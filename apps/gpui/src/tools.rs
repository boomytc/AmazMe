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

#[derive(serde::Serialize, Deserialize)]
pub struct FormOption {
    #[serde(default)]
    pub apis: Vec<String>,
    pub id: String,
    pub name: String,
    pub field: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub method: String,
}
#[derive(serde::Serialize, Deserialize)]
pub struct Form {
    pub id: String,
    pub options: Vec<FormOption>,
    pub name: String,
    pub renewal: Option<Value>,
}
#[derive(Deserialize)]
pub struct Provider {
    #[serde(default)]
    pub apis: Vec<String>,
    pub id: String,
    pub name: String,
    pub method: String,
    pub browser: bool,
}
#[derive(Deserialize)]
pub struct LoginStep {
    #[serde(default)]
    pub request: String,
    pub id: String,
    pub status: String,
    pub name: String,
    pub kind: String,
    pub label: String,
    pub options: Vec<Item>,
    pub links: Vec<Item>,
    pub notes: Vec<String>,
    pub code: String,
    pub error: String,
    pub prompt: String,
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
    Login {
        step: Option<Box<LoginStep>>,
    },
    Requestform(Form),
    Providers {
        items: Vec<Provider>,
    },
    Saved,
    Terminals {
        id: String,
        items: Vec<TermRow>,
    },
    Attached {
        #[serde(default)]
        folder: String,
        #[serde(default)]
        replaces: String,
        #[serde(default)]
        name: String,
        id: String,
        terminal: String,
    },
    Screen {
        #[serde(default)]
        style: String,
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
    ReviewRequest(String),
    CompleteRequest(String, String),
    LoginStart(String, String),
    LoginAnswer(String, String, String),
    LoginFinish(String),
    LoginCancel(String),
    LoginLink(String, String),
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
    Switch(Tab),
    Zoom(i32),
    Refresh,
}
#[derive(Deserialize)]
pub struct TermRow {
    pub id: String,
    pub name: String,
    pub ended: bool,
}
#[derive(Default)]
pub struct Tools {
    pub page: Page,
    pub previous: Vec<Page>,
    pub forward: Option<Page>,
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
    pub form: Option<Form>,
    pub providers: Vec<Provider>,
    pub login: Option<Box<LoginStep>>,
    pub terms: Vec<TermRow>,
    pub term_width: Option<f32>,
    pub switcher: Option<Tab>,
    pub kill: Option<(String, Tab)>,
    pub opening: Option<(Tab, Pane, bool)>,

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
    pub fn drop_login(&mut self) {
        if let Some(s) = self.tools.login.take()
            && let Some(link) = &self.link
        {
            link.send(json!({"op":"logincancel","id":s.id}));
        }
    }
    pub fn dismiss_tools(&mut self) {
        self.tools.pane = Pane::None;
        self.tools.dialog = None;
        self.tools.result = None;
    }
    pub fn reset_tools(&mut self) {
        for (key, t) in std::mem::take(&mut self.consoles) {
            t.surface.expose(false, 0);
            self.dock.tree.close(Tab::Console(key))
        }
        self.dismiss_tools();
        self.tools.folder = Folder::default();
        self.tools.preview = Preview::default();
        self.tools.terms.clear();
        self.tools.opening = None;
        self.tools.switcher = None;
        self.tools.kill = None;
        self.tools.changes = Changes::default();
        self.tools.history = Branches::default();
        self.tools.patch.clear();
        self.tools.agent.clear();
        self.tools.path.clear();
        self.tools.search_files = false;
        self.tools.file_query.clear();
    }
    fn activate_surface(&self, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.surface.view.focus_handle(cx), cx);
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
            ("设置".into(), Intent::Page(Page::Settings)),
            ("收件箱".into(), Intent::Page(Page::Inbox)),
            ("添加提供商".into(), Intent::Page(Page::Providers)),
        ];
        if !self.book.active.is_empty() {
            commands.extend([
                ("终端".into(), Intent::Tool(Action::Go(Pane::Terminals))),
                (
                    "新建终端".into(),
                    Intent::Tool(Action::Term("startterm", String::new())),
                ),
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
            n if n >= 32 => self.console_input(n, text, w, cx),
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
                        "compatible" => {
                            let Ok(form) = serde_json::from_str::<Value>(&text) else {
                                return;
                            };
                            json!({"op":"loginstart","id":id,"method":"api_key","form":form})
                        }
                        "grant" | "make" => {
                            if !self.tools.inbox.iter().any(|c| c.id == id && c.available) {
                                self.error = Some("请求已结束");
                                return;
                            }
                            let Ok(form) = serde_json::from_str::<Value>(&text) else {
                                return;
                            };
                            json!({"op":"complete","id":id,"form":form})
                        }
                        "forceend" | "renameterm" => {
                            json!({"op":kind_name,"id":owner,"terminal":id,"text":text})
                        }
                        "secret" | "code" | "logintext" => {
                            let Some(step) = &self.tools.login else {
                                return;
                            };
                            if step.prompt != id {
                                return;
                            }
                            json!({"op":"loginanswer","id":step.id,"prompt":id,"text":text})
                        }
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
            Inbox { items } => {
                if self
                    .tools
                    .form
                    .as_ref()
                    .is_some_and(|f| !items.iter().any(|c| c.id == f.id && c.available))
                {
                    self.tools.form = None;
                }
                if self.pending.as_deref() != Some("loginsave")
                    && self.tools.login.as_ref().is_some_and(|s| {
                        !s.request.is_empty()
                            && !items.iter().any(|c| c.id == s.request && c.available)
                    })
                {
                    self.drop_login();
                }
                self.tools.inbox = items;
            }
            Requestform(form)
                if self
                    .tools
                    .inbox
                    .iter()
                    .any(|c| c.id == form.id && c.available) =>
            {
                self.tools.form = Some(form)
            }
            Inboxerror => self.error = Some("无法刷新请求"),
            Saved => {
                if self.tools.page == Page::Providers {
                    self.visit(Page::Settings, w, cx)
                } else if self.tools.page == Page::Coding {
                    self.tools.pane = Pane::Settings;
                }
                self.tools.result = Some("已保存");
            }
            Providers { items } => self.tools.providers = items,
            Login { step } => {
                self.tools.login = step;
                if self.tools.login.as_ref().is_some_and(|s| {
                    self.tools.page
                        != if s.request.is_empty() {
                            Page::Providers
                        } else {
                            Page::Inbox
                        }
                        && !self.dock.tree.has(if s.request.is_empty() {
                            Tab::Settings
                        } else {
                            Tab::Inbox
                        })
                }) {
                    self.drop_login();
                }
            }
            Terminals { id, items } if id == self.book.active => self.terminal_list(items, w, cx),
            Attached {
                id,
                terminal,
                name,
                folder,
                replaces,
            } if id == self.book.active => self.attached(terminal, name, folder, replaces, w, cx),
            Screen {
                id,
                terminal,
                text,
                row,
                column,
                style,
                ended,
            } if id == self.book.active => {
                if let Some(t) = self.consoles.values_mut().find(|t| t.id == terminal) {
                    t.connected = !ended;
                    t.ended = ended;
                    t.surface.display(&text, row, column, &style)
                }
            }
            Detached {
                id,
                terminal,
                ended,
            } if id == self.book.active => {
                if let Some(t) = self.consoles.values_mut().find(|t| t.id == terminal) {
                    t.connected = false;
                    t.ended = ended;
                }
            }
            Job {
                id,
                terminal,
                program,
            } if id == self.book.active
                && !self.dock.folded
                && self.tools.kill.take() == Some((terminal.clone(), self.dock.tree.focus)) =>
            {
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
            ReviewRequest(target)=>self.request(json!({"op":"reviewrequest","id":target})),
            CompleteRequest(target,choice)=>self.request(json!({"op":"complete","id":target,"form":{"choice":choice}})),
            LoginStart(provider,method)=>self.request(json!({"op":"loginstart","id":provider,"method":method})),
            LoginAnswer(attempt,prompt,text)=>self.request(json!({"op":"loginanswer","id":attempt,"prompt":prompt,"text":text})),
            LoginFinish(attempt)=>self.request(json!({"op":"loginsave","id":attempt})),
            LoginCancel(attempt)=>self.request(json!({"op":"logincancel","id":attempt})),
            LoginLink(attempt,url)=>{
                if self.tools.login.as_ref().is_some_and(|s|s.id==attempt&&s.status=="working"&&s.links.iter().any(|l|l.id==url)){cx.open_url(&url)}
            }
            Go(Pane::Terminals) if !self.consoles.is_empty()=>{
                self.sheet=Panel::None;
                self.dock.folded=false;
                self.dock.anchor=None;
                let key=*self.consoles.keys().next_back().unwrap();
                self.select_tab(Tab::Console(key),w,cx);
                self.request(json!({"op":"terminals","id":id}));
            }
            Go(pane) => {
                self.sheet = Panel::None;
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
            Back if self.tools.pane==Pane::Providers && self.tools.login.is_some()=>self.request(json!({"op":"logincancel","id":self.tools.login.as_ref().unwrap().id})),
            Back if matches!(self.tools.pane,Pane::Patch|Pane::Revisions)=>self.tools.pane=Pane::Changes,
            Back if self.tools.pane==Pane::Agent=>self.tools.pane=Pane::History,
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
            Switch(tab)=>self.tools.switcher=if self.tools.switcher==Some(tab){None}else{Some(tab)},
            Term(op,terminal)=> {
                self.tools.switcher=None;
                if op=="endterm"{self.tools.kill=Some((terminal.clone(),self.dock.tree.focus));}
                if op=="attachterm" && let Some((&key,_))=self.consoles.iter().find(|(_,t)| t.id==terminal&&t.connected){
                    self.select_tab(Tab::Console(key),w,cx)
                }else if !self.book.active.is_empty(){
                    if matches!(op,"attachterm"|"startterm"|"restartterm"){
                        self.sheet=Panel::None;
                        if self.tools.pane==Pane::Search{ self.dismiss_tools(); }
                        self.tools.opening=Some(self.console_origin());
                    }
                    self.request(json!({"op":op,"id":id,"terminal":terminal}))
                }
            }
            Theme(theme) => self.tools.prefs.theme = theme,
            Motion => self.tools.prefs.still = !self.tools.prefs.still,
            Font(delta) => {
                self.tools.prefs.size =
                    (self.tools.prefs.size as i32 + delta).clamp(12, 21) as usize
            }
            Zoom(delta) => {
                self.tools.prefs.terminal =
                    (self.tools.prefs.terminal as i32 + delta).clamp(10, 24) as usize;
                for t in self.consoles.values(){t.surface.zoom(self.tools.prefs.terminal)}
self.select_tab(self.dock.tree.focus,w,cx)
            }
            DefaultModel => self
                .request(json!({"op":"default","id":self.book.parent,"model":self.book.selected})),
            Compact => self.request(json!({"op":"compact","id":id})),
            Refresh if self.tools.page==Page::Inbox=> self.request(json!({"op":"inbox"})),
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
