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
        _ => {
            println!(
                "PASS native composition, focus, session drafts, automatic split, interrupted motion, AX and reconnect isolation"
            );
            std::process::exit(0)
        }
    }
    cx.notify()
}

pub fn start(w: &Window, cx: &mut Context<Desk>) {
    cx.spawn_in(w, async move |this, cx| {
        for step in 0..=11 {
            let ms = if matches!(step, 0 | 4 | 7 | 10) {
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
