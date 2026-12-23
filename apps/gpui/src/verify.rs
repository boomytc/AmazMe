//! Offline, frontmost-window smoke test. No service connection or personal data.
use super::*;
use std::time::Duration;

fn require(ok: bool, what: &str) {
    if !ok {
        eprintln!("Failed: {what}");
        std::process::exit(1)
    }
}
fn sample(files: bool) -> Event {
    let mut rows = vec![Row {
        id: "1".into(),
        role: "user".into(),
        text: "把周六的读书会安排成一小时，多留点时间讨论。".into(),
        ..Default::default()
    }];
    if files {
        rows.push(Row {
            id: "2".into(),
            role: "assistant".into(),
            text: "开场留十分钟，大家读一段喜欢的文字。接着聊聊书里的城市，最后留半小时自由讨论。"
                .into(),
            ..Default::default()
        });
        rows.push(Row{
            id:"3".into(),
            role:"file".into(),
            title:"读书会安排.md".into(),
            text: "# 城市与记忆\n\n周六下午　湖畔书店二楼\n\n## 读书会安排\n\n14:00　读一段喜欢的文字\n\n14:10　聊聊书里最想去的城市\n\n14:25　自由讨论\n\n14:55　选下次共读的书".into(),
        });
    }
    Event::View {
        queued: Vec::new(),
        id: "one".into(),
        rows,
        busy: !files,
        fragment: String::new(),
        before: None,
    }
}
fn exercise(step: usize, desk: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    match step {
        0 => {
            require(desk.link.is_none(), "offline isolation");
            require(desk.editor.focused(), "initial responder");
            desk.connected = true;
            let model = Model {
                model: "test".into(),
                name: "本机示例".into(),
                thinking: "high".into(),
                levels: vec!["off".into(), "high".into()],
                ..Default::default()
            };
            desk.book.models = vec![model.clone()];
            desk.book.choose(Some(model));
            desk.editor.replace("🙂旧字", (2, 2));
            desk.editor.test_ime(false);
        }
        1 => {
            require(desk.editor.marked(), "marked text");
            desk.act(Intent::Panel(Panel::History), w, cx);
            require(desk.sheet == Panel::None, "composition retains focus");
            desk.editor.test_ime(true);
        }
        2 => {
            require(
                desk.editor.read().text == "🙂中文" && !desk.editor.marked(),
                "UTF-16 replacement",
            );
            desk.editor.replace("中文草稿", (2, 2));
            desk.event(Event::Selected { id: "one".into() }, w, cx);
            desk.event(sample(false), w, cx);
            require(!desk.book.edit().visible, "conversation first")
        }
        3 => desk.event(sample(true), w, cx),
        4 => {
            require(
                desk.book.edit().visible && desk.slide.amount > 0.95,
                "document opens",
            );
            require(desk.editor.accessible(), "accessibility tree");
        }
        5 => {
            require(
                !desk.book.edit().visible,
                "shortcut dispatched exactly once",
            );
            desk.event(sample(true), w, cx);
            require(!desk.book.edit().visible, "close survives a late snapshot");
            desk.act(Intent::Results, w, cx)
        }
        6 => desk.act(Intent::Close, w, cx),
        7 => {
            require(desk.slide.amount < 0.01, "interrupted transition settles");
            desk.event(Event::Selected { id: String::new() }, w, cx);
            desk.act(Intent::Panel(Panel::Thinking), w, cx)
        }
        8 => require(desk.options[1].is_focused(w), "current option focused"),
        9 => require(desk.options[0].is_focused(w), "arrow moves selection"),
        10 => {
            require(
                desk.sheet == Panel::None && desk.book.selected.as_ref().unwrap().thinking == "off",
                "enter applies option",
            );
            let d = desk.editor.read();
            require(
                d.text == "中文草稿" && d.selection == (2, 2) && desk.editor.focused(),
                "selection and focus restored",
            );
            desk.receive(Signal::Disconnected(desk.epoch + 1), w, cx);
            require(desk.connected, "stale connections ignored");
            desk.event(Event::Sent { id: String::new() }, w, cx);
            require(
                desk.editor.read().text == "中文草稿",
                "unsolicited ack preserves draft",
            );
            desk.submitted = Some("中文".into());
            desk.event(Event::Sent { id: String::new() }, w, cx);
            require(
                desk.editor.read().text == "中文草稿",
                "typing after send is preserved",
            );
            desk.submitted = Some("中文草稿".into());
            desk.event(Event::Sent { id: String::new() }, w, cx);
            require(
                desk.editor.read().text.is_empty(),
                "confirmed send clears matching draft",
            );
        }
        11 => {
            require(desk.tools.pane == Pane::Search, "search shortcut");
            require(desk.surface.focused(), "search focus");
            desk.surface.insert("中文");
            desk.surface.submit();
        }
        12 => {
            require(
                desk.tools.query == "中文" && desk.editor.read().text.is_empty(),
                "independent search input",
            );
            desk.event(Event::Selected { id: "one".into() }, w, cx);
            desk.act(Intent::Tool(Action::Go(Pane::Terminals)), w, cx);
            desk.notice(
                Notice::Attached {
                    folder: "~".into(),
                    replaces: String::new(),
                    name: String::new(),
                    id: "one".into(),
                    terminal: "a".into(),
                },
                w,
                cx,
            );
            desk.notice(
                Notice::Screen {
                    style: String::new(),
                    id: "one".into(),
                    terminal: "a".into(),
                    text: "$ ".into(),
                    row: 0,
                    column: 2,
                    ended: false,
                },
                w,
                cx,
            );
        }
        13 => {
            require(
                desk.consoles[&1].connected && desk.consoles[&1].surface.focused(),
                "terminal focus",
            );
            desk.consoles[&1].surface.insert("测试");
            desk.act(Intent::Tool(Action::Zoom(1)), w, cx);
            desk.notice(
                Notice::Detached {
                    id: "other".into(),
                    terminal: "a".into(),
                    ended: true,
                },
                w,
                cx,
            );
            require(
                desk.consoles[&1].connected && desk.tools.prefs.terminal == 14,
                "terminal isolation and zoom",
            );
        }
        14 => {
            require(
                desk.editor.focused() && desk.editor.read().text.is_empty(),
                "terminal cannot edit draft",
            );
            desk.act(Intent::Tool(Action::Go(Pane::Files)), w, cx);
            let notice=serde_json::from_str(r#"{"event":"directory","folder":"/project","up":"","local":true,"more":false,"items":[{"path":"/project/笔记.md","kind":"file","name":"笔记.md"}]}"#).unwrap();
            desk.notice(notice, w, cx);
        }
        15 => {
            require(desk.tools.folder.items.len() == 1, "file list");
            desk.notice(serde_json::from_str(r#"{"event":"file","path":"/project/笔记.md","name":"笔记.md","text":"内容","local":true}"#).unwrap(),w,cx);
        }
        16 => {
            require(desk.tools.pane == Pane::File, "file preview");
            desk.act(Intent::Insert("内容".into()), w, cx);
            desk.act(Intent::Tool(Action::Go(Pane::Settings)), w, cx);
            desk.act(Intent::Tool(Action::Motion), w, cx);
        }
        17 => {
            require(
                desk.tools.prefs.still && desk.editor.read().text == "内容",
                "reduced motion and insertion",
            );
            desk.act(Intent::Close, w, cx);
        }
        18 => require(
            desk.tools.pane == Pane::File
                && !desk.dock.tree.has(Tab::Settings)
                && desk.dock.visible(Tab::Document(1))
                && desk.editor.read().text == "内容",
            "closing the last tab selects its left neighbor and preserves the draft",
        ),
        19 => {
            desk.act(Intent::Tool(Action::Go(Pane::Changes)), w, cx);
            let changes = json!({"event":"changes","branch":"main","revision":"r","revisions":[{"id":"r","name":"未提交的更改"}],"files":[{"status":"modified","path":"a.rs","additions":1,"deletions":0}],"folders":[],"folder":"","cut":false});
            desk.notice(serde_json::from_value(changes).unwrap(), w, cx);
        }
        20 => {
            require(desk.tools.changes.files.len() == 1, "changed files");
            desk.notice(
                Notice::Patch {
                    path: "a.rs".into(),
                    text: "+fn main() {}".into(),
                    cut: false,
                },
                w,
                cx,
            );
        }
        21 => {
            require(desk.tools.pane == Pane::Patch, "patch");
            desk.act(Intent::Tool(Action::Go(Pane::History)), w, cx);
            let branches = json!({"event":"history","main":"a","branches":[{"id":"a","name":"原对话"}],"agents":[],"turns":[{"id":"1","name":"第一轮"}],"busy":false});
            desk.notice(serde_json::from_value(branches).unwrap(), w, cx);
        }
        22 => {
            require(desk.tools.history.turns.len() == 1, "history");
            desk.notice(Notice::Branch { id: "one".into() }, w, cx);
            require(
                desk.book.edit().rows.is_empty() && desk.editor.read().text == "内容",
                "switch clears previous branch but keeps unsent draft",
            );
        }
        23 => {
            desk.book.edit().attachments.push("草稿.png".into());
            desk.book.edit().busy = true;
            desk.book.edit().queued = vec![PendingMessage {
                item: 1,
                text: "排队追问".into(),
            }];
            desk.notice(
                Notice::Returned {
                    id: "one".into(),
                    items: vec![PendingMessage {
                        item: 2,
                        text: "已停止".into(),
                    }],
                },
                w,
                cx,
            );
        }
        24 => {
            require(desk.book.edit().returned.len() == 1, "returned input");
            desk.notice(
                Notice::Withdrawn {
                    id: "two".into(),
                    text: "忽略".into(),
                },
                w,
                cx,
            );
            desk.notice(
                Notice::Withdrawn {
                    id: "one".into(),
                    text: "排队追问".into(),
                },
                w,
                cx,
            );
            require(
                desk.editor.read().text == "内容\n排队追问",
                "withdraw keeps draft",
            );
            desk.act(Intent::RemoveFile("草稿.png".into()), w, cx);
            require(desk.book.edit().attachments.is_empty(), "remove attachment");
        }
        25 => {
            require(
                desk.consoles.is_empty(),
                "branch drops old terminal viewers",
            );
            desk.attached("a".into(), "保留".into(), "~".into(), String::new(), w, cx);
            desk.notice(
                Notice::Screen {
                    id: "one".into(),
                    terminal: "a".into(),
                    style: String::new(),
                    text: "$ ".into(),
                    row: 0,
                    column: 2,
                    ended: false,
                },
                w,
                cx,
            );
            desk.input(32 + 14, String::new(), w, cx);
            require(
                desk.dock.tree.focus == Tab::Console(2),
                "stale responder cannot refocus",
            );
            desk.notice(
                Notice::Attached {
                    folder: "~".into(),
                    replaces: String::new(),
                    name: String::new(),
                    id: "one".into(),
                    terminal: "b".into(),
                },
                w,
                cx,
            );
        }
        26 => {
            require(
                desk.consoles.len() == 2 && desk.consoles[&3].surface.focused(),
                "independent terminal focus",
            );
            if w.viewport_size().width >= px(840.) {
                require(
                    desk.dock.visible(Tab::Console(2)) && desk.dock.visible(Tab::Console(3)),
                    "two visible terminals",
                );
                let bounds = |tab| {
                    desk.dock
                        .plan
                        .groups
                        .iter()
                        .find(|g| g.active == tab)
                        .unwrap()
                        .bounds
                };
                let (a, b) = (bounds(Tab::Console(2)), bounds(Tab::Console(3)));
                require(
                    a.x < b.x && (a.y - b.y).abs() < 1.,
                    "horizontal terminal pair",
                )
            }
            desk.notice(
                Notice::Terminals {
                    id: "one".into(),
                    items: vec![tools::TermRow {
                        ended: false,
                        id: "a".into(),
                        name: "保留".into(),
                    }],
                },
                w,
                cx,
            );
            require(
                desk.consoles.len() == 1 && desk.consoles[&2].connected,
                "closing only the selected terminal",
            );
        }
        27 => {
            require(
                desk.consoles[&2].surface.focused(),
                "ending one terminal focuses its surviving peer",
            );
            desk.terminal_list(vec![], w, cx);
            require(
                desk.dock.tree.focus == Tab::Chat,
                "ending the last terminal restores chat",
            );
        }
        28 => {
            require(
                desk.tools.pane == Pane::Search && desk.surface.focused(),
                "command menu focus",
            );
            desk.surface.insert("设置");
        }
        29 => {
            require(desk.suggestions().len() == 1, "filter commands");
            desk.input(11, String::new(), w, cx);
            desk.surface.submit();
        }
        30 => require(
            desk.tools.page == Page::Settings && !desk.dock.tree.has(Tab::Settings),
            "settings command leaves session tabs intact",
        ),
        31 => {
            desk.act(Intent::Page(Page::Settings), w, cx);
            require(
                desk.tools.page == Page::Coding,
                "settings toggle restores coding",
            );
            desk.tool(Action::Go(Pane::Settings), w, cx);
            desk.sync_layout(true);
            desk.edit_layout(Edit::CloseGroup(Tab::Settings, false), w, cx);
            desk.edit_layout(Edit::Open(Tab::Settings, Pane::Inbox), w, cx);
        }
        32 if w.viewport_size().width < px(840.) => {
            require(
                desk.dock.plan.groups.len() == 1
                    && desk.dock.visible(Tab::Inbox)
                    && desk.dock.tree.split(),
                "compact keeps the split tree",
            );
            desk.edit_layout(Edit::Cycle(-1), w, cx);
        }
        33 if w.viewport_size().width < px(840.) => {
            require(
                desk.dock.visible(Tab::Settings),
                "compact cycles through tabs",
            );
            desk.act(Intent::Focus, w, cx);
        }
        34 if w.viewport_size().width < px(840.) => require(
            desk.dock.visible(Tab::Chat) && desk.editor.focused(),
            "compact restores chat focus",
        ),
        32..=41 if w.viewport_size().width >= px(840.) => {
            let tree = &desk.dock.tree;
            match step {
                32 => require(
                    tree.tabs() == [Tab::Chat, Tab::Settings, Tab::Inbox],
                    "prepare split",
                ),
                33 | 36 | 39 => require(desk.dock.drag.is_some(), "pointer captured on tab"),
                34 => require(
                    matches!(desk.dock.drop, Some((_, Edge::Bottom, _)))
                        && tree.groups().len() == 2,
                    "bottom drop preview does not mutate layout",
                ),
                35 => require(
                    tree.groups().len() == 3 && desk.dock.plan.handles.len() == 2,
                    "nested split on release",
                ),
                37 => require(
                    matches!(desk.dock.drop, Some((_, Edge::Center, _))),
                    "group drop preview",
                ),
                38 => require(
                    tree.groups().len() == 2
                        && tree.tabs() == [Tab::Chat, Tab::Settings, Tab::Inbox],
                    "empty split removed after grouping",
                ),
                40 => require(
                    matches!(desk.dock.drop, Some((_, Edge::Before(0), _))),
                    "insertion caret",
                ),
                41 => require(
                    tree.tabs() == [Tab::Chat, Tab::Inbox, Tab::Settings]
                        && desk.dock.drag.is_none(),
                    "tab reordered",
                ),
                _ => unreachable!(),
            }
        }
        42..=46 if w.viewport_size().width >= px(840.) => {
            if step == 42 {
                require(
                    desk.dock.tree.focus == Tab::Settings
                        && desk.dock.plan.groups.len() == 3
                        && desk.dock.drag.is_none(),
                    "split before preview is painted",
                )
            }
            if step == 44 {
                require(
                    desk.dock.tree.zoom && !desk.dock.visible(Tab::Chat),
                    "zoom active group",
                )
            }
            if step == 46 {
                require(
                    !desk.dock.tree.zoom && desk.dock.plan.groups.len() == 3,
                    "repeat shortcut without composer",
                )
            }
        }
        47 if w.viewport_size().width >= px(840.) => {
            desk.event(sample(true), w, cx);
            desk.book.edit().visible = true;
        }
        48 if w.viewport_size().width >= px(840.) => {
            require(
                desk.dock.tree.has(Tab::Result),
                "result in custom workspace",
            );
            desk.act(Intent::Results, w, cx);
        }
        49 if w.viewport_size().width >= px(840.) => {
            require(
                desk.dock.plan.groups.len() == 1
                    && desk.dock.visible(Tab::Chat)
                    && desk.dock.tree.has(Tab::Result),
                "fold keeps split tree",
            );
            desk.act(Intent::Results, w, cx);
        }
        50 if w.viewport_size().width >= px(840.) => {
            require(
                desk.dock.plan.groups.len() == 3
                    && desk.dock.visible(Tab::Result)
                    && desk.dock.tree.has(Tab::Settings),
                "unfold restores all groups",
            );
        }
        51 if w.viewport_size().width >= px(840.) => {
            let initial = desk.tools.prefs.rail;
            desk.dock.drag = Some(Drag::Rail(initial));
            desk.move_drag(316., 100.);
            require(desk.tools.prefs.rail == 316, "resize sidebar");
            desk.act(Intent::Close, w, cx);
            require(
                desk.tools.prefs.rail == initial && desk.dock.drag.is_none(),
                "cancel restores sidebar without closing any tab",
            );
        }
        52 => {
            desk.act(Intent::Tool(Action::Go(Pane::Providers)), w, cx);
            let step = json!({"event":"login","step":{"id":"attempt","status":"working","name":"示例","kind":"select","label":"登录方式","options":[{"id":"browser","name":"浏览器登录"}],"links":[{"id":"https://example.org/","name":"example.org"}],"notes":[],"code":"CODE","error":"","prompt":"method"}});
            desk.notice(serde_json::from_value(step).unwrap(), w, cx);
        }
        53 => {
            require(
                desk.tools
                    .login
                    .as_ref()
                    .is_some_and(|s| s.options.len() == 1 && s.code == "CODE")
                    && desk.dock.visible(Tab::Settings),
                "login steps on settings tab",
            );
            desk.edit_layout(Edit::Close(Tab::Settings), w, cx);
            require(
                desk.tools.login.is_none(),
                "closing login clears device code",
            )
        }
        54 => {
            require(desk.tools.opening.is_some(), "new terminal shortcut");
            desk.act(Intent::Tool(Action::Go(Pane::Settings)), w, cx);
        }
        55 => {
            desk.attached(
                "late".into(),
                "迟到的终端".into(),
                "~".into(),
                String::new(),
                w,
                cx,
            );
            require(
                desk.dock.visible(Tab::Settings)
                    && desk.consoles.is_empty()
                    && desk.tools.terms.iter().any(|r| r.id == "late"),
                "late terminal stays in list without stealing focus",
            );
        }
        _ => {
            println!(
                "PASS native composition, focus, session drafts, automatic split, interrupted motion, AX, search, terminal focus, file preview, changes, branches, attachments, queue, reconnect isolation and tab layout"
            );
            std::process::exit(0)
        }
    }
    cx.notify()
}

pub fn start(w: &Window, cx: &mut Context<Desk>) {
    cx.spawn_in(w, async move |this, cx| {
        for step in 0..=56 {
            let ms = if matches!(step, 0 | 4 | 7 | 10 | 11 | 13 | 14 | 18 | 26) {
                480
            } else {
                100
            };
            cx.background_executor()
                .timer(Duration::from_millis(ms))
                .await;
            let updated = this.update_in(cx, |desk, w, cx| exercise(step, desk, w, cx));
            require(updated.is_ok(), "window lifetime");
            if (32..=40).contains(&step) {
                let event = this
                    .update_in(cx, |desk, w, _| {
                        if w.viewport_size().width < px(840.) {
                            return None;
                        }
                        use gpui::{
                            MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
                            PlatformInput, point,
                        };
                        let down = (step - 32).is_multiple_of(3);
                        let tab = if down { Tab::Inbox } else { Tab::Settings };
                        let group = desk
                            .dock
                            .plan
                            .groups
                            .iter()
                            .find(|g| g.tabs.contains(&tab))
                            .unwrap();
                        let r = group.bounds;
                        let (x, y) = if down {
                            let i = group.tabs.iter().position(|t| *t == tab).unwrap();
                            (r.x + (i as f32 + 0.3) * group.slot(), r.y + 14.)
                        } else if step <= 34 {
                            (r.x + r.w / 2., r.y + r.h - 30.)
                        } else if step <= 37 {
                            (r.x + r.w / 2., r.y + r.h / 2.)
                        } else {
                            (r.x + 4., r.y + 14.)
                        };
                        let position = point(px(x), px(y));
                        let button = MouseButton::Left;
                        let modifiers = Default::default();
                        Some(match (step - 32) % 3 {
                            0 => PlatformInput::MouseDown(MouseDownEvent {
                                button,
                                position,
                                modifiers,
                                click_count: 1,
                                first_mouse: false,
                            }),
                            1 => PlatformInput::MouseMove(MouseMoveEvent {
                                position,
                                modifiers,
                                pressed_button: Some(button),
                            }),
                            _ => PlatformInput::MouseUp(MouseUpEvent {
                                button,
                                position,
                                modifiers,
                                click_count: 1,
                            }),
                        })
                    })
                    .unwrap();
                if let Some(e) = event {
                    cx.update(|w, cx| {
                        w.dispatch_event(e, cx);
                    })
                    .unwrap();
                }
            }
            if step == 41 {
                let (start, end) = this
                    .update_in(cx, |desk, _, _| {
                        let g = desk.dock.plan.groups.last().unwrap();
                        let r = g.bounds;
                        (
                            gpui::point(px(r.x + g.slot() * 1.25), px(r.y + 15.)),
                            gpui::point(px(r.x + r.w / 2.), px(r.y + r.h - 15.)),
                        )
                    })
                    .unwrap();
                cx.update(|w, cx| {
                    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
                    let button = MouseButton::Left;
                    let modifiers = Default::default();
                    w.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button,
                            position: start,
                            modifiers,
                            click_count: 1,
                            first_mouse: false,
                        }),
                        cx,
                    );
                    w.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            button,
                            position: end,
                            modifiers,
                            click_count: 1,
                        }),
                        cx,
                    );
                })
                .unwrap();
            }
            // Dispatch outside the entity update, as a real keyboard event would.
            let key = match step {
                4 => "cmd-shift-p",
                8 => "up",
                9 => "enter",
                10 => "cmd-shift-f",
                13 => "cmd-l",
                27 => "cmd-k",
                53 => "cmd-shift-t",
                42 | 44 => "cmd-;",
                43 | 45 => "z",
                _ => continue,
            };
            cx.update(|w, cx| {
                w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx);
            })
            .unwrap();
        }
    })
    .detach()
}
