//! Tab strips and divider handles are siblings of content. Pointer previews are a separate, noncommitting layer.
use super::*;
use amazme_gpui::layout::{BAR, Group};
use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
fn placed(r: Rect, bar: f32) -> Div {
    div()
        .absolute()
        .left(px(r.x))
        .top(px(r.y - bar))
        .w(px(r.w.max(0.)))
        .h(px(r.h.max(0.)))
}
impl Desk {
    fn band(&self, g: &Group, index: usize, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut strip = row().w_full().h(px(BAR)).bg(color(&p.panel));
        for (i, &tab) in g.tabs.iter().enumerate() {
            let id = index * 256 + i;
            let selected = g.active == tab;
            let focused = selected && tab == self.dock.tree.focus;
            let pending = matches!(tab,Tab::Document(n) if Some(n)==self.dock.pending);
            let show_close = tab != Tab::Chat && g.slot() > 64.;
            let mut tile = row()
                .id(("tile", id))
                .w(px(g.slot()))
                .h_full()
                .border_r_1()
                .border_t_1()
                .border_color(color(&p.stroke))
                .when(selected, |v| v.bg(color(&p.canvas)))
                .relative()
                .when(focused, |v| {
                    v.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .w_full()
                            .h(px(1.))
                            .bg(color(&p.focus)),
                    )
                })
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |d, _, w, cx| d.edit_layout(Edit::Close(tab), w, cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |d, _, w, cx| d.edit_layout(Edit::Menu(tab, false), w, cx)),
                )
                .child(
                    button(
                        ("tab", id),
                        self.tab_title(tab),
                        Intent::Layout(Edit::Select(tab)),
                        p,
                        cx,
                    )
                    .role(Role::Tab)
                    .aria_selected(selected)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px_1()
                    .rounded_none()
                    .text_size(px(13.))
                    .text_color(color(if focused { &p.text } else { &p.secondary }))
                    .when(pending, |v| v.italic())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |d, ev: &MouseDownEvent, w, cx| {
                            d.dock.menu = None;
                            if ev.click_count >= 2 {
                                d.edit_layout(Edit::Keep(tab), w, cx)
                            } else if w.viewport_size().width >= px(840.) && !d.dock.tree.zoom {
                                d.dock.drag = Some(Drag::Tab {
                                    tab,
                                    x: ev.position.x.into(),
                                    y: ev.position.y.into(),
                                    moved: false,
                                });
                                cx.notify()
                            }
                        }),
                    ),
                );
            if show_close {
                tile = tile.child(
                    button(
                        ("close-tab", id),
                        "×",
                        Intent::Layout(Edit::Close(tab)),
                        p,
                        cx,
                    )
                    .aria_label(format!("关闭{}", self.tab_title(tab)))
                    .w(px(20.))
                    .px_0()
                    .text_color(color(&p.secondary)),
                );
            }
            strip = strip.child(tile);
        }
        strip
            .child(
                button(
                    ("new-tab", index),
                    "＋",
                    Intent::Layout(Edit::Menu(g.active, true)),
                    p,
                    cx,
                )
                .aria_label("添加视图")
                .w(px(30.))
                .px_0(),
            )
            .child(flex())
            .when(g.tabs.len() > 1 || g.active != Tab::Chat, |b| {
                b.child(
                    button(
                        ("more-tabs", index),
                        "…",
                        Intent::Layout(Edit::Menu(g.active, false)),
                        p,
                        cx,
                    )
                    .aria_label("标签页操作")
                    .w(px(30.))
                    .px_0(),
                )
            })
    }
    fn tab_menu(
        &self,
        tab: Tab,
        add: bool,
        group: &Group,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut entries: Vec<(String, Edit)> = vec![];
        if add {
            if !self.book.active.is_empty() {
                entries.push(("产物".into(), Edit::Artifacts));
            }
            for (title, pane) in [
                ("文件", Pane::Files),
                ("终端", Pane::Terminals),
                ("更改", Pane::Changes),
            ] {
                if self.book.active.is_empty()
                    && matches!(pane, Pane::Terminals | Pane::Changes | Pane::History)
                {
                    continue;
                }
                entries.push((title.into(), Edit::Open(tab, pane)));
            }
            for t in self
                .dock
                .tree
                .tabs()
                .into_iter()
                .filter(|t| matches!(t, Tab::Document(_)) && *t != tab)
            {
                entries.push((self.tab_title(t), Edit::Select(t)))
            }
            entries.push(("新建…".into(), Edit::NewItem));
        } else {
            for &item in &group.tabs {
                entries.push((self.tab_title(item), Edit::Select(item)))
            }
            if group.tabs.len() > 1 {
                entries.push(("向右拆分".into(), Edit::Split(tab, Edge::Right)));
                entries.push(("向下拆分".into(), Edit::Split(tab, Edge::Bottom)));
            }
            if self.dock.tree.split() {
                entries.push((
                    if self.dock.tree.zoom {
                        "恢复布局"
                    } else {
                        "放大分组"
                    }
                    .into(),
                    Edit::Zoom(tab),
                ))
            }
            if tab != Tab::Chat {
                entries.push(("关闭".into(), Edit::Close(tab)))
            }
            if group.tabs.len() > 1 && !group.tabs.contains(&Tab::Chat) {
                entries.push(("关闭全部标签页".into(), Edit::CloseAll(tab)))
            }
            if group.tabs.iter().any(|t| *t != tab && *t != Tab::Chat) {
                entries.push(("关闭其他标签页".into(), Edit::CloseGroup(tab, false)))
            }
            if group
                .tabs
                .iter()
                .skip_while(|t| **t != tab)
                .skip(1)
                .any(|t| *t != Tab::Chat)
            {
                entries.push(("关闭右侧标签页".into(), Edit::CloseGroup(tab, true)))
            }
        }
        let r = group.bounds;
        let mut menu = col()
            .id("tab-actions")
            .role(Role::Menu)
            .bg(color(&p.canvas))
            .rounded(px(8.))
            .p_1()
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|d, _, _, cx| {
                d.dock.menu = None;
                cx.notify()
            }))
            .overflow_y_scroll()
            .size_full();
        let h = (entries.len() as f32 * 32. + 8.).min((r.h - BAR).max(48.));
        for (i, (name, edit)) in entries.into_iter().enumerate() {
            let selected = matches!(edit,Edit::Select(t) if t==group.active);
            menu = menu.child(
                button(("tab-op", i), name, Intent::Layout(edit), p, cx)
                    .justify_start()
                    .when(selected, |b| b.child("✓")),
            );
        }
        placed(
            Rect {
                x: if add {
                    r.x + (group.tabs.len() as f32 * group.slot()).min((r.w - 202.).max(0.))
                } else {
                    (r.x + r.w - 202.).max(r.x)
                },
                y: r.y + BAR,
                w: 200.,
                h,
            },
            self.design.metrics.bar,
        )
        .child(menu)
    }
    pub(super) fn panes(
        &self,
        mut body: Div,
        main: Div,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut content = Some(main);
        let bar = self.design.metrics.bar;
        let show_strip = self.bands();
        for (index, g) in self.dock.plan.groups.iter().enumerate() {
            let tab = g.active;
            let page = self.dock.page(tab);
            let mut area = col().size_full().overflow_hidden().bg(color(&p.canvas));
            if show_strip {
                area = area.child(self.band(g, index, p, cx))
            }
            let doc = if let Tab::Document(id) = tab {
                self.dock.docs.get(&id)
            } else {
                None
            };
            let inner = match tab {
                Tab::Chat => content.take().expect("exactly one chat surface"),
                Tab::Result if !self.dock.visible(Tab::Chat) => col()
                    .size_full()
                    .child(flex().min_h_0().child(self.work(p, cx)))
                    .child(div().px_3().pb_2().child(self.composer(p, cx))),
                Tab::Result => self.work(p, cx),
                Tab::Console(_) | Tab::Terminal => self.console_pane(tab, g.bounds, p, cx),
                _ => self.pane(page, doc, p, cx),
            };
            let surface = flex()
                .min_h_0()
                .size_full()
                .overflow_hidden()
                .id(("body", index))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |d, _, _, cx| {
                        if d.dock.tree.focus != tab {
                            d.dock.tree.activate(tab);
                            d.tools.pane = page;
                            d.dock.presented = page;
                            if let Tab::Document(id) = tab
                                && let Some(file) = d.dock.docs.get(&id)
                            {
                                d.tools.preview = file.clone()
                            }
                            cx.notify()
                        }
                    }),
                )
                .child(inner);
            body = body.child(
                placed(g.bounds, bar)
                    .overflow_hidden()
                    .child(area.child(surface)),
            );
        }
        for (i, h) in self.dock.plan.handles.iter().enumerate() {
            let current = if h.vertical {
                (h.bounds.y - h.area.y) / (h.area.h - amazme_gpui::layout::GAP)
            } else {
                (h.bounds.x - h.area.x) / (h.area.w - amazme_gpui::layout::GAP)
            };
            let handle = h.clone();
            let key = h.clone();
            let c = color(&p.focus);
            let line = placed(h.bounds, bar)
                .id(("splitter", i))
                .role(Role::Splitter)
                .aria_label(if h.vertical {
                    "调整分区高度"
                } else {
                    "调整分区宽度"
                })
                .aria_numeric_value((current * 100.).round() as f64)
                .tab_stop(true)
                .focusable()
                .flex()
                .justify_center()
                .items_center()
                .when(h.vertical, |el| el.cursor_row_resize())
                .when(!h.vertical, |el| el.cursor_col_resize())
                .hover(move |s| s.bg(c))
                .focus_visible(move |s| s.bg(c))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |d, ev: &MouseDownEvent, _, cx| {
                        if ev.click_count == 2 {
                            d.dock.tree.resize(&handle.path, 0.5);
                            d.schedule_save(cx)
                        } else {
                            d.dock.drag = Some(Drag::Divider(handle.clone()))
                        }
                        cx.notify()
                    }),
                )
                .on_key_down(cx.listener(move |d, e: &KeyDownEvent, _, cx| {
                    let delta = match (key.vertical, e.keystroke.key.as_str()) {
                        (true, "up") | (false, "left") => -0.025,
                        (true, "down") | (false, "right") => 0.025,
                        _ => return,
                    };
                    d.dock.tree.resize(&key.path, current + delta);
                    d.schedule_save(cx);
                    cx.stop_propagation();
                    cx.notify()
                }))
                .child(
                    div()
                        .bg(color(&p.stroke))
                        .when(h.vertical, |el| el.w_full().h(px(1.)))
                        .when(!h.vertical, |el| el.h_full().w(px(1.))),
                );
            body = body.child(line)
        }
        if let Some((tab, add)) = self.dock.menu
            && let Some(g) = self.dock.plan.groups.iter().find(|g| g.tabs.contains(&tab))
        {
            body = body.child(self.tab_menu(tab, add, g, p, cx))
        }
        body
    }
    // A short drag can start and end before GPUI paints the preview.
    pub(super) fn release(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if e.button != MouseButton::Left || self.dock.drag.is_none() {
            return;
        }
        let size = w.viewport_size();
        if e.position.x < px(0.)
            || e.position.y < px(0.)
            || e.position.x >= size.width
            || e.position.y >= size.height
        {
            self.cancel_drag();
            cx.notify();
        } else {
            self.move_drag(e.position.x.into(), e.position.y.into());
            self.finish_drag(w, cx)
        }
        cx.stop_propagation()
    }
    pub(super) fn gesture_layer(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut layer = div()
            .absolute()
            .inset_0()
            .id("gesture")
            .when(
                matches!(
                    self.dock.drag,
                    Some(Drag::Rail(_) | Drag::TermList { .. })
                        | Some(Drag::Divider(amazme_gpui::layout::Handle {
                            vertical: false,
                            ..
                        }))
                ),
                |d| d.cursor_col_resize(),
            )
            .when(
                matches!(
                    self.dock.drag,
                    Some(Drag::Divider(amazme_gpui::layout::Handle {
                        vertical: true,
                        ..
                    }))
                ),
                |d| d.cursor_row_resize(),
            )
            .occlude()
            .on_mouse_move(cx.listener(|d, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    d.move_drag(e.position.x.into(), e.position.y.into());
                    cx.notify()
                } else {
                    d.cancel_drag();
                    cx.notify()
                }
            }));
        if let Some((_, _, r)) = self.dock.drop {
            let mut c = color(&p.focus);
            if r.w > 3. {
                c.a = 0.18
            }
            layer = layer.child(placed(r, 0.).bg(c))
        }
        layer
    }
}
