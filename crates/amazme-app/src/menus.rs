//! Native macOS application menu bar definition (`AmazMe`, `File`, `Edit`, `View`).

use amazme_ui::{
    FocusTerminal, NewSession, ToggleInspector, TogglePalette, ToggleSidebar, ToggleTheme,
};
use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::{App, KeyBinding, Menu, MenuItem, OsAction, actions};

actions!(amazme, [Quit]);

/// Build the native desktop menu bar items for AmazMe.
pub fn build_app_menus() -> Vec<Menu> {
    vec![
        Menu::new("AmazMe").items([MenuItem::action("Quit AmazMe", Quit)]),
        Menu::new("File").items([MenuItem::action("New Session", NewSession)]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Command Palette…", TogglePalette),
            MenuItem::separator(),
            MenuItem::action("Toggle Sidebar", ToggleSidebar),
            MenuItem::action("Toggle Inspector", ToggleInspector),
            MenuItem::action("Focus Terminal", FocusTerminal),
            MenuItem::separator(),
            MenuItem::action("Toggle Light / Dark Theme", ToggleTheme),
        ]),
    ]
}

/// Bind application-level keys and install the native macOS menu bar on GPUI [`App`].
pub fn install_app_menus(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
    cx.set_menus(build_app_menus());
}
