use super::*;
use amazme_gpui::layout::*;
use std::collections::HashMap;
#[derive(Clone)]
pub enum Edit {
    Artifacts,
    NewItem,
    Select(Tab),
    Close(Tab),
    Keep(Tab),
    Menu(Tab, bool),
    Zoom(Tab),
    Open(Tab, Pane),
    CloseGroup(Tab, bool),
    CloseAll(Tab),
    Split(Tab, Edge),
    Cycle(isize),
    Index(usize),
    Direction(Edge, bool),
    Cancel,
}
#[derive(Clone)]
pub enum Drag {
    Tab {
        tab: Tab,
        x: f32,
        y: f32,
        moved: bool,
    },
    Divider(Handle),
    Rail(usize),
    TermList {
        initial: Option<f32>,
        right: f32,
        max: f32,
    },
}
#[derive(Default)]
pub struct Dock {
    pub tree: Layout,
    pub drag: Option<Drag>,
    pub drop: Option<(Tab, Edge, Rect)>,
    pub menu: Option<(Tab, bool)>,
    pub plan: Plan,
    pub folded: bool,
    pub key: String,
    pub docs: HashMap<u32, tools::Preview>,
    pub pending: Option<u32>,
    pub next: u32,
    pub presented: Pane,
    pub anchor: Option<Tab>,
    pub result: bool,
    pub chord: bool,
    pages: HashMap<Tab, Pane>,
    pub reload: Vec<Tab>,
    closing: Option<Rect>,
    pub init: bool,
}
impl Dock {
    pub fn visible(&self, tab: Tab) -> bool {
        self.plan.groups.iter().any(|g| g.active == tab)
    }
    pub fn title(&self, tab: Tab) -> String {
        if let Tab::Document(id) = tab
            && let Some(file) = self.docs.get(&id)
        {
            return file.name.clone();
        }
        tab.name().into()
    }
    pub fn show(&mut self, tab: Tab, ratio: f32) {
        self.folded = false;
        let anchor = self.anchor.take().filter(|a| self.tree.has(*a));
        let below = matches!(tab, Tab::Terminal | Tab::Console(_))
            && !self.tree.has(tab)
            && !matches!(anchor, Some(Tab::Terminal | Tab::Console(_)));
        if below {
            let first = !self.tree.split();
            self.tree.open(tab, Some(Tab::Chat), ratio);
            if self.tree.relocate(tab, Tab::Chat, Edge::Bottom) && first {
                self.tree.resize(&[], 0.66);
            }
        } else {
            self.tree.open(tab, anchor, ratio);
        }
    }
    pub fn page(&self, tab: Tab) -> Pane {
        match tab {
            Tab::Chat | Tab::Result => Pane::None,
            Tab::Files => Pane::Files,
            Tab::Document(_) => Pane::File,
            Tab::Terminal => Pane::Terminals,
            Tab::Console(_) => Pane::Terminal,
            Tab::Changes => self.pages.get(&tab).copied().unwrap_or(Pane::Changes),
            Tab::History => self.pages.get(&tab).copied().unwrap_or(Pane::History),
            Tab::Settings => self.pages.get(&tab).copied().unwrap_or(Pane::Settings),
            Tab::Inbox => Pane::Inbox,
            Tab::Tools => Pane::Home,
        }
    }
    fn tab(pane: Pane) -> Option<Tab> {
        Some(match pane {
            Pane::Files => Tab::Files,
            Pane::Terminals => Tab::Terminal,
            Pane::Changes | Pane::Patch | Pane::Revisions => Tab::Changes,
            Pane::History | Pane::Agent => Tab::History,
            Pane::Settings | Pane::Providers => Tab::Settings,
            Pane::Inbox => Tab::Inbox,
            Pane::Home => Tab::Tools,
            _ => return None,
        })
    }
    pub fn arrange(&mut self, bounds: Rect, compact: bool, motion: f32) {
        let mut p = self.tree.plan(bounds, compact, motion);
        if self.folded || (!self.tree.split() && self.tree.tabs().len() == 1) {
            let mut area = bounds;
            if motion > 0. {
                if self.closing.is_none() {
                    self.closing = self
                        .plan
                        .groups
                        .iter()
                        .find(|g| g.active == Tab::Chat)
                        .map(|g| g.bounds)
                }
                if let Some(from) = self.closing {
                    area.x += (from.x - bounds.x) * motion;
                    area.y += (from.y - bounds.y) * motion;
                    area.w += (from.w - bounds.w) * motion;
                    area.h += (from.h - bounds.h) * motion;
                }
            }
            p.groups = vec![Group {
                bounds: area,
                tabs: vec![Tab::Chat],
                active: Tab::Chat,
            }];
            p.handles.clear()
        } else if motion >= 0.998
            && p.groups
                .iter()
                .any(|g| g.bounds.w < 268. || g.bounds.h < 178.)
        {
            p = self.tree.plan(bounds, true, 1.);
        }
        if motion == 0. || !p.handles.is_empty() {
            self.closing = None
        }
        self.plan = p;
    }
    pub fn drag_to(&mut self, x: f32, y: f32) {
        match self.drag.as_mut() {
            Some(Drag::Tab {
                tab,
                x: start,
                y: top,
                moved,
            }) => {
                *moved |= (x - *start).abs() + (y - *top).abs() >= 5.;
                self.drop = None;
                if *moved
                    && let Some(group) = self.plan.groups.iter().find(|g| g.bounds.contains(x, y))
                {
                    let edge = group.target(x, y);
                    if group.active != *tab || group.tabs.len() > 1 {
                        self.drop = Some((group.active, edge, group.highlight(edge)))
                    }
                }
            }
            Some(Drag::Divider(handle)) => {
                let r = handle.area;
                let (offset, span, min) = if handle.vertical {
                    (y - r.y, r.h, 178.)
                } else {
                    (x - r.x, r.w, 268.)
                };
                let lower = (min / (span - GAP)).clamp(0.1, 0.5);
                self.tree.resize(
                    &handle.path,
                    ((offset - GAP / 2.) / (span - GAP)).clamp(lower, 1. - lower),
                );
            }
            _ => {}
        }
    }
    pub fn cancel(&mut self) {
        if let Some(Drag::Divider(h)) = self.drag.take() {
            self.tree.resize(&h.path, h.ratio)
        }
        self.drop = None;
        self.menu = None;
    }
}
impl Desk {
    pub fn bands(&self) -> bool {
        !self.book.active.is_empty() || (!self.dock.folded && self.dock.tree.tabs().len() > 1)
    }
    pub fn pane_key(&mut self, key: &gpui::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if !self.keys.is_focused(w) || !std::mem::take(&mut self.dock.chord) {
            return;
        }
        let t = self.dock.tree.focus;
        let k = &key.keystroke;
        let edit = match k.key.as_str() {
            "w" => Edit::Close(t),
            "z" => Edit::Zoom(t),
            "[" => Edit::Cycle(-1),
            "]" => Edit::Cycle(1),
            "-" => Edit::Split(t, Edge::Bottom),
            "\\" => Edit::Split(t, Edge::Right),
            "left" => Edit::Direction(Edge::Left, k.modifiers.shift),
            "right" => Edit::Direction(Edge::Right, k.modifiers.shift),
            "up" => Edit::Direction(Edge::Top, k.modifiers.shift),
            "down" => Edit::Direction(Edge::Bottom, k.modifiers.shift),
            digit => digit
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=9).contains(n))
                .map(|n| Edit::Index(n - 1))
                .unwrap_or(Edit::Cancel),
        };
        cx.stop_propagation();
        if self.dock.folded {
            self.focus(w, cx);
            return;
        }
        if self.dock.visible(Tab::Chat) {
            self.focus(w, cx)
        }
        self.edit_layout(edit, w, cx)
    }
    pub fn save_layout(&mut self) {
        if self.dock.init
            && !self.dock.key.is_empty()
            && let Some(resume) = self.resume.as_mut()
        {
            let saved = self.dock.tree.saved();
            if saved == Layout::default() {
                resume.layouts.remove(&self.dock.key);
            } else {
                resume.layouts.insert(self.dock.key.clone(), saved);
            }
        }
    }
    pub fn sync_layout(&mut self, wide: bool) {
        let key = self.book.key();
        if self.dock.key != key || self.resume.is_some() && !self.dock.init {
            self.save_layout();
            let mut tree = self
                .resume
                .as_ref()
                .and_then(|s| s.layouts.get(&key))
                .cloned()
                .unwrap_or_default();
            // Older builds persisted global destinations in individual session layouts.
            for tab in [Tab::Inbox, Tab::Settings] {
                tree.close(tab)
            }
            self.dock = Dock {
                key,
                reload: tree.tabs(),
                init: self.resume.is_some(),
                tree,
                ..Default::default()
            };
        }
        let visible = self.book.current().is_some_and(|s| s.visible);
        if visible != self.dock.result {
            self.dock.result = visible;
            if visible {
                let previous = self.dock.tree.focus;
                self.dock.show(Tab::Result, self.split.ratio);
                if wide
                    && previous == Tab::Chat
                    && self
                        .dock
                        .tree
                        .groups()
                        .iter()
                        .any(|g| g.active == Tab::Chat)
                {
                    self.dock.tree.focus = Tab::Chat
                }
            } else {
                self.dock.tree.close(Tab::Result)
            }
        }
        if self.tools.pane != self.dock.presented {
            self.dock.presented = self.tools.pane;
            if let Some(tab) = Dock::tab(self.tools.pane) {
                self.dock.pages.insert(tab, self.tools.pane);
                self.dock.show(tab, self.split.ratio)
            } else if self.tools.pane == Pane::File {
                let tab = if let Some((&id, _)) = self
                    .dock
                    .docs
                    .iter()
                    .find(|(_, d)| d.path == self.tools.preview.path)
                {
                    id
                } else if let Some(id) = self.dock.pending {
                    id
                } else {
                    self.dock.next += 1;
                    self.dock.pending = Some(self.dock.next);
                    self.dock.next
                };
                self.dock.docs.insert(tab, self.tools.preview.clone());
                self.dock.show(Tab::Document(tab), self.split.ratio);
            }
        }
    }
    // Hydrate only a restored tab that is on screen. Let the previous service
    // command complete before requesting another tab's data.
    pub fn hydrate_tab(&mut self) {
        if self.pending.is_some() || self.restoring.is_some() || !self.connected || self.offline {
            return;
        }
        let id = self.owner();
        while let Some(i) = self
            .dock
            .reload
            .iter()
            .position(|tab| self.dock.visible(*tab))
        {
            let command = match self.dock.reload.remove(i) {
                Tab::Files => {
                    self.surface.search("搜索文件", "");
                    json!({"op":"files","id":id,"path":"","hidden":self.tools.hidden})
                }
                Tab::History if !self.book.active.is_empty() => json!({"op":"history","id":id}),
                Tab::Changes if !self.book.active.is_empty() => json!({"op":"changes","id":id}),
                Tab::Terminal if !self.book.active.is_empty() => {
                    json!({"op":"terminals","id":id})
                }
                _ => continue,
            };
            self.request(command);
            break;
        }
    }
    pub fn move_drag(&mut self, x: f32, y: f32) {
        if let Some(Drag::TermList { right, max, .. }) = self.dock.drag {
            self.tools.term_width = Some((right - x).clamp(64., max));
        } else if matches!(self.dock.drag, Some(Drag::Rail(_))) {
            self.tools.prefs.rail = x.clamp(192., 420.) as usize
        } else {
            self.dock.drag_to(x, y)
        }
    }
    pub fn cancel_drag(&mut self) {
        if let Some(Drag::TermList { initial, .. }) = self.dock.drag {
            self.tools.term_width = initial;
        }
        if let Some(Drag::Rail(width)) = self.dock.drag {
            self.tools.prefs.rail = width
        }
        self.dock.cancel()
    }
    pub fn finish_drag(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.dock.drag, Some(Drag::Rail(_))) {
            self.save_appearance(cx)
        }
        if let Some(Drag::Tab { tab, moved, .. }) = self.dock.drag.take() {
            if moved {
                if let Some((target, edge, _)) = self.dock.drop.take() {
                    self.dock.tree.relocate(tab, target, edge);
                    if let Tab::Document(id) = tab
                        && self.dock.pending == Some(id)
                    {
                        self.dock.pending = None
                    }
                    self.select_tab(tab, w, cx);
                }
            } else {
                self.select_tab(tab, w, cx)
            }
        }
        self.dock.drop = None;
        self.schedule_save(cx);
        cx.notify()
    }
    pub fn select_tab(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        if !self.dock.tree.has(tab) {
            return;
        }
        self.dock.tree.activate(tab);
        let pane = self.dock.page(tab);
        self.tools.pane = pane;
        self.dock.presented = pane;
        if let Tab::Document(id) = tab
            && let Some(doc) = self.dock.docs.get(&id)
        {
            self.tools.preview = doc.clone()
        }
        if let Tab::Console(key) = tab
            && let Some(t) = self.consoles.get(&key)
        {
            w.focus(&t.surface.view.focus_handle(cx), cx)
        } else if tab == Tab::Files {
            w.focus(&self.surface.view.focus_handle(cx), cx)
        } else if tab == Tab::Chat || tab == Tab::Result {
            self.focus(w, cx)
        } else {
            w.focus(&self.keys, cx)
        }
    }
    fn close_tab(&mut self, tab: Tab) {
        if tab == Tab::Chat {
            return;
        }
        self.dock.reload.retain(|t| *t != tab);
        self.dock.pages.remove(&tab);
        self.dock.tree.close(tab);
        match tab {
            Tab::Settings | Tab::Inbox => {
                if self
                    .tools
                    .login
                    .as_ref()
                    .is_some_and(|s| s.request.is_empty() == (tab == Tab::Settings))
                {
                    self.drop_login();
                }
                if tab == Tab::Inbox {
                    self.tools.form = None
                }
            }
            Tab::Console(key) => self.stop_viewer(key),
            Tab::Result => {
                self.book.edit().close();
                self.dock.result = false;
            }
            Tab::Document(id) => {
                self.dock.docs.remove(&id);
                if self.dock.pending == Some(id) {
                    self.dock.pending = None
                }
            }
            _ => {}
        }
    }
    pub fn edit_layout(&mut self, edit: Edit, w: &mut Window, cx: &mut Context<Self>) {
        use Edit::*;
        self.dock.menu = None;
        match edit {
            NewItem => self.act(Intent::Page(Page::Create), w, cx),
            Artifacts => {
                if !self.dock.tree.has(Tab::Result) {
                    let page = self.book.edit();
                    if let Some(result) = page
                        .page
                        .clone()
                        .or_else(|| page.rows.iter().rev().find_map(|r| r.page(true)))
                    {
                        page.show(result)
                    }
                    self.dock.show(Tab::Result, self.split.ratio);
                }
                self.dock.folded = false;
                self.select_tab(Tab::Result, w, cx);
            }
            Select(t) => self.select_tab(t, w, cx),
            Close(t) => {
                self.close_tab(t);
                self.select_tab(self.dock.tree.focus, w, cx)
            }
            Keep(Tab::Document(id)) if self.dock.pending == Some(id) => self.dock.pending = None,
            Keep(t) | Zoom(t) => {
                self.select_tab(t, w, cx);
                self.dock.tree.zoom = self.dock.tree.split() && !self.dock.tree.zoom
            }
            Menu(t, add) => self.dock.menu = Some((t, add)),
            Cancel => self.cancel_drag(),
            Open(anchor, pane) => {
                if let Some(t) = Dock::tab(pane)
                    && self.dock.tree.has(t)
                {
                    self.select_tab(t, w, cx);
                    self.schedule_save(cx);
                    cx.notify();
                    return;
                }
                if self.pending.is_some() && pane != Pane::Settings {
                    return;
                }
                self.dock.anchor = Some(anchor);
                self.dock.presented = Pane::None;
                self.tool(Action::Go(pane), w, cx)
            }
            CloseAll(t) => {
                if let Some(g) = self
                    .dock
                    .tree
                    .groups()
                    .into_iter()
                    .find(|g| g.tabs.contains(&t))
                {
                    for s in g.tabs {
                        self.close_tab(s)
                    }
                    self.select_tab(self.dock.tree.focus, w, cx)
                }
            }
            CloseGroup(t, after) => {
                if let Some(g) = self.dock.tree.groups().iter().find(|g| g.tabs.contains(&t)) {
                    let mut remove = !after;
                    for &s in &g.tabs {
                        if s == t {
                            remove = true
                        } else if remove {
                            self.close_tab(s)
                        }
                    }
                    self.select_tab(t, w, cx)
                }
            }
            Split(t, edge) => {
                if self.dock.tree.relocate(t, t, edge) {
                    self.select_tab(t, w, cx)
                }
            }
            Index(_) | Cycle(_) => {
                let t = self.dock.tree.focus;
                if let Some(g) = self.dock.plan.groups.iter().find(|g| g.tabs.contains(&t)) {
                    let pos = g.tabs.iter().position(|s| *s == t).unwrap_or(0);
                    let next = match edit {
                        Index(i) => i,
                        Cycle(d) => (pos as isize + d).rem_euclid(g.tabs.len() as isize) as usize,
                        _ => return,
                    };
                    if let Some(&tab) = g.tabs.get(next) {
                        self.select_tab(tab, w, cx)
                    }
                }
            }
            Direction(edge, moving) => {
                let t = self.dock.tree.focus;
                if let Some(from) = self.dock.plan.groups.iter().find(|g| g.active == t) {
                    let r = from.bounds;
                    let (x, y) = match edge {
                        Edge::Left => (r.x - GAP - 1., r.y + r.h / 2.),
                        Edge::Right => (r.x + r.w + GAP + 1., r.y + r.h / 2.),
                        Edge::Top => (r.x + r.w / 2., r.y - GAP - 1.),
                        Edge::Bottom => (r.x + r.w / 2., r.y + r.h + GAP + 1.),
                        _ => return,
                    };
                    if let Some(to) = self
                        .dock
                        .plan
                        .groups
                        .iter()
                        .find(|g| g.bounds.contains(x, y))
                        .map(|g| g.active)
                    {
                        if moving {
                            self.dock.tree.relocate(t, to, Edge::Center);
                            self.select_tab(t, w, cx);
                        } else {
                            self.select_tab(to, w, cx)
                        }
                    }
                }
            }
        }
        self.schedule_save(cx);
        cx.notify()
    }
}
