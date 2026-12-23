//! The coding window's navigation bar, rail and footer share the same button handling as the transcript.
use super::*;
macro_rules! glyph{
 ($path:literal)=>{concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 20 20"><path fill="none" stroke="black" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" d=""#,$path,r#""/></svg>"#).as_bytes()}
}
const BACK: &[u8] = glyph!("M13 3L6 10L13 17");
const NEXT: &[u8] = glyph!("M7 3L14 10L7 17");
const DOWN: &[u8] = glyph!("M4 7L10 13L16 7");
const ADD: &[u8] = glyph!("M10 4V16M4 10H16");
const SEARCH: &[u8] = glyph!("M14 8.5A5.5 5.5 0 1 1 3 8.5A5.5 5.5 0 1 1 14 8.5M12.5 12.5L18 18");
const BOX: &[u8] = glyph!("M2 6L4 3H16L18 6V17H2ZM2 6H18M10 9V14M7 11L10 14L13 11");
const RAIL: &[u8] = glyph!("M2 3H18V17H2ZM7 3V17");
const INBOX: &[u8] = glyph!("M2 3H18V17H2ZM2 12H7L9 14H11L13 12H18");
const TOOLS: &[u8] = glyph!("M10 3L18 10L10 17L2 10Z");
const SETTINGS: &[u8] = glyph!(
    "M8 2L8.6 1H11.4L12 3.5L14 4.5L16 4L18 7L16 9V11L18 13L16 16L14 15.5L12 16.5L11.4 19H8.6L8 16.5L6 15.5L4 16L2 13L4 11V9L2 7L4 4L6 4.5L8 3.5ZM13 10A3 3 0 1 1 7 10A3 3 0 1 1 13 10"
);
fn icon(data: &'static [u8], size: f32, ink: &str) -> impl IntoElement {
    svg()
        .data(data)
        .text_color(color(ink))
        .size(px(size))
        .flex_none()
}
fn pict(
    id: &'static str,
    label: &'static str,
    data: &'static [u8],
    intent: Intent,
    p: &Palette,
    cx: &mut Context<Desk>,
) -> Stateful<Div> {
    button(id, "", intent, p, cx)
        .aria_label(label)
        .gap_0()
        .px_0()
        .w(px(32.))
        .child(icon(data, 16., &p.text))
}
fn line(
    id: &'static str,
    label: &'static str,
    data: &'static [u8],
    intent: Intent,
    p: &Palette,
    cx: &mut Context<Desk>,
) -> Stateful<Div> {
    button(id, label, intent, p, cx)
        .flex_row_reverse()
        .justify_start()
        .text_size(px(16.))
        .gap(px(10.))
        .px(px(7.))
        .rounded(px(4.))
        .child(icon(data, 16., &p.secondary))
}
impl Desk {
    pub(super) fn toolbar(&self, p: &Palette, wide: bool, cx: &mut Context<Self>) -> Div {
        let back = self.navigation.can(false);
        let next = self.navigation.can(true);
        let capsule = || {
            row()
                .rounded_full()
                .px_1()
                .h(px(37.))
                .bg(color(&p.panel))
                .border_1()
                .border_color(color(&p.stroke))
        };
        let result =
            self.tools.pane != Pane::None || self.book.current().is_some_and(|s| s.visible);
        let active = self.book.sessions.iter().find(|s| s.id == self.book.active);
        row()
            .h(px(self.design.metrics.bar))
            .pl(px(95.))
            .pr_3()
            .gap(px(7.))
            .border_b_1()
            .border_color(color(&p.stroke))
            .child(
                capsule()
                    .child(
                        pict("back-history", "后退", BACK, Intent::Navigate(false), p, cx)
                            .when(!back, |b| b.opacity(0.3).cursor_default().tab_stop(false)),
                    )
                    .child(div().h(px(20.)).w(px(1.)).bg(color(&p.stroke)))
                    .child(
                        pict("next-history", "前进", NEXT, Intent::Navigate(true), p, cx)
                            .when(!next, |b| b.opacity(0.3).cursor_default().tab_stop(false)),
                    ),
            )
            .child(
                capsule()
                    .child(pict("home", "首页", BRAND, Intent::New, p, cx))
                    .child(
                        button(
                            "instance",
                            "",
                            Intent::Tool(Action::Go(Pane::Settings)),
                            p,
                            cx,
                        )
                        .aria_label("本机设置")
                        .gap_1()
                        .px_1()
                        .child(div().size(px(9.)).rounded_full().bg(if self.connected {
                            rgb(0x34c759)
                        } else {
                            color(&p.secondary)
                        }))
                        .child("default")
                        .child(icon(DOWN, 14., &p.secondary)),
                    ),
            )
            .child(
                flex()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .when_some(active.filter(|_| wide), |d, s| {
                        d.child(
                            div()
                                .truncate()
                                .text_color(color(&p.secondary))
                                .child(s.name.clone()),
                        )
                    }),
            )
            .when(!wide, |b| {
                b.child(pict(
                    "open-drawer",
                    "会话",
                    RAIL,
                    Intent::Panel(Panel::History),
                    p,
                    cx,
                ))
            })
            .when(result, |b| {
                b.child(
                    button("workspace", "收起工作区", Intent::Results, p, cx).aria_expanded(true),
                )
            })
            .when(!result && !self.book.active.is_empty(), |b| {
                b.child(pict(
                    "add-view",
                    "添加视图",
                    ADD,
                    Intent::Tool(Action::Go(Pane::Home)),
                    p,
                    cx,
                ))
            })
    }
    pub(super) fn sidebar(&self, p: &Palette, collapsed: bool, cx: &mut Context<Self>) -> Div {
        let toggle = pict(
            "rail",
            if collapsed {
                "展开侧边栏"
            } else {
                "收起侧边栏"
            },
            RAIL,
            Intent::Panel(Panel::History),
            p,
            cx,
        )
        .aria_expanded(!collapsed);
        let inbox = pict(
            "inbox",
            "收件箱",
            INBOX,
            Intent::Tool(Action::Go(Pane::Inbox)),
            p,
            cx,
        )
        .aria_selected(self.tools.pane == Pane::Inbox)
        .when(!self.tools.inbox.is_empty(), |v| {
            v.bg(color(&p.hover)).aria_label("有待处理请求")
        });
        let things = pict(
            "things",
            "显示内容",
            TOOLS,
            Intent::Tool(Action::Go(Pane::Home)),
            p,
            cx,
        );
        let settings = pict(
            "settings",
            "设置",
            SETTINGS,
            Intent::Tool(Action::Go(Pane::Settings)),
            p,
            cx,
        )
        .aria_selected(self.tools.pane == Pane::Settings);
        let base = col()
            .size_full()
            .bg(color(&p.canvas))
            .pb_3()
            .border_r_1()
            .border_color(color(&p.stroke));
        if collapsed {
            return base
                .items_center()
                .pt_1()
                .child(pict("new", "新建", ADD, Intent::New, p, cx))
                .child(pict(
                    "find",
                    "搜索",
                    SEARCH,
                    Intent::Tool(Action::Go(Pane::Search)),
                    p,
                    cx,
                ))
                .child(flex())
                .child(inbox)
                .child(things)
                .child(settings)
                .child(toggle);
        }
        let mut list = col().id("sessions").overflow_y_scroll().flex_1().mt_2();
        for (i, project) in self.book.projects.iter().enumerate() {
            let active = self.book.parent == project.id;
            list = list.child(
                button(
                    ("place", i),
                    project.name.clone(),
                    Intent::Project(if active {
                        String::new()
                    } else {
                        project.id.clone()
                    }),
                    p,
                    cx,
                )
                .aria_expanded(active)
                .flex_row_reverse()
                .justify_start()
                .gap_2()
                .child(icon(if active { DOWN } else { NEXT }, 14., &p.secondary)),
            );
        }
        for (i, s) in self.book.sessions.iter().enumerate() {
            let selected = self.book.active == s.id;
            list = list.child(
                row()
                    .w_full()
                    .child(
                        button(
                            ("session", i),
                            s.name.clone(),
                            Intent::Open(s.id.clone()),
                            p,
                            cx,
                        )
                        .aria_selected(selected)
                        .justify_start()
                        .flex_1()
                        .min_w_0()
                        .px_1()
                        .rounded(px(4.))
                        .when(selected, |b| b.bg(color(&p.hover))),
                    )
                    .when(selected, |b| {
                        b.child(
                            button(
                                ("archive", i),
                                "归档",
                                Intent::Archive(s.id.clone(), true),
                                p,
                                cx,
                            )
                            .text_color(color(&p.secondary)),
                        )
                    }),
            );
        }
        list = list.child(
            line("archived", "归档", BOX, Intent::ArchiveList, p, cx)
                .mt_2()
                .text_color(color(&p.secondary))
                .aria_expanded(self.archived),
        );
        if self.archived {
            for (i, s) in self.book.archives.iter().enumerate() {
                list = list.child(
                    button(
                        ("restore", i),
                        format!("恢复 {}", s.name),
                        Intent::Archive(s.id.clone(), false),
                        p,
                        cx,
                    )
                    .justify_start(),
                );
            }
            if self.book.archives.is_empty() && self.pending.is_none() {
                list = list.child(div().pl_8().h(px(32.)).child("没有已归档的内容。"))
            }
        }
        base.px_4()
            .child(line("new", "新建", ADD, Intent::New, p, cx).text_color(color(&p.secondary)))
            .child(
                line(
                    "find",
                    "搜索",
                    SEARCH,
                    Intent::Tool(Action::Go(Pane::Search)),
                    p,
                    cx,
                )
                .text_color(color(&p.secondary)),
            )
            .child(list)
            .child(
                row()
                    .child(toggle)
                    .child(flex())
                    .child(inbox)
                    .child(things)
                    .child(settings),
            )
    }
    pub(super) fn rail_grip(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = color(&p.focus);
        row()
            .id("rail-border")
            .role(Role::Splitter)
            .aria_label("调整侧边栏大小")
            .aria_numeric_value(self.tools.prefs.rail as f64)
            .w(px(8.))
            .h_full()
            .ml(px(-4.))
            .mr(px(-4.))
            .cursor_col_resize()
            .focusable()
            .tab_stop(true)
            .focus_visible(move |s| s.bg(c))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|desk, ev: &gpui::MouseDownEvent, _, cx| {
                    if ev.click_count == 2 {
                        desk.tools.prefs.rail = 240;
                        desk.save_appearance(cx)
                    } else {
                        desk.rail_drag = true
                    }
                    cx.notify()
                }),
            )
            .on_key_down(cx.listener(|desk, ev: &KeyDownEvent, _, cx| {
                let step = match ev.keystroke.key.as_str() {
                    "left" => -16,
                    "right" => 16,
                    _ => return,
                };
                desk.tools.prefs.rail =
                    (desk.tools.prefs.rail as i32 + step).clamp(192, 420) as usize;
                desk.save_appearance(cx);
                cx.stop_propagation();
                cx.notify()
            }))
    }
}
