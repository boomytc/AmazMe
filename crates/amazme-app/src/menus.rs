//! Native macOS/desktop application menu bar definition (`AmazMe`, `File`, `Edit`, `View`)
//! with compile-time verified bilingual Chinese / English localization.

use std::sync::atomic::{AtomicBool, Ordering};

use amazme_core::ResolvedLocale;
use amazme_ui::{
    CloseActiveSession, CyclePermissionMode, FocusComposer, FocusTerminal, NewSession,
    OpenModelPicker, OpenSettings, OpenWorkspacePicker, ToggleInspector, TogglePalette,
    ToggleSidebar, ToggleTheme, menu_strings,
};
use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::{App, KeyBinding, Menu, MenuItem, OsAction, actions};

actions!(amazme, [Quit]);

static QUIT_KEY_BOUND: AtomicBool = AtomicBool::new(false);

/// Build the localized native desktop menu bar items for AmazMe.
pub fn build_app_menus(locale: ResolvedLocale) -> Vec<Menu> {
    let m = menu_strings(locale);
    vec![
        Menu::new(m.app_name).items([
            MenuItem::action(m.settings, OpenSettings),
            MenuItem::separator(),
            MenuItem::action(m.quit, Quit),
        ]),
        Menu::new(m.file).items([
            MenuItem::action(m.new_session, NewSession),
            MenuItem::action(m.open_workspace, OpenWorkspacePicker),
            MenuItem::separator(),
            MenuItem::action(m.close_session, CloseActiveSession),
        ]),
        Menu::new(m.edit).items([
            MenuItem::os_action(m.undo, Undo, OsAction::Undo),
            MenuItem::os_action(m.redo, Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(m.cut, Cut, OsAction::Cut),
            MenuItem::os_action(m.copy, Copy, OsAction::Copy),
            MenuItem::os_action(m.paste, Paste, OsAction::Paste),
            MenuItem::os_action(m.select_all, SelectAll, OsAction::SelectAll),
        ]),
        Menu::new(m.view).items([
            MenuItem::action(m.command_palette, TogglePalette),
            MenuItem::action(m.switch_model, OpenModelPicker),
            MenuItem::action(m.focus_input, FocusComposer),
            MenuItem::action(m.cycle_permission_mode, CyclePermissionMode),
            MenuItem::separator(),
            MenuItem::action(m.toggle_sidebar, ToggleSidebar),
            MenuItem::action(m.toggle_inspector, ToggleInspector),
            MenuItem::action(m.focus_terminal, FocusTerminal),
            MenuItem::separator(),
            MenuItem::action(m.toggle_theme, ToggleTheme),
        ]),
    ]
}

/// Bind application-level quit shortcut (once) and install or refresh the localized native menu bar.
pub fn install_app_menus(cx: &mut App, locale: ResolvedLocale) {
    if !QUIT_KEY_BOUND.swap(true, Ordering::SeqCst) {
        #[cfg(target_os = "macos")]
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([KeyBinding::new("ctrl-q", Quit, None)]);
    }
    cx.set_menus(build_app_menus(locale));
}
