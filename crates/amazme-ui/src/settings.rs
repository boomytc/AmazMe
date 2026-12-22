//! Centered 2-column Settings Modal (`SettingsView`) opened via `window.open_dialog(...)` (`⌘,`).
//!
//! Instantiated once as a persistent `Entity<SettingsView>` inside `CockpitView::new` (never
//! created inside a `window.open_dialog` render closure) so input focus, masked API key drafts,
//! and active tab state remain rock-solid across re-renders.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;

use amazme_core::{
    ApprovalModePreset, CustomHarnessConfig, DiscoveredHarness, HarnessKind, HarnessProtocol,
    LanguagePreference, ModelCatalogEntry, ModelSelection, Preferences, ProviderAuthKind,
    ProviderSummary, ProviderUpdateRequest, ResolvedLocale, ThemePreference,
};
use gpui_kit::component::{
    Icon, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    notification::Notification,
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::commands::{SettingsTab, UiArg3Callback, UiArgCallback, UiCallback};
use crate::i18n::{
    approval_mode_label, format_harness_note, format_model_count, format_provider_source, strings,
};
use crate::terminal::TerminalBridgeEnv;
use crate::theme::{
    CockpitPalette, FONT_SIZE_CODE, FONT_SIZE_HEADING, FONT_SIZE_META, FONT_SIZE_TITLE,
    FONT_SIZE_UI, MONO_FONT_FAMILY, harness_badge_colors, harness_short_label, palette,
};

/// Callbacks wired from `CockpitView` into [`SettingsView`].
pub struct SettingsCallbacks {
    pub on_update_preferences: UiArgCallback<Preferences>,
    pub on_update_provider: UiArgCallback<ProviderUpdateRequest>,
    pub on_refresh_providers: UiCallback,
    pub on_refresh_harnesses: UiCallback,
    pub on_test_harness: UiArg3Callback<String, PathBuf, Vec<String>>,
    pub on_close: UiCallback,
}

/// Persistent entity rendered inside the centered 2-column Settings Dialog.
pub struct SettingsView {
    active_tab: SettingsTab,
    tab_scroll_handles: HashMap<SettingsTab, ScrollHandle>,
    locale: ResolvedLocale,
    preferences: Preferences,
    discovered_harnesses: Vec<DiscoveredHarness>,
    providers: Vec<ProviderSummary>,
    model_catalog: Vec<ModelCatalogEntry>,
    bridge_env: Option<TerminalBridgeEnv>,

    // Provider inline editor state (masked API key never echoes stored secrets)
    editing_provider_id: Option<String>,
    provider_api_key_input: Entity<InputState>,
    provider_base_url_input: Entity<InputState>,

    // Default model inline picker state (per harness slug)
    picking_default_model_for: Option<String>,

    // Custom harness inline editor state
    editing_harness_slug: Option<String>,
    editing_harness_enabled: bool,
    harness_cmd_input: Entity<InputState>,
    harness_args_input: Entity<InputState>,
    harness_test_results: HashMap<String, (bool, String)>,

    callbacks: SettingsCallbacks,
}

impl SettingsView {
    pub fn new(
        window: &mut Window,
        locale: ResolvedLocale,
        preferences: Preferences,
        bridge_env: Option<TerminalBridgeEnv>,
        callbacks: SettingsCallbacks,
        cx: &mut Context<Self>,
    ) -> Self {
        let t = strings(locale);
        let provider_api_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t.settings_provider_api_key_placeholder)
                .masked(true)
        });
        let provider_base_url_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t.settings_provider_base_url_placeholder)
        });
        let harness_cmd_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("/usr/local/bin/pi"));
        let harness_args_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(t.settings_harness_args_placeholder));

        let mut tab_scroll_handles = HashMap::new();
        for &tab in SettingsTab::ALL {
            tab_scroll_handles.insert(tab, ScrollHandle::new());
        }

        Self {
            active_tab: SettingsTab::General,
            tab_scroll_handles,
            locale,
            preferences,
            discovered_harnesses: Vec::new(),
            providers: Vec::new(),
            model_catalog: Vec::new(),
            bridge_env,
            editing_provider_id: None,
            provider_api_key_input,
            provider_base_url_input,
            picking_default_model_for: None,
            editing_harness_slug: None,
            editing_harness_enabled: true,
            harness_cmd_input,
            harness_args_input,
            harness_test_results: HashMap::new(),
            callbacks,
        }
    }

    pub fn set_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        if let Some(handle) = self.tab_scroll_handles.get(&tab) {
            handle.set_offset(point(px(0.), px(0.)));
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync_data(
        &mut self,
        locale: ResolvedLocale,
        preferences: Preferences,
        discovered_harnesses: Vec<DiscoveredHarness>,
        providers: Vec<ProviderSummary>,
        model_catalog: Vec<ModelCatalogEntry>,
        bridge_env: Option<TerminalBridgeEnv>,
        cx: &mut Context<Self>,
    ) {
        self.locale = locale;
        self.preferences = preferences;
        self.discovered_harnesses = discovered_harnesses;
        self.providers = providers;
        self.model_catalog = model_catalog;
        self.bridge_env = bridge_env;
        cx.notify();
    }

    pub fn record_harness_test_result(
        &mut self,
        harness_slug: String,
        ok: bool,
        message: String,
        cx: &mut Context<Self>,
    ) {
        self.harness_test_results
            .insert(harness_slug, (ok, message));
        cx.notify();
    }

    /// Refresh localized input placeholders when language switches live without recreating entities.
    pub fn refresh_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = strings(self.locale);
        self.provider_api_key_input.update(cx, |input, cx| {
            input.set_placeholder(t.settings_provider_api_key_placeholder, window, cx);
        });
        self.provider_base_url_input.update(cx, |input, cx| {
            input.set_placeholder(t.settings_provider_base_url_placeholder, window, cx);
        });
        self.harness_args_input.update(cx, |input, cx| {
            input.set_placeholder(t.settings_harness_args_placeholder, window, cx);
        });
    }

    fn emit_prefs(&self, prefs: Preferences, window: &mut Window, cx: &mut Context<Self>) {
        (self.callbacks.on_update_preferences)(prefs, window, cx);
    }

    fn begin_edit_provider(
        &mut self,
        provider: &ProviderSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = strings(self.locale);
        self.editing_provider_id = Some(provider.id.clone());
        let base_url = provider.base_url.clone().unwrap_or_default();
        self.provider_api_key_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.set_placeholder(t.settings_provider_api_key_placeholder, window, cx);
        });
        self.provider_base_url_input.update(cx, |input, cx| {
            input.set_value(&base_url, window, cx);
            input.set_placeholder(t.settings_provider_base_url_placeholder, window, cx);
        });
        cx.notify();
    }

    fn save_provider_edit(&mut self, clear_key: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(provider_id) = self.editing_provider_id.take() else {
            return;
        };
        let raw_key = self
            .provider_api_key_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let raw_url = self
            .provider_base_url_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        self.provider_api_key_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });

        let req = ProviderUpdateRequest {
            provider_id,
            api_key: if !clear_key && !raw_key.is_empty() {
                Some(raw_key)
            } else {
                None
            },
            clear_api_key: clear_key,
            // Always pass `Some(raw_url)` (including empty string) so clearing custom `baseUrl`
            // removes the override from `models.json`.
            base_url: Some(raw_url),
        };
        (self.callbacks.on_update_provider)(req, window, cx);
        cx.notify();
    }

    fn begin_edit_harness(
        &mut self,
        slug: String,
        discovered: Option<&DiscoveredHarness>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (cmd_str, args_str, enabled) =
            initial_harness_edit_fields(&slug, &self.preferences, discovered);

        self.editing_harness_slug = Some(slug);
        self.editing_harness_enabled = enabled;
        self.harness_cmd_input.update(cx, |input, cx| {
            input.set_value(&cmd_str, window, cx);
        });
        self.harness_args_input.update(cx, |input, cx| {
            input.set_value(&args_str, window, cx);
        });
        cx.notify();
    }

    fn save_harness_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slug) = self.editing_harness_slug.take() else {
            return;
        };
        let cmd_text = self.harness_cmd_input.read(cx).value().trim().to_owned();
        let args_text = self.harness_args_input.read(cx).value().trim().to_owned();
        let args = parse_cli_args(&args_text);

        let mut next = self.preferences.clone();
        apply_harness_edit(
            &mut next,
            &slug,
            &cmd_text,
            args,
            self.editing_harness_enabled,
        );
        self.preferences = next.clone();
        self.emit_prefs(next, window, cx);
        cx.notify();
    }

    fn test_current_harness(&self, slug: String, window: &mut Window, cx: &mut Context<Self>) {
        let cmd_text = self.harness_cmd_input.read(cx).value().trim().to_owned();
        let args_text = self.harness_args_input.read(cx).value().trim().to_owned();
        let args = parse_cli_args(&args_text);

        let discovered = self
            .discovered_harnesses
            .iter()
            .find(|h| h.kind.slug() == slug);
        let (resolved_cmd, effective_args) =
            resolve_harness_test_invocation(&slug, &cmd_text, args, discovered);

        if let Some(cmd_path) = resolved_cmd {
            (self.callbacks.on_test_harness)(slug, cmd_path, effective_args, window, cx);
        } else {
            let t = strings(self.locale);
            window.push_notification(Notification::warning(t.settings_harness_test_empty_cmd), cx);
        }
    }

    fn render_general_tab(&self, p: &CockpitPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let t = strings(self.locale);
        let locale = self.locale;
        let cur_lang = self.preferences.language;
        let cur_theme = self.preferences.theme_mode;
        let send_enter = self.preferences.send_on_enter;
        let cur_approval = self.preferences.approval_mode;

        v_flex()
            .gap_3()
            .child(
                // Unified grouped preferences surface (replaces 3 stacked boxes so all 4 permission
                // cards fit cleanly on the first screen without clipping behind the footer).
                v_flex()
                    .rounded_lg()
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .child(settings_grouped_row(
                        t.settings_language_label,
                        t.settings_language_desc,
                        false,
                        p,
                        h_flex().gap_1p5().flex_wrap().children(
                            [
                                (LanguagePreference::Auto, t.settings_lang_auto),
                                (LanguagePreference::ZhCn, t.settings_lang_zh),
                                (LanguagePreference::EnUs, t.settings_lang_en),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(idx, (lang, label))| {
                                let active = cur_lang == lang;
                                settings_option_button(
                                    ("settings-lang", idx),
                                    label,
                                    active,
                                    p,
                                    cx.listener(move |this, _, window, cx| {
                                        let mut next = this.preferences.clone();
                                        next.language = lang;
                                        this.preferences = next.clone();
                                        this.emit_prefs(next, window, cx);
                                    }),
                                )
                            }),
                        ),
                    ))
                    .child(settings_grouped_row(
                        t.settings_theme_label,
                        t.settings_theme_desc,
                        true,
                        p,
                        h_flex().gap_1p5().flex_wrap().children(
                            [
                                (ThemePreference::System, t.settings_theme_system),
                                (ThemePreference::Light, t.settings_theme_light),
                                (ThemePreference::Dark, t.settings_theme_dark),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(idx, (pref, label))| {
                                let active = cur_theme == pref;
                                settings_option_button(
                                    ("settings-theme", idx),
                                    label,
                                    active,
                                    p,
                                    cx.listener(move |this, _, window, cx| {
                                        let mut next = this.preferences.clone();
                                        next.theme_mode = pref;
                                        this.preferences = next.clone();
                                        this.emit_prefs(next, window, cx);
                                    }),
                                )
                            }),
                        ),
                    ))
                    .child(settings_grouped_row(
                        t.settings_send_key_label,
                        t.settings_send_key_desc,
                        true,
                        p,
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child(settings_option_button(
                                "settings-send-enter",
                                t.settings_send_enter,
                                send_enter,
                                p,
                                cx.listener(|this, _, window, cx| {
                                    let mut next = this.preferences.clone();
                                    next.send_on_enter = true;
                                    this.preferences = next.clone();
                                    this.emit_prefs(next, window, cx);
                                }),
                            ))
                            .child(settings_option_button(
                                "settings-send-cmd-enter",
                                t.settings_send_cmd_enter,
                                !send_enter,
                                p,
                                cx.listener(|this, _, window, cx| {
                                    let mut next = this.preferences.clone();
                                    next.send_on_enter = false;
                                    this.preferences = next.clone();
                                    this.emit_prefs(next, window, cx);
                                }),
                            )),
                    )),
            )
            .child(
                // Unified 2x2 clickable radio cards for default permission mode
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded_lg()
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(FONT_SIZE_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.fg)
                                    .child(t.settings_approval_label),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_SIZE_META))
                                    .text_color(p.fg_secondary)
                                    .child(t.settings_approval_desc),
                            ),
                    )
                    .child(
                        v_flex().gap_2().children(
                            [
                                [ApprovalModePreset::Ask, ApprovalModePreset::AutoEdit],
                                [ApprovalModePreset::ReadOnly, ApprovalModePreset::FullAuto],
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(row_idx, pair)| {
                                h_flex().flex_wrap().gap_2().children(
                                    pair.into_iter().enumerate().map(|(col_idx, mode)| {
                                        let card_idx = row_idx * 2 + col_idx;
                                        let active = cur_approval == mode;
                                        let is_full_auto = mode == ApprovalModePreset::FullAuto;
                                        let (label, _) = approval_mode_label(mode, t);
                                        let (scope_tag, impact_desc) =
                                            permission_mode_impact_guide(mode, locale);
                                        let card_bg = if active {
                                            if is_full_auto {
                                                p.danger_bg
                                            } else {
                                                p.accent_soft
                                            }
                                        } else {
                                            p.sidebar_bg
                                        };
                                        let card_border = if active {
                                            if is_full_auto { p.danger_fg } else { p.accent }
                                        } else {
                                            p.border
                                        };
                                        let active_badge = match locale {
                                            ResolvedLocale::ZhCn => "当前",
                                            ResolvedLocale::EnUs => "Active",
                                        };

                                        v_flex()
                                            .id(("settings-approval-card", card_idx))
                                            .cursor_pointer()
                                            .flex_1()
                                            .min_w(px(210.))
                                            .p_2p5()
                                            .gap_1()
                                            .rounded_lg()
                                            .bg(card_bg)
                                            .border_1()
                                            .border_color(card_border)
                                            .hover(
                                                |s| {
                                                    if active { s } else { s.bg(p.card_hover_bg) }
                                                },
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if this.preferences.approval_mode != mode {
                                                    let mut next = this.preferences.clone();
                                                    next.approval_mode = mode;
                                                    this.preferences = next.clone();
                                                    this.emit_prefs(next, window, cx);
                                                }
                                            }))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .child(
                                                        h_flex()
                                                            .items_center()
                                                            .gap_2()
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .size(px(18.))
                                                                    .rounded_full()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .flex_shrink_0()
                                                                    .border_1()
                                                                    .bg(if active {
                                                                        if is_full_auto {
                                                                            p.danger_fg
                                                                        } else {
                                                                            p.accent
                                                                        }
                                                                    } else {
                                                                        p.card_bg
                                                                    })
                                                                    .border_color(if active {
                                                                        if is_full_auto {
                                                                            p.danger_fg
                                                                        } else {
                                                                            p.accent
                                                                        }
                                                                    } else {
                                                                        p.border_strong
                                                                    })
                                                                    .when(active, |radio| {
                                                                        radio.child(
                                                                            Icon::new(
                                                                                IconName::Check,
                                                                            )
                                                                            .xsmall()
                                                                            .text_color(
                                                                                p.primary_btn_fg,
                                                                            ),
                                                                        )
                                                                    }),
                                                            )
                                                            .when(is_full_auto, |row| {
                                                                row.child(
                                                                    Icon::new(
                                                                        IconName::TriangleAlert,
                                                                    )
                                                                    .xsmall()
                                                                    .text_color(p.danger_fg),
                                                                )
                                                            })
                                                            .child(
                                                                div()
                                                                    .text_size(px(FONT_SIZE_UI))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(
                                                                        if is_full_auto && active {
                                                                            p.danger_fg
                                                                        } else if active {
                                                                            p.accent
                                                                        } else {
                                                                            p.fg
                                                                        },
                                                                    )
                                                                    .truncate()
                                                                    .child(label),
                                                            ),
                                                    )
                                                    .when(active, |row| {
                                                        row.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px_1p5()
                                                                .py(px(1.))
                                                                .rounded_sm()
                                                                .bg(if is_full_auto {
                                                                    p.danger_bg
                                                                } else {
                                                                    p.selected_bg
                                                                })
                                                                .border_1()
                                                                .border_color(if is_full_auto {
                                                                    p.danger_border
                                                                } else {
                                                                    p.accent_border
                                                                })
                                                                .text_size(px(FONT_SIZE_META))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(if is_full_auto {
                                                                    p.danger_fg
                                                                } else {
                                                                    p.accent
                                                                })
                                                                .child(active_badge),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(FONT_SIZE_META))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if is_full_auto {
                                                        p.danger_fg
                                                    } else {
                                                        p.fg_secondary
                                                    })
                                                    .child(scope_tag),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(FONT_SIZE_META))
                                                    .text_color(p.fg_secondary)
                                                    .child(impact_desc),
                                            )
                                    }),
                                )
                            }),
                        ),
                    ),
            )
    }

    fn render_providers_tab(&self, p: &CockpitPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let t = strings(self.locale);
        let on_refresh = Rc::clone(&self.callbacks.on_refresh_providers);

        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(FONT_SIZE_HEADING))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.fg)
                                    .child(t.settings_providers_heading),
                            )
                            .child(
                                Button::new("settings-providers-refresh")
                                    .ghost()
                                    .small()
                                    .icon(Icon::new(IconName::RefreshCw))
                                    .label(t.common_refresh)
                                    .on_click(move |_, window, cx| {
                                        on_refresh(window, cx);
                                    }),
                            ),
                    )
                    .child(if self.providers.is_empty() {
                        div()
                            .p_3()
                            .rounded_md()
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.border)
                            .text_size(px(FONT_SIZE_UI))
                            .text_color(p.fg_secondary)
                            .child(t.settings_providers_empty)
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_2()
                            .children(self.providers.iter().enumerate().map(|(idx, prov)| {
                                let is_editing =
                                    self.editing_provider_id.as_deref() == Some(prov.id.as_str());
                                let prov_clone = prov.clone();
                                let auth_tag = match prov.auth_kind {
                                    ProviderAuthKind::ApiKey => "API Key",
                                    ProviderAuthKind::OAuth => "OAuth",
                                    ProviderAuthKind::EnvVar => "ENV",
                                    ProviderAuthKind::None => "-",
                                };

                                v_flex()
                                    .p_3()
                                    .gap_2()
                                    .rounded_lg()
                                    .bg(p.card_bg)
                                    .border_1()
                                    .border_color(if is_editing {
                                        p.accent_border
                                    } else {
                                        p.border
                                    })
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .size(px(7.))
                                                            .rounded_full()
                                                            .bg(if prov.configured {
                                                                p.success_fg
                                                            } else {
                                                                p.fg_muted
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(FONT_SIZE_UI))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(p.fg)
                                                            .child(prov.display_name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py(px(1.))
                                                            .rounded_sm()
                                                            .bg(if prov.configured {
                                                                p.success_bg
                                                            } else {
                                                                p.selected_bg
                                                            })
                                                            .text_size(px(FONT_SIZE_META))
                                                            .text_color(if prov.configured {
                                                                p.success_fg
                                                            } else {
                                                                p.fg_secondary
                                                            })
                                                            .child(if prov.configured {
                                                                t.settings_provider_configured
                                                            } else {
                                                                t.settings_provider_not_configured
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(FONT_SIZE_META))
                                                            .text_color(p.fg_secondary)
                                                            .child(format_model_count(
                                                                prov.model_count,
                                                                self.locale,
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                Button::new(("settings-prov-edit", idx))
                                                    .ghost()
                                                    .small()
                                                    .icon(Icon::new(IconName::Settings2))
                                                    .label(t.common_edit)
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.begin_edit_provider(
                                                                &prov_clone,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_3()
                                            .flex_wrap()
                                            .text_size(px(FONT_SIZE_META))
                                            .text_color(p.fg_secondary)
                                            .child(format!(
                                                "{auth_tag} · {}",
                                                format_provider_source(&prov.source, self.locale)
                                            ))
                                            .when_some(prov.masked_secret.clone(), |row, masked| {
                                                row.child(
                                                    div()
                                                        .font_family(MONO_FONT_FAMILY)
                                                        .text_color(p.fg_secondary)
                                                        .child(masked),
                                                )
                                            })
                                            .when_some(prov.base_url.clone(), |row, url| {
                                                row.child(
                                                    div()
                                                        .font_family(MONO_FONT_FAMILY)
                                                        .truncate()
                                                        .max_w(px(220.))
                                                        .child(url),
                                                )
                                            }),
                                    )
                                    .when(is_editing, |card| {
                                        card.child(
                                            v_flex()
                                                .pt_2()
                                                .gap_2()
                                                .border_t_1()
                                                .border_color(p.border_subtle)
                                                .child(
                                                    v_flex()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_SIZE_UI))
                                                                .text_color(p.fg_secondary)
                                                                .child(t.settings_provider_api_key),
                                                        )
                                                        .child(
                                                            Input::new(
                                                                &self.provider_api_key_input,
                                                            )
                                                            .small(),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_SIZE_UI))
                                                                .text_color(p.fg_secondary)
                                                                .child(t.settings_provider_base_url),
                                                        )
                                                        .child(
                                                            Input::new(
                                                                &self.provider_base_url_input,
                                                            )
                                                            .small(),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            Button::new(("prov-clear-key", idx))
                                                                .danger()
                                                                .small()
                                                                .label(
                                                                    t.settings_provider_clear_key,
                                                                )
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.save_provider_edit(
                                                                            true, window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            h_flex()
                                                                .gap_1p5()
                                                                .child(
                                                                    Button::new(("prov-cancel", idx))
                                                                        .ghost()
                                                                        .small()
                                                                        .label(t.common_cancel)
                                                                        .on_click(cx.listener(
                                                                            |this, _, window, cx| {
                                                                                this.editing_provider_id = None;
                                                                                this.provider_api_key_input.update(cx, |input, cx| {
                                                                                    input.set_value("", window, cx);
                                                                                });
                                                                                cx.notify();
                                                                            },
                                                                        )),
                                                                )
                                                                .child(settings_primary_button(
                                                                    ("prov-save", idx),
                                                                    t.common_save,
                                                                    p,
                                                                    cx.listener(
                                                                        |this, _, window, cx| {
                                                                            this.save_provider_edit(
                                                                                false, window, cx,
                                                                            );
                                                                        },
                                                                    ),
                                                                )),
                                                        ),
                                                ),
                                        )
                                    })
                            }))
                            .into_any_element()
                    }),
            )
            .child(
                // Default models per harness
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(FONT_SIZE_HEADING))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.fg)
                            .child(t.settings_default_models_heading),
                    )
                    .child(
                        v_flex().gap_1p5().children(
                            [
                                HarnessKind::Pi,
                                HarnessKind::DeepSeekHarness,
                                HarnessKind::Acp,
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(idx, kind)| {
                                let slug = kind.slug().to_owned();
                                let is_picking =
                                    self.picking_default_model_for.as_deref() == Some(slug.as_str());
                                let current = self.preferences.default_model_for(&kind).cloned();
                                let kind_clear = kind.clone();
                                let kind_clear_inline = kind.clone();
                                let kind_pick = kind.clone();
                                let slug_toggle = slug;
                                let (h_bg, h_fg, h_border) = harness_badge_colors(&kind, p);
                                let has_catalog = !self.model_catalog.is_empty();

                                v_flex()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(p.card_bg)
                                    .border_1()
                                    .border_color(if is_picking { p.accent_border } else { p.border })
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py(px(1.))
                                                            .rounded_sm()
                                                            .bg(h_bg)
                                                            .border_1()
                                                            .border_color(h_border)
                                                            .text_size(px(FONT_SIZE_META))
                                                            .text_color(h_fg)
                                                            .child(harness_short_label(&kind)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(FONT_SIZE_UI))
                                                            .font_family(MONO_FONT_FAMILY)
                                                            .text_color(if current.is_some() {
                                                                p.fg
                                                            } else {
                                                                p.fg_secondary
                                                            })
                                                            .truncate()
                                                            .child(
                                                                current
                                                                    .as_ref()
                                                                    .map(|m| {
                                                                        format!(
                                                                            "{}/{}",
                                                                            m.provider, m.model_id
                                                                        )
                                                                    })
                                                                    .unwrap_or_else(|| {
                                                                        t.composer_model_default
                                                                            .to_owned()
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_1()
                                                    .when(has_catalog, |row| {
                                                        row.child(
                                                            Button::new(("settings-def-pick", idx))
                                                                .ghost()
                                                                .small()
                                                                .label(if is_picking {
                                                                    t.common_close
                                                                } else {
                                                                    t.common_edit
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        if this
                                                                            .picking_default_model_for
                                                                            .as_deref()
                                                                            == Some(
                                                                                slug_toggle
                                                                                    .as_str(),
                                                                            )
                                                                        {
                                                                            this.picking_default_model_for =
                                                                                None;
                                                                        } else {
                                                                            this.picking_default_model_for =
                                                                                Some(
                                                                                    slug_toggle
                                                                                        .clone(),
                                                                                );
                                                                        }
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        )
                                                    })
                                                    .when(current.is_some(), |row| {
                                                        row.child(
                                                            Button::new(("settings-def-clear", idx))
                                                                .ghost()
                                                                .small()
                                                                .label(t.common_clear)
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        let mut prefs =
                                                                            this.preferences.clone();
                                                                        prefs.set_default_model(
                                                                            &kind_clear,
                                                                            None,
                                                                        );
                                                                        this.preferences =
                                                                            prefs.clone();
                                                                        this.picking_default_model_for =
                                                                            None;
                                                                        this.emit_prefs(
                                                                            prefs, window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .when(is_picking, |card| {
                                        let cur_ref = current.clone();
                                        card.child(
                                            v_flex()
                                                .pt_2()
                                                .gap_1()
                                                .border_t_1()
                                                .border_color(p.border_subtle)
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .text_size(px(FONT_SIZE_META))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(p.fg_secondary)
                                                                .child(
                                                                    t.settings_select_default_model,
                                                                ),
                                                        )
                                                        .when(cur_ref.is_some(), |hdr| {
                                                            hdr.child(
                                                                Button::new((
                                                                    "settings-def-list-clear",
                                                                    idx,
                                                                ))
                                                                .ghost()
                                                                .small()
                                                                .label(t.common_clear)
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        let mut prefs =
                                                                            this.preferences.clone();
                                                                        prefs.set_default_model(
                                                                            &kind_clear_inline,
                                                                            None,
                                                                        );
                                                                        this.preferences =
                                                                            prefs.clone();
                                                                        this.picking_default_model_for =
                                                                            None;
                                                                        this.emit_prefs(
                                                                            prefs, window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .id(("settings-def-model-scroll", idx))
                                                        .max_h(px(190.))
                                                        .overflow_y_scrollbar()
                                                        .child(v_flex().gap_0p5().children(
                                                            self.model_catalog
                                                                .iter()
                                                                .enumerate()
                                                                .map(|(m_idx, entry)| {
                                                                    let selected = cur_ref
                                                                        .as_ref()
                                                                        .is_some_and(|c| {
                                                                            c.provider
                                                                                == entry.provider
                                                                                && c.model_id
                                                                                    == entry.model_id
                                                                        });
                                                                    let sel =
                                                                        entry.to_selection(None);
                                                                    let k = kind_pick.clone();
                                                                    h_flex()
                                                                        .id((
                                                                            "settings-def-opt",
                                                                            idx * 1000 + m_idx,
                                                                        ))
                                                                        .cursor_pointer()
                                                                        .px_2()
                                                                        .py_1()
                                                                        .rounded_sm()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap_2()
                                                                        .bg(if selected {
                                                                            p.selected_bg
                                                                        } else {
                                                                            transparent_black()
                                                                        })
                                                                        .hover(|s| {
                                                                            s.bg(p.card_hover_bg)
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this,
                                                                                  _,
                                                                                  window,
                                                                                  cx| {
                                                                                let mut prefs = this
                                                                                    .preferences
                                                                                    .clone();
                                                                                prefs
                                                                                    .set_default_model(
                                                                                        &k,
                                                                                        Some(
                                                                                            sel.clone(
                                                                                            ),
                                                                                        ),
                                                                                    );
                                                                                this.preferences =
                                                                                    prefs.clone();
                                                                                this.picking_default_model_for = None;
                                                                                this.emit_prefs(
                                                                                    prefs, window,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            h_flex()
                                                                                .items_center()
                                                                                .gap_1p5()
                                                                                .min_w_0()
                                                                                .child(
                                                                                    div()
                                                                                        .text_size(px(FONT_SIZE_UI))
                                                                                        .text_color(
                                                                                            p.fg,
                                                                                        )
                                                                                        .truncate()
                                                                                        .child(
                                                                                            entry
                                                                                                .display_name
                                                                                                .clone(),
                                                                                        ),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .font_family(
                                                                                            MONO_FONT_FAMILY,
                                                                                        )
                                                                                        .text_size(px(FONT_SIZE_META))
                                                                                        .text_color(
                                                                                            p.fg_secondary,
                                                                                        )
                                                                                        .truncate()
                                                                                        .child(
                                                                                            format!(
                                                                                                "{}/{}",
                                                                                                entry.provider,
                                                                                                entry.model_id
                                                                                            ),
                                                                                        ),
                                                                                ),
                                                                        )
                                                                        .when(selected, |row| {
                                                                            row.child(
                                                                                Icon::new(
                                                                                    IconName::Check,
                                                                                )
                                                                                .xsmall()
                                                                                .text_color(
                                                                                    p.accent,
                                                                                ),
                                                                            )
                                                                        })
                                                                }),
                                                        )),
                                                ),
                                        )
                                    })
                            }),
                        ),
                    ),
            )
            .child(
                // Favorite models
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(FONT_SIZE_HEADING))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.fg)
                            .child(t.settings_favorite_models_heading),
                    )
                    .child(if self.preferences.favorite_models.is_empty() {
                        div()
                            .text_size(px(FONT_SIZE_UI))
                            .text_color(p.fg_secondary)
                            .child(t.settings_no_favorite_models)
                            .into_any_element()
                    } else {
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .children(
                                self.preferences.favorite_models.iter().enumerate().map(
                                    |(idx, fav)| {
                                        let fav_toggle = fav.clone();
                                        h_flex()
                                            .items_center()
                                            .gap_1()
                                            .px_2p5()
                                            .py_1()
                                            .rounded_full()
                                            .bg(p.card_bg)
                                            .border_1()
                                            .border_color(p.border)
                                            .text_size(px(FONT_SIZE_META))
                                            .text_color(p.fg_secondary)
                                            .child(
                                                Icon::new(IconName::StarFill)
                                                    .xsmall()
                                                    .text_color(p.approval_fg),
                                            )
                                            .child(format!("{}/{}", fav.provider, fav.model_id))
                                            .child(
                                                div()
                                                    .id(("settings-unfav", idx))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            let mut prefs =
                                                                this.preferences.clone();
                                                            prefs.toggle_favorite_model(
                                                                fav_toggle.clone(),
                                                            );
                                                            this.preferences = prefs.clone();
                                                            this.emit_prefs(prefs, window, cx);
                                                        },
                                                    ))
                                                    .child(
                                                        Icon::new(IconName::Close)
                                                            .xsmall()
                                                            .text_color(p.fg_muted),
                                                    ),
                                            )
                                    },
                                ),
                            )
                            .into_any_element()
                    }),
            )
    }

    fn render_harnesses_tab(&self, p: &CockpitPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let t = strings(self.locale);
        let on_rescan = Rc::clone(&self.callbacks.on_refresh_harnesses);
        let custom_map = self.preferences.effective_custom_harnesses();

        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(FONT_SIZE_HEADING))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.fg)
                            .child(t.settings_harnesses_heading),
                    )
                    .child(
                        Button::new("settings-harnesses-rescan")
                            .secondary()
                            .small()
                            .icon(Icon::new(IconName::RefreshCw))
                            .label(t.settings_harnesses_rescan)
                            .on_click(move |_, window, cx| {
                                on_rescan(window, cx);
                            }),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .children(
                        self.discovered_harnesses
                            .iter()
                            .enumerate()
                            .map(|(idx, h)| {
                                let slug = h.kind.slug().to_owned();
                                let is_editing =
                                    self.editing_harness_slug.as_deref() == Some(slug.as_str());
                                let h_clone = h.clone();
                                let slug_edit = slug.clone();
                                let slug_test = slug.clone();
                                let custom_cfg = lookup_custom_harness_config(&custom_map, &slug);
                                let is_enabled = custom_cfg.map(|c| c.enabled).unwrap_or(true);
                                let test_res = self.harness_test_results.get(&slug).cloned();
                                let (h_bg, h_fg, h_border) = harness_badge_colors(&h.kind, p);

                                v_flex()
                                    .p_3()
                                    .gap_2()
                                    .rounded_lg()
                                    .bg(p.card_bg)
                                    .border_1()
                                    .border_color(if is_editing {
                                        p.accent_border
                                    } else {
                                        p.border
                                    })
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .min_w_0()
                                                    .child(div().size(px(7.)).rounded_full().bg(
                                                        if h.available && is_enabled {
                                                            p.success_fg
                                                        } else {
                                                            p.fg_muted
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py(px(1.))
                                                            .rounded_sm()
                                                            .bg(h_bg)
                                                            .border_1()
                                                            .border_color(h_border)
                                                            .text_size(px(FONT_SIZE_META))
                                                            .text_color(h_fg)
                                                            .child(harness_short_label(&h.kind)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(FONT_SIZE_UI))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(p.fg)
                                                            .child(h.display_name.clone()),
                                                    )
                                                    .when_some(h.version.clone(), |row, ver| {
                                                        row.child(
                                                            div()
                                                                .text_size(px(FONT_SIZE_META))
                                                                .font_family(MONO_FONT_FAMILY)
                                                                .text_color(p.fg_secondary)
                                                                .child(ver),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .text_size(px(FONT_SIZE_META))
                                                            .text_color(if h.available {
                                                                p.success_fg
                                                            } else {
                                                                p.fg_secondary
                                                            })
                                                            .child(if h.available {
                                                                t.settings_harness_available
                                                            } else {
                                                                t.settings_harness_unavailable
                                                            }),
                                                    )
                                                    .child(
                                                        Button::new(("settings-harness-edit", idx))
                                                            .ghost()
                                                            .small()
                                                            .icon(Icon::new(IconName::Settings2))
                                                            .label(t.common_edit)
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.begin_edit_harness(
                                                                        slug_edit.clone(),
                                                                        Some(&h_clone),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .when_some(h.command.as_ref(), |card, cmd| {
                                        card.child(
                                            div()
                                                .font_family(MONO_FONT_FAMILY)
                                                .text_size(px(FONT_SIZE_META))
                                                .text_color(p.fg_secondary)
                                                .truncate()
                                                .child(cmd.display().to_string()),
                                        )
                                    })
                                    .when_some(h.note.clone(), |card, note| {
                                        let localized_note =
                                            format_harness_note(&note, h.available, self.locale);
                                        card.child(
                                            div()
                                                .text_size(px(FONT_SIZE_META))
                                                .text_color(if h.available {
                                                    p.fg_secondary
                                                } else {
                                                    p.approval_fg
                                                })
                                                .child(localized_note),
                                        )
                                    })
                                    .when_some(test_res, |card, (ok, msg)| {
                                        card.child(
                                            div()
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(if ok { p.success_bg } else { p.danger_bg })
                                                .text_size(px(FONT_SIZE_META))
                                                .text_color(if ok {
                                                    p.success_fg
                                                } else {
                                                    p.danger_fg
                                                })
                                                .child(msg),
                                        )
                                    })
                                    .when(is_editing, |card| {
                                        card.child(
                                v_flex()
                                    .pt_2()
                                    .gap_2()
                                    .border_t_1()
                                    .border_color(p.border_subtle)
                                    .child(
                                        v_flex()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_size(px(FONT_SIZE_UI))
                                                    .text_color(p.fg_secondary)
                                                    .child(t.settings_harness_command),
                                            )
                                            .child(Input::new(&self.harness_cmd_input).small()),
                                    )
                                    .child(
                                        v_flex()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_size(px(FONT_SIZE_UI))
                                                    .text_color(p.fg_secondary)
                                                    .child(t.settings_harness_args),
                                            )
                                            .child(Input::new(&self.harness_args_input).small()),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap_2()
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .child({
                                                        let enabled_now =
                                                            self.editing_harness_enabled;
                                                        let btn = Button::new((
                                                            "harness-toggle-enable",
                                                            idx,
                                                        ))
                                                        .small()
                                                        .label(if enabled_now {
                                                            t.common_enabled
                                                        } else {
                                                            t.common_disabled
                                                        })
                                                        .on_click(cx.listener(
                                                            |this, _, _, cx| {
                                                                this.editing_harness_enabled =
                                                                    !this.editing_harness_enabled;
                                                                cx.notify();
                                                            },
                                                        ));
                                                        if enabled_now {
                                                            btn.secondary()
                                                        } else {
                                                            btn.ghost()
                                                        }
                                                    })
                                                    .child(
                                                        Button::new(("harness-test", idx))
                                                            .secondary()
                                                            .small()
                                                            .icon(Icon::new(IconName::Play))
                                                            .label(t.settings_harness_test)
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.test_current_harness(
                                                                        slug_test.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .child(
                                                        Button::new(("harness-cancel", idx))
                                                            .ghost()
                                                            .small()
                                                            .label(t.common_cancel)
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.editing_harness_slug =
                                                                        None;
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    )
                                                    .child(settings_primary_button(
                                                        ("harness-save", idx),
                                                        t.common_save,
                                                        p,
                                                        cx.listener(|this, _, window, cx| {
                                                            this.save_harness_edit(window, cx);
                                                        }),
                                                    )),
                                            ),
                                    ),
                            )
                                    })
                            }),
                    ),
            )
    }

    fn render_bridge_shortcuts_tab(
        &self,
        p: &CockpitPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = strings(self.locale);
        let shortcuts: &[(&str, &str)] = match self.locale {
            ResolvedLocale::ZhCn => &[
                ("⌘,", "打开设置"),
                ("⌘K", "打开命令面板"),
                ("⌘/", "打开模型选择器"),
                ("Shift+Tab", "切换权限模式"),
                ("⌘O", "添加工作区"),
                ("⌘N", "新建会话"),
                ("⌘W", "关闭当前会话"),
                ("⌘L", "聚焦输入框"),
                ("⌘B", "切换左侧边栏"),
                ("⌘I", "切换右侧检查器"),
                ("⌘J", "聚焦内置终端"),
                ("Esc", "关闭浮层 / 中止生成"),
            ],
            ResolvedLocale::EnUs => &[
                ("⌘,", "Open Settings"),
                ("⌘K", "Command Palette"),
                ("⌘/", "Switch Model"),
                ("Shift+Tab", "Cycle Permission Mode"),
                ("⌘O", "Add Workspace"),
                ("⌘N", "New Session"),
                ("⌘W", "Close Active Session"),
                ("⌘L", "Focus Composer"),
                ("⌘B", "Toggle Sidebar"),
                ("⌘I", "Toggle Inspector"),
                ("⌘J", "Focus Embedded Terminal"),
                ("Esc", "Dismiss / Abort Streaming"),
            ],
        };

        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded_lg()
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .text_size(px(FONT_SIZE_HEADING))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.fg)
                            .child(t.settings_bridge_heading),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_SIZE_UI))
                            .text_color(p.fg_secondary)
                            .child(t.settings_bridge_desc),
                    )
                    .child(if let Some(ref env) = self.bridge_env {
                        let export_cmd = format!(
                            "export AMAZME_BRIDGE_URL='{}' AMAZME_BRIDGE_TOKEN='{}'",
                            env.url, env.token
                        );
                        let copy_payload = export_cmd;
                        let copied_msg = t.common_copied;
                        v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .px_2p5()
                                    .py_2()
                                    .rounded_md()
                                    .bg(p.code_bg)
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(FONT_SIZE_CODE))
                                    .text_color(p.fg_secondary)
                                    .child(format!("AMAZME_BRIDGE_URL={}", env.url)),
                            )
                            .child(
                                h_flex().justify_end().child(
                                    Button::new("settings-copy-bridge-env")
                                        .secondary()
                                        .small()
                                        .icon(Icon::new(IconName::Copy))
                                        .label(t.settings_bridge_copy_env)
                                        .on_click(cx.listener(move |_, _, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_payload.clone(),
                                            ));
                                            window.push_notification(
                                                Notification::success(copied_msg),
                                                cx,
                                            );
                                        })),
                                ),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .text_size(px(FONT_SIZE_UI))
                            .text_color(p.fg_secondary)
                            .child(t.settings_bridge_unavailable)
                            .into_any_element()
                    }),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded_lg()
                    .bg(p.card_bg)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .text_size(px(FONT_SIZE_HEADING))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.fg)
                            .child(t.settings_shortcuts_heading),
                    )
                    .child(
                        v_flex()
                            .gap_1p5()
                            .children(shortcuts.iter().map(|(key, desc)| {
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .py_0p5()
                                    .text_size(px(FONT_SIZE_UI))
                                    .child(
                                        div().text_color(p.fg_secondary).child((*desc).to_owned()),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded_sm()
                                            .bg(p.selected_bg)
                                            .border_1()
                                            .border_color(p.border)
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_size(px(FONT_SIZE_META))
                                            .text_color(p.fg)
                                            .child((*key).to_owned()),
                                    )
                            })),
                    ),
            )
    }
}

/// Structured bilingual `(scope_tag, impact_description)` guide for each [`ApprovalModePreset`].
pub(crate) fn permission_mode_impact_guide(
    mode: ApprovalModePreset,
    locale: ResolvedLocale,
) -> (&'static str, &'static str) {
    match (mode, locale) {
        (ApprovalModePreset::Ask, ResolvedLocale::ZhCn) => (
            "推荐 · 读写与命令均审批",
            "读取与代码检索自动放行；文件写入与终端命令均需逐次确认，兼顾灵活性与仓库安全。",
        ),
        (ApprovalModePreset::Ask, ResolvedLocale::EnUs) => (
            "Recommended · Prompts for edits & shell",
            "Reads and searches run freely; every file edit and shell command asks for confirmation first.",
        ),
        (ApprovalModePreset::AutoEdit, ResolvedLocale::ZhCn) => (
            "中等 · 自动改码，命令仍审批",
            "自动放行工作区内的文件修改，但执行终端命令与高风险操作仍需人工批准，适合高频迭代。",
        ),
        (ApprovalModePreset::AutoEdit, ResolvedLocale::EnUs) => (
            "Balanced · Auto file edits, shell asks",
            "Applies workspace file edits automatically while still requiring approval before running shell commands.",
        ),
        (ApprovalModePreset::ReadOnly, ResolvedLocale::ZhCn) => (
            "最严 · 禁止写入与命令",
            "仅允许阅读、搜索与分析，拦截全部文件写入和终端命令，适合代码审查与只读排查。",
        ),
        (ApprovalModePreset::ReadOnly, ResolvedLocale::EnUs) => (
            "Strictest · No writes or shell",
            "Allows reading, searching, and analysis only; blocks all file edits and shell execution.",
        ),
        (ApprovalModePreset::FullAuto, ResolvedLocale::ZhCn) => (
            "高风险 · 跳过全部审批",
            "跳过全部审批确认，自动修改文件并执行终端命令。仅建议在隔离分支或受控沙箱中启用。",
        ),
        (ApprovalModePreset::FullAuto, ResolvedLocale::EnUs) => (
            "High Risk · Skips all approvals",
            "Automatically applies file writes and executes shell commands without prompting. Use only in isolated sandboxes.",
        ),
    }
}

fn settings_option_button(
    id: impl Into<ElementId>,
    label: &'static str,
    active: bool,
    p: &CockpitPalette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (bg, hover_bg, border, fg) = if active {
        (p.accent_soft, p.accent_soft, p.accent, p.accent)
    } else {
        (p.card_bg, p.card_hover_bg, p.border, p.fg_secondary)
    };

    h_flex()
        .id(id)
        .cursor_pointer()
        .items_center()
        .gap_1p5()
        .px_3()
        .py_1p5()
        .rounded_md()
        .bg(bg)
        .border_1()
        .border_color(border)
        .hover(move |s| s.bg(hover_bg))
        .text_size(px(FONT_SIZE_UI))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .on_click(on_click)
        .when(active, |row| {
            row.child(Icon::new(IconName::Check).xsmall().text_color(p.accent))
        })
        .child(label)
}

fn settings_primary_button(
    id: impl Into<ElementId>,
    label: &'static str,
    p: &CockpitPalette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let hover_bg = p.primary_btn_hover_bg;
    div()
        .id(id)
        .cursor_pointer()
        .px_3p5()
        .py_1p5()
        .rounded_md()
        .bg(p.primary_btn_bg)
        .border_1()
        .border_color(p.primary_btn_bg)
        .hover(move |s| s.bg(hover_bg))
        .text_size(px(FONT_SIZE_UI))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.primary_btn_fg)
        .on_click(on_click)
        .child(label)
}

fn settings_grouped_row(
    title: &str,
    description: &str,
    top_divider: bool,
    p: &CockpitPalette,
    control: impl IntoElement,
) -> impl IntoElement {
    h_flex()
        .flex_wrap()
        .px_3()
        .py_2()
        .gap_x_3()
        .gap_y_1p5()
        .when(top_divider, |el| {
            el.border_t_1().border_color(p.border_subtle)
        })
        .items_center()
        .justify_between()
        .child(
            v_flex()
                .gap_0p5()
                .min_w(px(170.))
                .flex_1()
                .child(
                    div()
                        .text_size(px(FONT_SIZE_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.fg)
                        .child(title.to_owned()),
                )
                .child(
                    div()
                        .text_size(px(FONT_SIZE_META))
                        .text_color(p.fg_secondary)
                        .child(description.to_owned()),
                ),
        )
        .child(div().flex_shrink_0().child(control))
}

fn tab_icon(tab: SettingsTab) -> IconName {
    match tab {
        SettingsTab::General => IconName::Settings2,
        SettingsTab::ProvidersModels => IconName::Globe,
        SettingsTab::Harnesses => IconName::Cpu,
        SettingsTab::BridgeShortcuts => IconName::SquareTerminal,
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let t = strings(self.locale);
        let on_close_header = Rc::clone(&self.callbacks.on_close);
        let on_close_footer = Rc::clone(&self.callbacks.on_close);
        let footer_hint = match self.locale {
            ResolvedLocale::ZhCn => "上下滚动查看更多配置项 · 变更自动保存",
            ResolvedLocale::EnUs => "Scroll for more settings · Changes save automatically",
        };

        h_flex()
            .size_full()
            .bg(p.canvas_bg)
            .text_color(p.fg)
            .overflow_hidden()
            .child(
                // Left navigation rail (compact elastic width leaving more room for right content)
                v_flex()
                    .w(px(164.))
                    .min_w(px(140.))
                    .flex_shrink_0()
                    .h_full()
                    .bg(p.sidebar_bg)
                    .border_r_1()
                    .border_color(p.border)
                    .p_2p5()
                    .gap_1()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .pb_2p5()
                            .child(Icon::new(IconName::Settings).small().text_color(p.accent))
                            .child(
                                div()
                                    .text_size(px(FONT_SIZE_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.fg)
                                    .child(t.settings_title),
                            ),
                    )
                    .children(
                        SettingsTab::ALL
                            .iter()
                            .copied()
                            .enumerate()
                            .map(|(idx, tab)| {
                                let active = tab == self.active_tab;
                                h_flex()
                                    .id(("settings-nav-tab", idx))
                                    .cursor_pointer()
                                    .items_center()
                                    .gap_2()
                                    .px_2p5()
                                    .py_2()
                                    .rounded_md()
                                    .bg(if active {
                                        p.accent_soft
                                    } else {
                                        transparent_black()
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        p.accent
                                    } else {
                                        transparent_black()
                                    })
                                    .hover(|s| if active { s } else { s.bg(p.card_hover_bg) })
                                    .text_size(px(FONT_SIZE_UI))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active { p.accent } else { p.fg_secondary })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_tab(tab, cx);
                                    }))
                                    .child(Icon::new(tab_icon(tab)).small().text_color(if active {
                                        p.accent
                                    } else {
                                        p.fg_secondary
                                    }))
                                    .child(div().truncate().child(tab.label(t)))
                            }),
                    ),
            )
            .child(
                // Right scrollable content pane + fixed footer boundary
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .h_full()
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .px_5()
                            .py_3()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(p.border)
                            .child(
                                div()
                                    .text_size(px(FONT_SIZE_HEADING))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.fg)
                                    .child(self.active_tab.label(t)),
                            )
                            .child(
                                Button::new("settings-close-btn")
                                    .ghost()
                                    .small()
                                    .icon(Icon::new(IconName::Close))
                                    .on_click(move |_, window, cx| {
                                        on_close_header(window, cx);
                                    }),
                            ),
                    )
                    .child({
                        let scroll_handle = self
                            .tab_scroll_handles
                            .get(&self.active_tab)
                            .cloned()
                            .unwrap_or_default();
                        div()
                            .id(("settings-content-scroll", self.active_tab as usize))
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .px_4()
                            .pt_3()
                            .pb_6()
                            .overflow_y_scroll()
                            .track_scroll(&scroll_handle)
                            .vertical_scrollbar(&scroll_handle)
                            .child(match self.active_tab {
                                SettingsTab::General => {
                                    self.render_general_tab(&p, cx).into_any_element()
                                }
                                SettingsTab::ProvidersModels => {
                                    self.render_providers_tab(&p, cx).into_any_element()
                                }
                                SettingsTab::Harnesses => {
                                    self.render_harnesses_tab(&p, cx).into_any_element()
                                }
                                SettingsTab::BridgeShortcuts => {
                                    self.render_bridge_shortcuts_tab(&p, cx).into_any_element()
                                }
                            })
                    })
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .px_5()
                            .py_2p5()
                            .gap_3()
                            .items_center()
                            .justify_between()
                            .border_t_1()
                            .border_color(p.border_strong)
                            .bg(p.sidebar_bg)
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        Icon::new(IconName::ChevronDown)
                                            .xsmall()
                                            .text_color(p.fg_secondary),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(FONT_SIZE_UI - 1.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.fg_secondary)
                                            .child(footer_hint),
                                    ),
                            )
                            .child(settings_primary_button(
                                "settings-footer-close",
                                t.common_close,
                                &p,
                                move |_, window, cx| {
                                    on_close_footer(window, cx);
                                },
                            )),
                    ),
            )
    }
}

/// Format a deterministic summary of a [`ModelSelection`] for display.
pub fn format_model_selection(sel: &ModelSelection) -> String {
    if sel.provider.is_empty() {
        sel.model_id.clone()
    } else {
        format!("{}/{}", sel.provider, sel.model_id)
    }
}

/// Split CLI arguments while preserving single/double-quoted paths containing spaces.
pub fn parse_cli_args(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    let mut in_token = false;

    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else if ch == '\\' && q == '"' {
                    if let Some(&next) = chars.peek()
                        && (next == '"' || next == '\\')
                    {
                        current.push(chars.next().unwrap_or(next));
                    } else {
                        current.push(ch);
                    }
                } else {
                    current.push(ch);
                }
            }
            None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    in_token = true;
                }
                c if c.is_whitespace() => {
                    if in_token {
                        args.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                        in_token = true;
                    }
                }
                _ => {
                    current.push(ch);
                    in_token = true;
                }
            },
        }
    }
    if in_token || !current.is_empty() {
        args.push(current);
    }
    args
}

fn legacy_harness_aliases(slug: &str) -> &'static [&'static str] {
    match slug.to_ascii_lowercase().as_str() {
        "deepseek-harness" => &["dsh"],
        "claude-code" => &["claude"],
        _ => &[],
    }
}

fn lookup_custom_harness_config<'a>(
    map: &'a BTreeMap<String, CustomHarnessConfig>,
    slug: &str,
) -> Option<&'a CustomHarnessConfig> {
    if let Some(cfg) = map.get(slug) {
        return Some(cfg);
    }
    if let Some((_, cfg)) = map.iter().find(|(k, _)| k.eq_ignore_ascii_case(slug)) {
        return Some(cfg);
    }
    for alias in legacy_harness_aliases(slug) {
        if let Some((_, cfg)) = map.iter().find(|(k, _)| k.eq_ignore_ascii_case(alias)) {
            return Some(cfg);
        }
    }
    None
}

fn initial_harness_edit_fields(
    slug: &str,
    prefs: &Preferences,
    discovered: Option<&DiscoveredHarness>,
) -> (String, String, bool) {
    let effective = prefs.effective_custom_harnesses();
    let existing = lookup_custom_harness_config(&effective, slug);
    // Never pre-fill a diagnostic raw non-ACP CLI (e.g. raw `claude` / `codex` with
    // `HarnessProtocol::Unknown`) as if it were a runnable ACP adapter executable.
    let runnable_discovered = discovered.filter(|d| d.protocol != HarnessProtocol::Unknown);
    let cmd_str = existing
        .filter(|c| !c.command.as_os_str().is_empty())
        .map(|c| c.command.display().to_string())
        .or_else(|| {
            runnable_discovered
                .and_then(|d| d.command.as_ref())
                .map(|p| p.display().to_string())
        })
        .unwrap_or_default();
    let args_str = existing
        .filter(|c| !c.args.is_empty())
        .map(|c| format_cli_args(&c.args))
        .or_else(|| runnable_discovered.map(|d| format_cli_args(&d.args)))
        .unwrap_or_default();
    let enabled = existing.map(|c| c.enabled).unwrap_or(true);
    (cmd_str, args_str, enabled)
}

fn apply_harness_edit(
    prefs: &mut Preferences,
    slug: &str,
    cmd_text: &str,
    args: Vec<String>,
    enabled: bool,
) {
    // Clean up legacy alias keys and `custom_harness_paths` entries so edits or resets to the
    // canonical slug can never be shadowed by stale aliases (e.g. `dsh` / `claude`).
    let aliases = legacy_harness_aliases(slug);
    prefs.custom_harness_paths.retain(|k, _| {
        !k.eq_ignore_ascii_case(slug) && !aliases.iter().any(|a| k.eq_ignore_ascii_case(a))
    });
    prefs
        .custom_harnesses
        .retain(|k, _| !aliases.iter().any(|a| k.eq_ignore_ascii_case(a)));

    // Only remove the override when completely reset to default (empty cmd, empty args, enabled).
    if cmd_text.is_empty() && args.is_empty() && enabled {
        prefs
            .custom_harnesses
            .retain(|k, _| !k.eq_ignore_ascii_case(slug));
    } else {
        prefs.custom_harnesses.insert(
            slug.to_owned(),
            CustomHarnessConfig {
                command: PathBuf::from(cmd_text),
                args,
                enabled,
            },
        );
    }
}

fn default_protocol_args_for_slug(slug: &str) -> Vec<String> {
    match slug.to_ascii_lowercase().as_str() {
        "pi" => vec!["--mode".to_owned(), "rpc".to_owned()],
        "dsh" | "deepseek-harness" => vec!["--profile".to_owned(), "acp".to_owned()],
        "gemini" => vec!["--experimental-acp".to_owned()],
        "opencode" => vec!["acp".to_owned()],
        _ => Vec::new(),
    }
}

fn resolve_harness_test_invocation(
    slug: &str,
    cmd_text: &str,
    parsed_args: Vec<String>,
    discovered: Option<&DiscoveredHarness>,
) -> (Option<PathBuf>, Vec<String>) {
    let runnable_discovered = discovered.filter(|h| h.protocol != HarnessProtocol::Unknown);
    let trimmed = cmd_text.trim();
    if trimmed.is_empty() {
        let cmd = runnable_discovered.and_then(|h| h.command.clone());
        let args = if !parsed_args.is_empty() {
            parsed_args
        } else {
            runnable_discovered
                .map(|h| h.args.clone())
                .unwrap_or_default()
        };
        return (cmd, args);
    }

    let cmd_path = PathBuf::from(trimmed);
    let matches_discovered = runnable_discovered
        .and_then(|h| h.command.as_ref())
        .is_some_and(|d| d == &cmd_path);
    let effective_args = if !parsed_args.is_empty() {
        parsed_args
    } else if matches_discovered {
        runnable_discovered
            .map(|h| h.args.clone())
            .unwrap_or_default()
    } else {
        default_protocol_args_for_slug(slug)
    };
    (Some(cmd_path), effective_args)
}

/// Format CLI arguments back into a single editable string, quoting arguments containing spaces.
pub fn format_cli_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.chars().any(|c| c.is_whitespace() || c == '"') {
                format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::{
        apply_harness_edit, format_cli_args, initial_harness_edit_fields, parse_cli_args,
        resolve_harness_test_invocation,
    };
    use amazme_core::{
        CustomHarnessConfig, DiscoveredHarness, HarnessCapabilities, HarnessKind, HarnessProtocol,
        Preferences,
    };
    use std::path::PathBuf;

    #[test]
    fn cli_args_parse_and_format_preserve_quoted_paths_with_spaces() {
        let raw = r#"--dir "/Users/me/My Projects/dsh" run --silent dsh --profile acp"#;
        let parsed = parse_cli_args(raw);
        assert_eq!(
            parsed,
            vec![
                "--dir",
                "/Users/me/My Projects/dsh",
                "run",
                "--silent",
                "dsh",
                "--profile",
                "acp",
            ]
        );
        let formatted = format_cli_args(&parsed);
        assert_eq!(parse_cli_args(&formatted), parsed);

        assert_eq!(
            parse_cli_args("--path '/tmp/dir with space'"),
            vec!["--path", "/tmp/dir with space"]
        );
    }

    #[test]
    fn test_invocation_does_not_leak_wrapper_args_to_different_custom_command() {
        let discovered_dsh = DiscoveredHarness {
            kind: HarnessKind::DeepSeekHarness,
            display_name: "DeepSeek Harness".to_owned(),
            protocol: HarnessProtocol::DshAcp,
            available: true,
            command: Some(PathBuf::from("/opt/homebrew/bin/pnpm")),
            args: vec![
                "--dir".to_owned(),
                "/Users/me/deepseek-harness".to_owned(),
                "run".to_owned(),
                "--silent".to_owned(),
                "dsh".to_owned(),
                "--profile".to_owned(),
                "acp".to_owned(),
            ],
            version: Some("0.1.0".to_owned()),
            endpoint: None,
            capabilities: HarnessCapabilities::default(),
            note: None,
        };

        // Different custom command with empty args falls back to default DSH protocol args, not pnpm wrapper args.
        let (cmd, args) = resolve_harness_test_invocation(
            "deepseek-harness",
            "/usr/local/bin/dsh",
            Vec::new(),
            Some(&discovered_dsh),
        );
        assert_eq!(cmd, Some(PathBuf::from("/usr/local/bin/dsh")));
        assert_eq!(args, vec!["--profile", "acp"]);

        // Same discovered command with empty args retains discovered wrapper args.
        let (cmd, args) = resolve_harness_test_invocation(
            "deepseek-harness",
            "/opt/homebrew/bin/pnpm",
            Vec::new(),
            Some(&discovered_dsh),
        );
        assert_eq!(cmd, Some(PathBuf::from("/opt/homebrew/bin/pnpm")));
        assert_eq!(args, discovered_dsh.args);

        // Pi custom command with empty args falls back to `--mode rpc`.
        let (cmd, args) = resolve_harness_test_invocation("pi", "/opt/bin/pi", Vec::new(), None);
        assert_eq!(cmd, Some(PathBuf::from("/opt/bin/pi")));
        assert_eq!(args, vec!["--mode", "rpc"]);

        // Custom/ACP command with empty args falls back to empty args.
        let (cmd, args) =
            resolve_harness_test_invocation("claude", "/opt/bin/claude-acp", Vec::new(), None);
        assert_eq!(cmd, Some(PathBuf::from("/opt/bin/claude-acp")));
        assert!(args.is_empty());

        // Explicit args always win.
        let (cmd, args) = resolve_harness_test_invocation(
            "deepseek-harness",
            "/usr/local/bin/dsh",
            vec!["--custom".to_owned()],
            Some(&discovered_dsh),
        );
        assert_eq!(cmd, Some(PathBuf::from("/usr/local/bin/dsh")));
        assert_eq!(args, vec!["--custom"]);
    }

    #[test]
    fn raw_unknown_protocol_cli_is_never_prefilled_or_tested_as_acp_adapter() {
        let raw_codex = DiscoveredHarness {
            kind: HarnessKind::Codex,
            display_name: "Codex".to_owned(),
            protocol: HarnessProtocol::Unknown,
            available: false,
            command: Some(PathBuf::from("/opt/homebrew/bin/codex")),
            args: Vec::new(),
            version: None,
            endpoint: None,
            capabilities: HarnessCapabilities::default(),
            note: Some(
                "`codex` CLI detected, but `codex-acp` ACP adapter is not installed".to_owned(),
            ),
        };

        let prefs = Preferences::default();
        let (cmd_str, args_str, enabled) =
            initial_harness_edit_fields("codex", &prefs, Some(&raw_codex));
        assert!(cmd_str.is_empty(), "raw non-ACP CLI must not be pre-filled");
        assert!(args_str.is_empty());
        assert!(enabled);

        let (test_cmd, test_args) =
            resolve_harness_test_invocation("codex", "", Vec::new(), Some(&raw_codex));
        assert_eq!(test_cmd, None);
        assert!(test_args.is_empty());
    }

    #[test]
    fn harness_edit_reads_and_clears_legacy_slug_aliases() {
        let mut prefs = Preferences::default();
        prefs
            .custom_harness_paths
            .insert("dsh".to_owned(), PathBuf::from("/legacy/bin/dsh"));
        prefs.custom_harnesses.insert(
            "dsh".to_owned(),
            CustomHarnessConfig {
                command: PathBuf::from("/legacy/bin/dsh"),
                args: vec!["--profile".to_owned(), "acp".to_owned()],
                enabled: false,
            },
        );

        // Editing canonical `deepseek-harness` surfaces the legacy `dsh` config.
        let (cmd_str, args_str, enabled) =
            initial_harness_edit_fields("deepseek-harness", &prefs, None);
        assert_eq!(cmd_str, "/legacy/bin/dsh");
        assert_eq!(args_str, "--profile acp");
        assert!(!enabled);

        // Saving canonical override cleans up legacy `dsh` keys so they cannot shadow it.
        apply_harness_edit(
            &mut prefs,
            "deepseek-harness",
            "/usr/local/bin/dsh",
            vec!["--profile".to_owned(), "acp".to_owned()],
            true,
        );
        assert!(!prefs.custom_harnesses.contains_key("dsh"));
        assert!(!prefs.custom_harness_paths.contains_key("dsh"));
        assert_eq!(
            prefs
                .custom_harnesses
                .get("deepseek-harness")
                .map(|c| &c.command),
            Some(&PathBuf::from("/usr/local/bin/dsh"))
        );

        // Resetting to default removes both canonical and legacy keys.
        prefs
            .custom_harness_paths
            .insert("dsh".to_owned(), PathBuf::from("/legacy/bin/dsh"));
        apply_harness_edit(&mut prefs, "deepseek-harness", "", Vec::new(), true);
        assert!(!prefs.custom_harnesses.contains_key("deepseek-harness"));
        assert!(!prefs.custom_harnesses.contains_key("dsh"));
        assert!(!prefs.custom_harness_paths.contains_key("dsh"));
    }

    #[test]
    fn permission_mode_impact_guide_covers_all_presets_in_both_locales() {
        use super::permission_mode_impact_guide;
        use amazme_core::{ApprovalModePreset, ResolvedLocale};
        use std::collections::HashSet;

        let presets = [
            ApprovalModePreset::Ask,
            ApprovalModePreset::AutoEdit,
            ApprovalModePreset::ReadOnly,
            ApprovalModePreset::FullAuto,
        ];
        for locale in [ResolvedLocale::ZhCn, ResolvedLocale::EnUs] {
            let mut seen_descs = HashSet::new();
            for mode in presets {
                let (scope, desc) = permission_mode_impact_guide(mode, locale);
                assert!(!scope.trim().is_empty());
                assert!(!desc.trim().is_empty());
                assert!(
                    seen_descs.insert(desc),
                    "duplicate permission guide for {mode:?} in {locale:?}"
                );
            }
        }
    }
}
