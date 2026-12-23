//! Use the same keyboard, target and focus treatment as conversation controls.
use super::*;
use crate::tools::Action::*;
use gpui::{MouseButton, MouseDownEvent};
use std::path::Path;
fn item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    action: Action,
    p: &Palette,
    cx: &mut Context<Desk>,
) -> Stateful<Div> {
    button(id, label, Intent::Tool(action), p, cx)
        .justify_start()
        .min_w_0()
}
fn prompt(kind: &'static str, id: &str, value: &str, title: &str) -> Action {
    Prompt(kind, id.to_owned(), value.to_owned(), title.to_owned())
}
impl Desk {
    fn login_controls(&self, s: &tools::LoginStep, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut list = col().flex_none().gap_1();
        list = list.child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(s.name.clone()),
        );
        for note in &s.notes {
            list = list.child(paragraph(note))
        }
        for (i, link) in s.links.iter().enumerate() {
            list = list.child(item(
                ("signin-link", i),
                format!("打开 {}", link.name),
                LoginLink(s.id.clone(), link.id.clone()),
                p,
                cx,
            ));
        }
        if !s.code.is_empty() {
            list = list.child(row().child(flex().child(s.code.clone())).child(button(
                "copy-code",
                "复制设备码",
                Intent::Copy(s.code.clone()),
                p,
                cx,
            )));
        }
        match s.status.as_str() {
            "done" => {
                list = list.child(item(
                    "login-save",
                    "保存登录",
                    LoginFinish(s.id.clone()),
                    p,
                    cx,
                ))
            }
            "ended" => list = list.child(paragraph(&s.error)),
            _ if s.kind == "select" => {
                list = list.child(paragraph(&s.label));
                for (i, option) in s.options.iter().enumerate() {
                    list = list.child(item(
                        ("login-choice", i),
                        option.name.clone(),
                        LoginAnswer(s.id.clone(), s.prompt.clone(), option.id.clone()),
                        p,
                        cx,
                    ))
                }
            }
            _ if !s.prompt.is_empty() => {
                let (field, title) = match s.kind.as_str() {
                    "secret" => ("secret", "输入密钥"),
                    "manual_code" => ("code", "输入授权码"),
                    _ => ("logintext", "填写登录信息"),
                };
                list = list.child(item(
                    "login-input",
                    title,
                    prompt(field, &s.prompt, "", &s.label),
                    p,
                    cx,
                ))
            }
            _ if s.notes.is_empty() && s.links.is_empty() => list = list.child("正在等待登录…"),
            _ => {}
        }
        list = list.child(item(
            "cancel-login",
            if s.status == "ended" {
                "重新选择登录方式"
            } else {
                "取消登录"
            },
            LoginCancel(s.id.clone()),
            p,
            cx,
        ));
        list
    }
    pub(super) fn console_pane(
        &self,
        tab: Tab,
        bounds: Rect,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let current = if let Tab::Console(k) = tab {
            self.consoles.get(&k)
        } else {
            None
        };
        let compact = bounds.w < 500.;
        let expanded = compact && self.tools.switcher == Some(tab);
        let new = || Term("startterm", String::new());
        let mut main = col().flex_1().h_full();
        let mut footer = row()
            .h(px(28.))
            .px_2()
            .gap_2()
            .border_t_1()
            .border_color(color(&p.stroke))
            .text_size(px(12.))
            .text_color(color(&p.secondary));
        if let Some(t) = current {
            main = main.child(flex().min_h_0().child(t.surface.view.clone()));
            footer = footer
                .child(
                    div()
                        .truncate()
                        .min_w_0()
                        .child(format!("本机  {}", t.folder)),
                )
                .child(if t.ended {
                    "已退出"
                } else if t.connected {
                    "运行中"
                } else {
                    "未连接"
                });
            if !t.connected {
                let (label, op) = if t.ended {
                    ("在此重新启动", "restartterm")
                } else {
                    ("重新连接", "attachterm")
                };
                footer = footer.child(
                    item("retry-term", label, Term(op, t.id.clone()), p, cx)
                        .h_full()
                        .px_1(),
                );
            }
        } else {
            main =
                main.justify_center()
                    .items_center()
                    .child(item("start", "新建终端", new(), p, cx));
        }
        let mut head = row().px_1().h(px(32.));
        if compact {
            head = head.child(
                item(
                    "switch-term",
                    current.map_or("终端", |t| &t.name).to_owned(),
                    Switch(tab),
                    p,
                    cx,
                )
                .aria_label("切换终端")
                .child("⌄"),
            );
        }
        head = head
            .child(flex())
            .child(item("new-terminal", "＋", new(), p, cx).aria_label("新建终端"));
        let mut list = col().id("terminals").overflow_y_scroll().flex_1().px_1();
        for (i, r) in self.tools.terms.iter().enumerate() {
            let selected = current.is_some_and(|t| t.id == r.id);
            let ended = r.ended || self.consoles.values().any(|t| t.id == r.id && t.ended);
            let rename = prompt("renameterm", &r.id, &r.name, "重命名终端");
            let label = if ended { "移除" } else { "结束" };
            list = list.child(
                row()
                    .rounded(px(6.))
                    .when(selected, |v| v.bg(color(&p.hover)))
                    .child(
                        item(
                            ("show-term", i),
                            r.name.clone(),
                            Term("attachterm", r.id.clone()),
                            p,
                            cx,
                        )
                        .aria_selected(selected)
                        .flex_1()
                        .px_1()
                        .text_size(px(13.))
                        .when(ended, |v| v.text_color(color(&p.secondary)))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |d, _ev: &MouseDownEvent, w, cx| {
                                d.tool(rename.clone(), w, cx)
                            }),
                        ),
                    )
                    .child(
                        item(("kill-term", i), "×", Term("endterm", r.id.clone()), p, cx)
                            .aria_label(format!("{label}{}", r.name))
                            .w(px(24.))
                            .px_1(),
                    ),
            );
        }
        if compact {
            return col()
                .size_full()
                .child(head)
                .when(expanded, |v| v.child(list))
                .when(!expanded, |v| v.child(main).child(footer));
        }
        let max = bounds.w / 2.;
        let right = bounds.x + bounds.w;
        let width = self.tools.term_width.unwrap_or(192.).clamp(64., max);
        let ink = color(&p.focus);
        let divider = div()
            .id("term-width")
            .role(Role::Splitter)
            .aria_label("调整终端列表宽度")
            .aria_numeric_value(width as f64)
            .focusable()
            .tab_stop(true)
            .cursor_col_resize()
            .w(px(5.))
            .h_full()
            .flex_none()
            .hover(move |v| v.bg(ink))
            .focus_visible(move |v| v.bg(ink))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |d, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        d.tools.term_width = None
                    } else {
                        d.dock.drag = Some(Drag::TermList {
                            initial: d.tools.term_width,
                            right,
                            max,
                        })
                    }
                    cx.notify()
                }),
            )
            .on_key_down(cx.listener(move |d, e: &KeyDownEvent, _, cx| {
                let delta = match e.keystroke.key.as_str() {
                    "left" => 12.,
                    "right" => -12.,
                    _ => return,
                };
                d.tools.term_width = Some((width + delta).clamp(64., max));
                cx.notify();
                cx.stop_propagation()
            }));
        let side = col()
            .flex_none()
            .w(px(width))
            .h_full()
            .border_l_1()
            .border_color(color(&p.stroke))
            .child(head)
            .child(list);
        col()
            .size_full()
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .child(main)
                    .child(divider)
                    .child(side),
            )
            .child(footer)
    }
    pub(super) fn pane(
        &self,
        pane: Pane,
        doc: Option<&tools::Preview>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = &self.tools;
        let mut body = col().size_full().bg(color(&p.canvas)).p_3().gap_2();
        let title = match pane {
            Pane::None => return col(),
            Pane::Home => "工具",
            Pane::Search => "搜索命令和位置",
            Pane::Files => Path::new(&t.folder.folder)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("文件"),
            Pane::File => &doc.unwrap_or(&t.preview).name,
            Pane::Terminals | Pane::Terminal => "终端",
            Pane::Inbox => "收件箱",
            Pane::Providers => "添加提供商",
            Pane::Settings => "设置",
            Pane::Changes => "版本变更",
            Pane::Revisions => "选择版本",
            Pane::History => "对话分支",
            Pane::Agent => "子任务",
            Pane::Patch => &t.path,
        };
        let mut bar = row()
            .gap_1()
            .when(
                matches!(
                    pane,
                    Pane::Patch
                        | Pane::Agent
                        | Pane::Providers
                        | Pane::Revisions
                        | Pane::File
                        | Pane::Terminal
                ),
                |b| {
                    b.child(
                        button(
                            "back",
                            "‹",
                            if t.page != Page::Coding {
                                Intent::Navigate(false)
                            } else {
                                Intent::Tool(Back)
                            },
                            p,
                            cx,
                        )
                        .text_size(px(22.))
                        .aria_label("返回"),
                    )
                },
            )
            .child(
                flex()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.to_owned()),
            );
        if matches!(
            pane,
            Pane::Inbox | Pane::Files | Pane::Terminals | Pane::Changes | Pane::History
        ) {
            bar = bar.child(item("refresh", "刷新", Refresh, p, cx));
        }
        if pane == Pane::Search {
            bar = bar.child(button("dismiss-search", "关闭", Intent::Close, p, cx));
        }
        if !matches!(pane, Pane::Settings | Pane::Home | Pane::File) {
            body = body.child(bar);
        }
        if let Some(note) = t.result
            && (pane == t.pane || t.page != Page::Coding)
        {
            body = body.child(
                row()
                    .id("status")
                    .role(Role::Status)
                    .aria_label(note)
                    .text_color(color(&p.secondary))
                    .child(note),
            );
        }
        let mut list = col()
            .id(("tools-list", pane as usize))
            .flex_1()
            .overflow_y_scroll()
            .gap_1();
        match pane {
            Pane::Home => {
                list = list
                    .child(item("find", "搜索会话", Go(Pane::Search), p, cx))
                    .child(item("files", "文件", Go(Pane::Files), p, cx));
                if !self.book.active.is_empty() {
                    list = list.child(item("term", "终端", Go(Pane::Terminals), p, cx));
                    if let Some(s) = self.book.sessions.iter().find(|s| s.id == self.book.active) {
                        list = list.child(item(
                            "rename",
                            "重命名会话",
                            prompt("rename", &s.id, &s.name, "重命名会话"),
                            p,
                            cx,
                        ));
                    }
                    list = list
                        .child(item("changes", "版本变更", Go(Pane::Changes), p, cx))
                        .child(item("branch", "对话分支", Go(Pane::History), p, cx))
                        .child(item("export", "导出对话", Export, p, cx))
                        .child(item("compact", "压缩上下文", Compact, p, cx));
                }
                if let Some(project) = self.book.projects.iter().find(|s| s.id == self.book.parent)
                {
                    list = list.child(item(
                        "rename-project",
                        "重命名项目",
                        prompt("rename", &project.id, &project.name, "重命名项目"),
                        p,
                        cx,
                    ));
                }
                if !t.inbox.is_empty() {
                    list = list.child(item("requests", "待处理请求", Go(Pane::Inbox), p, cx))
                }
                list = list.child(item("settings", "设置", Go(Pane::Settings), p, cx));
            }
            Pane::Search | Pane::Files => {
                let search = pane == Pane::Search;
                body = body.child(
                    row()
                        .gap_1()
                        .child(
                            flex()
                                .h(px(32.))
                                .rounded(px(8.))
                                .bg(color(&p.hover))
                                .child(self.surface.view.clone()),
                        )
                        .child(item(
                            "search-btn",
                            if search {
                                "搜索消息"
                            } else {
                                "搜索文件"
                            },
                            Search,
                            p,
                            cx,
                        )),
                );
                if search {
                    let commands = self.suggestions();
                    let count = commands.len();
                    list = list.track_scroll(&t.scroll);
                    for (i, (label, action)) in commands.into_iter().enumerate() {
                        list = list.child(
                            button(("command", i), label, action, p, cx)
                                .justify_start()
                                .when(t.cursor == Some(i), |b| {
                                    b.bg(color(&p.hover)).aria_selected(true)
                                }),
                        );
                    }
                    for (i, hit) in t.hits.iter().enumerate() {
                        let label = format!("{}  {}", hit.name, hit.snippet);
                        list = list.child(
                            item(("hit", i), hit.name.clone(), Jump(hit.clone()), p, cx)
                                .aria_label(label)
                                .when(t.cursor == Some(count + i), |b| {
                                    b.bg(color(&p.hover)).aria_selected(true)
                                })
                                .flex_col()
                                .items_start()
                                .h(px(60.))
                                .justify_center()
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_color(color(&p.secondary))
                                        .child(hit.snippet.clone()),
                                ),
                        );
                    }
                    if !t.query.is_empty() && self.pending.is_none() && t.hits.is_empty() {
                        list = list.child("没有匹配的消息")
                    }
                    if t.hits.len() >= t.limit && t.limit > 0 && t.limit < 100 {
                        list = list.child(item("more-hits", "显示更多", More, p, cx))
                    }
                } else {
                    let folder = &t.folder;
                    let mut actions = row().text_size(px(12.)).gap_1();
                    if !folder.up.is_empty() {
                        actions =
                            actions.child(item("up", "上一级", Folder(folder.up.clone()), p, cx));
                    }
                    if folder.local {
                        actions = actions
                            .child(item(
                                "new-file",
                                "新建文件",
                                prompt("filename", "", "", "文件名"),
                                p,
                                cx,
                            ))
                            .child(item(
                                "mkdir",
                                "新建文件夹",
                                prompt("mkdir", "", "", "文件夹名称"),
                                p,
                                cx,
                            ));
                    }
                    body = body.child(actions);
                    for (i, f) in folder.items.iter().enumerate() {
                        let dir = f.kind == "directory";
                        if f.kind == "symlink" {
                            list = list.child(
                                row()
                                    .px_2()
                                    .h(px(32.))
                                    .text_color(color(&p.secondary))
                                    .child(div().truncate().child(f.name.clone())),
                            );
                            continue;
                        }
                        let action = if dir {
                            Folder(f.path.clone())
                        } else {
                            Read(f.path.clone())
                        };
                        let label = if dir {
                            format!("{} /", f.name)
                        } else {
                            f.name.clone()
                        };
                        let mut line = row()
                            .w_full()
                            .child(item(("open-file", i), label, action, p, cx).flex_1());
                        if folder.local {
                            line = line
                                .child(
                                    item(
                                        ("rename-file", i),
                                        "改名",
                                        Native("renamefile", f.path.clone()),
                                        p,
                                        cx,
                                    )
                                    .text_size(px(12.))
                                    .aria_label(format!("重命名 {}", f.name)),
                                )
                                .child(
                                    item(
                                        ("trash", i),
                                        "移入废纸篓",
                                        Native("trash", f.path.clone()),
                                        p,
                                        cx,
                                    )
                                    .text_size(px(12.))
                                    .aria_label(format!("将 {} 移入废纸篓", f.name)),
                                );
                        }
                        list = list.child(line);
                    }
                    if folder.more {
                        list = list.child(item("more-files", "显示更多", More, p, cx))
                    }
                    if t.search_files {
                        list = list.child(item("clear", "返回文件夹", Refresh, p, cx))
                    } else {
                        list = list.child(
                            item(
                                "hidden",
                                if t.hidden {
                                    "隐藏点文件"
                                } else {
                                    "显示隐藏文件"
                                },
                                Hidden,
                                p,
                                cx,
                            )
                            .text_color(color(&p.secondary)),
                        )
                    }
                }
            }
            Pane::File => {
                let file = doc.unwrap_or(&t.preview);
                if file.local {
                    body = body.child(
                        row()
                            .gap_1()
                            .child(item(
                                "preview",
                                "快速查看",
                                Native("quicklook", file.path.clone()),
                                p,
                                cx,
                            ))
                            .child(item(
                                "reveal",
                                "在访达中显示",
                                Native("reveal", file.path.clone()),
                                p,
                                cx,
                            ))
                            .when(file.text.is_some(), |el| {
                                el.child(item(
                                    "edit",
                                    "编辑",
                                    Native("editfile", file.path.clone()),
                                    p,
                                    cx,
                                ))
                            }),
                    );
                }
                if let Some(text) = &file.text {
                    body = body.child(
                        row()
                            .child(button(
                                "copy-file",
                                "复制",
                                Intent::Copy(text.clone()),
                                p,
                                cx,
                            ))
                            .child(button(
                                "attach-file",
                                "插入消息",
                                Intent::Insert(text.clone()),
                                p,
                                cx,
                            )),
                    );
                    let doc = file.name.ends_with(".md");
                    list = list.child(
                        div()
                            .id("preview-doc")
                            .role(Role::Document)
                            .aria_label(text.clone())
                            .flex_none()
                            .w_full()
                            .when(!doc, |b| b.font_family("Menlo").text_size(px(13.)))
                            .child(if doc {
                                paragraph(text)
                            } else {
                                div().child(text.clone())
                            }),
                    );
                } else if !file.local {
                    list = list.child("无法预览此文件")
                }
            }
            Pane::History => {
                let h = &t.history;
                for (i, a) in h.agents.iter().enumerate() {
                    list = list.child(item(
                        ("agent", i),
                        format!("查看子任务 {}", a.name),
                        Inspect("agent", a.id.clone()),
                        p,
                        cx,
                    ));
                }
                for (i, b) in h.branches.iter().enumerate() {
                    let current = h.main == b.id;
                    if current || h.busy {
                        list = list.child(
                            row()
                                .px_2()
                                .h(px(32.))
                                .when(current, |el| el.bg(color(&p.hover)))
                                .child(flex().truncate().child(b.name.clone()))
                                .when(current, |v| v.child("✓")),
                        );
                    } else {
                        list = list.child(item(
                            ("branch", i),
                            b.name.clone(),
                            Inspect("branch", b.id.clone()),
                            p,
                            cx,
                        ))
                    }
                }
                if !h.busy && !h.turns.is_empty() {
                    list = list.child(
                        div()
                            .px_2()
                            .mt_3()
                            .text_color(color(&p.secondary))
                            .child("从这条消息之前创建分支"),
                    );
                    for (i, turn) in h.turns.iter().rev().enumerate() {
                        list = list.child(item(
                            ("fork", i),
                            turn.name.clone(),
                            Inspect("fork", turn.id.clone()),
                            p,
                            cx,
                        ));
                    }
                }
            }
            Pane::Revisions => {
                for (i, rev) in t.changes.revisions.iter().enumerate() {
                    list = list.child(
                        item(
                            ("revision", i),
                            rev.name.clone(),
                            Diff(rev.id.clone(), String::new()),
                            p,
                            cx,
                        )
                        .when(rev.id == t.changes.revision, |b| {
                            b.bg(color(&p.hover)).aria_selected(true)
                        }),
                    );
                }
            }
            Pane::Changes => {
                let review = &t.changes;
                if let Some(r) = review.revisions.iter().find(|r| r.id == review.revision) {
                    body = body.child(
                        row()
                            .gap_1()
                            .child(
                                item("revisions", r.name.clone(), Go(Pane::Revisions), p, cx)
                                    .flex_1(),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(color(&p.secondary))
                                    .child(review.branch.clone()),
                            ),
                    );
                } else if self.pending.is_none() {
                    list = list.child("没有可查看的变更")
                }
                if !review.folder.is_empty() {
                    list = list.child(item(
                        "changes-root",
                        "返回全部变更",
                        Diff(review.revision.clone(), String::new()),
                        p,
                        cx,
                    ))
                }
                for (i, path) in review.folders.iter().enumerate() {
                    list = list.child(item(
                        ("folder-diff", i),
                        path.clone(),
                        Diff(review.revision.clone(), path.clone()),
                        p,
                        cx,
                    ));
                }
                for (i, file) in review.files.iter().enumerate() {
                    let status = match file.status.as_str() {
                        "added" => "新增",
                        "deleted" => "删除",
                        "renamed" => "改名",
                        "copied" => "复制",
                        _ => "修改",
                    };
                    let label = format!(
                        "{} {}，新增 {} 行，删除 {} 行",
                        status, file.path, file.additions, file.deletions
                    );
                    list = list.child(
                        item(
                            ("patch", i),
                            file.path.clone(),
                            Patch(file.path.clone()),
                            p,
                            cx,
                        )
                        .aria_label(label)
                        .child(flex())
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(color(&p.secondary))
                                .child(format!("+{}  −{}", file.additions, file.deletions)),
                        ),
                    );
                }
                if review.cut {
                    list = list.child("仅显示部分变更")
                }
            }
            Pane::Patch | Pane::Agent => {
                let detail = if pane == Pane::Patch {
                    &t.patch
                } else {
                    &t.agent
                };
                body = body.child(row().child(button(
                    "copy-detail",
                    "复制",
                    Intent::Copy(detail.clone()),
                    p,
                    cx,
                )));
                if pane == Pane::Patch {
                    list = list.child(
                        div()
                            .id("patch")
                            .role(Role::Document)
                            .aria_label(detail.clone())
                            .flex_none()
                            .font_family("Menlo")
                            .text_size(px(13.))
                            .child(detail.clone()),
                    );
                } else {
                    list = list.child(paragraph(detail))
                }
            }
            Pane::Terminals | Pane::Terminal => unreachable!("per-terminal surface"),
            Pane::Settings => {
                list = list.child(
                    row()
                        .gap_1()
                        .child(flex().child("终端字号"))
                        .child(
                            item("term-smaller", "−", Zoom(-1), p, cx).aria_label("缩小终端文字"),
                        )
                        .child(t.prefs.terminal.to_string())
                        .child(
                            item("term-larger", "＋", Zoom(1), p, cx).aria_label("放大终端文字"),
                        ),
                );

                let mut themes = row().gap_1().child(flex().child("外观"));
                for (i, title) in ["系统", "浅色", "深色"].into_iter().enumerate() {
                    themes = themes.child(
                        item(("theme", i), title, Theme(i), p, cx)
                            .aria_selected(i == t.prefs.theme)
                            .when(i == t.prefs.theme, |b| b.bg(color(&p.hover))),
                    );
                }
                list = list
                    .child(themes)
                    .child(
                        row()
                            .gap_1()
                            .child(flex().child("对话字号"))
                            .child(item("smaller", "−", Font(-1), p, cx).aria_label("减小字号"))
                            .child(t.prefs.size.to_string())
                            .child(item("larger", "＋", Font(1), p, cx).aria_label("增大字号")),
                    )
                    .child(
                        item("motion", "减少动态效果", Motion, p, cx)
                            .aria_selected(t.prefs.still)
                            .when(t.prefs.still, |b| b.child("✓")),
                    )
                    .child(
                        button(
                            "providers",
                            "添加提供商",
                            Intent::Page(Page::Providers),
                            p,
                            cx,
                        )
                        .mt_3(),
                    );
                if let Some(model) = &self.book.selected {
                    list = list.child(item(
                        "default",
                        format!("将 {} 设为默认模型", model.name),
                        DefaultModel,
                        p,
                        cx,
                    ));
                }
            }
            Pane::Providers => {
                if let Some(s) = &t.login {
                    if s.request.is_empty() {
                        list = list.child(self.login_controls(s, p, cx))
                    } else {
                        list = list.child(item(
                            "resume-login",
                            "继续处理登录请求",
                            Go(Pane::Inbox),
                            p,
                            cx,
                        ))
                    }
                } else {
                    for (i, provider) in t.providers.iter().enumerate() {
                        if !provider.apis.is_empty() {
                            let spec = json!({"option":{"id":provider.id,"name":provider.name,"field":"compatible","value":"","apis":provider.apis},"name":""});
                            list = list.child(item(
                                ("provider", i),
                                provider.name.clone(),
                                prompt(
                                    "compatible",
                                    &provider.id,
                                    &spec.to_string(),
                                    &provider.name,
                                ),
                                p,
                                cx,
                            ));
                            continue;
                        }
                        let label = if provider.method == "api_key" {
                            "API 密钥"
                        } else if provider.browser {
                            "浏览器登录"
                        } else {
                            "登录"
                        };
                        list = list.child(
                            item(
                                ("provider", i),
                                provider.name.clone(),
                                LoginStart(provider.id.clone(), provider.method.clone()),
                                p,
                                cx,
                            )
                            .aria_label(format!("{} {}", provider.name, label))
                            .w_full()
                            .child(flex())
                            .child(div().text_color(color(&p.secondary)).child(label)),
                        );
                    }
                }
            }
            Pane::Inbox => {
                for (i, card) in t.inbox.iter().enumerate() {
                    let summary = format!(
                        "{}，{}，{}，{}",
                        card.description, card.asker, card.place, card.why
                    );
                    let mut group = col()
                        .id(("request-group", i))
                        .role(Role::Group)
                        .aria_label(summary)
                        .flex_none()
                        .gap_2()
                        .py_2()
                        .child(
                            div()
                                .text_color(color(&p.secondary))
                                .child(card.place.clone()),
                        )
                        .child(div().child(card.asker.clone()))
                        .child(div().child(card.description.clone()));
                    if !card.why.is_empty() {
                        group = group.child(div().child(card.why.clone()))
                    }
                    if card.available {
                        match card.kind.as_str() {
                            "question" if card.choices.is_empty() => {
                                group = group.child(item(
                                    ("reply", i),
                                    "回复",
                                    prompt("answer", &card.id, "", &card.description),
                                    p,
                                    cx,
                                ))
                            }
                            "question" => {
                                for (j, choice) in card.choices.iter().enumerate() {
                                    group = group.child(item(
                                        ("choice", i * 10 + j),
                                        choice.clone(),
                                        Reply(card.id.clone(), choice.clone()),
                                        p,
                                        cx,
                                    ));
                                }
                            }
                            "elevation" | "mcp" | "make" => {
                                if let Some(s) = t.login.as_ref().filter(|s| s.request == card.id) {
                                    group = group.child(self.login_controls(s, p, cx));
                                } else if let Some(f) = t.form.as_ref().filter(|f| f.id == card.id)
                                {
                                    if f.options.is_empty() {
                                        group = group.child(item(
                                            ("retry-request", i),
                                            "重新检查可用选项",
                                            ReviewRequest(card.id.clone()),
                                            p,
                                            cx,
                                        ))
                                    } else if card.kind == "elevation" {
                                        let title = format!("允许 {} 获得管理员权限？", card.asker);
                                        group = group.child(item(
                                            ("permission", i),
                                            "选择范围和时长",
                                            prompt(
                                                "grant",
                                                &card.id,
                                                &serde_json::to_string(f).unwrap(),
                                                &title,
                                            ),
                                            p,
                                            cx,
                                        ))
                                    } else {
                                        for (j, op) in f.options.iter().enumerate() {
                                            let (label, action) = if op.field == "connected"
                                                || op.field == "mcp"
                                            {
                                                (
                                                    if op.field == "connected" {
                                                        format!("确认已连接 {}", op.name)
                                                    } else {
                                                        format!("登录 {}", op.name)
                                                    },
                                                    CompleteRequest(card.id.clone(), op.id.clone()),
                                                )
                                            } else {
                                                let label = if op.field == "login" {
                                                    format!(
                                                        "添加 {} {}",
                                                        op.name,
                                                        if op.method == "api_key" {
                                                            "API 密钥"
                                                        } else {
                                                            "登录"
                                                        }
                                                    )
                                                } else {
                                                    format!("创建{}", op.name)
                                                };
                                                let spec = json!({"option":op,"name":f.name});
                                                (
                                                    label.clone(),
                                                    prompt(
                                                        "make",
                                                        &card.id,
                                                        &spec.to_string(),
                                                        &label,
                                                    ),
                                                )
                                            };
                                            group = group.child(item(
                                                ("request-option", j),
                                                label,
                                                action,
                                                p,
                                                cx,
                                            ))
                                        }
                                    }
                                } else {
                                    group = group.child(item(
                                        ("review-request", i),
                                        match card.kind.as_str() {
                                            "elevation" => "查看授权范围",
                                            "make" => "选择要创建的资源",
                                            "mcp" => "查看登录方式",
                                            _ => "查看请求",
                                        },
                                        ReviewRequest(card.id.clone()),
                                        p,
                                        cx,
                                    ))
                                }
                            }
                            _ => group = group.child("此请求需要在网页中处理"),
                        }
                    }
                    list = list.child(
                        group.child(
                            item(("decline", i), "拒绝", Decline(card.id.clone()), p, cx)
                                .aria_label(format!("拒绝{}", card.description)),
                        ),
                    );
                }
                if t.inbox.is_empty() && self.pending.is_none() {
                    list = list.child("全部处理完毕")
                }
            }
            Pane::None => {}
        }
        body.child(list)
    }
}
