//! Pure presentation state. The service owns conversation identity and history.
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, time::Duration};

#[derive(Debug, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub title: String,
}
#[derive(Debug, Deserialize, Clone, Default)]
pub struct Item {
    pub id: String,
    pub name: String,
}
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct Model {
    pub provider: String,
    pub model: String,
    pub thinking: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub levels: Vec<String>,
}
#[derive(Debug, Deserialize, Clone)]
pub struct PendingMessage {
    pub item: u64,
    pub text: String,
}
#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum Event {
    Ready,
    Failed,
    Done {
        op: String,
    },
    Sent {
        id: String,
    },
    Projects {
        projects: Vec<Item>,
    },
    Sessions {
        sessions: Vec<Item>,
        parent: String,
    },
    Archives {
        sessions: Vec<Item>,
    },
    Models {
        models: Vec<Model>,
        model: Option<Model>,
    },
    Model {
        model: Model,
    },
    Selected {
        id: String,
    },
    View {
        #[serde(default)]
        queued: Vec<PendingMessage>,
        id: String,
        rows: Vec<Row>,
        busy: bool,
        fragment: String,
        before: Option<u64>,
    },
    Older {
        id: String,
        rows: Vec<Row>,
        before: Option<u64>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResultPage {
    pub source: String,
    pub name: String,
    pub body: String,
    pub code: bool,
}

impl Row {
    pub fn page(&self, explicit: bool) -> Option<ResultPage> {
        let text = self.text.trim();
        if text.is_empty() || !matches!(self.role.as_str(), "assistant" | "tool" | "file") {
            return None;
        }
        let page = |name: &str, body: &str, code| {
            Some(ResultPage {
                source: self.id.clone(),
                name: name.to_owned(),
                body: body.to_owned(),
                code,
            })
        };
        if self.role == "file" {
            return page(
                &self.title,
                &self.text,
                !self.title.ends_with(".md") && !self.title.ends_with(".txt"),
            );
        }
        if self.role == "tool" {
            let label = match self.title.as_str() {
                "read" => "文件内容",
                "write" => "写入结果",
                "edit" => "修改结果",
                "bash" | "shell" => "终端输出",
                _ => "工具结果",
            };
            return (explicit || text.lines().count() >= 6)
                .then(|| page(label, text, true))
                .flatten();
        }
        if let Some((_, block)) = text.split_once("```")
            && let Some((lang, rest)) = block.split_once('\n')
            && let Some((body, _)) = rest.split_once("\n```")
            && !body.trim().is_empty()
        {
            let md = matches!(lang.trim(), "markdown" | "md");
            return page(if md { "文稿" } else { "代码" }, body, !md);
        }
        if let Some(title) = text.lines().find_map(|l| l.strip_prefix("# "))
            && text.lines().count() >= 4
        {
            return page(title, text, false);
        }
        explicit.then(|| page("回复", text, false)).flatten()
    }
}
#[derive(Default)]
pub struct Session {
    pub attachments: Vec<String>,
    pub queued: Vec<PendingMessage>,
    pub returned: Vec<PendingMessage>,
    pub rows: Vec<Row>,
    pub busy: bool,
    pub fragment: String,
    pub before: Option<u64>,
    pub page: Option<ResultPage>,
    pub visible: bool,
    pub pinned: bool,
    pub draft: String,
    pub selection: (usize, usize),
    initialized: bool,
    dismissed: bool,
    turn: Option<String>,
    loaded_history: bool,
}
impl Session {
    pub fn show(&mut self, page: ResultPage) {
        self.page = Some(page);
        self.visible = true;
        self.dismissed = false;
    }
    pub fn close(&mut self) {
        self.visible = false;
        self.pinned = false;
        self.dismissed = true;
    }
    pub fn new_turn(&mut self) {
        self.dismissed = false;
        if !self.pinned {
            self.visible = false;
        }
    }
    pub fn merge(&mut self, rows: Vec<Row>, busy: bool, fragment: String, before: Option<u64>) {
        let previous = self.rows.last().map(|row| row.id.clone());
        let turn = rows
            .iter()
            .rev()
            .find(|r| r.role == "user")
            .map(|r| r.id.clone());
        if turn.is_some() && self.turn != turn {
            self.new_turn();
            self.turn = turn
        }
        if self.initialized && !self.dismissed && !self.pinned {
            let start = rows
                .iter()
                .rposition(|x| x.role == "user" || Some(&x.id) == previous.as_ref())
                .map_or(0, |i| i + 1);
            if let Some(result) = rows[start..].iter().rev().find_map(|r| r.page(false)) {
                self.show(result);
            }
        }

        if let Some(first) = rows.first()
            && let Some(i) = self.rows.iter().position(|r| r.id == first.id)
        {
            if i == 0 && !self.loaded_history {
                self.before = before
            } else if i > 0 {
                self.loaded_history = true;
            }
            self.rows.truncate(i);
            self.rows.extend(rows);
        } else {
            self.rows = rows;
            self.before = before;
            self.loaded_history = false
        }
        self.busy = busy;
        self.fragment = fragment;
        self.initialized = true;
    }
    pub fn prepend(&mut self, mut rows: Vec<Row>, before: Option<u64>) {
        rows.retain(|r| !self.rows.iter().any(|existing| existing.id == r.id));
        rows.append(&mut self.rows);
        self.rows = rows;
        self.before = before;
        self.loaded_history = true;
    }
}
#[derive(Default)]
pub struct Book {
    pub active: String,
    pub parent: String,
    pub sessions: Vec<Item>,
    pub projects: Vec<Item>,
    pub archives: Vec<Item>,
    pub models: Vec<Model>,
    pub selected: Option<Model>,
    pub pages: HashMap<String, Session>,
}
impl Book {
    pub fn key(&self) -> String {
        if self.active.is_empty() {
            format!("draft:{}", self.parent)
        } else {
            self.active.clone()
        }
    }
    pub fn current(&self) -> Option<&Session> {
        self.pages.get(&self.key())
    }
    pub fn edit(&mut self) -> &mut Session {
        self.pages.entry(self.key()).or_default()
    }
    pub fn choose(&mut self, model: Option<Model>) {
        self.selected = match model {
            Some(choice) => self
                .models
                .iter()
                .find(|x| x.model == choice.model && x.provider == choice.provider)
                .map(|m| Model {
                    thinking: choice.thinking.clone(),
                    ..m.clone()
                })
                .or(Some(choice)),
            None => self.models.first().cloned(),
        };
    }
}

// A critically damped spring integrated analytically. Reversals preserve both
// position and speed. Long pauses and reduced motion settle immediately.
#[derive(Default)]
pub struct Slide {
    pub amount: f32,
    velocity: f32,
}
impl Slide {
    pub fn step(&mut self, open: bool, elapsed: Duration, reduced: bool) -> bool {
        let target = if open { 1. } else { 0. };
        let dt = elapsed.as_secs_f32();
        let d = self.amount - target;
        let speed = 32.;
        let c = self.velocity + speed * d;
        let decay = (-speed * dt).exp();
        self.amount = (target + (d + c * dt) * decay).clamp(0., 1.);
        self.velocity = (self.velocity - speed * c * dt) * decay;
        if reduced
            || dt > 0.4
            || ((self.amount - target).abs() < 0.001 && self.velocity.abs() < 0.04)
        {
            self.amount = target;
            self.velocity = 0.;
            return false;
        }
        true
    }
}
/// Preserve readable widths on both sides even as navigation slides in.
#[derive(Clone, Copy)]
pub struct Split {
    pub ratio: f32,
}
impl Default for Split {
    fn default() -> Self {
        Self { ratio: 0.49 }
    }
}
impl Split {
    pub fn width(self, available: f32) -> Option<f32> {
        if available < 840. {
            return None;
        }
        Some((self.ratio * available).clamp(344., available - 432.))
    }
    pub fn resize(&mut self, available: f32, requested: f32) {
        if available >= 840. {
            self.ratio = requested.clamp(344., available - 432.) / available;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(n: usize, text: &str) -> Row {
        Row {
            id: n.to_string(),
            role: if n == 0 { "user" } else { "assistant" }.into(),
            text: text.into(),
            ..Default::default()
        }
    }
    const DOC: &str = "# 路线\n一\n二\n三";
    #[test]
    fn split_respects_chat_and_result_minimums() {
        let mut split = Split::default();
        assert!(split.width(820.).is_none());
        split.resize(1000., 999.);
        assert_eq!(split.width(1000.), Some(568.));
        split.resize(1000., 10.);
        assert_eq!(split.width(1000.), Some(344.));
        assert_eq!(split.width(840.), Some(344.));
    }
    #[test]
    fn files_preserve_indentation_and_final_newline() {
        let r = Row {
            role: "file".into(),
            text: "    keep\n".into(),
            title: "code.py".into(),
            ..Default::default()
        };
        assert_eq!(r.page(false).unwrap().body, r.text);
        let mut s = Session::default();
        s.merge(vec![], false, String::new(), None);
        s.merge(vec![r], false, String::new(), None);
        assert!(s.visible);
        s.merge(vec![row(0, "接着聊")], false, String::new(), None);
        assert!(!s.visible);
    }
    #[test]
    fn session_turn_and_manual_close() {
        let mut s = Session::default();
        s.merge(
            vec![row(0, "写一份计划"), row(1, DOC)],
            false,
            String::new(),
            None,
        );
        assert!(!s.visible);
        s.merge(
            vec![row(0, "写一份计划"), row(1, DOC), row(2, DOC)],
            true,
            String::new(),
            None,
        );
        assert!(s.visible);
        s.close();
        s.merge(
            vec![row(0, "写一份计划"), row(2, DOC), row(3, DOC)],
            false,
            String::new(),
            None,
        );
        assert!(!s.visible);
        s.show(row(3, DOC).page(false).unwrap());
        s.pinned = true;
        s.new_turn();
        assert!(s.visible);
        s.pinned = false;
        s.new_turn();
        assert!(!s.visible)
    }
    #[test]
    fn short_replies_and_partial_code_do_not_open() {
        assert!(row(1, "好").page(false).is_none());
        assert!(row(1, "好").page(true).is_some());
        assert!(row(1, "```rust\nfn main()").page(false).is_none());
    }
    #[test]
    fn inactive_session_cannot_replace_current_draft_or_result() {
        let mut b = Book::default();
        b.edit().draft = "草稿".into();
        b.active = "old".into();
        b.edit().show(row(2, DOC).page(false).unwrap());
        b.active.clear();
        assert_eq!(b.edit().draft, "草稿");
        assert!(!b.edit().visible);
    }
    #[test]
    fn older_pages_survive_live_updates() {
        let mut s = Session::default();
        s.merge(vec![row(2, "2")], true, String::new(), Some(1));
        s.prepend(vec![row(1, "1")], None);
        s.merge(
            vec![row(2, "2"), row(3, "3")],
            false,
            String::new(),
            Some(1),
        );
        assert_eq!(s.rows.len(), 3);
        assert!(s.before.is_none())
    }
    #[test]
    fn motion_reverses_and_settles_at_any_refresh_rate() {
        for fps in [30., 60., 120.] {
            let mut s = Slide::default();
            let dt = Duration::from_secs_f32(1. / fps);
            for _ in 0..3 {
                s.step(true, dt, false);
            }
            let p = s.amount;
            s.step(false, Duration::ZERO, false);
            assert!((p - s.amount).abs() < 0.0001);
            for _ in 0..80 {
                s.step(false, dt, false);
            }
            assert_eq!(s.amount, 0.);
            assert!(!s.step(true, dt, true));
            assert_eq!(s.amount, 1.);
        }
    }
}
