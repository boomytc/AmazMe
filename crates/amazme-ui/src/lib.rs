//! GPUI + GPUI Kit native desktop cockpit views and embedded PTY terminal for AmazMe.

pub mod cockpit;
pub mod commands;
pub mod composer;
pub mod conversation;
pub mod inspector;
pub mod palette;
pub mod sidebar;
pub mod terminal;
pub mod theme;
pub mod titlebar;

pub use cockpit::{
    ApproveTopPending, CockpitView, DenyTopPending, DismissOrAbort, FocusTerminal, NewSession,
    ToggleInspector, TogglePalette, ToggleSidebar, ToggleTheme, bind_cockpit_keys,
};
pub use commands::{
    FilePreview, InspectorTab, ModelOption, ToastLevel, ToastNotification, UiCommand,
    UiCommandSender, UiEvent,
};
pub use inspector::DiffTabSurface;
pub use palette::{
    PaletteAction, PaletteCategory, PaletteCommand, build_palette_commands,
    filter_palette_commands, fuzzy_match_score,
};
pub use terminal::{TerminalBridgeEnv, TerminalGrid, TerminalPaneView};
pub use theme::{CockpitPalette, init_theme, palette, palette_for, set_theme_mode, toggle_theme};
