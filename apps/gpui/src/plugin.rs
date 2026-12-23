//! GPUI owns the window. One WebKit page owns the entire plugin tree and its routing.
use amazme_gpui::design::Design;
use gpui::{
    App, Bounds, Context, Div, KeyBinding, Menu, MenuItem, NativeView, OsAction, Role, Window,
    WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size, svg,
};
use std::{ffi::c_void, ptr::NonNull, sync::OnceLock};
actions!(
    desktop,
    [
        Back, Forward, Home, Reload, Close, Minimize, Quit, Copy, Cut, Paste, SelectAll, Undo, Redo
    ]
);
#[link(name = "AmazMePage")]
unsafe extern "C" {
    fn am_page(report: extern "C" fn(i32), height: f64, width: f64) -> *mut c_void;
    fn am_navigate(ptr: *mut c_void, action: i32);
}
const CONTROLS_WIDTH: f32 = 220.;
static EVENTS: OnceLock<async_channel::Sender<i32>> = OnceLock::new();
extern "C" fn report(flags: i32) {
    if let Some(sender) = EVENTS.get() {
        let _ = sender.try_send(flags);
    }
}
struct Desktop {
    page: NativeView,
    ptr: NonNull<c_void>,
    flags: i32,
    design: Design,
    _events: gpui::Task<()>,
}
impl Desktop {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::unbounded();
        assert!(EVENTS.set(tx).is_ok());
        let design = Design::load();
        // SAFETY: NativeView retains the view on the AppKit thread before releasing the constructor retain.
        let (page, ptr) = unsafe {
            let ptr = NonNull::new(am_page(
                report,
                design.metrics.bar.into(),
                CONTROLS_WIDTH.into(),
            ))
            .unwrap();
            let view = NativeView::new(ptr, w, cx).expect("native plugin surface");
            am_navigate(ptr.as_ptr(), 0);
            (view, ptr)
        };
        page.reserve_action::<Back>();
        page.reserve_action::<Forward>();
        page.reserve_action::<Home>();
        page.reserve_action::<Quit>();
        page.reserve_action::<Close>();
        page.reserve_action::<Minimize>();
        page.reserve_action::<Reload>();
        let events = cx.spawn_in(w, async move |this, cx| {
            while let Ok(flags) = rx.recv().await {
                if this
                    .update(cx, |d: &mut Self, cx| {
                        if d.flags != flags {
                            d.flags = flags;
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            page,
            ptr,
            flags: 0,
            design,
            _events: events,
        }
    }
    fn go(&self, action: i32) {
        // SAFETY: the retained page is alive and all actions are dispatched on the main thread.
        unsafe { am_navigate(self.ptr.as_ptr(), action) }
    }
}
fn row() -> Div {
    div().flex().items_center().flex_none()
}
fn color(value: &str) -> gpui::Rgba {
    rgb(u32::from_str_radix(value, 16).unwrap())
}
impl Render for Desktop {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.design.palette(self.flags & 8 != 0);
        let ink = color(&p.text);
        let hover = color(&p.hover);
        let focus = color(&p.focus);
        let control = |id: &'static str,
                       label: &'static str,
                       data: &'static [u8],
                       action: i32,
                       active: bool| {
            row()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .justify_center()
                .size(px(32.))
                .rounded_full()
                .when(!active, |b| b.opacity(0.3))
                .when(active, |b| {
                    b.focusable()
                        .tab_stop(true)
                        .cursor_pointer()
                        .hover(move |v| v.bg(hover))
                        .focus_visible(move |v| v.border_2().border_color(focus))
                        .on_click(cx.listener(move |d, _, _, _| d.go(action)))
                        .on_key_down(cx.listener(move |d, key: &gpui::KeyDownEvent, _, cx| {
                            if matches!(key.keystroke.key.as_str(), "space" | "enter") {
                                cx.stop_propagation();
                                d.go(action)
                            }
                        }))
                })
                .child(svg().data(data).size(px(16.)).text_color(ink))
        };
        let capsule = || {
            row()
                .px(px(4.))
                .h(px(37.))
                .rounded_full()
                .bg(color(&p.canvas))
                .border_1()
                .border_color(color(&p.stroke))
                .shadow_xs()
        };
        let bar = row()
            .absolute()
            .left_0()
            .top_0()
            .occlude()
            .w(px(CONTROLS_WIDTH))
            .bg(color(&p.canvas))
            .h(px(self.design.metrics.bar))
            .pl(px(95.))
            .gap(px(7.))
            .border_b_1()
            .border_color(color(&p.stroke))
            .child(
                capsule()
                    .child(control("back", "后退", BACK, 1, self.flags & 1 != 0))
                    .child(div().w(px(1.)).h(px(20.)).bg(color(&p.stroke)))
                    .child(control("forward", "前进", NEXT, 2, self.flags & 2 != 0)),
            )
            .child(capsule().child(control("home", "首页", BRAND, 3, self.flags & 4 != 0)))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(gpui::WindowControlArea::Drag),
            );
        div()
            .id("amazme")
            .role(Role::Application)
            .aria_label("AmazMe")
            .flex()
            .flex_col()
            .size_full()
            .bg(color(&p.canvas))
            .on_action(cx.listener(|d, _: &Back, _, _| d.go(1)))
            .on_action(cx.listener(|d, _: &Forward, _, _| d.go(2)))
            .on_action(cx.listener(|d, _: &Home, _, _| d.go(3)))
            .on_action(cx.listener(|d, _: &Reload, _, _| d.go(4)))
            .on_action(|_: &Minimize, w, _| w.minimize_window())
            .on_action(|_: &Close, w, _| w.remove_window())
            .child(self.page.clone())
            .child(bar)
    }
}
fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("cmd-[", Back, None),
            KeyBinding::new("cmd-]", Forward, None),
            KeyBinding::new("cmd-shift-h", Home, None),
            KeyBinding::new("cmd-r", Reload, None),
            KeyBinding::new("cmd-w", Close, None),
            KeyBinding::new("cmd-m", Minimize, None),
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-z", Undo, None),
            KeyBinding::new("cmd-shift-z", Redo, None),
            KeyBinding::new("cmd-x", Cut, None),
            KeyBinding::new("cmd-c", Copy, None),
            KeyBinding::new("cmd-v", Paste, None),
            KeyBinding::new("cmd-a", SelectAll, None),
        ]);
        cx.set_menus([
            Menu::new("AmazMe").items([MenuItem::action("退出 AmazMe", Quit)]),
            Menu::new("文件").items([MenuItem::action("关闭窗口", Close)]),
            Menu::new("编辑").items([
                MenuItem::os_action("撤销", Undo, OsAction::Undo),
                MenuItem::os_action("重做", Redo, OsAction::Redo),
                MenuItem::Separator,
                MenuItem::os_action("剪切", Cut, OsAction::Cut),
                MenuItem::os_action("拷贝", Copy, OsAction::Copy),
                MenuItem::os_action("粘贴", Paste, OsAction::Paste),
                MenuItem::os_action("全选", SelectAll, OsAction::SelectAll),
            ]),
            Menu::new("显示").items([MenuItem::action("重新加载", Reload)]),
            Menu::new("历史记录").items([
                MenuItem::action("后退", Back),
                MenuItem::action("前进", Forward),
                MenuItem::action("首页", Home),
            ]),
            Menu::new("窗口").items([MenuItem::action("最小化", Minimize)]),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1409.), px(840.)), cx);
        cx.open_window(
            WindowOptions {
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("AmazMe".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(gpui::point(px(16.), px(17.))),
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(460.), px(320.))),
                ..Default::default()
            },
            |w, cx| cx.new(|cx| Desktop::new(w, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    })
}
const BRAND:&[u8]=br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 78"><path d="M4 69L31 13Q33 9 38 9H42Q47 9 49 13L76 69H62Q58 69 56 65L40 30L24 65Q22 69 18 69ZM35 57H45L50 69H30Z"/></svg>"#;
macro_rules! glyph{
 ($path:literal)=>{concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 20 20"><path fill="none" stroke="black" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" d=""#,$path,r#""/></svg>"#).as_bytes()}
}
const BACK: &[u8] = glyph!("M13 3L6 10L13 17");
const NEXT: &[u8] = glyph!("M7 3L14 10L7 17");
