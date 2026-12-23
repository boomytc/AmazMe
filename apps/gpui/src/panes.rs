//! Use the same keyboard, target and focus treatment as conversation controls.
use super::*;
use crate::tools::Action::*;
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
    pub(super) fn pane(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        let t = &self.tools;
        let mut body = col()
            .size_full()
            .bg(color(&p.panel))
            .rounded(px(16.))
            .p_3()
            .gap_2();
        let title = match t.pane {
            Pane::None => return col(),
            Pane::Home => "工具",
            Pane::Search => "搜索会话",
            Pane::Files => Path::new(&t.folder.folder)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("文件"),
            Pane::File => &t.preview.name,
            Pane::Terminals | Pane::Terminal => "终端",
            Pane::Inbox => "待处理请求",
            Pane::Providers => "添加模型供应商",
            Pane::Settings => "设置",
        };
        let mut bar = row()
            .gap_1()
            .when(t.pane != Pane::Home, |b| {
                b.child(
                    item("back", "‹", Back, p, cx)
                        .text_size(px(22.))
                        .aria_label("返回"),
                )
            })
            .child(
                flex()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.to_owned()),
            );
        if matches!(t.pane, Pane::Inbox | Pane::Files | Pane::Terminals) {
            bar = bar.child(item("refresh", "刷新", Refresh, p, cx));
        }
        if t.pane == Pane::Terminal {
            bar = bar
                .child(item("smaller", "−", Zoom(-1), p, cx).aria_label("缩小终端文字"))
                .child(item("larger", "＋", Zoom(1), p, cx).aria_label("放大终端文字"))
                .child(item(
                    "rename-term",
                    "重命名",
                    prompt("renameterm", &t.terminal, "", "重命名终端"),
                    p,
                    cx,
                ))
                .child(item(
                    "end",
                    "结束",
                    Term("endterm", t.terminal.clone()),
                    p,
                    cx,
                ));
        }
        body = body.child(bar);
        if let Some(note) = t.result {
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
            .id(("tools-list", t.pane as usize))
            .flex_1()
            .overflow_y_scroll()
            .gap_1();
        match t.pane {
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
                        .child(item("export", "导出已加载的对话", Export, p, cx))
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
                let search = t.pane == Pane::Search;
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
                            if search { "搜索" } else { "搜索文件" },
                            Search,
                            p,
                            cx,
                        )),
                );
                if search {
                    for (i, hit) in t.hits.iter().enumerate() {
                        let label = format!("{}  {}", hit.name, hit.snippet);
                        list = list.child(
                            item(("hit", i), hit.name.clone(), Jump(hit.clone()), p, cx)
                                .aria_label(label)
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
                let file = &t.preview;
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
            Pane::Terminals => {
                if !self.book.active.is_empty() {
                    list = list.child(item(
                        "open-terminal",
                        "新建终端",
                        Term("startterm", String::new()),
                        p,
                        cx,
                    ))
                } else {
                    list = list.child("在会话中打开终端")
                }
                for (i, term) in t.terms.iter().enumerate() {
                    list = list.child(item(
                        ("terminal", i),
                        term.name.clone(),
                        Term("attachterm", term.id.clone()),
                        p,
                        cx,
                    ));
                }
            }
            Pane::Terminal => return body.child(flex().min_h_0().child(self.surface.view.clone())),
            Pane::Settings => {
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
                    .child(item("providers", "添加模型供应商", Go(Pane::Providers), p, cx).mt_3());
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
                for (i, provider) in t.providers.iter().enumerate() {
                    list = list.child(item(
                        ("provider", i),
                        provider.name.clone(),
                        prompt(
                            "secret",
                            &provider.id,
                            "",
                            &format!("添加 {}", provider.name),
                        ),
                        p,
                        cx,
                    ));
                }
            }
            Pane::Inbox => {
                for (i, card) in t.inbox.iter().enumerate() {
                    let mut group = col()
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
                            "elevation" => {
                                group = group.child(item(
                                    ("grant", i),
                                    "允许一小时",
                                    prompt(
                                        "grant",
                                        &card.id,
                                        "",
                                        &format!(
                                            "允许 {} 在“{}”获得一小时管理员权限？",
                                            card.asker, card.place
                                        ),
                                    ),
                                    p,
                                    cx,
                                ))
                            }
                            _ => group = group.child("请在网页版完成此请求"),
                        }
                    }
                    list = list.child(group.child(item(
                        ("decline", i),
                        "拒绝",
                        Decline(card.id.clone()),
                        p,
                        cx,
                    )));
                }
                if t.inbox.is_empty() && self.pending.is_none() {
                    list = list.child("暂无待处理请求")
                }
            }
            Pane::None => {}
        }
        body.child(list)
    }
}
