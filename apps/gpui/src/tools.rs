//! Tab details are independent. Session, prompt and terminal ids are checked before acting on late responses.
use super::*;
use serde::Deserialize;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Pane {
    #[default]
    None,
    Home,
    Search,
    Files,
    File,
    Terminals,
    Terminal,
    Settings,
    Providers,
    Changes,
    Revisions,
    Patch,
    History,
    Agent,
    Inbox,
}
#[derive(Clone, Deserialize)]
pub struct Hit {
    pub id: String,
    pub parent: String,
    pub name: String,
    pub snippet: String,
    pub entry: u64,
}
#[derive(Clone, Deserialize)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub kind: String,
}
#[derive(Clone, Deserialize)]
pub struct Card {
    pub id: String,
    pub kind: String,
    pub place: String,
    pub asker: String,
    pub description: String,
    pub why: String,
    pub choices: Vec<String>,
    pub available: bool,
}
#[derive(Deserialize, Default)]
pub struct Folder {
    pub folder: String,
    pub up: String,
    pub items: Vec<Entry>,
    pub more: bool,
    pub local: bool,
}
#[derive(Clone, Deserialize, Default)]
pub struct Preview {
    pub name: String,
    pub path: String,
    pub text: Option<String>,
    pub local: bool,
}
#[derive(Default, Deserialize)]
pub struct Changes {
    pub branch: String,
    pub revisions: Vec<Item>,
    pub revision: String,
    pub folders: Vec<String>,
    pub folder: String,
    pub files: Vec<Change>,
    pub cut: bool,
}
#[derive(Deserialize)]
pub struct Change {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
    pub status: String,
}
#[derive(Default, Deserialize)]
pub struct Branches {
    pub main: String,
    pub branches: Vec<Item>,
    pub turns: Vec<Item>,
    pub agents: Vec<Item>,
    pub busy: bool,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum Notice {
    Returned {
        id: String,
        items: Vec<PendingMessage>,
    },
    Withdrawn {
        id: String,
        text: String,
    },
    Changes(Changes),
    Patch {
        path: String,
        text: String,
        cut: bool,
    },
    History(Branches),
    Agent {
        text: String,
    },
    Branch {
        id: String,
    },
    Export {
        text: String,
    },
    Directory(Folder),
    File(Preview),
    Native {
        action: String,
        path: String,
        folder: String,
    },
    Hits {
        query: String,
        hits: Vec<Hit>,
    },
    Inbox {
        items: Vec<Card>,
    },
    Inboxerror,
    Providers {
        items: Vec<Item>,
    },
    Saved,
    Terminals {
        id: String,
        items: Vec<Item>,
    },
    Attached {
        id: String,
        terminal: String,
    },
    Screen {
        id: String,
        terminal: String,
        text: String,
        row: isize,
        column: usize,
        ended: bool,
    },
    Detached {
        id: String,
        terminal: String,
        ended: bool,
    },
    Termerror,
    Job {
        id: String,
        terminal: String,
        program: String,
    },
}
#[derive(Clone)]
pub enum Action {
    Go(Pane),
    Back,
    Search,
    More,
    Jump(Hit),
    Folder(String),
    Hidden,
    Read(String),
    Native(&'static str, String),
    Prompt(&'static str, String, String, String),
    Reply(String, String),
    Decline(String),
    Term(&'static str, String),
    Theme(usize),
    Font(i32),
    Motion,
    DefaultModel,
    Compact,
    Export,
    Inspect(&'static str, String),
    Diff(String, String),
    Patch(String),
    Zoom(i32),
    Refresh,
}
#[derive(Default)]
pub struct Tools {
    pub pane: Pane,
    pub changes: Changes,
    pub history: Branches,
    pub patch: String,
    pub agent: String,
    pub path: String,
    pub folder: Folder,
    pub preview: Preview,
    pub hits: Vec<Hit>,
    pub query: String,
    pub filter: String,
    pub cursor: Option<usize>,
    pub scroll: ScrollHandle,
    pub limit: usize,
    pub hidden: bool,
    pub inbox: Vec<Card>,
    pub providers: Vec<Item>,
    pub terms: Vec<Item>,
    pub terminal: String,
    pub connected: bool,
    pub result: Option<&'static str>,
    pub mark: Option<(String, u64)>,
    dialog: Option<(u64, String, String, String)>,
    pub search_files: bool,
    pub searching: bool,
    pub file_query: String,
    pub prefs: resume::Preferences,
}
impl Desk {
    pub fn owner(&self) -> String {
        if self.book.active.is_empty() {
            self.book.parent.clone()
        } else {
            self.book.active.clone()
        }
    }
    fn stream(&self, mut cmd: Value) {
        if self.tools.terminal.is_empty() || !self.connected {
            return;
        }
        cmd["id"] = json!(self.book.active);
        cmd["terminal"] = json!(self.tools.terminal);
        if let Some(link) = &self.link {
            link.send(cmd);
        }
    }
    pub fn stop_viewer(&mut self) {
        if !self.tools.terminal.is_empty() {
            self.stream(json!({"op":"detach"}))
        }
        self.tools.terminal.clear();
        self.tools.connected = false;
    }
    pub fn dismiss_tools(&mut self) {
        self.tools.pane = Pane::None;
        self.tools.dialog = None;
        self.tools.result = None;
    }
    pub fn reset_tools(&mut self) {
        self.stop_viewer();
        self.dismiss_tools();
        self.tools.folder = Folder::default();
        self.tools.preview = Preview::default();
        self.tools.terms.clear();
        self.tools.changes = Changes::default();
        self.tools.history = Branches::default();
        self.tools.patch.clear();
        self.tools.agent.clear();
        self.tools.path.clear();
        self.tools.search_files = false;
        self.tools.file_query.clear();
    }
    fn activate_surface(&self, w: &mut Window, cx: &mut Context<Self>) {
        let view = if self.tools.pane == Pane::Terminal {
            &self.console.view
        } else {
            &self.surface.view
        };
        w.focus(&view.focus_handle(cx), cx);
    }
    fn dialog(&mut self, kind: &str, id: String, value: &str, title: &str) {
        if self.tools.dialog.is_some() {
            return;
        }
        self.tools.dialog = Some((self.epoch, self.owner(), kind.into(), id));
        self.editor.operation(kind, value, title);
    }
    pub fn suggestions(&self) -> Vec<(String, Intent)> {
        let filter = self.tools.filter.to_lowercase();
        let mut commands = vec![
            ("新建会话".into(), Intent::New),
            ("文件".into(), Intent::Tool(Action::Go(Pane::Files))),
            ("设置".into(), Intent::Tool(Action::Go(Pane::Settings))),
            ("收件箱".into(), Intent::Tool(Action::Go(Pane::Inbox))),
            (
                "添加模型供应商".into(),
                Intent::Tool(Action::Go(Pane::Providers)),
            ),
        ];
        if !self.book.active.is_empty() {
            commands.extend([
                ("终端".into(), Intent::Tool(Action::Go(Pane::Terminals))),
                ("版本变更".into(), Intent::Tool(Action::Go(Pane::Changes))),
                ("对话分支".into(), Intent::Tool(Action::Go(Pane::History))),
            ]);
        }
        for place in &self.book.projects {
            commands.push((place.name.clone(), Intent::Project(place.id.clone())))
        }
        for session in &self.book.sessions {
            commands.push((session.name.clone(), Intent::Open(session.id.clone())))
        }
        commands
            .into_iter()
            .filter(|(label, _)| label.to_lowercase().contains(&filter))
            .collect()
    }
    pub fn input(&mut self, kind: i32, text: String, w: &mut Window, cx: &mut Context<Self>) {
        match kind {
            1 | 2 if self.tools.connected && self.dock.visible(Tab::Terminal) => {
                self.stream(json!({"op":if kind==1{"keys"}else{"paste"},"text":text}))
            }
            10 if self.tools.pane == Pane::Search => {
                self.tools.filter = text.trim().to_owned();
                self.tools.cursor = None;
                self.tools.scroll.scroll_to_item(0);
                if self.tools.filter != self.tools.query {
                    self.tools.hits.clear();
                    self.tools.query.clear();
                }
            }
            11 | 12 if self.tools.pane == Pane::Search => {
                let count = self.suggestions().len() + self.tools.hits.len();
                if count > 0 {
                    let index = match (self.tools.cursor, kind) {
                        (None, 11) => 0,
                        (None, _) => count - 1,
                        (Some(i), 11) => (i + 1) % count,
                        (Some(i), _) => (i + count - 1) % count,
                    };
                    self.tools.cursor = Some(index);
                    self.tools.scroll.scroll_to_item(index);
                }
            }
            3 if self.tools.pane == Pane::Search || self.dock.visible(Tab::Files) => {
                if self.pending.is_some() {
                    return;
                }
                if self.tools.pane != Pane::Search {
                    self.tools.pane = Pane::Files;
                }
                let query = text.trim().to_owned();
                if self.tools.pane == Pane::Search {
                    self.tools.filter = query.clone();
                    if let Some(index) = self.tools.cursor.take() {
                        let commands = self.suggestions();
                        let action = commands
                            .get(index)
                            .map(|(_, intent)| intent.clone())
                            .or_else(|| {
                                self.tools
                                    .hits
                                    .get(index.saturating_sub(commands.len()))
                                    .map(|h| Intent::Tool(Action::Jump(h.clone())))
                            });
                        if let Some(action) = action {
                            self.dismiss_tools();
                            self.act(action, w, cx);
                            return;
                        }
                    }
                    self.tools.hits.clear();
                    self.tools.query = query.clone();
                    self.tools.limit = 20;
                    if !query.is_empty() {
                        self.request(json!({"op":"search","text":query,"limit":20}))
                    }
                } else {
                    self.tools.search_files = !query.is_empty();
                    self.tools.file_query = query.clone();
                    self.request(json!({"op":"findfile","id":self.owner(),"path":self.tools.folder.folder,"text":query,"hidden":self.tools.hidden}))
                }
            }
            4 => self.act(Intent::Close, w, cx),
            5 if !self.tools.terminal.is_empty() => {
                if let Some((cols, rows)) = text.split_once(' ')
                    && let (Ok(cols), Ok(rows)) = (cols.parse::<usize>(), rows.parse::<usize>())
                {
                    self.stream(json!({"op":"resize","cols":cols,"rows":rows}));
                }
            }
            6..=9 => {
                let Some((epoch, owner, kind_name, id)) = self.tools.dialog.take() else {
                    return;
                };
                if epoch != self.epoch || owner != self.owner() {
                    return;
                }
                if kind == 9 {
                    self.error = Some("文件操作未完成，请检查文件是否已更改");
                    if !text.is_empty() {
                        self.editor.save(&text)
                    }
                } else if kind == 8 {
                    self.tool(Action::Folder(self.tools.folder.folder.clone()), w, cx)
                } else if kind == 6 {
                    let cmd = match kind_name.as_str() {
                        "filename" | "mkdir" => {
                            json!({"op":if kind_name=="mkdir"{"mkdir"}else{"newfile"},"id":owner,"path":self.tools.folder.folder,"text":text,"hidden":self.tools.hidden})
                        }
                        "grant" => json!({"op":"grant","id":id}),
                        "forceend" | "renameterm" => {
                            json!({"op":kind_name,"id":owner,"terminal":id,"text":text})
                        }
                        "secret" => json!({"op":"addprovider","id":id,"text":text}),
                        "answer" | "rename" => json!({"op":kind_name,"id":id,"text":text}),
                        _ => return,
                    };
                    self.request(cmd)
                }
            }
            _ => {}
        }
    }
    pub fn notice(&mut self, e: Notice, w: &mut Window, cx: &mut Context<Self>) {
        use Notice::*;
        let view = self.tools.pane;
        match e {
            Returned { id, items } => self.book.pages.entry(id).or_default().returned = items,
            Withdrawn { id, text } if id == self.book.active => {
                let draft = self.editor.read().text;
                let content = if draft.is_empty() {
                    text
                } else {
                    format!("{draft}\n{text}")
                };
                self.editor
                    .replace(&content, (content.encode_utf16().count(), 0));
                self.changed();
                self.schedule_save(cx);
                self.focus(w, cx)
            }
            History(snapshot) if view == Pane::History => self.tools.history = snapshot,
            Branch { id } if id == self.book.active => {
                self.reset_tools();
                self.tools.mark = None;
                let files = std::mem::take(&mut self.book.edit().attachments);
                *self.book.edit() = Session::default();
                self.book.edit().attachments = files;
                self.remember();
                self.history = ScrollHandle::new();
            }
            Changes(value)
                if matches!(view, Pane::Changes | Pane::Revisions)
                    || self.dock.tree.has(Tab::Changes) =>
            {
                self.tools.changes = value;
                if view == Pane::Revisions {
                    self.tools.pane = Pane::Changes;
                }
            }
            Patch { path, text, cut } if view == Pane::Changes => {
                self.tools.path = path;
                self.tools.patch = text;
                self.tools.pane = Pane::Patch;
                if cut {
                    self.tools.result = Some("仅显示部分差异")
                }
            }
            Agent { text } if view == Pane::History => {
                self.tools.agent = text;
                self.tools.pane = Pane::Agent
            }
            Export { text } if self.pending.as_deref() == Some("export") => self.editor.save(&text),
            Directory(folder) if view == Pane::Files || self.dock.tree.has(Tab::Files) => {
                self.tools.folder = folder
            }
            File(page) if view == Pane::Files => {
                self.tools.preview = page;
                self.tools.pane = Pane::File;
                self.focus(w, cx)
            }
            Native {
                action,
                path,
                folder,
            } if matches!(view, Pane::Files | Pane::File) && folder == self.tools.folder.folder => {
                let name = std::path::Path::new(&path)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                let title = match action.as_str() {
                    "renamefile" => format!("重命名“{name}”"),
                    "trash" => format!("将“{name}”移入废纸篓？"),
                    "editfile" | "newfile" => name.to_string(),
                    "quicklook" | "reveal" => {
                        self.editor.operation(&action, &path, &name);
                        return;
                    }
                    _ => return,
                };
                self.dialog(&action, String::new(), &path, &title)
            }
            Hits { query, hits } if query == self.tools.query => self.tools.hits = hits,
            Inbox { items } => self.tools.inbox = items,
            Inboxerror => self.error = Some("无法刷新请求"),
            Saved => {
                self.tools.result = Some("已保存");
                self.tools.pane = Pane::Settings;
            }
            Providers { items } => self.tools.providers = items,
            Terminals { id, items }
                if self.book.active == id && matches!(view, Pane::Terminals | Pane::Terminal) =>
            {
                self.stop_viewer();
                self.tools.pane = Pane::Terminals;
                self.tools.terms = items;
                if view == Pane::Terminal && !self.dock.visible(Tab::Chat) {
                    self.dock.tree.activate(Tab::Chat);
                    self.tools.pane = Pane::None;
                }
                self.focus(w, cx);
            }
            Terminals { id, items }
                if self.book.active == id
                    && self.dock.tree.has(Tab::Terminal)
                    && self.tools.terminal.is_empty() =>
            {
                self.tools.terms = items
            }
            Attached { id, terminal } if self.book.active == id => {
                self.tools.terminal = terminal;
                if view != Pane::Terminals {
                    self.stop_viewer();
                    return;
                }
                self.tools.pane = Pane::Terminal;
                self.tools.connected = false;
                self.console.terminal(self.tools.prefs.terminal);
                self.activate_surface(w, cx)
            }
            Screen {
                id,
                terminal,
                text,
                row,
                column,
                ended,
            } if id == self.book.active && terminal == self.tools.terminal => {
                self.tools.connected = !ended;
                self.console.display(&text, row, column)
            }
            Detached {
                id,
                terminal,
                ended,
            } if id == self.book.active && terminal == self.tools.terminal => {
                self.tools.connected = false;
                self.tools.result = Some(if ended {
                    "已结束"
                } else {
                    "连接已断开"
                })
            }
            Job {
                id,
                terminal,
                program,
            } if id == self.book.active && terminal == self.tools.terminal => {
                let title = if program.is_empty() {
                    "结束正在运行的进程？".into()
                } else {
                    format!("结束“{program}”？")
                };
                self.dialog("forceend", terminal, "", &title)
            }
            Termerror => self.error = Some("终端未接收输入，请检查连接或分行粘贴"),
            _ => {}
        }
    }
    pub fn reveal_match(&mut self) {
        let Some((id, entry)) = &self.tools.mark else {
            return;
        };
        if *id != self.book.active {
            return;
        }
        if let Some(s) = self.book.current() {
            let prefix = format!("{entry}-");
            if let Some(i) = s.rows.iter().position(|r| r.id.starts_with(&prefix)) {
                self.history
                    .scroll_to_top_of_item(i + usize::from(s.before.is_some()));
            } else if let Some(before) = s.before
                && *entry <= before
                && self.pending.is_none()
            {
                self.request(json!({"op":"older","before":before,"id":id}));
            }
        }
    }
    pub fn tool(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        use Action::*;
        let id = self.owner();
        self.tools.result = None;
        if self.pending.is_some()
            && !matches!(
                action,
                Go(Pane::Home | Pane::Settings) | Back | Theme(_) | Font(_) | Motion | Zoom(_)
            )
        {
            return;
        }
        let preferences = matches!(action, Theme(_) | Font(_) | Zoom(_) | Motion);
        match action {
            Go(pane) => {
                self.sheet = Panel::None;
                if pane==Pane::Terminals&&!self.tools.terminal.is_empty() && self.tools.pane!=Pane::Terminal{
                    self.tools.pane=Pane::Terminal;
                    self.dock.presented=Pane::None;
                    self.activate_surface(w,cx);return
                }
                self.dock.presented=Pane::None;
                self.tools.pane = pane;
                self.focus(w, cx);
                match pane {
                    Pane::Files => self.tool(Folder(self.tools.folder.folder.clone()), w, cx),
                    Pane::Search => {
                        self.tools.filter.clear();self.tools.query.clear();self.tools.hits.clear();
                        self.tools.cursor=None;
                        self.tools.scroll=ScrollHandle::new();
                        self.surface.search("搜索命令、会话和项目","");
                        self.activate_surface(w, cx)
                    }
                    Pane::History => self.request(json!({"op":"history","id":id})),
                    Pane::Changes=>self.request(json!({"op":"changes","id":id})),
                    Pane::Inbox => self.request(json!({"op":"inbox"})),
                    Pane::Terminals => self.request(json!({"op":"terminals","id":id})),
                    Pane::Providers => self.request(json!({"op":"providers"})),
                    _ => {}
                }
            }
            Back if matches!(self.tools.pane,Pane::Patch|Pane::Revisions)=>self.tools.pane=Pane::Changes,
            Back if self.tools.pane==Pane::Agent=>self.tools.pane=Pane::History,
            Back if self.tools.pane==Pane::Terminal=>{self.stop_viewer();self.tool(Go(Pane::Terminals),w,cx)},
            Back => self.tool(
                Go(match self.tools.pane {
                    Pane::File => Pane::Files,
                    Pane::Terminal => Pane::Terminals,
                    Pane::Providers => Pane::Settings,
                    _ => Pane::Home,
                }),
                w,
                cx,
            ),
            Search => self.surface.submit(),
            More => {
                if self.tools.pane == Pane::Search {
                    self.tools.limit = (self.tools.limit + 20).min(100);
                    self.request(
                        json!({"op":"search","text":self.tools.query,"limit":self.tools.limit}),
                    );
                } else {
                    self.request(json!({"op":"files","id":id,"path":self.tools.folder.folder,"hidden":self.tools.hidden,"limit":self.tools.folder.items.len()/200+1}));
                }
            }
            Jump(hit) => {
                self.dismiss_tools();
                self.tools.mark = Some((hit.id.clone(), hit.entry));
                if hit.parent != self.book.parent {
                    self.remember();
                    self.restoring = Some((hit.parent.clone(), hit.id));
                    self.request(json!({"op":"project","id":hit.parent}));
                } else if hit.id == self.book.active {
                    self.reveal_match()
                } else {
                    self.act(Intent::Open(hit.id), w, cx)
                }
                self.focus(w, cx);
            }
            Folder(path) => {
                self.tools.pane = Pane::Files;
                self.tools.search_files = false;self.tools.file_query.clear();
                self.surface.search("搜索文件", "");
                self.request(json!({"op":"files","id":id,"path":path,"hidden":self.tools.hidden}));
            }
            Hidden => {
                self.tools.hidden = !self.tools.hidden;
                self.tool(Go(Pane::Files), w, cx)
            }
            Read(path) => self.request(json!({"op":"readfile","id":id,"path":path})),
            Native(name, path) => {
                self.request(json!({"op":"native","id":id,"path":path,"text":name}))
            }
            Prompt(name, target, value, title) => self.dialog(name, target, &value, &title),
            Reply(target, text) => self.request(json!({"op":"answer","id":target,"text":text})),
            Decline(target) => self.request(json!({"op":"decline","id":target})),
            Term(op, terminal) => self.request(json!({"op":op,"id":id,"terminal":terminal})),
            Theme(theme) => self.tools.prefs.theme = theme,
            Motion => self.tools.prefs.still = !self.tools.prefs.still,
            Font(delta) => {
                self.tools.prefs.size =
                    (self.tools.prefs.size as i32 + delta).clamp(12, 21) as usize
            }
            Zoom(delta) => {
                self.tools.prefs.terminal =
                    (self.tools.prefs.terminal as i32 + delta).clamp(10, 24) as usize;
                self.console.zoom(self.tools.prefs.terminal);
                self.activate_surface(w, cx)
            }
            DefaultModel => self
                .request(json!({"op":"default","id":self.book.parent,"model":self.book.selected})),
            Compact => self.request(json!({"op":"compact","id":id})),
            Refresh => self.tool(Go(self.tools.pane), w, cx),
            Export=>self.request(json!({"op":"export","id":id})),
            Inspect(op,target)=>self.request(json!({"op":op,"id":id,"text":target})),
            Diff(revision,folder)=>self.request(json!({"op":"changes","id":id,"text":revision,"folder":(!folder.is_empty()).then_some(folder)})),
            Patch(path)=>self.request(json!({"op":"patch","id":id,"text":self.tools.changes.revision,"path":path,"folder":(!self.tools.changes.folder.is_empty()).then_some(&self.tools.changes.folder)})),
        }
        if !preferences {
            return;
        }
        self.save_appearance(cx);
        self.editor
            .appearance(self.tools.prefs.theme, self.tools.prefs.size + 1);
    }
}
