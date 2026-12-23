use super::*;
#[path = "panes.rs"]
mod panes;
use amazme_gpui::design::Palette;
use gpui::{
    Div, ElementId, FontWeight, KeyDownEvent, Role, SharedString, Stateful, WindowAppearance, div,
    rgb, svg,
};
const BRAND:&[u8]=br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 78"><path d="M4 69L31 13Q33 9 38 9H42Q47 9 49 13L76 69H62Q58 69 56 65L40 30L24 65Q22 69 18 69ZM35 57H45L50 69H30Z"/></svg>"#;
fn color(s: &str) -> gpui::Rgba {
    rgb(u32::from_str_radix(s, 16).unwrap())
}
fn row() -> Div {
    div().flex().items_center().flex_none()
}
fn col() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
fn flex() -> Div {
    div().flex_1().min_w_0()
}
fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    intent: Intent,
    p: &Palette,
    cx: &mut Context<Desk>,
) -> Stateful<Div> {
    let label = label.into();
    let hover = if matches!(intent, Intent::Send) {
        color(&p.secondary)
    } else {
        color(&p.hover)
    };
    let ring = color(&p.focus);
    let keyboard = intent.clone();
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .focusable()
        .tab_stop(true)
        .justify_center()
        .gap_1()
        .px(px(9.))
        .h(px(32.))
        .rounded(px(8.))
        .border_2()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .focus_visible(move |s| s.border_color(ring))
        .on_click(cx.listener(move |this, _, w, cx| this.act(intent.clone(), w, cx)))
        .on_key_down(cx.listener(move |this, key: &KeyDownEvent, w, cx| {
            if matches!(key.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                this.act(keyboard.clone(), w, cx)
            }
        }))
        .child(div().truncate().min_w_0().child(label))
}
fn level(s: &str) -> &str {
    match s {
        "off" => "关闭思考",
        "minimal" => "极低",
        "low" => "低",
        "medium" => "中",
        "high" => "高",
        "xhigh" | "max" => "最高",
        _ => s,
    }
}
fn paragraph(text: &str) -> Div {
    let mut body = col().gap_2().w_full().flex_none();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let line = line.trim();
        let heading = line.starts_with("# ") || line.starts_with("## ") || line.starts_with("### ");
        body = body.child(
            div()
                .w_full()
                .flex_none()
                .when(heading, |el| {
                    el.font_weight(FontWeight::SEMIBOLD)
                        .mt(px(6.))
                        .mb(px(2.))
                        .text_size(px(if line.starts_with("# ") { 24. } else { 17. }))
                        .line_height(px(if line.starts_with("# ") { 34. } else { 25. }))
                })
                .child(if heading {
                    line.trim_start_matches('#').trim().to_owned()
                } else {
                    line.to_owned()
                }),
        );
    }
    body
}
impl Desk {
    fn toolbar(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let active = self.book.sessions.iter().find(|s| s.id == self.book.active);
        let result =
            self.tools.pane != Pane::None || self.book.current().is_some_and(|s| s.visible);
        let available = self.book.current().is_some_and(|s| {
            s.page.is_some()
                || s.rows
                    .iter()
                    .any(|r| r.role == "assistant" || r.role == "tool" || r.role == "file")
        });
        row()
            .h(px(self.design.metrics.bar))
            .pl(px(90.))
            .pr_3()
            .gap_1()
            .child(
                button("history", "会话", Intent::Panel(Panel::History), p, cx)
                    .aria_expanded(self.sheet == Panel::History),
            )
            .child(button("new", "新建", Intent::New, p, cx))
            .child(
                flex()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .when_some(active, |div, item| {
                        div.child(
                            gpui::div()
                                .truncate()
                                .text_color(color(&p.secondary))
                                .child(item.name.clone()),
                        )
                    }),
            )
            .when(!self.tools.inbox.is_empty(), |bar| {
                bar.child(button(
                    "inbox",
                    "请求",
                    Intent::Tool(Action::Go(Pane::Inbox)),
                    p,
                    cx,
                ))
            })
            .when(self.tools.pane == Pane::None, |bar| {
                bar.child(button(
                    "tools",
                    "工具",
                    Intent::Tool(Action::Go(Pane::Home)),
                    p,
                    cx,
                ))
            })
            .when(available || result, |div| {
                div.child(
                    button(
                        "workspace",
                        if result {
                            "收起工作区"
                        } else {
                            "工作区"
                        },
                        Intent::Results,
                        p,
                        cx,
                    )
                    .aria_expanded(result),
                )
            })
    }
    fn sidebar(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let archive = self.sheet == Panel::Archived;
        let sessions = if archive {
            &self.book.archives
        } else {
            &self.book.sessions
        };
        let mut list = col().id("sessions").overflow_y_scroll().flex_1().gap_1();
        for (i, s) in sessions.iter().enumerate() {
            let selected = self.book.active == s.id;
            let action = if archive {
                Intent::Archive(s.id.clone(), false)
            } else {
                Intent::Open(s.id.clone())
            };
            let label = if archive {
                format!("恢复 {}", s.name)
            } else {
                s.name.clone()
            };
            list = list.child(
                row()
                    .w_full()
                    .child(
                        button(("session", i), label, action, p, cx)
                            .aria_selected(selected)
                            .justify_start()
                            .flex_1()
                            .min_w_0()
                            .when(selected, |b| b.bg(color(&p.hover))),
                    )
                    .when(!archive && selected, |b| {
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
        col()
            .size_full()
            .gap_3()
            .p_3()
            .bg(color(&p.panel))
            .child(
                row()
                    .child(
                        button("recent", "最近", Intent::Panel(Panel::History), p, cx)
                            .aria_selected(!archive)
                            .when(!archive, |b| b.bg(color(&p.hover))),
                    )
                    .child(
                        button("archived", "已归档", Intent::Panel(Panel::Archived), p, cx)
                            .aria_selected(archive)
                            .when(archive, |b| b.bg(color(&p.hover))),
                    ),
            )
            .child(
                button(
                    "search",
                    "搜索会话",
                    Intent::Tool(Action::Go(Pane::Search)),
                    p,
                    cx,
                )
                .justify_start(),
            )
            .child(list)
            .child(
                button(
                    "project-list",
                    "切换项目",
                    Intent::Panel(Panel::Projects),
                    p,
                    cx,
                )
                .justify_start(),
            )
    }
    fn choices(&self, p: &Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let selected_index = self.selected_option();
        let mut options = Vec::new();
        let mut add = |i: usize, text: String, intent: Intent| {
            let index = options.len();
            let selected = index == selected_index;
            let item = button(("option", i), text, intent, p, cx)
                .justify_start()
                .aria_selected(selected)
                .when_some(self.options.get(index), |item, handle| {
                    item.track_focus(handle)
                })
                .when(selected, |b| b.bg(color(&p.hover)).child("✓"))
                .on_key_down(cx.listener(move |this, key: &KeyDownEvent, w, cx| {
                    let count = this.option_count();
                    if count == 0 {
                        return;
                    }
                    let target = match key.keystroke.key.as_str() {
                        "up" => (index + count - 1) % count,
                        "down" => (index + 1) % count,
                        _ => return,
                    };
                    cx.stop_propagation();
                    this.focus_option(target, w, cx);
                }));
            options.push(item);
        };
        match self.sheet {
            Panel::Models => {
                for (i, m) in self.book.models.iter().enumerate() {
                    add(i, m.name.clone(), Intent::Choose(m.clone()));
                }
            }
            Panel::Thinking => {
                if let Some(m) = &self.book.selected {
                    for (i, l) in m.levels.iter().enumerate() {
                        add(
                            i,
                            level(l).to_string(),
                            Intent::Choose(Model {
                                thinking: l.clone(),
                                ..m.clone()
                            }),
                        );
                    }
                }
            }
            Panel::Projects => {
                add(usize::MAX, "从文件夹创建项目…".to_owned(), Intent::Create);
                add(0, "不使用项目".into(), Intent::Project(String::new()));
                for (i, item) in self.book.projects.iter().enumerate() {
                    add(i + 1, item.name.clone(), Intent::Project(item.id.clone()))
                }
            }
            _ => {}
        }
        col()
            .id("selector")
            .role(Role::List)
            .aria_label(match self.sheet {
                Panel::Models => "选择模型",
                Panel::Thinking => "思考级别",
                _ => "选择项目",
            })
            .size_full()
            .p_2()
            .bg(color(&p.panel))
            .rounded(px(12.))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.act(Intent::Close, w, cx)))
            .child(
                col()
                    .id("choices")
                    .track_scroll(&self.option_scroll)
                    .overflow_y_scroll()
                    .gap_1()
                    .flex_1()
                    .children(options),
            )
    }
    fn composer(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let m = &self.design.metrics;
        let busy = self.book.current().is_some_and(|s| s.busy);
        let files = self
            .book
            .current()
            .map(|s| s.attachments.as_slice())
            .unwrap_or_default();
        let ready = self.filled || !files.is_empty();
        let enabled = self.connected && self.pending.is_none() && (busy || ready);
        let mut controls = row().gap_1().text_size(px(13.)).child(
            button("attach", "＋", Intent::Attach, p, cx)
                .aria_label("添加附件")
                .text_size(px(20.)),
        );
        if let Some(model) = &self.book.selected {
            controls = controls
                .child(
                    button(
                        "models",
                        model.name.clone(),
                        Intent::Panel(Panel::Models),
                        p,
                        cx,
                    )
                    .flex_shrink(1.)
                    .min_w_0(),
                )
                .when(model.levels.len() > 1, |el| {
                    el.child(
                        button(
                            "thinking",
                            level(&model.thinking).to_string(),
                            Intent::Panel(Panel::Thinking),
                            p,
                            cx,
                        )
                        .aria_label(format!("思考级别 {}", level(&model.thinking))),
                    )
                });
        }
        let send = button("submit", if busy { "■" } else { "↑" }, Intent::Send, p, cx)
            .aria_label(if busy { "停止生成" } else { "发送消息" })
            .text_size(px(if busy { 14. } else { 20. }))
            .w(px(m.control))
            .px_0()
            .rounded_full()
            .bg(color(&p.text))
            .text_color(color(&p.panel))
            .when(!enabled, |b| b.opacity(0.3).cursor_default());
        col()
            .flex_none()
            .w_full()
            .p(px(m.gap))
            .gap_2()
            .bg(color(&p.panel))
            .rounded(px(2. * m.radius))
            .border_1()
            .border_color(color(&p.stroke))
            .when(!files.is_empty(), |el| {
                let mut attachments = row().id("attachments").w_full().overflow_x_scroll().gap_1();
                for (i, path) in files.iter().enumerate() {
                    let name = std::path::Path::new(path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy();
                    attachments = attachments.child(
                        button(
                            ("attached", i),
                            name.to_string(),
                            Intent::RemoveFile(path.clone()),
                            p,
                            cx,
                        )
                        .aria_label(format!("移除附件 {name}"))
                        .text_size(px(12.))
                        .bg(color(&p.hover))
                        .child("×"),
                    );
                }
                el.child(attachments)
            })
            .when(busy && ready, |el| {
                el.child(
                    row()
                        .justify_end()
                        .gap_1()
                        .child(button("steer", "立即追问", Intent::Queue(true), p, cx))
                        .child(button("queue", "排队发送", Intent::Queue(false), p, cx)),
                )
            })
            .child(
                div()
                    .mx_2()
                    .h(px(34. + (self.lines - 1) as f32 * 21.))
                    .child(self.editor.view.clone()),
            )
            .child(controls.child(flex()).child(send))
    }
    fn conversation(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut list = col()
            .id("messages")
            .role(Role::Log)
            .aria_label("对话")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.history)
            .w_full()
            .gap_5()
            .py_4();
        if let Some(s) = self.book.current() {
            if s.before.is_some() {
                list = list.child(button("older", "显示更早的消息", Intent::More, p, cx))
            }
            for (i, r) in s.rows.iter().enumerate() {
                let line = match r.role.as_str() {
                    "user" => row().w_full().justify_end().pl_8().child(
                        div()
                            .min_w_0()
                            .px_4()
                            .py_3()
                            .rounded(px(15.))
                            .bg(color(&p.hover))
                            .child(r.text.clone()),
                    ),
                    "tool" | "file" => {
                        let Some(page) = r.page(true) else { continue };
                        row().child(
                            button(
                                ("tool", i),
                                format!("查看{}", page.name),
                                Intent::Show(page),
                                p,
                                cx,
                            )
                            .bg(color(&p.panel))
                            .text_color(color(&p.secondary)),
                        )
                    }
                    _ => {
                        let mut response = col().flex_1().gap_2().child(paragraph(&r.text));
                        if let Some(page) = r.page(true) {
                            response = response.child(
                                row()
                                    .text_color(color(&p.secondary))
                                    .text_size(px(12.))
                                    .child(button(
                                        ("result", i),
                                        "在工作区打开",
                                        Intent::Show(page),
                                        p,
                                        cx,
                                    ))
                                    .child(button(
                                        ("copy", i),
                                        "复制",
                                        Intent::Copy(r.text.clone()),
                                        p,
                                        cx,
                                    )),
                            );
                        }
                        row()
                            .items_start()
                            .gap_3()
                            .child(
                                svg()
                                    .data(BRAND)
                                    .text_color(color(&p.text))
                                    .size(px(22.))
                                    .flex_none(),
                            )
                            .child(response)
                    }
                };
                list = list.child(
                    line.id(("message", i))
                        .when(
                            self.tools.mark.as_ref().is_some_and(|(id, entry)| {
                                id == &self.book.active && r.id.starts_with(&format!("{entry}-"))
                            }),
                            |row| row.bg(color(&p.hover)).rounded(px(8.)),
                        )
                        .role(Role::Group)
                        .aria_label(format!(
                            "{}  {}",
                            if r.role == "user" { "我" } else { "AmazMe" },
                            r.text
                        )),
                );
            }
            for (i, message) in s.returned.iter().enumerate() {
                list = list.child(
                    row()
                        .w_full()
                        .child(flex().truncate().child(message.text.clone()))
                        .child(button(
                            ("take", i),
                            "恢复到草稿",
                            Intent::Take(message.item),
                            p,
                            cx,
                        )),
                );
            }
            for (i, pending) in s.queued.iter().enumerate() {
                list = list.child(
                    row()
                        .w_full()
                        .child(flex().truncate().child(pending.text.clone()))
                        .child(button(
                            ("withdraw", i),
                            "撤回",
                            Intent::Withdraw(pending.item),
                            p,
                            cx,
                        )),
                );
            }
            if s.busy || !s.fragment.is_empty() {
                list = list.child(
                    row()
                        .items_start()
                        .gap_3()
                        .child(svg().data(BRAND).text_color(color(&p.text)).size(px(22.)))
                        .child(flex().child(if s.fragment.is_empty() {
                            "正在思考…".to_owned()
                        } else {
                            s.fragment.clone()
                        })),
                );
            }
        }
        col()
            .flex_1()
            .w_full()
            .text_size(px(self.tools.prefs.size as f32))
            .line_height(px(self.tools.prefs.size as f32 + 9.))
            .child(list)
    }
    fn work(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        if self.tools.pane != Pane::None {
            return self.pane(p, cx);
        }
        let Some(s) = self.book.current() else {
            return col();
        };
        let Some(page) = &s.page else { return col() };
        let bar = row()
            .w_full()
            .gap_1()
            .text_size(px(13.))
            .child(flex().truncate().child(page.name.clone()))
            .child(
                button(
                    "pin",
                    if s.pinned { "取消固定" } else { "固定" },
                    Intent::Pin,
                    p,
                    cx,
                )
                .aria_selected(s.pinned),
            )
            .child(button(
                "copy-result",
                "复制",
                Intent::Copy(page.body.clone()),
                p,
                cx,
            ))
            .child(button("save-result", "另存为", Intent::Save, p, cx));
        let body = if page.code {
            div()
                .font_family("Menlo")
                .text_size(px(13.))
                .child(page.body.clone())
        } else {
            paragraph(&page.body)
        };
        col()
            .size_full()
            .bg(color(&p.panel))
            .px_4()
            .py_3()
            .gap_3()
            .rounded(px(16.))
            .child(bar)
            .child(
                col()
                    .id("document")
                    .role(Role::Document)
                    .aria_label(format!("{}  {}", page.name, page.body))
                    .track_scroll(&self.preview)
                    .flex_1()
                    .overflow_y_scroll()
                    .line_height(px(24.))
                    .text_size(px(15.))
                    .px_3()
                    .child(body),
            )
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.design.palette(matches!(
            w.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        let wide = w.viewport_size().width >= px(840.);
        let now = Instant::now();
        let dt = now - self.last;
        self.last = now;
        let reduced = self.tools.prefs.still || self.editor.reduced();
        let active = self.book.current();
        let results = self.tools.pane != Pane::None || active.is_some_and(|s| s.visible);
        let history = matches!(self.sheet, Panel::History | Panel::Archived);
        let available = f32::from(w.viewport_size().width) - if history { 224. } else { 0. };
        let narrow = !wide || self.split.width(available).is_none();
        if narrow || !results {
            self.dragging = false;
        }
        let motion = self.slide.step(
            results,
            dt.min(std::time::Duration::from_millis(34)),
            reduced || narrow,
        );
        let slide_side = self.side.step(
            history,
            dt.min(std::time::Duration::from_millis(34)),
            reduced || !wide,
        );
        if motion || slide_side {
            w.request_animation_frame()
        }
        let empty = active.is_none_or(|s| s.rows.is_empty() && !s.busy && s.fragment.is_empty());
        let compact = w.viewport_size().height < px(460.);
        let exposed = matches!(self.tools.pane, Pane::Search | Pane::Files | Pane::Terminal)
            && (wide || !history);
        let panel = usize::from_str_radix(&p.panel, 16).unwrap();
        let background = if self.tools.pane == Pane::Terminal {
            panel
        } else {
            usize::from_str_radix(&p.hover, 16).unwrap()
        };
        if self.surfaces != Some((exposed, panel, background)) {
            self.editor.panel(panel);
            self.surface.expose(exposed, background);
            self.surfaces = Some((exposed, panel, background));
        }
        let short = narrow && results;
        let center = empty && !short && !history;
        let margin = if center {
            ((f32::from(w.viewport_size().width)
                - self.slide.amount * self.split.width(available).unwrap_or(0.))
                * 0.15)
                .clamp(16., 220.)
        } else if wide {
            28.
        } else {
            16.
        };
        let mut main = col().flex_1().h_full().px(px(margin)).pb_4().gap_3();
        let choose = matches!(
            self.sheet,
            Panel::Models | Panel::Thinking | Panel::Projects
        );
        if !wide && history {
            main = main.child(flex().min_h_0().child(self.sidebar(p, cx)));
        } else if short {
            main = main.child(flex().min_h_0().child(self.work(p, cx)));
        } else if empty {
            main = main
                .justify_center()
                .items_center()
                .when(!compact, |v| {
                    v.child(
                        svg()
                            .data(BRAND)
                            .text_color(color(&p.text))
                            .size(px(52.))
                            .mb_3(),
                    )
                })
                .child(
                    button(
                        "project",
                        self.book
                            .projects
                            .iter()
                            .find(|x| x.id == self.book.parent)
                            .map(|x| x.name.clone())
                            .unwrap_or_else(|| "选择项目".to_string()),
                        Intent::Panel(Panel::Projects),
                        p,
                        cx,
                    )
                    .text_color(color(&p.secondary)),
                );
        } else {
            main = main.child(self.conversation(p, cx))
        }
        if let Some(error) = self.error {
            main = main.child(
                row()
                    .id("error")
                    .role(Role::Alert)
                    .aria_label(error)
                    .justify_center()
                    .gap_2()
                    .child(error)
                    .when(!self.connected, |v| {
                        v.child(button("retry", "重新连接", Intent::Retry, p, cx))
                    }),
            );
        } else if !self.connected {
            main = main.child(
                row()
                    .justify_center()
                    .text_color(color(&p.secondary))
                    .child("正在连接…"),
            );
        } else if self.book.models.is_empty() {
            main = main.child(row().justify_center().child(button(
                "add-provider",
                "添加模型供应商",
                Intent::Tool(Action::Go(Pane::Providers)),
                p,
                cx,
            )));
        }
        main = main.child(self.composer(p, cx));
        if choose {
            let count = self.option_count();
            self.options.resize_with(count, || cx.focus_handle());
            let height = f32::from(w.viewport_size().height) - self.design.metrics.bar;
            let attachments = active.is_some_and(|s| !s.attachments.is_empty());
            let editor = 92.
                + (self.lines - 1) as f32 * 21.
                + if attachments { 40. } else { 0. }
                + if active.is_some_and(|s| s.busy) && (attachments || self.filled) {
                    40.
                } else {
                    0.
                };
            let y = if center {
                (height + editor) * 0.5 - if compact { 8. } else { 52. }
            } else {
                editor + 24.
            };
            let y = y.min(height - 92.);
            let h = (12. + 36. * count as f32).min(height - y - 4.);
            let left = if self.sheet == Panel::Thinking {
                margin + 76.
            } else {
                margin
            };
            main = main.relative().child(
                div()
                    .absolute()
                    .bottom(px(y))
                    .left(px(left))
                    .w(px(256.))
                    .h(px(h))
                    .child(self.choices(p, cx)),
            );
        }
        let mut body = row()
            .items_start()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden();
        if wide && self.side.amount > 0.001 {
            let width = 224.;
            body = body.child(
                div()
                    .h_full()
                    .flex_none()
                    .w(px(width * self.side.amount))
                    .overflow_hidden()
                    .child(div().h_full().w(px(width)).child(self.sidebar(p, cx))),
            );
        }
        body = body.child(main);
        if !narrow && self.slide.amount > 0.001 {
            let available = f32::from(w.viewport_size().width) - 224. * self.side.amount;
            let width = self.split.width(available).unwrap_or(344.);
            let stroke = color(&p.stroke);
            let hover = color(&p.hover);
            let ring = color(&p.focus);
            let grip = row()
                .id("divider")
                .role(Role::Splitter)
                .aria_label("调整工作区宽度")
                .aria_numeric_value(width as f64)
                .focusable()
                .tab_stop(true)
                .w(px(12.))
                .h_full()
                .justify_center()
                .cursor_col_resize()
                .hover(move |s| s.bg(hover))
                .focus_visible(move |s| s.bg(ring))
                .child(div().rounded_full().h(px(40.)).w(px(3.)).bg(stroke))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                        if ev.click_count == 2 {
                            this.split = Split::default()
                        } else {
                            this.dragging = true
                        }
                        cx.notify()
                    }),
                )
                .on_key_down(cx.listener(move |this, key: &KeyDownEvent, _, cx| {
                    let delta = match key.keystroke.key.as_str() {
                        "left" => 24.,
                        "right" => -24.,
                        _ => return,
                    };
                    this.split.resize(available, width + delta);
                    cx.stop_propagation();
                    cx.notify()
                }));
            body = body.child(grip.w(px(12. * self.slide.amount)));

            body = body.child(
                div()
                    .flex_none()
                    .h_full()
                    .overflow_hidden()
                    .w(px(width * self.slide.amount))
                    .child(
                        div()
                            .h_full()
                            .w(px(width))
                            .pr_4()
                            .pb_4()
                            .child(self.work(p, cx)),
                    ),
            );
        }
        col()
            .id("desk")
            .role(Role::Application)
            .aria_label("AmazMe")
            .size_full()
            .bg(color(&p.canvas))
            .text_color(color(&p.text))
            .text_size(px(self.design.metrics.body))
            .line_height(px(self.design.metrics.line))
            .font_family("PingFang SC")
            .on_action(cx.listener(|this, _: &ToolsMenu, w, cx| {
                this.act(Intent::Tool(Action::Go(Pane::Home)), w, cx)
            }))
            .on_action(cx.listener(|this, _: &Settings, w, cx| {
                this.act(Intent::Tool(Action::Go(Pane::Settings)), w, cx)
            }))
            .on_action(cx.listener(|this, _: &Find, w, cx| {
                this.act(Intent::Tool(Action::Go(Pane::Search)), w, cx)
            }))
            .on_action(cx.listener(|this, _: &Files, w, cx| {
                this.act(Intent::Tool(Action::Go(Pane::Files)), w, cx)
            }))
            .on_action(cx.listener(|this, _: &Terminals, w, cx| {
                this.act(Intent::Tool(Action::Go(Pane::Terminals)), w, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenFiles, w, cx| this.act(Intent::Attach, w, cx)))
            .on_action(
                cx.listener(|this, _: &InsertText, w, cx| this.act(Intent::InsertText, w, cx)),
            )
            .on_action(cx.listener(|this, _: &NewChat, w, cx| this.act(Intent::New, w, cx)))
            .on_action(cx.listener(|this, _: &History, w, cx| {
                this.act(Intent::Panel(Panel::History), w, cx)
            }))
            .on_action(cx.listener(|this, _: &Results, w, cx| this.act(Intent::Results, w, cx)))
            .on_action(cx.listener(|this, _: &FocusInput, w, cx| this.act(Intent::Focus, w, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, w, cx| this.act(Intent::Close, w, cx)))
            .on_action(|_: &Next, w, cx| w.focus_next(cx))
            .on_action(|_: &Previous, w, cx| w.focus_prev(cx))
            .on_action(cx.listener(|this, _: &Close, w, _| {
                this.save();
                w.remove_window()
            }))
            .on_action(|_: &Minimize, w, _| w.minimize_window())
            .on_action(cx.listener(|this, _: &Undo, _, _| {
                if !this.surface.focused() {
                    this.editor.undo(false)
                }
            }))
            .on_action(cx.listener(|this, _: &Redo, _, _| {
                if !this.surface.focused() {
                    this.editor.undo(true)
                }
            }))
            .child(self.toolbar(p, cx))
            .child(body)
            .when(self.dragging, |root| {
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .cursor_col_resize()
                        .on_mouse_move(cx.listener(
                            move |this, ev: &gpui::MouseMoveEvent, w, cx| {
                                this.split.resize(
                                    available,
                                    f32::from(w.viewport_size().width - ev.position.x),
                                );
                                cx.notify()
                            },
                        ))
                        .on_mouse_up(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.dragging = false;
                                this.schedule_save(cx);
                                cx.notify()
                            }),
                        ),
                )
            })
            .when(self.copied.is_some(), |root| {
                root.child(
                    row()
                        .absolute()
                        .top(px(8.))
                        .left_1_2()
                        .id("copied")
                        .role(Role::Status)
                        .aria_label("已复制")
                        .bg(color(&p.hover))
                        .px_3()
                        .h(px(32.))
                        .rounded(px(8.))
                        .child("已复制"),
                )
            })
    }
}
