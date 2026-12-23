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
                    id: "one".into(),
                    terminal: "a".into(),
                },
                w,
                cx,
            );
            desk.notice(
                Notice::Screen {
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
                desk.tools.connected && desk.surface.focused(),
                "terminal focus",
            );
            desk.surface.insert("测试");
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
                desk.tools.connected && desk.tools.prefs.terminal == 14,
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
            desk.tools.pane == Pane::None && desk.editor.focused(),
            "back to conversation",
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
            desk.act(Intent::Tool(Action::Go(Pane::Terminals)), w, cx);
            desk.notice(
                Notice::Attached {
                    id: "one".into(),
                    terminal: "b".into(),
                },
                w,
                cx,
            );
        }
        26 => desk.notice(
            Notice::Terminals {
                id: "one".into(),
                items: vec![],
            },
            w,
            cx,
        ),
        27 => require(
            desk.editor.focused(),
            "closing a terminal restores keyboard shortcuts",
        ),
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
            desk.tools.pane == Pane::Settings,
            "keyboard command menu selection",
        ),
        _ => {
            println!(
                "PASS native composition, focus, session drafts, automatic split, interrupted motion, AX, search, terminal focus, file preview, changes, branches, attachments, queue and reconnect isolation"
            );
            std::process::exit(0)
        }
    }
    cx.notify()
}

pub fn start(w: &Window, cx: &mut Context<Desk>) {
    cx.spawn_in(w, async move |this, cx| {
        for step in 0..=31 {
            let ms = if matches!(step, 0 | 4 | 7 | 10 | 11 | 13 | 14 | 18) {
                480
            } else {
                100
            };
            cx.background_executor()
                .timer(Duration::from_millis(ms))
                .await;
            let updated = this.update_in(cx, |desk, w, cx| exercise(step, desk, w, cx));
            require(updated.is_ok(), "window lifetime");
            // Dispatch outside the entity update, as a real keyboard event would.
            let key = match step {
                4 => "cmd-shift-p",
                8 => "up",
                9 => "enter",
                10 => "cmd-shift-f",
                13 => "cmd-l",
                27 => "cmd-k",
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
