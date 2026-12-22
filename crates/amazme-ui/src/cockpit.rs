//! Top-level GPUI desktop view (`CockpitView`) assembling TitleBar, 3-pane Resizable Layout,
//! Conversation + Codex-grade Composer, 4-in-1 Inspector, centered 2-column Settings Dialog,
//! floating Notifications, `⌘K` Command Palette, and cross-platform shortcuts.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use amazme_core::{
    AppState, ApprovalDecision, ApprovalKind, ApprovalModePreset, ApprovalOutcome, BridgeAction,
    DEFAULT_INSPECTOR_WIDTH, DEFAULT_SIDEBAR_WIDTH, DiffFile as CoreDiffFile, HarnessCapabilities,
    HarnessEventKind, HarnessKind, MAX_INSPECTOR_WIDTH, MAX_SIDEBAR_WIDTH, MIN_INSPECTOR_WIDTH,
    MIN_SIDEBAR_WIDTH, ModelCatalogEntry, ModelSelection, NoticeLevel, Preferences,
    PromptAttachment, PromptMode, PromptRequest, ResolvedLocale, SessionId, SessionStatus,
    ThinkingLevel, WorkspaceEntry, parse_unified_diff,
};
use gpui_kit::component::{
    ResizablePanelEvent, ResizableState, WindowExt as _,
    command::CommandState,
    diff::{DiffFile as KitDiffFile, DiffMode, DiffState},
    h_resizable,
    input::{InputEvent, InputState, TextareaState},
    notification::{Notification, NotificationType},
    resizable_panel,
    status_bar::StatusBar,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{
    FilePreview, InspectorTab, ModelOption, SettingsTab, ToastLevel, ToastNotification, UiCommand,
    UiCommandSender, UiEvent,
};
use crate::composer::{
    ComposerHandlers, ComposerProps, effective_thinking_levels, extract_at_mention_query,
    fuzzy_filter_models, fuzzy_filter_workspace_files, next_approval_mode,
    ordered_model_picker_items, render_composer, strip_trailing_at_mention,
};
use crate::conversation::{
    ConversationHandlers, ConversationProps, ErrorCtaAction, render_conversation,
};
use crate::i18n::{resolve_locale, strings};
use crate::inspector::{
    DiffTabSurface, InspectorHandlers, InspectorProps, render_inspector, synthesize_unified_patch,
};
use crate::palette::{PaletteAction, build_palette_commands_localized, render_command_palette};
use crate::settings::{SettingsCallbacks, SettingsView};
use crate::sidebar::{SidebarHandlers, SidebarProps, render_sidebar};
use crate::terminal::{TerminalBridgeEnv, TerminalPaneView};
use crate::theme::{palette, set_theme_mode, set_theme_preference_in_window, toggle_theme};
use crate::titlebar::{TitlebarHandlers, TitlebarProps, render_titlebar};

actions!(
    amazme_ui,
    [
        TogglePalette,
        ToggleSidebar,
        ToggleInspector,
        FocusTerminal,
        NewSession,
        OpenWorkspacePicker,
        CloseActiveSession,
        OpenSettings,
        OpenModelPicker,
        FocusComposer,
        CyclePermissionMode,
        ToggleTheme,
        DismissOrAbort,
        ApproveTopPending,
        DenyTopPending,
    ]
);

#[cfg(target_os = "macos")]
macro_rules! mod_key {
    ($k:literal) => {
        concat!("cmd-", $k)
    };
}

#[cfg(not(target_os = "macos"))]
macro_rules! mod_key {
    ($k:literal) => {
        concat!("ctrl-", $k)
    };
}

/// Register all global AmazMe cockpit keyboard shortcuts on the GPUI `App`.
pub fn bind_cockpit_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(mod_key!(","), OpenSettings, Some("Cockpit")),
        KeyBinding::new(mod_key!("k"), TogglePalette, Some("Cockpit")),
        KeyBinding::new(mod_key!("/"), OpenModelPicker, Some("Cockpit")),
        KeyBinding::new(mod_key!("b"), ToggleSidebar, Some("Cockpit")),
        KeyBinding::new(mod_key!("i"), ToggleInspector, Some("Cockpit")),
        KeyBinding::new(mod_key!("j"), FocusTerminal, Some("Cockpit")),
        KeyBinding::new(mod_key!("n"), NewSession, Some("Cockpit")),
        KeyBinding::new(mod_key!("o"), OpenWorkspacePicker, Some("Cockpit")),
        KeyBinding::new(mod_key!("w"), CloseActiveSession, Some("Cockpit")),
        KeyBinding::new(mod_key!("l"), FocusComposer, Some("Cockpit")),
        KeyBinding::new(mod_key!("shift-t"), ToggleTheme, Some("Cockpit")),
        KeyBinding::new(
            "shift-tab",
            CyclePermissionMode,
            Some("Cockpit && !Terminal"),
        ),
        // Scope Escape so focused embedded PTY terminals receive raw 0x1b.
        KeyBinding::new("escape", DismissOrAbort, Some("Cockpit && !Terminal")),
        // Scope quick approval keys strictly to the Approvals panel when not typing in an Input.
        KeyBinding::new(
            mod_key!("enter"),
            ApproveTopPending,
            Some("Approvals && !Input"),
        ),
        KeyBinding::new(
            mod_key!("backspace"),
            DenyTopPending,
            Some("Approvals && !Input"),
        ),
    ]);
}

fn push_toast_notification(toast: &ToastNotification, window: &mut Window, cx: &mut App) {
    let ntype = match toast.level {
        ToastLevel::Info => NotificationType::Info,
        ToastLevel::Success => NotificationType::Success,
        ToastLevel::Warning => NotificationType::Warning,
        ToastLevel::Error => NotificationType::Error,
    };
    let notif = match &toast.body {
        Some(body) if !body.is_empty() => Notification::new()
            .with_type(ntype)
            .title(toast.title.clone())
            .message(body.clone())
            .autohide(true),
        _ => Notification::new()
            .with_type(ntype)
            .message(toast.title.clone())
            .autohide(true),
    };
    window.push_notification(notif, cx);
}

/// Top-level native GPUI cockpit view driven by `AppState` and bidirectional `UiCommand`/`UiEvent`.
pub struct CockpitView {
    focus_handle: FocusHandle,
    approvals_focus_handle: FocusHandle,
    state: AppState,
    preferences: Preferences,
    locale: ResolvedLocale,
    cmd_tx: UiCommandSender,
    bridge_env: Option<TerminalBridgeEnv>,

    // Layout & navigation state
    sidebar_visible: bool,
    sidebar_width: f32,
    inspector_visible: bool,
    inspector_width: f32,
    inspector_tab: InspectorTab,
    palette_open: bool,
    history_expanded: bool,
    selected_new_harness: HarnessKind,
    pre_session_thinking: ThinkingLevel,

    // Persistent modal & input entities
    settings_view: Entity<SettingsView>,
    composer_state: Entity<TextareaState>,
    model_search_input: Entity<InputState>,
    file_search_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    composer_approval_inputs: HashMap<String, Entity<InputState>>,
    composer_approval_input_subs: HashMap<String, Subscription>,
    inspector_approval_inputs: HashMap<String, Entity<InputState>>,
    inspector_approval_input_subs: HashMap<String, Subscription>,
    command_state: Entity<CommandState>,
    resizable_state: Entity<ResizableState>,
    resizable_sub: Option<Subscription>,
    terminal_view: Entity<TerminalPaneView>,
    timeline_scroll_handle: ScrollHandle,
    preview_scroll_handle: ScrollHandle,

    // Composer popovers, mentions & attachments
    model_popover_open: bool,
    model_selected_index: usize,
    at_mention_selected_index: usize,
    thinking_popover_open: bool,
    permission_popover_open: bool,
    attach_popover_open: bool,
    prompt_mode: PromptMode,
    pending_initial_prompt: Option<PromptRequest>,
    attach_desktop_context: bool,
    attached_files: Vec<PathBuf>,
    session_models: HashMap<SessionId, Vec<ModelOption>>,

    // Sidebar session management local state
    expanded_session_groups: HashSet<String>,
    renaming_session_id: Option<SessionId>,
    confirm_close_session_id: Option<SessionId>,

    // Diff & file preview state
    workspace_diffs: Vec<CoreDiffFile>,
    selected_diff_path: Option<String>,
    diff_surface: DiffTabSurface,
    diff_state: Entity<DiffState>,
    file_preview: Option<FilePreview>,

    // Per-card disclosure toggles
    expanded_tools: HashSet<String>,
    expanded_tool_groups: HashSet<String>,
    expanded_thinking: HashSet<String>,
    expanded_sandboxes: HashSet<String>,

    _subscriptions: Vec<Subscription>,
}

impl CockpitView {
    /// Construct a new [`CockpitView`] wired to an initial [`AppState`], [`UiCommandSender`],
    /// and optional loopback [`TerminalBridgeEnv`].
    pub fn new(
        window: &mut Window,
        initial_state: AppState,
        cmd_tx: UiCommandSender,
        bridge_env: Option<TerminalBridgeEnv>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let approvals_focus_handle = cx.focus_handle();
        let preferences = Preferences::default();
        let locale = resolve_locale(preferences.language);
        let t = strings(locale);

        let composer_state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t.composer_placeholder_enter)
                .auto_grow(2, 7)
                .soft_wrap(true)
                .submit_on_enter(true)
        });
        let model_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.composer_model_search));
        let file_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.inspector_files_search));
        let rename_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t.sidebar_rename_placeholder));

        let command_state = cx.new(|cx| CommandState::new(window, cx));
        let resizable_state = cx.new(|_| ResizableState::default());
        let diff_state = cx.new(|cx| DiffState::new(Vec::<KitDiffFile>::new(), cx));

        let initial_cwd = initial_state
            .active_workspace()
            .map(|w| w.path.clone())
            .or_else(|| initial_state.desktop_context.active_workspace.clone());
        let terminal_view = cx.new(|cx| {
            let mut tv = TerminalPaneView::new(initial_cwd, bridge_env.clone(), cx);
            tv.set_locale(locale, cx);
            tv
        });

        // Pre-built persistent SettingsView (never constructed inside `window.open_dialog` closure)
        let weak_self = cx.weak_entity();
        let settings_callbacks = SettingsCallbacks {
            on_update_preferences: {
                let weak = weak_self.clone();
                Rc::new(move |prefs, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.apply_and_persist_preferences(prefs, window, cx);
                    });
                })
            },
            on_update_provider: {
                let weak = weak_self.clone();
                Rc::new(move |req, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.send_cmd(UiCommand::UpdateProviderConfig(req));
                        cx.notify();
                    });
                })
            },
            on_refresh_providers: {
                let weak = weak_self.clone();
                Rc::new(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.send_cmd(UiCommand::RefreshProviders);
                        cx.notify();
                    });
                })
            },
            on_refresh_harnesses: {
                let weak = weak_self.clone();
                Rc::new(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.send_cmd(UiCommand::RefreshHarnesses);
                        cx.notify();
                    });
                })
            },
            on_test_harness: {
                let weak = weak_self;
                Rc::new(move |slug, command, args, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.send_cmd(UiCommand::TestHarnessCommand {
                            harness_slug: slug,
                            command,
                            args,
                        });
                        cx.notify();
                    });
                })
            },
            on_close: Rc::new(|window, cx| {
                window.close_dialog(cx);
            }),
        };
        let settings_view = cx.new(|cx| {
            SettingsView::new(
                window,
                locale,
                preferences.clone(),
                bridge_env.clone(),
                settings_callbacks,
                cx,
            )
        });

        let selected_new_harness = initial_state
            .discovered_harnesses
            .iter()
            .find(|h| h.available)
            .map(|h| h.kind.clone())
            .unwrap_or(HarnessKind::Pi);

        let composer_sub = cx.subscribe_in(
            &composer_state,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { secondary, shift } => {
                    if !*shift && !*secondary && this.has_active_at_mention_matches(cx) {
                        this.confirm_at_mention(window, cx);
                        return;
                    }
                    let should_send = if this.preferences.send_on_enter {
                        !*shift
                    } else {
                        *secondary
                    };
                    if should_send {
                        this.submit_prompt(window, cx);
                    }
                }
                InputEvent::Change => {
                    this.at_mention_selected_index = 0;
                    cx.notify();
                }
                _ => {}
            },
        );
        let model_search_sub = cx.subscribe_in(
            &model_search_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.model_selected_index = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } if this.model_popover_open => {
                    this.confirm_selected_model(window, cx);
                }
                _ => {}
            },
        );
        let file_search_sub = cx.subscribe(&file_search_input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let rename_sub = cx.subscribe_in(
            &rename_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.commit_session_rename(window, cx);
                }
            },
        );
        // Live OS Light/Dark appearance tracking when `ThemePreference::System` is active.
        let appearance_weak = cx.weak_entity();
        let appearance_sub = window.observe_window_appearance(move |window, cx| {
            let _ = appearance_weak.update(cx, |this, cx| {
                if this.preferences.theme_mode == amazme_core::ThemePreference::System {
                    set_theme_preference_in_window(
                        amazme_core::ThemePreference::System,
                        window,
                        cx,
                    );
                    cx.notify();
                }
            });
        });

        let mut view = Self {
            focus_handle,
            approvals_focus_handle,
            state: initial_state,
            preferences,
            locale,
            cmd_tx,
            bridge_env,
            sidebar_visible: true,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            inspector_visible: true,
            inspector_width: DEFAULT_INSPECTOR_WIDTH,
            inspector_tab: InspectorTab::DiffFiles,
            palette_open: false,
            history_expanded: false,
            selected_new_harness,
            pre_session_thinking: ThinkingLevel::Medium,
            settings_view,
            composer_state,
            model_search_input,
            file_search_input,
            rename_input,
            composer_approval_inputs: HashMap::new(),
            composer_approval_input_subs: HashMap::new(),
            inspector_approval_inputs: HashMap::new(),
            inspector_approval_input_subs: HashMap::new(),
            command_state,
            resizable_state,
            resizable_sub: None,
            terminal_view,
            timeline_scroll_handle: ScrollHandle::new(),
            preview_scroll_handle: ScrollHandle::new(),
            model_popover_open: false,
            model_selected_index: 0,
            at_mention_selected_index: 0,
            thinking_popover_open: false,
            permission_popover_open: false,
            attach_popover_open: false,
            prompt_mode: PromptMode::Normal,
            pending_initial_prompt: None,
            attach_desktop_context: false,
            attached_files: Vec::new(),
            session_models: HashMap::new(),
            expanded_session_groups: HashSet::new(),
            renaming_session_id: None,
            confirm_close_session_id: None,
            workspace_diffs: Vec::new(),
            selected_diff_path: None,
            diff_surface: DiffTabSurface::DiffView,
            diff_state,
            file_preview: None,
            expanded_tools: HashSet::new(),
            expanded_tool_groups: HashSet::new(),
            expanded_thinking: HashSet::new(),
            expanded_sandboxes: HashSet::new(),
            _subscriptions: vec![
                composer_sub,
                model_search_sub,
                file_search_sub,
                rename_sub,
                appearance_sub,
            ],
        };
        view.attach_resizable_subscription(cx);
        view.sync_diff_state(cx);
        view.sync_approval_inputs(window, cx);
        view.sync_settings_view(cx);
        view
    }

    /// Return the currently active resolved UI locale (for native menu bar synchronization).
    pub fn current_locale(&self) -> ResolvedLocale {
        self.locale
    }

    /// Apply persisted layout, locale, theme, and harness preferences onto the cockpit view.
    pub fn apply_preferences(&mut self, prefs: &Preferences, cx: &mut Context<Self>) {
        let sanitized = prefs.clone().sanitized();
        let next_locale = resolve_locale(sanitized.language);
        let send_on_enter = sanitized.send_on_enter;

        let layout_changed = (self.sidebar_width - sanitized.sidebar_width).abs() > 0.5
            || self.sidebar_visible != sanitized.sidebar_visible
            || (self.inspector_width - sanitized.inspector_width).abs() > 0.5
            || self.inspector_visible != sanitized.inspector_visible;

        self.sidebar_width = sanitized.sidebar_width;
        self.sidebar_visible = sanitized.sidebar_visible;
        self.inspector_width = sanitized.inspector_width;
        self.inspector_visible = sanitized.inspector_visible;
        let prev_harness = self.selected_new_harness.clone();
        let prev_default_thinking = self
            .preferences
            .default_model_for(&prev_harness)
            .and_then(|sel| sel.thinking_level);
        if let Some(ref default_harness) = sanitized.default_harness {
            self.selected_new_harness = default_harness.clone();
        }
        let next_default_thinking = sanitized
            .default_model_for(&self.selected_new_harness)
            .and_then(|sel| sel.thinking_level);
        // Only adopt default-model thinking when the harness or its configured default thinking
        // actually changed (e.g. initial load or Settings edit), never clobbering an explicit
        // pre-session thinking override on unrelated `PreferencesUpdated` events.
        if let Some(def_thinking) = next_default_thinking
            && (self.selected_new_harness != prev_harness
                || next_default_thinking != prev_default_thinking)
        {
            self.pre_session_thinking = def_thinking;
        }
        self.locale = next_locale;
        self.preferences = sanitized;

        self.composer_state.update(cx, |ta, cx| {
            ta.set_submit_on_enter(send_on_enter, cx);
        });
        self.terminal_view.update(cx, |tv, cx| {
            tv.set_locale(next_locale, cx);
        });
        if layout_changed {
            self.rebuild_resizable_state(cx);
        }
        self.sync_settings_view(cx);
        cx.notify();
    }

    /// Apply preferences when a `&mut Window` is available (also updates live input placeholders and theme).
    pub fn apply_preferences_in_window(
        &mut self,
        prefs: &Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_theme = self.preferences.theme_mode;
        self.apply_preferences(prefs, cx);
        if self.preferences.theme_mode != prev_theme
            || self.preferences.theme_mode == amazme_core::ThemePreference::System
        {
            set_theme_preference_in_window(self.preferences.theme_mode, window, cx);
        }
        self.refresh_localized_placeholders(window, cx);
    }

    fn apply_and_persist_preferences(
        &mut self,
        prefs: Preferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sanitized = prefs.sanitized();
        set_theme_preference_in_window(sanitized.theme_mode, window, cx);
        self.apply_preferences(&sanitized, cx);
        self.refresh_localized_placeholders(window, cx);
        self.send_cmd(UiCommand::UpdatePreferences(Box::new(sanitized)));
        cx.notify();
    }

    fn refresh_localized_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = strings(self.locale);
        let composer_ph = if self.preferences.send_on_enter {
            t.composer_placeholder_enter
        } else {
            t.composer_placeholder_cmd_enter
        };
        self.composer_state.update(cx, |ta, cx| {
            ta.set_placeholder(composer_ph, window, cx);
        });
        self.model_search_input.update(cx, |inp, cx| {
            inp.set_placeholder(t.composer_model_search, window, cx);
        });
        self.file_search_input.update(cx, |inp, cx| {
            inp.set_placeholder(t.inspector_files_search, window, cx);
        });
        self.rename_input.update(cx, |inp, cx| {
            inp.set_placeholder(t.sidebar_rename_placeholder, window, cx);
        });
        self.settings_view.update(cx, |sv, cx| {
            sv.refresh_placeholders(window, cx);
        });
    }

    fn flattened_model_catalog(&self) -> Vec<ModelCatalogEntry> {
        let mut out = Vec::new();
        for entries in self.state.model_catalog.values() {
            for entry in entries {
                if !out.iter().any(|e: &ModelCatalogEntry| {
                    e.provider == entry.provider && e.model_id == entry.model_id
                }) {
                    out.push(entry.clone());
                }
            }
        }
        out
    }

    fn sync_settings_view(&self, cx: &mut Context<Self>) {
        let locale = self.locale;
        let prefs = self.preferences.clone();
        let harnesses = self.state.discovered_harnesses.clone();
        let providers = self.state.providers.clone();
        let catalog = self.flattened_model_catalog();
        let bridge_env = self.bridge_env.clone();
        self.settings_view.update(cx, |sv, cx| {
            sv.sync_data(locale, prefs, harnesses, providers, catalog, bridge_env, cx);
        });
    }

    /// Open the centered 2-column Settings Dialog (reusing the persistent `Entity<SettingsView>`).
    pub fn open_settings(
        &mut self,
        tab: Option<SettingsTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(target_tab) = tab {
            self.settings_view.update(cx, |sv, cx| {
                sv.set_tab(target_tab, cx);
            });
        }
        self.sync_settings_view(cx);
        self.send_cmd(UiCommand::RefreshProviders);
        if window.has_active_dialog(cx) {
            return;
        }
        let view = self.settings_view.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .centered()
                .w(px(760.))
                .p_0()
                .overlay(true)
                .overlay_closable(true)
                .keyboard(true)
                .close_button(false)
                .on_close(|_, _, _| {})
                .content({
                    let v = view.clone();
                    move |content, _, _| content.p_0().child(v.clone())
                })
        });
    }

    /// Launch the native OS directory picker (`NSOpenPanel` on macOS) to add a workspace folder.
    fn pick_workspace_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = strings(self.locale);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t.sidebar_open_folder_prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |view, _, cx| {
                    view.add_workspace_path(dir, cx);
                });
            }
        })
        .detach();
    }

    fn add_workspace_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.state.add_workspace(WorkspaceEntry::from_path(&path));
        self.send_cmd(UiCommand::AddWorkspace { path: path.clone() });
        self.send_cmd(UiCommand::ListWorkspaceFiles {
            workspace_path: Some(path),
        });
        cx.notify();
    }

    fn sync_approval_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = strings(self.locale);
        let active_ids: HashSet<String> = self
            .state
            .approval_inbox
            .items()
            .iter()
            .map(|item| item.request.id.clone())
            .collect();

        self.composer_approval_inputs
            .retain(|req_id, _| active_ids.contains(req_id));
        self.composer_approval_input_subs
            .retain(|req_id, _| active_ids.contains(req_id));
        self.inspector_approval_inputs
            .retain(|req_id, _| active_ids.contains(req_id));
        self.inspector_approval_input_subs
            .retain(|req_id, _| active_ids.contains(req_id));

        let pending_snapshot: Vec<_> = self.state.approval_inbox.items().to_vec();
        for item in pending_snapshot {
            let req_id = item.request.id.clone();
            let placeholder = item
                .request
                .placeholder
                .clone()
                .unwrap_or_else(|| t.approval_reply_placeholder.to_owned());

            // Keep distinct InputState entities for Composer takeover vs Inspector Inbox so the same
            // Entity<InputState> is never mounted twice in the same GPUI frame.
            if !self.composer_approval_inputs.contains_key(&req_id) {
                let ph = placeholder.clone();
                let input_entity = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
                let sid = item.request.session_id.clone();
                let rid = req_id.clone();
                let kind = item.request.kind;
                let sub = cx.subscribe_in(
                    &input_entity,
                    window,
                    move |this, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.submit_approval_reply(
                                sid.clone(),
                                rid.clone(),
                                kind,
                                true,
                                window,
                                cx,
                            );
                        }
                    },
                );
                self.composer_approval_inputs
                    .insert(req_id.clone(), input_entity);
                self.composer_approval_input_subs
                    .insert(req_id.clone(), sub);
            }

            if !self.inspector_approval_inputs.contains_key(&req_id) {
                let input_entity =
                    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                let sid = item.request.session_id.clone();
                let rid = req_id.clone();
                let kind = item.request.kind;
                let sub = cx.subscribe_in(
                    &input_entity,
                    window,
                    move |this, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.submit_approval_reply(
                                sid.clone(),
                                rid.clone(),
                                kind,
                                false,
                                window,
                                cx,
                            );
                        }
                    },
                );
                self.inspector_approval_inputs
                    .insert(req_id.clone(), input_entity);
                self.inspector_approval_input_subs.insert(req_id, sub);
            }
        }
    }

    fn submit_approval_reply(
        &mut self,
        session_id: SessionId,
        request_id: String,
        kind: ApprovalKind,
        from_composer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let primary = if from_composer {
            &self.composer_approval_inputs
        } else {
            &self.inspector_approval_inputs
        };
        let secondary = if from_composer {
            &self.inspector_approval_inputs
        } else {
            &self.composer_approval_inputs
        };
        let text = primary
            .get(&request_id)
            .map(|inp| inp.read(cx).value().trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                secondary
                    .get(&request_id)
                    .map(|inp| inp.read(cx).value().trim().to_owned())
            })
            .unwrap_or_default();
        if let Some(inp) = self.composer_approval_inputs.get(&request_id) {
            inp.update(cx, |i, cx| i.set_value("", window, cx));
        }
        if let Some(inp) = self.inspector_approval_inputs.get(&request_id) {
            inp.update(cx, |i, cx| i.set_value("", window, cx));
        }
        let outcome = if kind == ApprovalKind::ExtensionInput {
            ApprovalOutcome::Input { value: text }
        } else {
            ApprovalOutcome::Deny {
                reason: if text.is_empty() { None } else { Some(text) },
            }
        };
        let decision = ApprovalDecision {
            request_id: request_id.clone(),
            outcome: outcome.clone(),
        };
        self.state.resolve_approval(&request_id, outcome);
        self.send_cmd(UiCommand::ResolveApproval {
            session_id,
            decision,
        });
        self.sync_approval_inputs(window, cx);
        cx.notify();
    }

    fn attach_resizable_subscription(&mut self, cx: &mut Context<Self>) {
        let state_entity = self.resizable_state.clone();
        let sub = cx.subscribe(
            &state_entity,
            |this, state, event: &ResizablePanelEvent, cx| {
                if matches!(event, ResizablePanelEvent::Resized) {
                    let sizes = state.read(cx).sizes().clone();
                    let mut changed = false;
                    if this.sidebar_visible
                        && sizes.len() >= 2
                        && let Some(&w) = sizes.first()
                    {
                        let clamped = f32::from(w).clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
                        if (clamped - this.sidebar_width).abs() > 1.0 {
                            this.sidebar_width = clamped;
                            changed = true;
                        }
                    }
                    if this.inspector_visible
                        && let Some(&w) = sizes.last()
                        && sizes.len() >= 2
                    {
                        let clamped = f32::from(w).clamp(MIN_INSPECTOR_WIDTH, MAX_INSPECTOR_WIDTH);
                        if (clamped - this.inspector_width).abs() > 1.0 {
                            this.inspector_width = clamped;
                            changed = true;
                        }
                    }
                    if changed {
                        this.persist_layout();
                    }
                }
            },
        );
        self.resizable_sub = Some(sub);
    }

    fn rebuild_resizable_state(&mut self, cx: &mut Context<Self>) {
        self.resizable_state = cx.new(|_| ResizableState::default());
        self.attach_resizable_subscription(cx);
    }

    fn persist_layout(&self) {
        self.send_cmd(UiCommand::UpdateLayout {
            sidebar_width: self.sidebar_width,
            inspector_width: self.inspector_width,
            sidebar_visible: self.sidebar_visible,
            inspector_visible: self.inspector_visible,
        });
    }

    fn set_sidebar_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.sidebar_visible != visible {
            self.sidebar_visible = visible;
            self.preferences.sidebar_visible = visible;
            self.rebuild_resizable_state(cx);
            self.persist_layout();
        }
    }

    fn set_inspector_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.inspector_visible != visible {
            self.inspector_visible = visible;
            self.preferences.inspector_visible = visible;
            self.rebuild_resizable_state(cx);
            self.persist_layout();
        }
    }

    fn is_timeline_near_bottom(&self) -> bool {
        let max_y = f32::from(self.timeline_scroll_handle.max_offset().y);
        if max_y <= 1.0 {
            return true;
        }
        let cur_y = f32::from(self.timeline_scroll_handle.offset().y);
        (max_y + cur_y) <= 48.0
    }

    fn active_session_capabilities(&self) -> HarnessCapabilities {
        let target_harness = self
            .state
            .active_session()
            .map(|s| &s.summary.harness)
            .unwrap_or(&self.selected_new_harness);
        if let Some(found) = self
            .state
            .discovered_harnesses
            .iter()
            .find(|h| &h.kind == target_harness)
        {
            return found.capabilities;
        }
        match target_harness {
            HarnessKind::Pi => HarnessCapabilities {
                supports_fork: true,
                supports_tree: true,
                supports_steer: true,
                supports_follow_up: true,
                supports_thinking_level: true,
                supports_approval: true,
                supports_compaction: true,
                supports_bash: true,
            },
            HarnessKind::DeepSeekHarness => HarnessCapabilities {
                supports_thinking_level: true,
                supports_approval: true,
                ..HarnessCapabilities::default()
            },
            _ => HarnessCapabilities {
                supports_approval: true,
                ..HarnessCapabilities::default()
            },
        }
    }

    /// Merge live session models with the stateless global model catalog so model picking
    /// works seamlessly BOTH before and during sessions.
    fn merged_available_models(&self) -> Vec<ModelOption> {
        let mut out: Vec<ModelOption> = Vec::new();
        if let Some(sid) = self.state.active_session_id.as_ref()
            && let Some(live) = self.session_models.get(sid)
        {
            for m in live {
                if !out
                    .iter()
                    .any(|e| e.provider == m.provider && e.model_id == m.model_id)
                {
                    out.push(m.clone());
                }
            }
        }
        for entries in self.state.model_catalog.values() {
            for entry in entries {
                if !out
                    .iter()
                    .any(|e| e.provider == entry.provider && e.model_id == entry.model_id)
                {
                    out.push(ModelOption::from(entry));
                }
            }
        }
        out
    }

    /// Push a [`UiEvent`] from `amazme-app` into the cockpit view and trigger a GPUI re-render.
    pub fn apply_ui_event(&mut self, event: UiEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            UiEvent::StateUpdated(next_state) => {
                let prev_active_sid = self.state.active_session_id.clone();
                let prev_session_diffs = self
                    .state
                    .active_session()
                    .map(|s| s.diffs.clone())
                    .unwrap_or_default();
                let prev_entry_count = self
                    .state
                    .active_session()
                    .map(|s| s.entries.len())
                    .unwrap_or(0);
                let stick = self.is_timeline_near_bottom();

                self.state = *next_state;

                if !self.state.discovered_harnesses.is_empty()
                    && !self
                        .state
                        .discovered_harnesses
                        .iter()
                        .any(|h| h.available && h.kind == self.selected_new_harness)
                {
                    let ws_default = self
                        .state
                        .active_workspace()
                        .and_then(|w| w.default_harness.clone())
                        .filter(|kind| {
                            self.state
                                .discovered_harnesses
                                .iter()
                                .any(|h| h.available && &h.kind == kind)
                        });
                    if let Some(best) = ws_default.or_else(|| {
                        self.state
                            .discovered_harnesses
                            .iter()
                            .find(|h| h.available)
                            .map(|h| h.kind.clone())
                    }) {
                        self.selected_new_harness = best;
                    }
                }

                let new_workspace = self
                    .state
                    .active_workspace()
                    .map(|w| w.path.clone())
                    .or_else(|| self.state.desktop_context.active_workspace.clone());
                let active_sid_str = self
                    .state
                    .active_session_id
                    .as_ref()
                    .map(|id| id.as_str().to_owned());
                self.terminal_view.update(cx, |term, cx| {
                    term.set_workspace_cwd(new_workspace, cx);
                    term.set_active_session_id(active_sid_str);
                });

                if let Some(sid) = self.state.active_session_id.clone()
                    && let Some(queued_prompt) = self.pending_initial_prompt.take()
                {
                    self.send_cmd(UiCommand::SendPrompt {
                        session_id: sid,
                        request: queued_prompt,
                    });
                }

                let next_session_diffs = self
                    .state
                    .active_session()
                    .map(|s| s.diffs.clone())
                    .unwrap_or_default();
                if self.workspace_diffs.is_empty()
                    && (self.state.active_session_id != prev_active_sid
                        || next_session_diffs != prev_session_diffs)
                {
                    self.sync_diff_state(cx);
                }

                let next_entry_count = self
                    .state
                    .active_session()
                    .map(|s| s.entries.len())
                    .unwrap_or(0);
                if stick && next_entry_count > prev_entry_count {
                    self.timeline_scroll_handle.scroll_to_bottom();
                }

                self.sync_approval_inputs(window, cx);
                self.sync_settings_view(cx);
            }
            UiEvent::HarnessEventReceived(ev) => {
                let affects_diff = matches!(
                    ev.kind,
                    HarnessEventKind::DiffUpdated(_)
                        | HarnessEventKind::ToolCallFinished(amazme_core::ToolCallState {
                            diff: Some(_),
                            ..
                        })
                );
                let affects_approvals = matches!(
                    ev.kind,
                    HarnessEventKind::ApprovalRequested(_)
                        | HarnessEventKind::ApprovalResolved { .. }
                );
                let affects_timeline = matches!(
                    ev.kind,
                    HarnessEventKind::TimelineAppended(_)
                        | HarnessEventKind::TextDelta { .. }
                        | HarnessEventKind::ThinkingDelta { .. }
                        | HarnessEventKind::ToolCallStarted(_)
                        | HarnessEventKind::ToolCallFinished(_)
                        | HarnessEventKind::ApprovalRequested(_)
                        | HarnessEventKind::CompactionFinished { .. }
                );
                let stick = affects_timeline && self.is_timeline_near_bottom();
                let is_active = self.state.active_session_id.as_ref() == Some(&ev.session_id);

                self.state.apply_harness_event(*ev);

                if affects_diff && is_active {
                    self.sync_diff_state(cx);
                }
                if affects_approvals {
                    self.sync_approval_inputs(window, cx);
                }
                if stick && is_active {
                    self.timeline_scroll_handle.scroll_to_bottom();
                }
            }
            UiEvent::BridgeActionReceived(action) => {
                self.handle_bridge_action(action, window, cx);
            }
            UiEvent::GitDiffLoaded {
                workspace_path: _,
                files,
            } => {
                self.workspace_diffs = files;
                if self.selected_diff_path.is_none()
                    || !self
                        .workspace_diffs
                        .iter()
                        .any(|f| Some(f.path.as_str()) == self.selected_diff_path.as_deref())
                {
                    self.selected_diff_path = self.workspace_diffs.first().map(|f| f.path.clone());
                }
                self.sync_diff_state(cx);
                if let Some(ref sel) = self.selected_diff_path {
                    self.diff_state.update(cx, |ds, cx| {
                        ds.scroll_to_file(sel, cx);
                    });
                }
            }
            UiEvent::FilePreviewLoaded(preview) => {
                self.state.desktop_context.active_file = Some(preview.path.clone());
                if !self
                    .state
                    .desktop_context
                    .open_files
                    .contains(&preview.path)
                {
                    self.state
                        .desktop_context
                        .open_files
                        .push(preview.path.clone());
                }
                let scroll_line = preview.line;
                self.file_preview = Some(preview);
                self.set_inspector_visible(true, cx);
                self.inspector_tab = InspectorTab::DiffFiles;
                self.diff_surface = DiffTabSurface::FilePreview;
                if let Some(ln) = scroll_line {
                    let target_idx = (ln as usize).saturating_sub(4);
                    self.preview_scroll_handle.scroll_to_top_of_item(target_idx);
                } else {
                    self.preview_scroll_handle.set_offset(point(px(0.), px(0.)));
                }
            }
            UiEvent::SessionTreeLoaded { session_id, tree } => {
                if let Some(session) = self.state.session_mut(&session_id) {
                    session.session_tree = Some(tree);
                }
            }
            UiEvent::AvailableModelsLoaded { session_id, models } => {
                if !models.is_empty()
                    && let Some(sid) = session_id.or_else(|| self.state.active_session_id.clone())
                {
                    self.session_models.insert(sid, models);
                }
            }
            UiEvent::ModelCatalogLoaded(catalog) => {
                self.state.set_harness_models("default", catalog);
                self.sync_settings_view(cx);
            }
            UiEvent::ProvidersLoaded(providers) => {
                self.state.set_providers(providers);
                self.sync_settings_view(cx);
            }
            UiEvent::HistoricalSessionsLoaded(entries) => {
                self.state.set_historical_sessions(entries);
            }
            UiEvent::WorkspaceFilesLoaded {
                workspace_path: _,
                files,
            } => {
                self.state.set_workspace_files(files);
            }
            UiEvent::PreferencesUpdated(prefs) => {
                self.apply_preferences_in_window(&prefs, window, cx);
            }
            UiEvent::HarnessTestCompleted {
                harness_slug,
                ok,
                message,
            } => {
                let ntype = if ok {
                    NotificationType::Success
                } else {
                    NotificationType::Error
                };
                window.push_notification(
                    Notification::new()
                        .with_type(ntype)
                        .message(message.clone()),
                    cx,
                );
                self.settings_view.update(cx, |sv, cx| {
                    sv.record_harness_test_result(harness_slug, ok, message, cx);
                });
            }
            UiEvent::SessionCreationFailed { .. } => {
                // Runtime already emits the single localized ToastNotification for session creation failure.
                // Restore the queued prompt text, file attachments, and desktop context cleanly.
                if let Some(queued) = self.pending_initial_prompt.take() {
                    self.restore_queued_prompt(queued, window, cx);
                }
            }
            UiEvent::ToastNotification(toast) => {
                push_toast_notification(&toast, window, cx);
            }
            UiEvent::ThemeChanged(mode) => {
                set_theme_mode(mode, cx);
            }
        }
        cx.notify();
    }

    fn send_cmd(&self, cmd: UiCommand) {
        if let Err(err) = self.cmd_tx.send(cmd) {
            tracing::debug!(?err, "UI command channel closed");
        }
    }

    fn current_diff_files(&self) -> Vec<CoreDiffFile> {
        if !self.workspace_diffs.is_empty() {
            return self.workspace_diffs.clone();
        }
        self.state
            .active_session()
            .map(|s| s.diffs.clone())
            .unwrap_or_default()
    }

    fn sync_diff_state(&mut self, cx: &mut Context<Self>) {
        let files = self.current_diff_files();
        let patch = synthesize_unified_patch(&files);
        let parsed = if patch.trim().is_empty() {
            Vec::new()
        } else {
            KitDiffFile::parse(&patch).unwrap_or_default()
        };
        self.diff_state.update(cx, |diff_state, cx| {
            diff_state.set_files(parsed, cx);
        });
    }

    fn handle_bridge_action(
        &mut self,
        action: BridgeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            BridgeAction::OpenFile { path, line, .. } => {
                self.set_inspector_visible(true, cx);
                self.inspector_tab = InspectorTab::DiffFiles;
                self.diff_surface = DiffTabSurface::FilePreview;
                self.send_cmd(UiCommand::ReadWorkspaceFile { path, line });
            }
            BridgeAction::ShowDiff { path, patch } => {
                self.set_inspector_visible(true, cx);
                self.inspector_tab = InspectorTab::DiffFiles;
                self.diff_surface = DiffTabSurface::DiffView;
                if let Some(patch_text) = patch {
                    let parsed = parse_unified_diff(&patch_text);
                    if !parsed.is_empty() {
                        self.workspace_diffs = parsed;
                        self.sync_diff_state(cx);
                    }
                } else {
                    let workspace_path = self.state.active_workspace().map(|w| w.path.clone());
                    self.send_cmd(UiCommand::RefreshGitDiff { workspace_path });
                }
                if let Some(p) = path {
                    let s = p.display().to_string();
                    self.selected_diff_path = Some(s.clone());
                    self.diff_state.update(cx, |state, cx| {
                        state.scroll_to_file(&s, cx);
                    });
                }
            }
            BridgeAction::FocusSession { session_id } => {
                self.select_session_local(session_id, cx);
            }
            BridgeAction::Notify { level, title, body } => {
                let toast = ToastNotification {
                    id: format!("bridge-{}", chrono::Utc::now().timestamp_millis()),
                    level: match level {
                        NoticeLevel::Info => ToastLevel::Info,
                        NoticeLevel::Warning => ToastLevel::Warning,
                        NoticeLevel::Error => ToastLevel::Error,
                    },
                    title,
                    body: if body.is_empty() { None } else { Some(body) },
                };
                push_toast_notification(&toast, window, cx);
            }
            BridgeAction::SendPrompt {
                session_id,
                message,
                mode,
            } => {
                if let Some(sid) = session_id.or_else(|| self.state.active_session_id.clone()) {
                    self.send_cmd(UiCommand::SendPrompt {
                        session_id: sid,
                        request: PromptRequest {
                            message,
                            mode,
                            attachments: Vec::new(),
                            desktop_context: None,
                        },
                    });
                }
            }
            BridgeAction::Status | BridgeAction::GetContext | BridgeAction::ListSessions => {}
        }
    }

    fn select_session_local(&mut self, session_id: SessionId, cx: &mut Context<Self>) {
        self.confirm_close_session_id = None;
        self.state.select_session(&session_id);
        let active_sid_str = self
            .state
            .active_session_id
            .as_ref()
            .map(|id| id.as_str().to_owned());
        self.terminal_view.update(cx, |term, _| {
            term.set_active_session_id(active_sid_str);
        });
        self.send_cmd(UiCommand::SelectSession { session_id });
        self.sync_diff_state(cx);
    }

    fn restore_queued_prompt(
        &mut self,
        queued: PromptRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restore_text = queued.message;
        self.composer_state.update(cx, |input, cx| {
            input.set_value(&restore_text, window, cx);
        });
        for att in queued.attachments {
            if let PromptAttachment::FilePath { path } = att
                && !self.attached_files.contains(&path)
            {
                self.attached_files.push(path);
            }
        }
        if queued.desktop_context.is_some() {
            self.attach_desktop_context = true;
        }
    }

    fn create_session(&mut self, harness: HarnessKind, cx: &mut Context<Self>) {
        self.selected_new_harness = harness.clone();
        let workspace_path = self
            .state
            .active_workspace()
            .map(|w| w.path.clone())
            .or_else(|| self.state.desktop_context.active_workspace.clone());
        let preferred_model = self.preferences.default_model_for(&harness).cloned();
        let (provider, model_id) = match preferred_model {
            Some(sel) => (Some(sel.provider), Some(sel.model_id)),
            None => (None, None),
        };
        let thinking_level = Some(self.pre_session_thinking);
        self.send_cmd(UiCommand::CreateSession {
            harness,
            workspace_path,
            title: None,
            provider,
            model_id,
            thinking_level,
        });
        cx.notify();
    }

    fn request_close_session(&mut self, session_id: SessionId, cx: &mut Context<Self>) {
        let is_busy = self.state.session(&session_id).is_some_and(|s| {
            matches!(
                s.summary.status,
                SessionStatus::Streaming | SessionStatus::AwaitingApproval
            )
        });
        if is_busy && self.confirm_close_session_id.as_ref() != Some(&session_id) {
            self.confirm_close_session_id = Some(session_id);
            cx.notify();
            return;
        }
        self.confirm_close_session_id = None;
        self.session_models.remove(&session_id);
        self.state.remove_session(&session_id);
        self.send_cmd(UiCommand::CloseSession { session_id });
        self.sync_diff_state(cx);
        cx.notify();
    }

    fn start_session_rename(
        &mut self,
        session_id: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_title = self
            .state
            .session(&session_id)
            .map(|s| s.summary.title.clone())
            .unwrap_or_default();
        self.renaming_session_id = Some(session_id);
        self.rename_input.update(cx, |input, cx| {
            input.set_value(&current_title, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_session_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session_id) = self.renaming_session_id.take() else {
            return;
        };
        let title = self.rename_input.read(cx).value().trim().to_owned();
        self.rename_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        if !title.is_empty() {
            self.state.rename_session(&session_id, title.clone());
            self.send_cmd(UiCommand::RenameSession { session_id, title });
        }
        cx.notify();
    }

    fn attach_workspace_rel_file(
        &mut self,
        rel_path: String,
        strip_at_mention: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let full_path = self
            .state
            .active_workspace()
            .map(|w| w.path.join(&rel_path))
            .unwrap_or_else(|| PathBuf::from(&rel_path));
        if !self.attached_files.contains(&full_path) {
            self.attached_files.push(full_path);
        }
        if strip_at_mention {
            let current = self.composer_state.read(cx).value().to_string();
            let stripped = strip_trailing_at_mention(&current);
            self.composer_state.update(cx, |ta, cx| {
                ta.set_value(&stripped, window, cx);
                ta.focus(window, cx);
            });
        }
        self.attach_popover_open = false;
        cx.notify();
    }

    fn select_model(
        &mut self,
        provider: String,
        model_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model_popover_open = false;
        let current_thinking = self
            .state
            .active_session()
            .map(|s| s.summary.thinking_level)
            .unwrap_or(self.pre_session_thinking);
        let sel = ModelSelection::new(provider.clone(), model_id.clone())
            .with_thinking_level(Some(current_thinking));
        let target_harness = self
            .state
            .active_session()
            .map(|s| s.summary.harness.clone())
            .unwrap_or_else(|| self.selected_new_harness.clone());

        let mut next_prefs = self.preferences.clone();
        next_prefs.record_recent_model(sel.clone());
        next_prefs.set_default_model(&target_harness, Some(sel));
        self.apply_and_persist_preferences(next_prefs, window, cx);

        if let Some(session_id) = self.state.active_session_id.clone() {
            self.send_cmd(UiCommand::SetModel {
                session_id,
                provider,
                model_id,
            });
        }
        cx.notify();
    }

    fn toggle_favorite_model(
        &mut self,
        provider: String,
        model_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next_prefs = self.preferences.clone();
        next_prefs.toggle_favorite_model(ModelSelection::new(provider, model_id));
        self.apply_and_persist_preferences(next_prefs, window, cx);
    }

    fn set_thinking_level(&mut self, level: ThinkingLevel, cx: &mut Context<Self>) {
        self.thinking_popover_open = false;
        self.pre_session_thinking = level;
        if let Some(session_id) = self.state.active_session_id.clone() {
            self.send_cmd(UiCommand::SetThinkingLevel { session_id, level });
        }
        cx.notify();
    }

    fn set_approval_mode(
        &mut self,
        mode: ApprovalModePreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.permission_popover_open = false;
        if mode == ApprovalModePreset::FullAuto {
            let t = strings(self.locale);
            window.push_notification(
                Notification::warning(t.composer_permission_full_auto_warn),
                cx,
            );
        }
        if let Some(session_id) = self.state.active_session_id.clone() {
            self.send_cmd(UiCommand::SetApprovalMode { session_id, mode });
        } else {
            let mut next_prefs = self.preferences.clone();
            next_prefs.approval_mode = mode;
            self.apply_and_persist_preferences(next_prefs, window, cx);
        }
        cx.notify();
    }

    fn submit_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.composer_state.read(cx).value().to_string();
        let text = raw.trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.composer_state.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });

        let desktop_context =
            if self.attach_desktop_context && self.state.desktop_context.active_file.is_some() {
                Some(self.state.desktop_context.clone())
            } else {
                None
            };
        let attachments: Vec<PromptAttachment> = std::mem::take(&mut self.attached_files)
            .into_iter()
            .map(|path| PromptAttachment::FilePath { path })
            .collect();

        let Some(session_id) = self.state.active_session_id.clone() else {
            self.pending_initial_prompt = Some(PromptRequest {
                message: text,
                mode: PromptMode::Normal,
                attachments,
                desktop_context,
            });
            self.create_session(self.selected_new_harness.clone(), cx);
            let t = strings(self.locale);
            window.push_notification(Notification::info(t.composer_starting_session), cx);
            cx.notify();
            return;
        };

        self.state.auto_title_from_prompt(&session_id, &text);

        let is_streaming = self
            .state
            .active_session()
            .is_some_and(|s| s.summary.status == SessionStatus::Streaming);
        let caps = self.active_session_capabilities();
        let mode = if is_streaming {
            match self.prompt_mode {
                PromptMode::FollowUp if caps.supports_follow_up => PromptMode::FollowUp,
                PromptMode::Steer if caps.supports_steer => PromptMode::Steer,
                _ if caps.supports_steer => PromptMode::Steer,
                _ if caps.supports_follow_up => PromptMode::FollowUp,
                _ => PromptMode::Normal,
            }
        } else {
            PromptMode::Normal
        };

        self.send_cmd(UiCommand::SendPrompt {
            session_id,
            request: PromptRequest {
                message: text,
                mode,
                attachments,
                desktop_context,
            },
        });
        cx.notify();
    }

    fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_open = false;
        match action {
            PaletteAction::CreateSession(kind) => self.create_session(kind, cx),
            PaletteAction::SelectSession(session_id) => {
                self.select_session_local(session_id, cx);
            }
            PaletteAction::CloseActiveSession => {
                if let Some(sid) = self.state.active_session_id.clone() {
                    self.request_close_session(sid, cx);
                }
            }
            PaletteAction::OpenSettings(tab) => {
                self.open_settings(tab, window, cx);
            }
            PaletteAction::OpenModelPicker => {
                self.open_model_picker(window, cx);
            }
            PaletteAction::AddWorkspace => {
                self.pick_workspace_folder(window, cx);
            }
            PaletteAction::FocusComposer => {
                self.composer_state
                    .update(cx, |ta, cx| ta.focus(window, cx));
            }
            PaletteAction::SwitchLanguage(lang) => {
                let mut next = self.preferences.clone();
                next.language = lang;
                self.apply_and_persist_preferences(next, window, cx);
            }
            PaletteAction::ToggleTheme => {
                let mode = toggle_theme(cx);
                self.preferences.theme_mode = if mode.is_dark() {
                    amazme_core::ThemePreference::Dark
                } else {
                    amazme_core::ThemePreference::Light
                };
                self.send_cmd(UiCommand::ToggleTheme { mode });
                self.sync_settings_view(cx);
            }
            PaletteAction::ToggleSidebar => {
                self.set_sidebar_visible(!self.sidebar_visible, cx);
            }
            PaletteAction::ToggleInspector => {
                self.set_inspector_visible(!self.inspector_visible, cx);
            }
            PaletteAction::OpenInspectorTab(tab) => {
                self.open_inspector_tab(tab, window, cx);
            }
            PaletteAction::CompactActiveSession => {
                if self.active_session_capabilities().supports_compaction
                    && let Some(session_id) = self.state.active_session_id.clone()
                {
                    self.send_cmd(UiCommand::CompactSession {
                        session_id,
                        instructions: None,
                    });
                }
            }
            PaletteAction::AbortActiveSession => {
                if let Some(session_id) = self.state.active_session_id.clone() {
                    self.send_cmd(UiCommand::AbortSession { session_id });
                }
            }
            PaletteAction::RefreshGitDiff => {
                let workspace_path = self.state.active_workspace().map(|w| w.path.clone());
                self.send_cmd(UiCommand::RefreshGitDiff { workspace_path });
            }
            PaletteAction::RefreshHarnesses => {
                self.send_cmd(UiCommand::RefreshHarnesses);
            }
        }
        cx.notify();
    }

    fn open_inspector_tab(
        &mut self,
        tab: InspectorTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_inspector_visible(true, cx);
        self.inspector_tab = tab;
        if tab == InspectorTab::Terminal {
            let handle = self.terminal_view.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        } else if tab == InspectorTab::Approvals {
            window.focus(&self.approvals_focus_handle, cx);
        } else if tab == InspectorTab::ContextTree
            && self.active_session_capabilities().supports_tree
            && let Some(sid) = self.state.active_session_id.clone()
        {
            self.send_cmd(UiCommand::LoadSessionTree { session_id: sid });
        }
    }

    fn close_all_composer_popovers(&mut self) {
        self.model_popover_open = false;
        self.thinking_popover_open = false;
        self.permission_popover_open = false;
        self.attach_popover_open = false;
    }

    fn open_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_all_composer_popovers();
        self.model_popover_open = true;
        self.model_selected_index = 0;
        self.model_search_input.update(cx, |inp, cx| {
            inp.set_value("", window, cx);
            inp.focus(window, cx);
        });
        let harness = self
            .state
            .active_session()
            .map(|s| s.summary.harness.clone())
            .unwrap_or_else(|| self.selected_new_harness.clone());
        self.send_cmd(UiCommand::ListAvailableModels {
            harness: Some(harness),
        });
        cx.notify();
    }

    fn current_ordered_model_items(&self, cx: &App) -> Vec<ModelOption> {
        let available = self.merged_available_models();
        let query = self.model_search_input.read(cx).value().to_string();
        let filtered: Vec<ModelOption> = fuzzy_filter_models(&available, &query)
            .into_iter()
            .cloned()
            .collect();
        ordered_model_picker_items(
            &filtered,
            &self.preferences.favorite_models,
            &self.preferences.recent_models,
        )
    }

    fn navigate_model_picker(&mut self, delta: isize, cx: &mut Context<Self>) {
        let items = self.current_ordered_model_items(cx);
        let len = items.len();
        if len == 0 {
            self.model_selected_index = 0;
            return;
        }
        let cur = self.model_selected_index.min(len - 1) as isize;
        let next = (cur + delta).rem_euclid(len as isize) as usize;
        self.model_selected_index = next;
        cx.notify();
    }

    fn confirm_selected_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.current_ordered_model_items(cx);
        if items.is_empty() {
            return;
        }
        let idx = self.model_selected_index.min(items.len() - 1);
        let picked = &items[idx];
        self.select_model(picked.provider.clone(), picked.model_id.clone(), window, cx);
    }

    fn current_at_mention_matches(&self, cx: &App) -> Vec<String> {
        let text = self.composer_state.read(cx).value().to_string();
        let Some(query) = extract_at_mention_query(&text) else {
            return Vec::new();
        };
        fuzzy_filter_workspace_files(&self.state.workspace_files, query, 8)
            .into_iter()
            .map(|item| item.rel_path.clone())
            .collect()
    }

    fn has_active_at_mention_matches(&self, cx: &App) -> bool {
        !self.current_at_mention_matches(cx).is_empty()
    }

    fn navigate_at_mention(&mut self, delta: isize, cx: &mut Context<Self>) {
        let matches = self.current_at_mention_matches(cx);
        let len = matches.len();
        if len == 0 {
            self.at_mention_selected_index = 0;
            return;
        }
        let cur = self.at_mention_selected_index.min(len - 1) as isize;
        let next = (cur + delta).rem_euclid(len as isize) as usize;
        self.at_mention_selected_index = next;
        cx.notify();
    }

    fn confirm_at_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.current_at_mention_matches(cx);
        if matches.is_empty() {
            return;
        }
        let idx = self.at_mention_selected_index.min(matches.len() - 1);
        let rel_path = matches[idx].clone();
        self.at_mention_selected_index = 0;
        self.attach_workspace_rel_file(rel_path, true, window, cx);
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = true;
        self.command_state.update(cx, |cmd, cx| {
            cmd.set_query("", window, cx);
        });
        let cmd_state = self.command_state.clone();
        cmd_state.update(cx, |cmd, cx| {
            cmd.focus(window, cx);
        });
        cx.notify();
    }

    fn resolve_top_pending(&mut self, approve: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = self.state.approval_inbox.items().first().cloned() else {
            return;
        };
        let is_select_or_input = matches!(
            first.request.kind,
            ApprovalKind::ExtensionSelect | ApprovalKind::ExtensionInput
        );
        if approve && is_select_or_input {
            return;
        }
        let outcome = if approve {
            ApprovalOutcome::ApproveOnce
        } else if is_select_or_input {
            ApprovalOutcome::Cancel
        } else {
            ApprovalOutcome::Deny { reason: None }
        };
        let decision = ApprovalDecision {
            request_id: first.request.id.clone(),
            outcome,
        };
        self.state
            .resolve_approval(&decision.request_id, decision.outcome.clone());
        self.send_cmd(UiCommand::ResolveApproval {
            session_id: first.request.session_id,
            decision,
        });
        self.sync_approval_inputs(window, cx);
        cx.notify();
    }
}

impl Focusable for CockpitView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CockpitView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let t = strings(self.locale);
        let active_session = self.state.active_session();
        let workspace_name = self
            .state
            .active_workspace()
            .map(|w| w.name.as_str())
            .unwrap_or("AmazMe");
        let pending_approvals_count = self.state.approval_inbox.count();
        let dirty_files_count = self
            .workspace_diffs
            .len()
            .max(self.state.desktop_context.git_dirty_count);

        let entity = cx.entity();

        // Titlebar
        let titlebar_el = render_titlebar(
            TitlebarProps {
                workspace_name,
                session_title: active_session.map(|s| s.summary.title.as_str()),
                harness: active_session.map(|s| &s.summary.harness),
                session_status: active_session.map(|s| s.summary.status),
                dirty_files_count,
                pending_approvals: pending_approvals_count,
                sidebar_visible: self.sidebar_visible,
                inspector_visible: self.inspector_visible,
                is_dark: p.is_dark,
                locale: self.locale,
            },
            &p,
            TitlebarHandlers {
                on_toggle_sidebar: {
                    let e = entity.clone();
                    Box::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.set_sidebar_visible(!this.sidebar_visible, cx);
                            cx.notify();
                        });
                    })
                },
                on_toggle_inspector: {
                    let e = entity.clone();
                    Box::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.set_inspector_visible(!this.inspector_visible, cx);
                            cx.notify();
                        });
                    })
                },
                on_open_diff: {
                    let e = entity.clone();
                    Box::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.open_inspector_tab(InspectorTab::DiffFiles, window, cx);
                            this.diff_surface = DiffTabSurface::DiffView;
                            cx.notify();
                        });
                    })
                },
                on_open_approvals: {
                    let e = entity.clone();
                    Box::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.open_inspector_tab(InspectorTab::Approvals, window, cx);
                            cx.notify();
                        });
                    })
                },
                on_open_palette: {
                    let e = entity.clone();
                    Box::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.open_palette(window, cx);
                        });
                    })
                },
                on_toggle_theme: {
                    let e = entity.clone();
                    Box::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            let mode = toggle_theme(cx);
                            this.preferences.theme_mode = if mode.is_dark() {
                                amazme_core::ThemePreference::Dark
                            } else {
                                amazme_core::ThemePreference::Light
                            };
                            this.send_cmd(UiCommand::ToggleTheme { mode });
                            this.sync_settings_view(cx);
                            cx.notify();
                        });
                    })
                },
            },
        );

        // Sidebar
        let sidebar_el = if self.sidebar_visible {
            Some(render_sidebar(
                SidebarProps {
                    locale: self.locale,
                    workspaces: &self.state.workspaces,
                    active_workspace_id: self.state.active_workspace_id.as_deref(),
                    selected_new_harness: &self.selected_new_harness,
                    sessions: &self.state.sessions,
                    active_session_id: self.state.active_session_id.as_ref(),
                    discovered_harnesses: &self.state.discovered_harnesses,
                    historical_sessions: &self.state.historical_sessions,
                    history_expanded: self.history_expanded,
                    expanded_session_groups: &self.expanded_session_groups,
                    renaming_session_id: self.renaming_session_id.as_ref(),
                    rename_input: &self.rename_input,
                    confirm_close_session_id: self.confirm_close_session_id.as_ref(),
                },
                &p,
                SidebarHandlers {
                    on_select_workspace: {
                        let e = entity.clone();
                        Rc::new(move |path, _, cx| {
                            e.update(cx, |this, cx| {
                                if let Some((ws_id, ws_default_harness)) = this
                                    .state
                                    .workspaces
                                    .iter()
                                    .find(|w| w.path == path)
                                    .map(|w| (w.id.clone(), w.default_harness.clone()))
                                {
                                    this.state.select_workspace(&ws_id);
                                    if let Some(default_h) = ws_default_harness {
                                        this.selected_new_harness = default_h;
                                    }
                                }
                                this.terminal_view.update(cx, |term, cx| {
                                    term.set_workspace_cwd(Some(path.clone()), cx);
                                });
                                this.send_cmd(UiCommand::SelectWorkspace { path: path.clone() });
                                this.send_cmd(UiCommand::ListWorkspaceFiles {
                                    workspace_path: Some(path),
                                });
                                cx.notify();
                            });
                        })
                    },
                    on_pick_workspace_folder: {
                        let e = entity.clone();
                        Rc::new(move |window, cx| {
                            e.update(cx, |this, cx| this.pick_workspace_folder(window, cx));
                        })
                    },
                    on_remove_workspace: {
                        let e = entity.clone();
                        Rc::new(move |workspace_id, _, cx| {
                            e.update(cx, |this, cx| {
                                this.state.remove_workspace(&workspace_id);
                                this.send_cmd(UiCommand::RemoveWorkspace { workspace_id });
                                cx.notify();
                            });
                        })
                    },
                    on_pick_new_harness: {
                        let e = entity.clone();
                        Rc::new(move |kind, _, cx| {
                            e.update(cx, |this, cx| {
                                this.selected_new_harness = kind;
                                cx.notify();
                            });
                        })
                    },
                    on_create_session: {
                        let e = entity.clone();
                        Rc::new(move |kind, _, cx| {
                            e.update(cx, |this, cx| this.create_session(kind, cx));
                        })
                    },
                    on_select_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                this.select_session_local(session_id, cx);
                                cx.notify();
                            });
                        })
                    },
                    on_close_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| this.request_close_session(session_id, cx));
                        })
                    },
                    on_toggle_pin_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                this.state.toggle_pin_session(&session_id);
                                this.send_cmd(UiCommand::TogglePinSession { session_id });
                                cx.notify();
                            });
                        })
                    },
                    on_start_rename_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, window, cx| {
                            e.update(cx, |this, cx| {
                                this.start_session_rename(session_id, window, cx);
                            });
                        })
                    },
                    on_commit_rename_session: {
                        let e = entity.clone();
                        Rc::new(move |window, cx| {
                            e.update(cx, |this, cx| this.commit_session_rename(window, cx));
                        })
                    },
                    on_cancel_rename_session: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.renaming_session_id = None;
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_group_expand: {
                        let e = entity.clone();
                        Rc::new(move |group_id, _, cx| {
                            e.update(cx, |this, cx| {
                                if !this.expanded_session_groups.remove(&group_id) {
                                    this.expanded_session_groups.insert(group_id);
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_history: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.history_expanded = !this.history_expanded;
                                if this.history_expanded {
                                    let ws = this.state.active_workspace().map(|w| w.path.clone());
                                    this.send_cmd(UiCommand::ListHistoricalSessions {
                                        workspace_path: ws,
                                    });
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_resume_historical: {
                        let e = entity.clone();
                        Rc::new(move |entry, _, cx| {
                            e.update(cx, |this, cx| {
                                this.send_cmd(UiCommand::ResumeHistoricalSession { entry });
                                cx.notify();
                            });
                        })
                    },
                    on_open_settings: {
                        let e = entity.clone();
                        Rc::new(move |window, cx| {
                            e.update(cx, |this, cx| this.open_settings(None, window, cx));
                        })
                    },
                },
            ))
        } else {
            None
        };

        // Conversation timeline
        let active_caps = self.active_session_capabilities();
        let conversation_el = render_conversation(
            ConversationProps {
                locale: self.locale,
                session: active_session,
                active_capabilities: active_caps,
                has_workspace: !self.state.workspaces.is_empty(),
                discovered_harnesses: &self.state.discovered_harnesses,
                providers: &self.state.providers,
                scroll_handle: &self.timeline_scroll_handle,
                expanded_tools: &self.expanded_tools,
                expanded_tool_groups: &self.expanded_tool_groups,
                expanded_thinking: &self.expanded_thinking,
                expanded_sandboxes: &self.expanded_sandboxes,
            },
            &p,
            ConversationHandlers {
                on_create_session: {
                    let e = entity.clone();
                    Rc::new(move |kind, _, cx| {
                        e.update(cx, |this, cx| this.create_session(kind, cx));
                    })
                },
                on_pick_workspace_folder: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| this.pick_workspace_folder(window, cx));
                    })
                },
                on_open_settings: {
                    let e = entity.clone();
                    Rc::new(move |tab, window, cx| {
                        e.update(cx, |this, cx| this.open_settings(Some(tab), window, cx));
                    })
                },
                on_toggle_tool: {
                    let e = entity.clone();
                    Rc::new(move |call_id, _, cx| {
                        e.update(cx, |this, cx| {
                            if !this.expanded_tools.remove(&call_id) {
                                this.expanded_tools.insert(call_id);
                            }
                            cx.notify();
                        });
                    })
                },
                on_toggle_tool_group: {
                    let e = entity.clone();
                    Rc::new(move |group_id, _, cx| {
                        e.update(cx, |this, cx| {
                            if !this.expanded_tool_groups.remove(&group_id) {
                                this.expanded_tool_groups.insert(group_id);
                            }
                            cx.notify();
                        });
                    })
                },
                on_toggle_thinking: {
                    let e = entity.clone();
                    Rc::new(move |entry_id, _, cx| {
                        e.update(cx, |this, cx| {
                            if !this.expanded_thinking.remove(&entry_id) {
                                this.expanded_thinking.insert(entry_id);
                            }
                            cx.notify();
                        });
                    })
                },
                on_toggle_sandbox: {
                    let e = entity.clone();
                    Rc::new(move |call_id, _, cx| {
                        e.update(cx, |this, cx| {
                            if !this.expanded_sandboxes.remove(&call_id) {
                                this.expanded_sandboxes.insert(call_id);
                            }
                            cx.notify();
                        });
                    })
                },
                on_open_diff_file: {
                    let e = entity.clone();
                    Rc::new(move |path, _, cx| {
                        e.update(cx, |this, cx| {
                            this.set_inspector_visible(true, cx);
                            this.inspector_tab = InspectorTab::DiffFiles;
                            this.diff_surface = DiffTabSurface::DiffView;
                            this.selected_diff_path = Some(path.clone());
                            this.diff_state.update(cx, |ds, cx| {
                                ds.scroll_to_file(&path, cx);
                            });
                            cx.notify();
                        });
                    })
                },
                on_open_approvals: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.open_inspector_tab(InspectorTab::Approvals, window, cx);
                            cx.notify();
                        });
                    })
                },
                on_open_palette: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| this.open_palette(window, cx));
                    })
                },
                on_copy_text: {
                    let copied_msg = t.common_copied;
                    Rc::new(move |text, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        window.push_notification(Notification::success(copied_msg), cx);
                    })
                },
                on_edit_resend: {
                    let e = entity.clone();
                    Rc::new(move |text, window, cx| {
                        e.update(cx, |this, cx| {
                            this.composer_state.update(cx, |ta, cx| {
                                ta.set_value(&text, window, cx);
                                ta.focus(window, cx);
                            });
                            cx.notify();
                        });
                    })
                },
                on_retry_prompt: {
                    let e = entity.clone();
                    Rc::new(move |prompt, _, cx| {
                        e.update(cx, |this, cx| {
                            if let Some(session_id) = this.state.active_session_id.clone() {
                                this.send_cmd(UiCommand::SendPrompt {
                                    session_id,
                                    request: PromptRequest {
                                        message: prompt,
                                        mode: PromptMode::Normal,
                                        attachments: Vec::new(),
                                        desktop_context: None,
                                    },
                                });
                            }
                            cx.notify();
                        });
                    })
                },
                on_fork_entry: {
                    let e = entity.clone();
                    Rc::new(move |entry_id, _, cx| {
                        e.update(cx, |this, cx| {
                            if this.active_session_capabilities().supports_fork
                                && let Some(session_id) = this.state.active_session_id.clone()
                            {
                                this.send_cmd(UiCommand::ForkSession {
                                    session_id,
                                    entry_id,
                                });
                            }
                            cx.notify();
                        });
                    })
                },
                on_dismiss_error: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            if let Some(session_id) = this.state.active_session_id.clone() {
                                this.state.dismiss_error(&session_id);
                                this.send_cmd(UiCommand::DismissSessionError { session_id });
                            }
                            cx.notify();
                        });
                    })
                },
                on_error_cta: {
                    let e = entity.clone();
                    Rc::new(move |action, window, cx| {
                        e.update(cx, |this, cx| match action {
                            ErrorCtaAction::OpenProviderSettings => {
                                this.open_settings(Some(SettingsTab::ProvidersModels), window, cx);
                            }
                            ErrorCtaAction::OpenModelPicker => {
                                this.open_model_picker(window, cx);
                            }
                            ErrorCtaAction::CompactSession => {
                                if let Some(session_id) = this.state.active_session_id.clone() {
                                    this.send_cmd(UiCommand::CompactSession {
                                        session_id,
                                        instructions: None,
                                    });
                                }
                            }
                            ErrorCtaAction::OpenHarnessSettings => {
                                this.open_settings(Some(SettingsTab::Harnesses), window, cx);
                            }
                        });
                    })
                },
            },
        );

        // Composer
        let available_models = self.merged_available_models();
        let composer_text = self.composer_state.read(cx).value().to_string();
        let at_query_owned = extract_at_mention_query(&composer_text).map(str::to_owned);
        let model_search_query = self.model_search_input.read(cx).value().to_string();

        let pre_session_sel = self
            .preferences
            .default_model_for(&self.selected_new_harness);
        let current_provider = active_session
            .and_then(|s| s.summary.provider.as_deref())
            .or_else(|| pre_session_sel.map(|s| s.provider.as_str()));
        let current_model = active_session
            .and_then(|s| s.summary.model_id.as_deref())
            .or_else(|| pre_session_sel.map(|s| s.model_id.as_str()));

        let matched_model_opt = current_model.and_then(|mid| {
            available_models.iter().find(|m| {
                m.model_id == mid
                    && (current_provider.is_none() || current_provider == Some(m.provider.as_str()))
            })
        });
        let supported_thinking = effective_thinking_levels(
            active_session
                .map(|s| s.summary.supported_thinking_levels.as_slice())
                .unwrap_or(&[]),
            matched_model_opt
                .map(|m| m.thinking_levels.as_slice())
                .unwrap_or(&[]),
            matched_model_opt.map(|m| m.supports_thinking),
            active_caps.supports_thinking_level,
        );

        let active_session_approvals: Vec<_> = self
            .state
            .active_session_id
            .as_ref()
            .map(|sid| {
                self.state
                    .approval_inbox
                    .items_for_session(sid)
                    .into_iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        let current_approval_mode = active_session
            .map(|s| s.summary.approval_mode)
            .unwrap_or(self.preferences.approval_mode);

        let model_search_focus_handle = self.model_search_input.read(cx).focus_handle(cx);
        let composer_el = render_composer(
            ComposerProps {
                locale: self.locale,
                textarea: &self.composer_state,
                model_search_input: &self.model_search_input,
                model_search_focus_handle: &model_search_focus_handle,
                model_selected_index: self.model_selected_index,
                at_mention_selected_index: self.at_mention_selected_index,
                has_session: active_session.is_some(),
                send_on_enter: self.preferences.send_on_enter,
                status: active_session
                    .map(|s| s.summary.status)
                    .unwrap_or(SessionStatus::Idle),
                capabilities: active_caps,
                prompt_mode: self.prompt_mode,
                attach_desktop_context: self.attach_desktop_context,
                desktop_context: &self.state.desktop_context,
                attached_files: &self.attached_files,
                workspace_files: &self.state.workspace_files,
                at_mention_query: at_query_owned.as_deref(),
                current_provider,
                current_model,
                available_models: &available_models,
                favorite_models: &self.preferences.favorite_models,
                recent_models: &self.preferences.recent_models,
                model_search_query: &model_search_query,
                model_popover_open: self.model_popover_open,
                thinking_popover_open: self.thinking_popover_open,
                permission_popover_open: self.permission_popover_open,
                attach_popover_open: self.attach_popover_open,
                thinking_level: active_session
                    .map(|s| s.summary.thinking_level)
                    .unwrap_or(self.pre_session_thinking),
                supported_thinking_levels: &supported_thinking,
                approval_mode: current_approval_mode,
                context_budget: active_session.and_then(|s| s.summary.context_budget.as_ref()),
                active_session_approvals: &active_session_approvals,
                approval_inputs: &self.composer_approval_inputs,
            },
            &p,
            ComposerHandlers {
                on_send: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| this.submit_prompt(window, cx));
                    })
                },
                on_abort: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            if let Some(session_id) = this.state.active_session_id.clone() {
                                this.send_cmd(UiCommand::AbortSession { session_id });
                            }
                            cx.notify();
                        });
                    })
                },
                on_set_prompt_mode: {
                    let e = entity.clone();
                    Rc::new(move |mode, _, cx| {
                        e.update(cx, |this, cx| {
                            this.prompt_mode = mode;
                            cx.notify();
                        });
                    })
                },
                on_remove_desktop_context: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.attach_desktop_context = false;
                            cx.notify();
                        });
                    })
                },
                on_attach_file: {
                    let e = entity.clone();
                    Rc::new(move |rel_path, strip_at_mention, window, cx| {
                        e.update(cx, |this, cx| {
                            this.attach_workspace_rel_file(rel_path, strip_at_mention, window, cx);
                        });
                    })
                },
                on_remove_attached_file: {
                    let e = entity.clone();
                    Rc::new(move |path, _, cx| {
                        e.update(cx, |this, cx| {
                            this.attached_files.retain(|p| p != &path);
                            cx.notify();
                        });
                    })
                },
                on_attach_desktop_file: {
                    let e = entity.clone();
                    Rc::new(move |_, cx| {
                        e.update(cx, |this, cx| {
                            if this.state.desktop_context.active_file.is_some() {
                                this.attach_desktop_context = true;
                            }
                            this.attach_popover_open = false;
                            cx.notify();
                        });
                    })
                },
                on_select_model: {
                    let e = entity.clone();
                    Rc::new(move |provider, model_id, window, cx| {
                        e.update(cx, |this, cx| {
                            this.select_model(provider, model_id, window, cx);
                        });
                    })
                },
                on_toggle_favorite_model: {
                    let e = entity.clone();
                    Rc::new(move |provider, model_id, window, cx| {
                        e.update(cx, |this, cx| {
                            this.toggle_favorite_model(provider, model_id, window, cx);
                        });
                    })
                },
                on_model_nav: {
                    let e = entity.clone();
                    Rc::new(move |delta, _, cx| {
                        e.update(cx, |this, cx| {
                            this.navigate_model_picker(delta, cx);
                        });
                    })
                },
                on_at_mention_nav: {
                    let e = entity.clone();
                    Rc::new(move |delta, _, cx| {
                        e.update(cx, |this, cx| {
                            this.navigate_at_mention(delta, cx);
                        });
                    })
                },
                on_at_mention_confirm: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.confirm_at_mention(window, cx);
                        });
                    })
                },
                on_set_thinking_level: {
                    let e = entity.clone();
                    Rc::new(move |level, _, cx| {
                        e.update(cx, |this, cx| this.set_thinking_level(level, cx));
                    })
                },
                on_set_approval_mode: {
                    let e = entity.clone();
                    Rc::new(move |mode, window, cx| {
                        e.update(cx, |this, cx| this.set_approval_mode(mode, window, cx));
                    })
                },
                on_model_popover_change: {
                    let e = entity.clone();
                    Rc::new(move |open, window, cx| {
                        e.update(cx, |this, cx| {
                            if open {
                                this.open_model_picker(window, cx);
                            } else {
                                this.model_popover_open = false;
                                cx.notify();
                            }
                        });
                    })
                },
                on_thinking_popover_change: {
                    let e = entity.clone();
                    Rc::new(move |open, _, cx| {
                        e.update(cx, |this, cx| {
                            if open {
                                this.close_all_composer_popovers();
                            }
                            this.thinking_popover_open = open;
                            cx.notify();
                        });
                    })
                },
                on_permission_popover_change: {
                    let e = entity.clone();
                    Rc::new(move |open, _, cx| {
                        e.update(cx, |this, cx| {
                            if open {
                                this.close_all_composer_popovers();
                            }
                            this.permission_popover_open = open;
                            cx.notify();
                        });
                    })
                },
                on_attach_popover_change: {
                    let e = entity.clone();
                    Rc::new(move |open, _, cx| {
                        e.update(cx, |this, cx| {
                            if open {
                                this.close_all_composer_popovers();
                            }
                            this.attach_popover_open = open;
                            if open && this.state.workspace_files.is_empty() {
                                let ws = this.state.active_workspace().map(|w| w.path.clone());
                                this.send_cmd(UiCommand::ListWorkspaceFiles { workspace_path: ws });
                            }
                            cx.notify();
                        });
                    })
                },
                on_open_context_inspector: {
                    let e = entity.clone();
                    Rc::new(move |window, cx| {
                        e.update(cx, |this, cx| {
                            this.open_inspector_tab(InspectorTab::ContextTree, window, cx);
                            cx.notify();
                        });
                    })
                },
                on_resolve_approval: {
                    let e = entity.clone();
                    Rc::new(move |session_id, decision, window, cx| {
                        e.update(cx, |this, cx| {
                            this.state
                                .resolve_approval(&decision.request_id, decision.outcome.clone());
                            this.send_cmd(UiCommand::ResolveApproval {
                                session_id,
                                decision,
                            });
                            this.sync_approval_inputs(window, cx);
                            cx.notify();
                        });
                    })
                },
                on_submit_approval_reply: {
                    let e = entity.clone();
                    Rc::new(move |session_id, request_id, kind, window, cx| {
                        e.update(cx, |this, cx| {
                            this.submit_approval_reply(
                                session_id, request_id, kind, true, window, cx,
                            );
                        });
                    })
                },
            },
        );

        // Inspector right pane (0px when collapsed!)
        let diff_files = self.current_diff_files();
        let diff_mode = self.diff_state.read(cx).mode();
        let file_search_query = self.file_search_input.read(cx).value().to_string();
        let inspector_el = if self.inspector_visible {
            Some(render_inspector(
                InspectorProps {
                    locale: self.locale,
                    active_tab: self.inspector_tab,
                    diff_surface: self.diff_surface,
                    diff_mode,
                    diff_files: &diff_files,
                    selected_diff_path: self.selected_diff_path.as_deref(),
                    diff_state: &self.diff_state,
                    workspace_files: &self.state.workspace_files,
                    file_search_input: &self.file_search_input,
                    file_search_query: &file_search_query,
                    file_preview: self.file_preview.as_ref(),
                    preview_scroll_handle: &self.preview_scroll_handle,
                    active_session,
                    active_capabilities: active_caps,
                    pending_approvals: self.state.approval_inbox.items(),
                    resolved_approvals: self.state.approval_inbox.resolved_history(),
                    approval_inputs: &self.inspector_approval_inputs,
                    approvals_focus_handle: &self.approvals_focus_handle,
                    terminal_view: &self.terminal_view,
                },
                &p,
                InspectorHandlers {
                    on_select_tab: {
                        let e = entity.clone();
                        Rc::new(move |tab, window, cx| {
                            e.update(cx, |this, cx| {
                                this.open_inspector_tab(tab, window, cx);
                                cx.notify();
                            });
                        })
                    },
                    on_set_diff_surface: {
                        let e = entity.clone();
                        Rc::new(move |surface, _, cx| {
                            e.update(cx, |this, cx| {
                                this.diff_surface = surface;
                                if surface == DiffTabSurface::FilesBrowser
                                    && this.state.workspace_files.is_empty()
                                {
                                    let ws = this.state.active_workspace().map(|w| w.path.clone());
                                    this.send_cmd(UiCommand::ListWorkspaceFiles {
                                        workspace_path: ws,
                                    });
                                } else if surface == DiffTabSurface::FilePreview
                                    && let Some(ref rel_path) = this.selected_diff_path
                                {
                                    let full_path = this
                                        .state
                                        .active_workspace()
                                        .map(|w| w.path.join(rel_path))
                                        .unwrap_or_else(|| PathBuf::from(rel_path));
                                    let needs_load = this
                                        .file_preview
                                        .as_ref()
                                        .is_none_or(|fp| fp.path != full_path);
                                    if needs_load {
                                        this.send_cmd(UiCommand::ReadWorkspaceFile {
                                            path: full_path,
                                            line: None,
                                        });
                                    }
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_toggle_diff_mode: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                this.diff_state.update(cx, |state, cx| {
                                    let next = match state.mode() {
                                        DiffMode::Split => DiffMode::Unified,
                                        _ => DiffMode::Split,
                                    };
                                    state.set_mode(next, cx);
                                });
                                cx.notify();
                            });
                        })
                    },
                    on_refresh_git_diff: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                let workspace_path =
                                    this.state.active_workspace().map(|w| w.path.clone());
                                this.send_cmd(UiCommand::RefreshGitDiff { workspace_path });
                                cx.notify();
                            });
                        })
                    },
                    on_refresh_workspace_files: {
                        let e = entity.clone();
                        Rc::new(move |_, cx| {
                            e.update(cx, |this, cx| {
                                let workspace_path =
                                    this.state.active_workspace().map(|w| w.path.clone());
                                this.send_cmd(UiCommand::ListWorkspaceFiles { workspace_path });
                                cx.notify();
                            });
                        })
                    },
                    on_select_diff_file: {
                        let e = entity.clone();
                        Rc::new(move |path, _, cx| {
                            e.update(cx, |this, cx| {
                                this.selected_diff_path = Some(path.clone());
                                if this.diff_surface == DiffTabSurface::FilePreview {
                                    let full_path = this
                                        .state
                                        .active_workspace()
                                        .map(|w| w.path.join(&path))
                                        .unwrap_or_else(|| PathBuf::from(&path));
                                    this.send_cmd(UiCommand::ReadWorkspaceFile {
                                        path: full_path,
                                        line: None,
                                    });
                                } else {
                                    this.diff_surface = DiffTabSurface::DiffView;
                                    this.diff_state.update(cx, |state, cx| {
                                        state.scroll_to_file(&path, cx);
                                    });
                                }
                                cx.notify();
                            });
                        })
                    },
                    on_open_workspace_file: {
                        let e = entity.clone();
                        Rc::new(move |rel_path, _, cx| {
                            e.update(cx, |this, cx| {
                                let full_path = this
                                    .state
                                    .active_workspace()
                                    .map(|w| w.path.join(&rel_path))
                                    .unwrap_or_else(|| PathBuf::from(&rel_path));
                                this.diff_surface = DiffTabSurface::FilePreview;
                                this.send_cmd(UiCommand::ReadWorkspaceFile {
                                    path: full_path,
                                    line: None,
                                });
                                cx.notify();
                            });
                        })
                    },
                    on_attach_preview_file: {
                        let e = entity.clone();
                        Rc::new(move |path, window, cx| {
                            e.update(cx, |this, cx| {
                                if !this.attached_files.contains(&path) {
                                    this.attached_files.push(path);
                                }
                                let t_inner = strings(this.locale);
                                window.push_notification(
                                    Notification::success(t_inner.inspector_preview_attached_toast),
                                    cx,
                                );
                                cx.notify();
                            });
                        })
                    },
                    on_compact_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                if !this.active_session_capabilities().supports_compaction {
                                    return;
                                }
                                this.send_cmd(UiCommand::CompactSession {
                                    session_id,
                                    instructions: None,
                                });
                                cx.notify();
                            });
                        })
                    },
                    on_refresh_session_tree: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                if !this.active_session_capabilities().supports_tree {
                                    return;
                                }
                                this.send_cmd(UiCommand::LoadSessionTree { session_id });
                                cx.notify();
                            });
                        })
                    },
                    on_fork_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, entry_id, _, cx| {
                            e.update(cx, |this, cx| {
                                if !this.active_session_capabilities().supports_fork {
                                    return;
                                }
                                this.send_cmd(UiCommand::ForkSession {
                                    session_id,
                                    entry_id,
                                });
                                cx.notify();
                            });
                        })
                    },
                    on_focus_session: {
                        let e = entity.clone();
                        Rc::new(move |session_id, _, cx| {
                            e.update(cx, |this, cx| {
                                this.select_session_local(session_id, cx);
                                cx.notify();
                            });
                        })
                    },
                    on_resolve_approval: {
                        let e = entity.clone();
                        Rc::new(move |session_id, decision, window, cx| {
                            e.update(cx, |this, cx| {
                                this.state.resolve_approval(
                                    &decision.request_id,
                                    decision.outcome.clone(),
                                );
                                this.send_cmd(UiCommand::ResolveApproval {
                                    session_id,
                                    decision,
                                });
                                this.sync_approval_inputs(window, cx);
                                cx.notify();
                            });
                        })
                    },
                    on_submit_approval_reply: {
                        let e = entity.clone();
                        Rc::new(move |session_id, request_id, kind, window, cx| {
                            e.update(cx, |this, cx| {
                                this.submit_approval_reply(
                                    session_id, request_id, kind, false, window, cx,
                                );
                            });
                        })
                    },
                },
            ))
        } else {
            None
        };

        // Resizable 3-pane workspace body (collapsed right pane takes 0px; center column min_w 400px)
        let layout_key = ((self.sidebar_visible as usize) << 1) | (self.inspector_visible as usize);
        let mut split =
            h_resizable(("amazme-cockpit-split", layout_key)).with_state(&self.resizable_state);
        if let Some(sidebar) = sidebar_el {
            split = split.child(
                resizable_panel()
                    .size(px(self.sidebar_width))
                    .size_range(px(MIN_SIDEBAR_WIDTH)..px(MAX_SIDEBAR_WIDTH))
                    .fixed()
                    .child(sidebar),
            );
        }
        split = split.child(
            resizable_panel().child(
                v_flex()
                    .size_full()
                    .min_w(px(400.))
                    .bg(p.canvas_bg)
                    .child(div().flex_1().min_h_0().child(conversation_el))
                    .child(composer_el),
            ),
        );
        if let Some(inspector) = inspector_el {
            split = split.child(
                resizable_panel()
                    .size(px(self.inspector_width))
                    .size_range(px(MIN_INSPECTOR_WIDTH)..px(MAX_INSPECTOR_WIDTH))
                    .fixed()
                    .child(inspector),
            );
        }

        // Clean StatusBar (no PTY 88×28, no `no-git`, no raw toast text!)
        let branch_opt = self
            .state
            .desktop_context
            .git_branch
            .as_deref()
            .or_else(|| active_session.and_then(|s| s.summary.git_branch.as_deref()));
        let left_status = match branch_opt {
            Some(branch) if dirty_files_count > 0 => {
                format!("{workspace_name} · {branch} ({dirty_files_count}Δ)")
            }
            Some(branch) => format!("{workspace_name} · {branch}"),
            None => format!("{workspace_name} · {}", t.status_local_folder),
        };
        let right_status = if pending_approvals_count > 0 {
            format!(
                "{} {} · {} {}",
                self.state.sessions.len(),
                t.status_sessions,
                pending_approvals_count,
                t.status_pending
            )
        } else {
            format!("{} {}", self.state.sessions.len(), t.status_sessions)
        };

        // Optional ⌘K Command Palette overlay
        let palette_overlay = if self.palette_open {
            let summaries: Vec<_> = self
                .state
                .sessions
                .iter()
                .map(|s| s.summary.clone())
                .collect();
            let can_compact = active_session.is_some() && active_caps.supports_compaction;
            let can_abort =
                active_session.is_some_and(|s| s.summary.status == SessionStatus::Streaming);
            let commands = build_palette_commands_localized(
                &self.state.discovered_harnesses,
                &summaries,
                self.state.active_session_id.as_ref(),
                can_compact,
                can_abort,
                self.locale,
            );
            let e_exec = entity.clone();
            let e_close = entity;
            Some(render_command_palette(
                &self.command_state,
                &commands,
                self.locale,
                &p,
                move |action, window, cx| {
                    e_exec.update(cx, |this, cx| {
                        this.execute_palette_action(action, window, cx);
                    });
                },
                move |_, cx| {
                    e_close.update(cx, |this, cx| {
                        this.palette_open = false;
                        cx.notify();
                    });
                },
            ))
        } else {
            None
        };

        let _ = window;

        div()
            .relative()
            .size_full()
            .key_context("Cockpit")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenModelPicker, window, cx| {
                if this.model_popover_open {
                    this.model_popover_open = false;
                    cx.notify();
                } else {
                    this.open_model_picker(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusComposer, window, cx| {
                this.composer_state
                    .update(cx, |ta, cx| ta.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &CloseActiveSession, _, cx| {
                if let Some(sid) = this.state.active_session_id.clone() {
                    this.request_close_session(sid, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CyclePermissionMode, window, cx| {
                let current = this
                    .state
                    .active_session()
                    .map(|s| s.summary.approval_mode)
                    .unwrap_or(this.preferences.approval_mode);
                let next = next_approval_mode(current);
                this.set_approval_mode(next, window, cx);
            }))
            .on_action(cx.listener(|this, _: &TogglePalette, window, cx| {
                if this.palette_open {
                    this.palette_open = false;
                    cx.notify();
                } else {
                    this.open_palette(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.set_sidebar_visible(!this.sidebar_visible, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| {
                this.set_inspector_visible(!this.inspector_visible, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusTerminal, window, cx| {
                this.open_inspector_tab(InspectorTab::Terminal, window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewSession, _, cx| {
                this.create_session(this.selected_new_harness.clone(), cx);
            }))
            .on_action(cx.listener(|this, _: &OpenWorkspacePicker, window, cx| {
                this.pick_workspace_folder(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTheme, _, cx| {
                let mode = toggle_theme(cx);
                this.preferences.theme_mode = if mode.is_dark() {
                    amazme_core::ThemePreference::Dark
                } else {
                    amazme_core::ThemePreference::Light
                };
                this.send_cmd(UiCommand::ToggleTheme { mode });
                this.sync_settings_view(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DismissOrAbort, window, cx| {
                if window.has_active_dialog(cx) {
                    window.close_dialog(cx);
                } else if this.palette_open {
                    this.palette_open = false;
                    cx.notify();
                } else if this.model_popover_open
                    || this.thinking_popover_open
                    || this.permission_popover_open
                    || this.attach_popover_open
                {
                    this.model_popover_open = false;
                    this.thinking_popover_open = false;
                    this.permission_popover_open = false;
                    this.attach_popover_open = false;
                    cx.notify();
                } else if this.renaming_session_id.is_some() {
                    this.renaming_session_id = None;
                    cx.notify();
                } else if this.confirm_close_session_id.is_some() {
                    this.confirm_close_session_id = None;
                    cx.notify();
                } else if let Some(queued) = this.pending_initial_prompt.take() {
                    this.restore_queued_prompt(queued, window, cx);
                    cx.notify();
                } else if let Some(session) = this.state.active_session()
                    && session.summary.status == SessionStatus::Streaming
                {
                    let sid = session.summary.id.clone();
                    this.send_cmd(UiCommand::AbortSession { session_id: sid });
                }
            }))
            .on_action(cx.listener(|this, _: &ApproveTopPending, window, cx| {
                if this.inspector_visible && this.inspector_tab == InspectorTab::Approvals {
                    this.resolve_top_pending(true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DenyTopPending, window, cx| {
                if this.inspector_visible && this.inspector_tab == InspectorTab::Approvals {
                    this.resolve_top_pending(false, window, cx);
                }
            }))
            .child(
                v_flex()
                    .size_full()
                    .bg(p.canvas_bg)
                    .text_color(p.fg)
                    .child(titlebar_el)
                    .child(div().flex_1().min_h_0().child(split))
                    .child(StatusBar::new().left(left_status).right(right_status)),
            )
            .when_some(palette_overlay, |root, overlay| root.child(overlay))
    }
}
