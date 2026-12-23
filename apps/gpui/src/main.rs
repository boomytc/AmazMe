mod consoles;
mod dock;
use amazme_gpui::layout::{Edge, Rect, Tab};
use dock::{Dock, Drag, Edit};
mod editor;
mod link;
mod menu;
mod navigation;
mod resume;
mod surface;
mod tools;
use tools::{Action, Notice, Pane, Tools};
mod ui;
mod verify;
use amazme_gpui::{design::Design, workspace::*};
use editor::Editor;
use gpui::{
    App, Bounds, Context, Focusable, ScrollHandle, Window, WindowBounds, WindowOptions, prelude::*,
    px, size,
};
use link::Link;
use menu::*;
use serde_json::{Value, json};
use std::{sync::OnceLock, time::Instant};

enum Signal {
    Editor(i32),
    Input(i32, String),
    Notice(u64, Notice),
    Service(u64, Event),
    Disconnected(u64),
}
// A process owns one workspace window. Never re-enter GPUI from AppKit callbacks.
static SIGNALS: OnceLock<async_channel::Sender<Signal>> = OnceLock::new();
extern "C" fn report(kind: i32) {
    if let Some(tx) = SIGNALS.get() {
        let _ = tx.try_send(Signal::Editor(kind));
    }
}
#[derive(Clone, Copy, Default, PartialEq)]
enum Panel {
    #[default]
    None,
    History,
    Models,
    Thinking,
    Projects,
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Page {
    #[default]
    Coding,
    Home,
    Inbox,
    Settings,
    Create,
    Providers,
}
#[derive(Clone)]
enum Intent {
    Page(Page),
    Layout(Edit),
    Tool(Action),
    Navigate(bool),
    ArchiveList,
    Quote(String),
    Create,
    New,
    Panel(Panel),
    Open(String),
    Project(String),
    Archive(String, bool),
    More,
    Show(ResultPage),
    Results,
    Pin,
    Close,
    Copy(String),
    Insert(String),
    Save,
    Send,
    Attach,
    RemoveFile(String),
    InsertText,
    Queue(bool),
    Withdraw(u64),
    Take(u64),
    Choose(Model),
    Retry,
    Focus,
}
struct Desk {
    design: Design,
    book: Book,
    editor: Editor,
    surface: surface::Surface,
    consoles: std::collections::BTreeMap<u32, consoles::Console>,
    next_console: u32,
    dock: Dock,
    keys: gpui::FocusHandle,
    tools: Tools,
    surfaces: Option<(bool, bool, bool, usize, usize)>,
    link: Option<Link>,
    epoch: u64,
    connected: bool,
    pending: Option<String>,
    error: Option<&'static str>,
    submitted: Option<String>,
    sheet: Panel,
    options: Vec<gpui::FocusHandle>,
    option_scroll: ScrollHandle,
    resume: Option<resume::Resume>,
    restoring: Option<(String, String)>,
    save_job: Option<gpui::Task<()>>,
    offline: bool,
    split: Split,
    slide: Slide,
    side: Slide,
    navigation: navigation::Navigation,
    archived: bool,
    last: Instant,
    history: ScrollHandle,
    preview: ScrollHandle,
    filled: bool,
    lines: usize,
    _job: gpui::Task<()>,
    copied: Option<Instant>,
}
impl Desk {
    fn reserve(view: &gpui::NativeView) {
        view.reserve_action::<FocusInput>();
        view.reserve_action::<Results>();
        view.reserve_action::<Quit>();
        view.reserve_action::<PaneKeys>();
        view.reserve_action::<PreviousPage>();
        view.reserve_action::<NextPage>();
        view.reserve_action::<History>();
        view.reserve_action::<Find>();
        view.reserve_action::<Files>();
        view.reserve_action::<Settings>();
        view.reserve_action::<Terminals>();
        view.reserve_action::<NewTerminal>();
        view.reserve_action::<ToolsMenu>();
    }
    fn new(test: bool, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::unbounded();
        assert!(SIGNALS.set(tx).is_ok());
        let editor = Editor::new(report, w, cx);
        editor.view.reserve_action::<OpenFiles>();
        editor.view.reserve_action::<InsertText>();
        editor.view.reserve_action::<NewChat>();
        let surface = surface::Surface::new(w, cx);
        for view in [&surface.view, &editor.view] {
            Self::reserve(view)
        }
        let job = cx.spawn_in(w, async move |this, cx| {
            while let Ok(signal) = rx.recv().await {
                if this
                    .update_in(cx, |desk: &mut Desk, w, cx| desk.receive(signal, w, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut desk = Self {
            design: Design::load(),
            book: Book::default(),
            editor,
            surface,
            consoles: Default::default(),
            next_console: 0,
            dock: Dock::default(),
            keys: cx.focus_handle(),
            tools: Tools::default(),
            surfaces: None,
            link: None,
            epoch: 0,
            connected: false,
            pending: None,
            error: None,
            submitted: None,
            sheet: Panel::None,
            options: Vec::new(),
            option_scroll: ScrollHandle::new(),
            resume: None,
            restoring: None,
            save_job: None,
            offline: test,
            split: Split::default(),
            slide: Slide::default(),
            side: Slide::default(),
            navigation: navigation::Navigation::default(),
            archived: false,
            last: Instant::now(),
            history: ScrollHandle::new(),
            preview: ScrollHandle::new(),
            filled: false,
            lines: 1,
            _job: job,
            copied: None,
        };
        cx.on_app_quit(|desk, _| {
            desk.save();
            desk.link.take();
            async {}
        })
        .detach();
        desk.focus(w, cx);
        if test {
            verify::start(w, cx)
        } else {
            desk.connect()
        }
        desk
    }
    fn save(&mut self) {
        self.save_layout();
        if self.resume.is_none() || self.restoring.is_some() || self.editor.marked() {
            return;
        }
        self.remember();
        if self
            .resume
            .as_ref()
            .unwrap()
            .save(&self.book, self.split)
            .is_err()
        {
            self.error = Some("草稿未能保存到本机");
        }
    }
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.resume.is_none() {
            return;
        }
        self.save_job = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(650))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.save();
                cx.notify()
            });
        }));
    }
    fn resume_selection(&mut self) {
        if let Some((project, id)) = self.restoring.take() {
            if project != self.book.parent && self.book.projects.iter().any(|s| s.id == project) {
                self.restoring = Some((project.clone(), id));
                self.request(json!({"op":"project","id":project}));
            } else if !id.is_empty() && self.book.sessions.iter().any(|s| s.id == id) {
                self.request(json!({"op":"open","id":id}));
            } else if !self.book.active.is_empty() {
                // The previous session may have been archived while disconnected.
                self.remember();
                self.book.active.clear();
                self.restore();
            }
        }
    }
    fn save_appearance(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.resume.as_mut() {
            state.preferences = self.tools.prefs;
            self.schedule_save(cx);
        }
    }
    fn connect(&mut self) {
        self.epoch += 1;
        self.link = None;
        self.connected = false;
        self.pending = None;
        self.error = None;
        match Link::open(SIGNALS.get().unwrap().clone(), self.epoch) {
            Ok(link) => self.link = Some(link),
            Err(_) => self.error = Some("无法启动本机连接"),
        }
    }
    fn focus(&self, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.editor.view.focus_handle(cx), cx);
    }
    fn remember(&mut self) {
        let draft = self.editor.read();
        let page = self.book.edit();
        page.draft = draft.text;
        page.selection = draft.selection;
    }
    fn restore(&mut self) {
        let page = self.book.edit();
        self.editor.replace(&page.draft, page.selection);
        self.changed();
    }
    fn changed(&mut self) {
        let text = self.editor.read().text;
        self.filled = !text.trim().is_empty();
        if text.is_empty() {
            self.lines = 1;
        }
    }
    fn request(&mut self, cmd: Value) {
        if self.pending.is_some() || !self.connected || self.offline {
            return;
        }
        let op = cmd["op"].as_str().unwrap().to_owned();
        if self.link.as_ref().is_some_and(|link| link.send(cmd)) {
            self.pending = Some(op);
            self.error = None;
        } else {
            self.error = Some("无法连接本机服务");
            self.connected = false
        }
    }
    fn receive(&mut self, signal: Signal, w: &mut Window, cx: &mut Context<Self>) {
        match signal {
            Signal::Notice(n, notice) if n == self.epoch => self.notice(notice, w, cx),
            Signal::Input(kind, text) => self.input(kind, text, w, cx),
            Signal::Editor(1) => {
                self.changed();
                self.schedule_save(cx)
            }
            Signal::Editor(2) if !self.book.current().is_some_and(|s| s.busy) => {
                self.act(Intent::Send, w, cx)
            }
            Signal::Editor(lines @ 101..=105) => self.lines = (lines - 100) as usize,
            Signal::Editor(3) => self.act(Intent::Close, w, cx),
            Signal::Editor(4) => self.error = Some("请选择小于 500 KB 的纯文本文件"),
            Signal::Editor(6) => {
                self.remember();
                self.request(json!({"op":"create","text":self.editor.folder()}))
            }
            Signal::Editor(7) => {
                if let Ok(paths) = serde_json::from_str::<Vec<String>>(&self.editor.folder()) {
                    let files = &mut self.book.edit().attachments;
                    for path in paths {
                        if files.len() >= 100 {
                            self.error = Some("一次最多添加 100 个附件");
                            break;
                        }
                        if !files.contains(&path) {
                            files.push(path);
                        }
                    }
                }
                self.focus(w, cx);
            }
            Signal::Editor(5) => self.error = Some("保存失败，请选择其他位置"),
            Signal::Disconnected(n) if self.epoch == n => {
                self.connected = false;
                self.pending = None;
                self.submitted = None;
                self.reset_tools();
                self.tools.inbox.clear();
                self.tools.form = None;
                self.tools.login = None;
                self.error = Some("连接已断开，请重新连接")
            }
            Signal::Service(n, event) if self.epoch == n => self.event(event, w, cx),
            _ => return,
        }
        cx.notify()
    }
    fn event(&mut self, e: Event, w: &mut Window, cx: &mut Context<Self>) {
        match e {
            Event::Ready => {
                self.connected = true;
                self.error = None;
                if self.resume.is_none() && !self.offline {
                    self.resume = resume::Resume::local(&self.book.parent).ok();
                    if let Some(state) = self.resume.as_mut() {
                        self.restoring = state.load(&mut self.book, &mut self.split);
                        self.tools.prefs = state.preferences;
                        self.editor
                            .appearance(state.preferences.theme, state.preferences.size + 1);
                        let switching_project =
                            self.restoring.as_ref().is_some_and(|(project, _)| {
                                *project != self.book.parent
                                    && self.book.projects.iter().any(|s| s.id == *project)
                            });
                        if !self.editor.read().text.is_empty() {
                            self.restoring = None
                        } else if !switching_project {
                            self.restore()
                        }
                    }
                }
                self.navigation.record(&self.book.parent, &self.book.active);
                if let Some(link) = &self.link {
                    link.send(json!({"op":"inbox"}));
                }
                if self.restoring.is_some() {
                    self.resume_selection()
                } else if !self.book.active.is_empty() {
                    self.request(json!({"op":"open","id":self.book.active}));
                }
            }
            Event::Failed => {
                self.tools.opening = None;
                self.restoring = None;
                self.error = Some(match self.pending.as_deref() {
                    Some("loginstart") => "无法开始登录，请检查是否有其他登录正在进行",
                    Some("loginanswer" | "logincancel") => "登录步骤已更新，请重新查看",
                    Some("loginsave") => "登录未保存，请检查授权并重试",
                    Some("complete") => "请求未完成，请检查填写内容和授权范围",
                    Some("answer" | "reviewrequest" | "decline") => "请求已更新，请重新查看",
                    Some("files" | "mkdir" | "readfile" | "native" | "findfile" | "newfile") => {
                        "无法访问文件，请检查路径和权限"
                    }
                    Some("startterm" | "attachterm") => "无法连接终端，请检查会话的工作目录",
                    _ => "操作未完成，请重试",
                });
                self.pending = None;
                self.submitted = None
            }
            Event::Done { op } => {
                if self.pending.as_ref() == Some(&op) {
                    self.pending = None;
                    if op == "compact" {
                        self.tools.result = Some("已请求压缩上下文")
                    }
                    if op == "open" || op == "older" {
                        self.reveal_match()
                    }
                    if op == "project" && self.restoring.is_some() {
                        if self
                            .restoring
                            .as_ref()
                            .is_some_and(|(project, _)| project == &self.book.parent)
                        {
                            self.resume_selection()
                        } else {
                            self.restoring = None
                        }
                    }
                    if self.pending.is_none() && self.restoring.is_none() {
                        self.navigation.record(&self.book.parent, &self.book.active);
                    }
                    self.schedule_save(cx);
                }
            }
            Event::Sessions { sessions, parent } => {
                self.book.sessions = sessions;
                let changed = self.book.parent != parent;
                self.book.parent = parent;
                if changed {
                    self.reset_tools();
                }
                if changed
                    && self.book.active.is_empty()
                    && (self.restoring.is_none() || self.editor.read().text.is_empty())
                    && matches!(self.pending.as_deref(), Some("project" | "create"))
                {
                    self.restore();
                }
            }
            Event::Projects { projects } => self.book.projects = projects,
            Event::Archives { sessions } => {
                self.book.archives = sessions;
            }
            Event::Models { models, model } => {
                self.book.models = models;
                self.book.choose(model)
            }
            Event::Model { model } => self.book.choose(Some(model)),
            Event::Selected { id } => {
                if self.pending.as_deref() == Some("archive") {
                    self.navigation.forget(&self.book.active);
                }
                self.reset_tools();
                if self.dock.key == id {
                    self.dock.reload = self.dock.tree.tabs()
                }
                if self
                    .tools
                    .mark
                    .as_ref()
                    .is_some_and(|(target, _)| target != &id)
                    && self.restoring.is_none()
                {
                    self.tools.mark = None
                }
                if self.pending.as_deref() == Some("send") {
                    self.book.edit().draft.clear();
                    let files = std::mem::take(&mut self.book.edit().attachments);
                    self.book.active = id;
                    self.book.edit().attachments = files;
                } else {
                    self.remember();
                    self.book.active = id;
                    self.restore();
                }
                self.sheet = Panel::None;
                self.history = ScrollHandle::new();
                self.history.scroll_to_bottom();
                self.preview = ScrollHandle::new();
                self.focus(w, cx)
            }
            Event::Sent { id } => {
                if id == self.book.active && self.submitted.is_some() {
                    self.book.edit().attachments.clear();
                }
                if id == self.book.active
                    && self
                        .submitted
                        .take()
                        .is_some_and(|sent| self.editor.read().text == sent)
                {
                    self.editor.replace("", (0, 0));
                    self.changed();
                    self.book.edit().draft.clear();
                    self.save();
                }
                self.history.scroll_to_bottom();
            }
            Event::Older { id, rows, before } => {
                self.book.pages.entry(id).or_default().prepend(rows, before)
            }
            Event::View {
                queued,
                id,
                rows,
                busy,
                fragment,
                before,
            } => {
                let active = self.book.active == id;
                let session = self.book.pages.entry(id).or_default();
                let follow = self.history.max_offset().y + self.history.offset().y < px(40.);
                let last = session.page.as_ref().map(|r| r.source.clone());
                session.queued = queued;
                session.merge(rows, busy, fragment, before);
                if active && follow {
                    self.history.scroll_to_bottom()
                }
                if active && session.page.as_ref().map(|r| &r.source) != last.as_ref() {
                    self.preview = ScrollHandle::new();
                }
            }
        }
    }
    fn option_count(&self) -> usize {
        match self.sheet {
            Panel::Models => self.book.models.len(),
            Panel::Thinking => self.book.selected.as_ref().map_or(0, |m| m.levels.len()),
            Panel::Projects => self.book.projects.len() + 2,
            _ => 0,
        }
    }
    fn selected_option(&self) -> usize {
        let selected = self.book.selected.as_ref();
        match self.sheet {
            Panel::Models => self
                .book
                .models
                .iter()
                .position(|m| {
                    selected.is_some_and(|s| s.model == m.model && s.provider == m.provider)
                })
                .unwrap_or(0),
            Panel::Thinking => selected
                .and_then(|m| m.levels.iter().position(|l| *l == m.thinking))
                .unwrap_or(0),
            Panel::Projects => self
                .book
                .projects
                .iter()
                .position(|x| x.id == self.book.parent)
                .map_or(1, |i| i + 2),
            _ => 0,
        }
    }
    fn focus_option(&self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.options.get(index) {
            w.focus(handle, cx);
            self.option_scroll.scroll_to_item(index);
        }
    }
    fn visit(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        if self.tools.page != page {
            self.drop_login();
            self.tools.form = None;
            self.tools.result = None;
        }
        self.cancel_drag();
        self.sheet = Panel::None;
        self.tools.page = page;
        if self.tools.pane == Pane::Search {
            self.tools.pane = self.dock.page(self.dock.tree.focus);
        }
        if page == Page::Coding {
            self.tools.previous.clear();
            if self.dock.folded {
                self.focus(w, cx)
            } else {
                self.select_tab(self.dock.tree.focus, w, cx)
            }
        } else {
            w.focus(&self.keys, cx);
            match page {
                Page::Inbox => self.request(json!({"op":"inbox"})),
                Page::Providers => self.request(json!({"op":"providers"})),
                _ => {}
            }
        }
        cx.notify()
    }
    fn act(&mut self, intent: Intent, w: &mut Window, cx: &mut Context<Self>) {
        if self.editor.marked()
            || (self.surface.focused() && self.surface.marked())
            || self
                .consoles
                .values()
                .any(|t| t.surface.focused() && t.surface.marked())
        {
            return;
        }
        let id = self.book.active.clone();
        let page = self.tools.page;
        if matches!(
            intent,
            Intent::Open(_)
                | Intent::Project(_)
                | Intent::New
                | Intent::Focus
                | Intent::Show(_)
                | Intent::Results
                | Intent::Create
                | Intent::Tool(
                    Action::Go(
                        Pane::Files | Pane::Terminals | Pane::Changes | Pane::History | Pane::Home
                    ) | Action::Term(..)
                        | Action::Jump(_)
                )
        ) {
            self.tools.forward = None;
            if page != Page::Coding {
                self.visit(Page::Coding, w, cx);
            }
        }
        match intent {
            Intent::Page(target) => {
                self.tools.forward = None;
                if target == page && matches!(target, Page::Inbox | Page::Settings) {
                    self.visit(Page::Coding, w, cx)
                } else if target != page {
                    self.tools.previous.push(page);
                    self.visit(target, w, cx)
                }
            }
            Intent::Navigate(true) if self.tools.forward.is_some() => {
                let next = self.tools.forward.take().unwrap();
                self.tools.previous.push(page);
                self.visit(next, w, cx)
            }
            Intent::Close | Intent::Navigate(false)
                if page != Page::Coding
                    && self.sheet == Panel::None
                    && self.tools.pane != Pane::Search =>
            {
                self.tools.forward = Some(page);
                let target = self.tools.previous.pop().unwrap_or_default();
                self.visit(target, w, cx)
            }
            Intent::Layout(edit) => self.edit_layout(edit, w, cx),
            Intent::Close if self.dock.drag.is_some() || self.dock.menu.is_some() => {
                self.edit_layout(Edit::Cancel, w, cx)
            }
            Intent::Results if self.dock.folded => {
                self.dock.folded = false;
                self.edit_layout(Edit::Select(self.dock.tree.focus), w, cx)
            }
            Intent::Results
                if self
                    .dock
                    .tree
                    .tabs()
                    .iter()
                    .any(|t| !matches!(t, Tab::Chat | Tab::Result)) =>
            {
                self.dock.folded = true;
                self.tools.pane = Pane::None;
                self.focus(w, cx)
            }
            Intent::Close
                if self.sheet == Panel::None
                    && self.tools.pane != Pane::Search
                    && !self.dock.folded
                    && self.dock.tree.focus != Tab::Chat =>
            {
                self.edit_layout(Edit::Close(self.dock.tree.focus), w, cx)
            }
            Intent::Tool(action) => self.tool(action, w, cx),
            Intent::Quote(text) => {
                let quote = text
                    .lines()
                    .map(|l| format!("> {l}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                self.editor.insert(&format!("{quote}\n\n"));
                self.focus(w, cx);
            }
            Intent::Navigate(forward) => {
                if self.pending.is_none()
                    && self.connected
                    && let Some((project, target)) = self.navigation.step(forward)
                {
                    self.dismiss_tools();
                    if project != self.book.parent {
                        self.remember();
                        self.restoring = Some((project.clone(), target));
                        self.request(json!({"op":"project","id":project}));
                    } else {
                        self.act(Intent::Open(target), w, cx)
                    }
                }
            }
            Intent::ArchiveList => {
                self.archived = !self.archived;
                if self.archived {
                    self.request(json!({"op":"archives"}))
                }
            }
            Intent::Panel(Panel::History) if w.viewport_size().width >= px(840.) => {
                self.tools.prefs.collapsed = !self.tools.prefs.collapsed;
                self.sheet = Panel::None;
                self.save_appearance(cx);
                self.focus(w, cx)
            }
            Intent::Create => {
                self.sheet = Panel::None;
                self.focus(w, cx);
                self.editor.pick_project()
            }
            Intent::Retry => {
                // Keep the live draft in the editor even if reconnect fails again.
                if self.resume.is_some() && self.restoring.is_none() {
                    self.save();
                    self.restoring = Some((self.book.parent.clone(), self.book.active.clone()));
                }
                self.connect()
            }
            Intent::Focus => {
                self.dismiss_tools();
                self.dock.tree.zoom = false;
                self.dock.tree.activate(Tab::Chat);
                self.sheet = Panel::None;
                self.focus(w, cx)
            }
            Intent::New => {
                self.dock.tree.activate(Tab::Chat);
                self.dismiss_tools();
                if id.is_empty() {
                    self.sheet = Panel::None;
                    self.focus(w, cx)
                } else {
                    self.request(json!({"op":"open","id":""}))
                }
            }
            Intent::Panel(panel) => {
                self.sheet = if self.sheet == panel {
                    Panel::None
                } else {
                    panel
                };
                if self.sheet == Panel::None {
                    self.focus(w, cx)
                }
                if matches!(
                    self.sheet,
                    Panel::Models | Panel::Thinking | Panel::Projects
                ) {
                    self.option_scroll = ScrollHandle::new();
                    self.options = (0..self.option_count())
                        .map(|_| cx.focus_handle())
                        .collect();
                    self.focus_option(self.selected_option(), w, cx);
                }
            }
            Intent::Open(target) => {
                self.dismiss_tools();
                self.sheet = Panel::None;
                if id != target {
                    self.request(json!({"op":"open","id":target}))
                }
                self.focus(w, cx)
            }
            Intent::Project(project) => {
                self.dismiss_tools();
                self.sheet = Panel::None;
                self.remember();
                self.request(json!({"op":"project","id":project}));
                self.focus(w, cx);
            }
            Intent::Archive(target, archive) => {
                self.request(json!({"op":if archive{"archive"}else{"restore"},"id":target}));
                self.sheet = Panel::None;
                self.archived = false;
            }
            Intent::More => {
                if let Some(before) = self.book.edit().before {
                    self.request(json!({"op":"older","before":before,"id":id}))
                }
            }
            Intent::Show(page) => {
                self.dock.result = false;
                self.dismiss_tools();
                self.book.edit().show(page);
                self.sheet = Panel::None;
                self.preview = ScrollHandle::new();
                self.focus(w, cx)
            }
            Intent::Results => {
                self.dismiss_tools();
                let page = self.book.edit();
                if page.visible {
                    page.close()
                } else if let Some(result) = page
                    .page
                    .clone()
                    .or_else(|| page.rows.iter().rev().find_map(|r| r.page(true)))
                {
                    page.show(result)
                }
                self.sheet = Panel::None;
                self.focus(w, cx)
            }
            Intent::Pin => {
                let page = self.book.edit();
                page.pinned = !page.pinned;
                self.focus(w, cx);
            }
            Intent::Close => {
                if self.sheet != Panel::None {
                    self.sheet = Panel::None
                } else if self.tools.pane != Pane::None {
                    self.dismiss_tools();
                } else {
                    self.book.edit().close()
                }
                self.focus(w, cx)
            }
            Intent::Insert(text) => {
                self.editor.insert(&text);
                self.focus(w, cx)
            }
            Intent::Copy(text) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                let at = Instant::now();
                self.copied = Some(at);
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1300))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if this.copied == Some(at) {
                            this.copied = None;
                            cx.notify()
                        }
                    });
                })
                .detach();
                self.focus(w, cx);
            }
            Intent::Save => {
                if let Some(p) = self.book.current().and_then(|s| s.page.as_ref()) {
                    self.editor.save(&p.body)
                }
            }
            Intent::Attach if self.pending.is_none() => self.editor.choose_files(),
            Intent::Attach => {}
            Intent::RemoveFile(path) => {
                if self.pending.is_none() {
                    self.book.edit().attachments.retain(|p| p != &path)
                }
            }
            Intent::InsertText => self.editor.attach(),
            Intent::Take(item) => self.request(json!({"op":"take","id":id,"item":item})),
            Intent::Withdraw(item) => self.request(json!({"op":"withdraw","id":id,"item":item})),
            Intent::Choose(m) => {
                if id.is_empty() {
                    self.book.selected = Some(m)
                } else {
                    self.request(json!({"op":"choose","id":id,"model":m}))
                }
                self.sheet = Panel::None;
                self.focus(w, cx)
            }
            Intent::Send | Intent::Queue(_) => {
                if self.pending.is_some() || !self.connected || self.offline {
                    return;
                }
                let text = self.editor.read().text;
                let files = self.book.edit().attachments.clone();
                if self.book.edit().busy && matches!(intent, Intent::Send) {
                    self.request(json!({"op":"stop","id":id}));
                } else if !text.trim().is_empty() || !files.is_empty() {
                    if self.book.selected.is_none() {
                        self.error = Some("请先选择模型");
                        cx.notify();
                        return;
                    }
                    self.tools.mark = None;
                    self.dock.tree.activate(Tab::Chat);
                    self.submitted = Some(text.clone());
                    if !self.book.edit().busy {
                        self.book.edit().new_turn();
                    }
                    self.sheet = Panel::None;
                    self.request(
                        json!({"op":"send","id":id,"text":text,"paths":files,"mode":if matches!(intent,Intent::Queue(true)){"steer"}else{"followUp"},"model":self.book.selected}),
                    );
                }
                self.focus(w, cx)
            }
        }
        cx.notify()
    }
}
impl Drop for Desk {
    fn drop(&mut self) {
        self.save()
    }
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let narrow = args.last().is_some_and(|s| s == "--narrow");
    let test = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => false,
        ["--self-test"] | ["--self-test", "--narrow"] => true,
        _ => std::process::exit(2),
    };
    gpui_platform::application().run(move |cx: &mut App| {
        if test {
            let fonts = cx.text_system();
            let id = fonts.resolve_font(&gpui::font("PingFang SC"));
            assert!(fonts.advance(id, px(14.), '中').unwrap().width > px(0.));
        }
        menus(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(
            None,
            size(px(if narrow { 460. } else { 1100. }), px(720.)),
            cx,
        );
        cx.open_window(
            WindowOptions {
                titlebar: Some(gpui::TitlebarOptions {
                    appears_transparent: true,
                    traffic_light_position: Some(gpui::point(px(16.), px(17.))),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(460.), px(320.))),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| Desk::new(test, window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
