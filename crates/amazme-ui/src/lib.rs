//! GPUI + GPUI Kit native desktop cockpit views, bilingual i18n, Settings modal, and embedded PTY terminal for AmazMe.

pub mod cockpit;
pub mod commands;
pub mod composer;
pub mod conversation;
pub mod i18n;
pub mod inspector;
pub mod palette;
pub mod settings;
pub mod sidebar;
pub mod terminal;
pub mod theme;
pub mod titlebar;

pub use cockpit::{
    ApproveTopPending, CloseActiveSession, CockpitView, CyclePermissionMode, DenyTopPending,
    DismissOrAbort, FocusComposer, FocusTerminal, NewSession, OpenModelPicker, OpenSettings,
    OpenWorkspacePicker, ToggleInspector, TogglePalette, ToggleSidebar, ToggleTheme,
    bind_cockpit_keys,
};
pub use commands::{
    FilePreview, InspectorTab, ModelOption, SettingsTab, ToastLevel, ToastNotification, UiCommand,
    UiCommandSender, UiEvent,
};
pub use i18n::{
    EN_US, LocaleTable, MenuStrings, ZH_CN, detect_system_locale, format_discovered_harnesses,
    format_harness_resume_unavailable, format_harness_unavailable, format_provider_saved,
    format_session_start_failed, menu_strings, resolve_locale, strings,
};
pub use inspector::DiffTabSurface;
pub use palette::{
    PaletteAction, PaletteCategory, PaletteCommand, build_palette_commands_localized,
    filter_palette_commands, fuzzy_match_score,
};
pub use settings::{SettingsCallbacks, SettingsView};
pub use terminal::{
    TerminalBridgeEnv, TerminalGrid, TerminalPaneView, compute_terminal_dimensions,
    format_cd_command,
};
pub use theme::{
    CockpitPalette, MONO_FONT_FAMILY, init_theme, palette, palette_for, set_theme_mode,
    set_theme_preference, set_theme_preference_in_window, toggle_theme,
};
