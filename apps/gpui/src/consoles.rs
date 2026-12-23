//! Each live viewer owns a native surface. Callback routes are never recycled, even across sessions.
use super::*;
pub struct Console {
    pub id: String,
    pub name: String,
    pub folder: String,
    pub surface: surface::Surface,
    pub connected: bool,
    pub ended: bool,
}
impl Desk {
    pub fn tab_title(&self, tab: Tab) -> String {
        if let Tab::Console(k) = tab
            && let Some(t) = self.consoles.get(&k)
        {
            return if self.consoles.len() == 1 {
                "终端".into()
            } else {
                t.name.clone()
            };
        }
        self.dock.title(tab)
    }
    pub fn stop_viewer(&mut self, key: u32) {
        if let Some(t) = self.consoles.remove(&key) {
            t.surface.expose(false, 0);
            if let Some(link) = &self.link {
                link.send(json!({"op":"detach","id":self.book.active,"terminal":t.id}));
            }
        }
    }
    pub fn console_origin(&self) -> (Tab, Pane, bool) {
        (self.dock.tree.focus, self.tools.pane, self.dock.folded)
    }
    pub fn attached(
        &mut self,
        id: String,
        name: String,
        folder: String,
        replaces: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A late response may create a job, but it must never move input away from another tab.
        if let Some(from) = self.tools.opening.take()
            && (self.tools.page != Page::Coding
                || from != self.console_origin()
                || self.sheet != Panel::None)
        {
            if !self.tools.terms.iter().any(|row| row.id == id) {
                self.tools.terms.push(tools::TermRow {
                    ended: false,
                    id: id.clone(),
                    name: if name.is_empty() {
                        format!("终端 {}", self.tools.terms.len() + 1)
                    } else {
                        name
                    },
                })
            }
            if let Some(link) = &self.link {
                link.send(json!({"op":"detach","id":self.book.active,"terminal":id}));
            }
            return;
        }
        if let Some((&k, _)) = self.consoles.iter().find(|(_, t)| t.id == id) {
            let size = self.tools.prefs.terminal;
            let t = &self.consoles[&k];
            t.surface.terminal(k, &t.name, size);
            self.select_tab(Tab::Console(k), w, cx);
            return;
        }
        self.sync_layout(w.viewport_size().width >= px(840.));
        let prior = self.dock.tree.focus;
        self.next_console += 1;
        let key = self.next_console;
        let name = if name.is_empty() {
            self.tools
                .terms
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.name.clone())
                .unwrap_or_else(|| format!("终端 {key}"))
        } else {
            name
        };
        let surface = surface::Surface::new(w, cx);
        Self::reserve(&surface.view);
        surface.terminal(key, &name, self.tools.prefs.terminal);
        if !self.tools.terms.iter().any(|row| row.id == id) {
            self.tools.terms.push(tools::TermRow {
                ended: false,
                id: id.clone(),
                name: name.clone(),
            });
        }
        self.consoles.insert(
            key,
            Console {
                id,
                name,
                folder,
                surface,
                connected: false,
                ended: false,
            },
        );
        let tab = Tab::Console(key);
        self.dock.anchor = Some(prior).filter(|t| matches!(t, Tab::Console(_) | Tab::Terminal));
        self.dock.show(tab, self.split.ratio);
        if prior == Tab::Terminal {
            self.dock.tree.close(prior);
        } else if let Tab::Console(old) = prior {
            if !replaces.is_empty() && self.consoles[&old].id == replaces {
                self.stop_viewer(old);
                self.dock.tree.close(prior);
            } else {
                self.dock.tree.relocate(tab, prior, Edge::Right);
            }
        }
        self.select_tab(tab, w, cx);
        self.schedule_save(cx);
    }
    pub fn terminal_list(
        &mut self,
        items: Vec<tools::TermRow>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut gone = vec![];
        for (&k, t) in &mut self.consoles {
            if let Some(row) = items.iter().find(|i| i.id == t.id) {
                t.name = row.name.clone()
            } else {
                gone.push(k)
            }
        }
        self.tools.terms = items;
        if self.tools.pane == Pane::Terminals
            && self.consoles.is_empty()
            && self.tools.opening.is_none()
            && !self.dock.folded
            && let Some(row) = self
                .tools
                .terms
                .iter()
                .rev()
                .find(|i| !i.ended)
                .or(self.tools.terms.last())
        {
            self.tool(Action::Term("attachterm", row.id.clone()), w, cx)
        }
        let restore = matches!(self.dock.tree.focus,Tab::Console(k) if gone.contains(&k));
        for k in gone {
            self.stop_viewer(k);
            self.dock.tree.close(Tab::Console(k))
        }
        if restore && !self.dock.folded && self.tools.pane != Pane::Search {
            let next = self
                .dock
                .tree
                .groups()
                .into_iter()
                .map(|g| g.active)
                .find(|t| matches!(t, Tab::Console(_)))
                .or_else(|| self.consoles.keys().next().map(|k| Tab::Console(*k)));
            if next.is_none() {
                self.dock.tree.zoom = false
            }
            self.select_tab(next.unwrap_or(Tab::Chat), w, cx)
        }
    }
    pub fn console_input(
        &mut self,
        code: i32,
        text: String,
        _w: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        let k = (code / 32) as u32;
        let Some(t) = self.consoles.get(&k) else {
            return;
        };
        if self.tools.page != Page::Coding
            || !self.dock.visible(Tab::Console(k))
            || self.tools.pane == Pane::Search
        {
            return;
        }
        let kind = code % 32;
        if kind == 14 {
            self.dock.tree.activate(Tab::Console(k));
            self.tools.pane = Pane::Terminal;
            self.dock.presented = Pane::Terminal;
            return;
        }
        let mut cmd = match kind {
            5 => {
                let Some((c, r)) = text.split_once(' ') else {
                    return;
                };
                let (Ok(cols), Ok(rows)) = (c.parse::<usize>(), r.parse::<usize>()) else {
                    return;
                };
                json!({"op":"resize","cols":cols,"rows":rows})
            }
            1 | 2 | 13 if t.connected => {
                json!({"op":match kind{1=>"keys",2=>"paste",_=>"pointer"},"text":text})
            }
            _ => return,
        };
        cmd["id"] = json!(self.book.active);
        cmd["terminal"] = json!(t.id);
        if let Some(link) = &self.link {
            link.send(cmd);
        }
    }
}
