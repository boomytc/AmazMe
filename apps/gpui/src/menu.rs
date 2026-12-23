use gpui::{App, KeyBinding, actions};
actions!(
    workspace,
    [
        NextPage,
        PreviousPage,
        OpenFiles,
        InsertText,
        Find,
        Settings,
        Terminals,
        Files,
        ToolsMenu,
        Results,
        NewChat,
        History,
        FocusInput,
        Next,
        Previous,
        Dismiss,
        Quit,
        Cut,
        Copy,
        Paste,
        SelectAll,
        Undo,
        Redo,
        Close,
        Minimize
    ]
);

pub fn menus(cx: &mut App) {
    use gpui::{Menu, MenuItem, OsAction};
    cx.bind_keys([
        KeyBinding::new("cmd-[", PreviousPage, None),
        KeyBinding::new("cmd-]", NextPage, None),
        KeyBinding::new("cmd-o", OpenFiles, None),
        KeyBinding::new("cmd-shift-o", InsertText, None),
        KeyBinding::new("cmd-shift-f", Find, None),
        KeyBinding::new("cmd-,", Settings, None),
        KeyBinding::new("cmd-shift-e", Files, None),
        KeyBinding::new("cmd-j", Terminals, None),
        KeyBinding::new("cmd-k", Find, None),
        KeyBinding::new("cmd-shift-p", Results, None),
        KeyBinding::new("cmd-n", NewChat, None),
        KeyBinding::new("cmd-b", History, None),
        KeyBinding::new("cmd-l", FocusInput, None),
        KeyBinding::new("tab", Next, None),
        KeyBinding::new("shift-tab", Previous, None),
        KeyBinding::new("escape", Dismiss, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-x", Cut, None),
        KeyBinding::new("cmd-c", Copy, None),
        KeyBinding::new("cmd-v", Paste, None),
        KeyBinding::new("cmd-a", SelectAll, None),
        KeyBinding::new("cmd-z", Undo, None),
        KeyBinding::new("cmd-shift-z", Redo, None),
        KeyBinding::new("cmd-w", Close, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
    cx.set_menus([
        Menu::new("AmazMe").items([
            MenuItem::action("设置…", Settings),
            MenuItem::Separator,
            MenuItem::action("退出 AmazMe", Quit),
        ]),
        Menu::new("文件").items([
            MenuItem::action("添加附件…", OpenFiles),
            MenuItem::action("插入文本文件…", InsertText),
        ]),
        Menu::new("编辑").items([
            MenuItem::action("撤销", Undo),
            MenuItem::action("重做", Redo),
            MenuItem::Separator,
            MenuItem::os_action("剪切", Cut, OsAction::Cut),
            MenuItem::os_action("拷贝", Copy, OsAction::Copy),
            MenuItem::os_action("粘贴", Paste, OsAction::Paste),
            MenuItem::os_action("全选", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("历史记录").items([
            MenuItem::action("后退", PreviousPage),
            MenuItem::action("前进", NextPage),
        ]),
        Menu::new("窗口").items([
            MenuItem::action("新建会话", NewChat),
            MenuItem::action("会话列表", History),
            MenuItem::action("搜索命令和位置", Find),
            MenuItem::action("工具", ToolsMenu),
            MenuItem::action("文件", Files),
            MenuItem::action("终端", Terminals),
            MenuItem::action("工作区", Results),
            MenuItem::action("输入消息", FocusInput),
            MenuItem::action("最小化", Minimize),
            MenuItem::action("关闭窗口", Close),
        ]),
    ]);
}
