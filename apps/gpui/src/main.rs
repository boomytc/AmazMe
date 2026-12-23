use amazme_gpui::design::Design;
use gpui::{
    App, Bounds, Context, FocusHandle, Focusable, KeyBinding, KeyDownEvent, NativeView, Role,
    Window, WindowAppearance, WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size,
};
use std::{ffi::c_void, ptr::NonNull};

unsafe extern "C" {
    fn amazme_create(mode: i32, report: extern "C" fn(i32)) -> *mut c_void;
    fn amazme_composing(view: *mut c_void) -> bool;
    fn amazme_release(view: *mut c_void);
    fn amazme_command(view: *mut c_void, command: i32);
}

// One workspace per pilot process. Defer callbacks until after AppKit leaves
// the responder chain so that a signal can never re-enter a GPUI render.
static EVENTS: std::sync::OnceLock<async_channel::Sender<i32>> = std::sync::OnceLock::new();
extern "C" fn report(event: i32) {
    if let Some(queue) = EVENTS.get() {
        let _ = queue.try_send(event);
    }
}

actions!(
    pilot,
    [
        ToggleCommands,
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

fn menus(cx: &mut App) {
    use gpui::{Menu, MenuItem, OsAction};
    cx.bind_keys([
        KeyBinding::new("cmd-shift-p", ToggleCommands, None),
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
        Menu::new("AmazMe").items([MenuItem::action("退出 AmazMe", Quit)]),
        Menu::new("编辑").items([
            MenuItem::action("撤销", Undo),
            MenuItem::action("重做", Redo),
            MenuItem::Separator,
            MenuItem::os_action("剪切", Cut, OsAction::Cut),
            MenuItem::os_action("拷贝", Copy, OsAction::Copy),
            MenuItem::os_action("粘贴", Paste, OsAction::Paste),
            MenuItem::os_action("全选", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("窗口").items([
            MenuItem::action("视图操作", ToggleCommands),
            MenuItem::action("最小化", Minimize),
            MenuItem::action("关闭窗口", Close),
        ]),
    ]);
}
const COMMANDS: [&str; 5] = ["返回", "重新连接", "放大", "缩小", "实际大小"];

struct Pilot {
    design: Design,
    mode: i32,
    web: NativeView,
    pointer: NonNull<c_void>,
    controls: [FocusHandle; 5],
    open: bool,
    theme: Option<bool>,
    _events: gpui::Task<()>,
}

impl Pilot {
    fn new(mode: i32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (sender, receiver) = async_channel::unbounded();
        EVENTS.set(sender).expect("one pilot window");
        let events = cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                if event == 12 && mode == 3 {
                    cx.update(|w, cx| {
                        w.dispatch_keystroke(gpui::Keystroke::parse("cmd-shift-p").unwrap(), cx);
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(100))
                        .await;
                    this.update_in(cx, |this: &mut Pilot, w, cx| {
                        if this.open || !this.web.focus_handle(cx).is_focused(w) {
                            eprintln!("IME lost focus");
                            std::process::exit(28)
                        }
                        this.command(event);
                    })
                    .unwrap();
                } else if matches!(event, 10 | 11) && mode == 3 {
                    for (key, expected) in [
                        ("cmd-shift-p", Some(0)),
                        ("shift-tab", Some(4)),
                        ("tab", Some(0)),
                        ("tab", Some(1)),
                        ("left", Some(0)),
                        ("escape", None),
                    ] {
                        cx.update(|w, cx| {
                            w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx);
                        })
                        .unwrap();
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(100))
                            .await;
                        this.update_in(cx, |this: &mut Pilot, w, cx| {
                            assert_eq!(this.open, expected.is_some());
                            if let Some(i) = expected {
                                assert!(this.controls[i].is_focused(w));
                                this.command(13 + i as i32);
                            } else {
                                assert!(this.web.focus_handle(cx).is_focused(w));
                                // SAFETY: self-test checks the same live attachment.
                                this.command(event)
                            }
                        })
                        .unwrap();
                    }
                } else if this
                    .update(cx, |this, cx| {
                        this.theme = match event {
                            1 => Some(false),
                            2 => Some(true),
                            _ => None,
                        };
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        // SAFETY: both toolkits use the main thread. NativeView retains the WKWebView
        // for its entire attachment, so we can balance the creator's retain immediately.
        let (web, pointer) = unsafe {
            let pointer = NonNull::new(amazme_create(mode, report)).expect("WebKit workspace");
            let web = NativeView::new(pointer, window, cx).expect("macOS native view");
            amazme_release(pointer.as_ptr());
            (web, pointer)
        };
        web.reserve_action::<ToggleCommands>();
        web.reserve_action::<Quit>();
        window.focus(&web.focus_handle(cx), cx);
        Self {
            web,
            pointer,
            mode,
            theme: None,
            _events: events,
            design: Design::load(),
            controls: std::array::from_fn(|_| cx.focus_handle()),
            open: false,
        }
    }
    fn toggle(&mut self, _: &ToggleCommands, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.run(0, window, cx);
            return;
        }
        // SAFETY: self.web keeps this view attached for the duration of the query.
        if unsafe { amazme_composing(self.pointer.as_ptr()) } {
            return;
        }
        self.command(5);
        self.open = true;
        window.focus(&self.controls[0], cx);
        cx.notify();
    }
    fn command(&self, id: i32) {
        // SAFETY: the attachment is still owned by self.web.
        unsafe { amazme_command(self.pointer.as_ptr(), id) }
    }
    fn run(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        if index != 0 {
            self.command(index as i32);
        }
        if index != 1 {
            let weak = cx.weak_entity();
            window.on_next_frame(move |w, cx| {
                if let Some(entity) = weak.upgrade() {
                    let pilot = entity.read(cx);
                    if pilot.web.focus_handle(cx).is_focused(w) {
                        pilot.command(6)
                    }
                }
            });
        }
        window.focus(&self.web.focus_handle(cx), cx);
        cx.notify();
    }
    fn keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let Some(i) = self.controls.iter().position(|f| f.is_focused(window)) else {
            return;
        };
        let key = &event.keystroke;
        let n = COMMANDS.len();
        match key.key.as_str() {
            "escape" => self.run(0, window, cx),
            "enter" | "space" => self.run(i, window, cx),
            "left" | "up" | "right" | "down" | "tab" => {
                let back = matches!(key.key.as_str(), "left" | "up")
                    || key.key == "tab" && key.modifiers.shift;
                window.focus(&self.controls[(i + if back { n - 1 } else { 1 }) % n], cx);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Pilot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = match self.mode {
            1 => false,
            2 => true,
            _ => self.theme.unwrap_or(matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            )),
        };
        let p = self.design.palette(dark);
        let m = &self.design.metrics;
        let color = |s: &str| rgb(u32::from_str_radix(s, 16).unwrap());
        let hover = color(&p.hover);
        let button = |id: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(id)
                .flex()
                .items_center()
                .justify_center()
                .h(px(m.control))
                .px(px(m.gap))
                .flex_none()
                .border(px(m.ring))
                .border_color(gpui::transparent_black())
                .rounded(px(m.radius))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(id)
        };
        let mut bar = div()
            .id("tools")
            .role(Role::Toolbar)
            .aria_label("视图操作")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(m.unit))
            .pl(px(92.))
            .pr(px(m.gap))
            .h(px(m.bar))
            .bg(color(&p.canvas))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(gpui::WindowControlArea::Drag),
            );
        if self.open {
            bar = bar
                .on_key_down(cx.listener(Self::keys))
                .on_mouse_down_out(cx.listener(|this, _, w, cx| this.run(0, w, cx)));
            for (i, label) in COMMANDS.iter().enumerate() {
                let focused = self.controls[i].is_focused(window);
                bar = bar.child(
                    button(label)
                        .track_focus(&self.controls[i])
                        .aria_selected(focused)
                        .when(focused, |b| b.bg(hover).border_color(color(&p.focus)))
                        .on_click(cx.listener(move |this, _, w, cx| this.run(i, w, cx))),
                );
            }
        } else {
            bar = bar.child(
                button("视图")
                    .aria_keyshortcuts("Meta+Shift+P")
                    .aria_expanded(false)
                    .on_click(cx.listener(|this, _, w, cx| this.toggle(&ToggleCommands, w, cx))),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family("PingFang SC")
            .text_size(px(m.body))
            .line_height(px(m.line))
            .text_color(color(&p.text))
            .bg(color(&p.canvas))
            .on_action(cx.listener(Self::toggle))
            .on_action(|_: &Close, w, _| w.remove_window())
            .on_action(|_: &Minimize, w, _| w.minimize_window())
            .on_action(cx.listener(|this, _: &Undo, _, _| this.command(7)))
            .on_action(cx.listener(|this, _: &Redo, _, _| this.command(8)))
            .child(bar)
            .child(div().flex_1().min_h_0().child(self.web.clone()))
    }
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let narrow = args.last().is_some_and(|s| s == "--narrow");
    let mode = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => 0,
        ["--benchmark", "light"] | ["--benchmark", "light", "--narrow"] => 1,
        ["--benchmark", "dark"] | ["--benchmark", "dark", "--narrow"] => 2,
        ["--self-test"] | ["--self-test", "--narrow"] => 3,
        _ => std::process::exit(2),
    };
    gpui_platform::application().run(move |cx: &mut App| {
        if mode == 3 {
            let fonts = cx.text_system();
            let id = fonts.resolve_font(&gpui::font("PingFang SC"));
            assert!(fonts.advance(id, px(14.), '中').unwrap().width > px(0.));
        }
        menus(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(
            None,
            size(px(if narrow { 460. } else { 1100. }), px(720.)),
            cx,
        );
        cx.open_window(
            WindowOptions {
                titlebar: Some(gpui::TitlebarOptions {
                    appears_transparent: true,
                    traffic_light_position: Some(gpui::point(px(16.), px(17.))),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(460.), px(320.))),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Pilot::new(mode, window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
