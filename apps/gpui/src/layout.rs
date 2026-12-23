//! A split owns its two children. Groups own the order and selection of their tabs.
//! Only commit an edit after both source and destination have been resolved.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Tab {
    #[default]
    Chat,
    Files,
    Terminal,
    Changes,
    History,
    Settings,
    Inbox,
    Result,
    Tools,
    Document(u32),
    Console(u32),
}
impl Tab {
    pub fn name(self) -> &'static str {
        match self {
            Self::Chat => "聊天",
            Self::Files => "文件",
            Self::Terminal => "终端",
            Self::Console(_) => "终端",
            Self::Changes => "变更",
            Self::History => "分支",
            Self::Settings => "设置",
            Self::Inbox => "收件箱",
            Self::Result => "产物",
            Self::Tools => "内容",
            Self::Document(_) => "预览",
        }
    }
    pub fn temporary(self) -> bool {
        matches!(
            self,
            Self::Document(_) | Self::Console(_) | Self::Result | Self::Tools
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
    Center,
    Before(usize),
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Node {
    Group {
        tabs: Vec<Tab>,
        active: Tab,
    },
    Split {
        vertical: bool,
        ratio: f32,
        a: Box<Node>,
        b: Box<Node>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Layout {
    pub root: Node,
    pub focus: Tab,
    #[serde(skip)]
    pub zoom: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
#[derive(Clone, Debug)]
pub struct Group {
    pub bounds: Rect,
    pub tabs: Vec<Tab>,
    pub active: Tab,
}
#[derive(Clone, Debug)]
pub struct Handle {
    pub path: Vec<bool>,
    pub area: Rect,
    pub bounds: Rect,
    pub vertical: bool,
    pub ratio: f32,
}
#[derive(Default)]
pub struct Plan {
    pub groups: Vec<Group>,
    pub handles: Vec<Handle>,
}
pub const BAR: f32 = 34.;
pub const GAP: f32 = 6.;
impl Rect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn parts(self, vertical: bool, ratio: f32) -> (Self, Self, Self) {
        let mut a = self;
        let mut b = self;
        let mut line = self;
        if vertical {
            a.h = ((self.h - GAP).max(0.) * ratio).round();
            line.y += a.h;
            line.h = GAP;
            b.y = line.y + GAP;
            b.h = (self.h - a.h - GAP).max(0.);
        } else {
            a.w = ((self.w - GAP).max(0.) * ratio).round();
            line.x += a.w;
            line.w = GAP;
            b.x = line.x + GAP;
            b.w = (self.w - a.w - GAP).max(0.);
        }
        (a, b, line)
    }
}
impl Group {
    pub fn slot(&self) -> f32 {
        ((self.bounds.w - 64.).max(1.) / self.tabs.len().max(1) as f32).min(
            match self.tabs.as_slice() {
                [Tab::Chat] => 74.,
                [Tab::Console(_) | Tab::Terminal] => 104.,
                _ => 134.,
            },
        )
    }
    pub fn target(&self, x: f32, y: f32) -> Edge {
        let r = self.bounds;
        if y < r.y + BAR {
            return Edge::Before((((x - r.x) / self.slot() + 0.5) as usize).min(self.tabs.len()));
        }
        let u = (x - r.x) / r.w;
        let v = (y - r.y - BAR) / (r.h - BAR).max(1.);
        let mut best = (Edge::Center, 0.25);
        for (edge, d) in [
            (Edge::Left, u),
            (Edge::Right, 1. - u),
            (Edge::Top, v),
            (Edge::Bottom, 1. - v),
        ] {
            if d < best.1 {
                best = (edge, d)
            }
        }
        best.0
    }
    pub fn highlight(&self, edge: Edge) -> Rect {
        let mut r = self.bounds;
        if let Edge::Before(i) = edge {
            return Rect {
                x: r.x + i as f32 * self.slot(),
                y: r.y,
                w: 3.,
                h: BAR,
            };
        }
        r.y += BAR;
        r.h = (r.h - BAR).max(1.);
        match edge {
            Edge::Left => r.w *= 0.5,
            Edge::Right => {
                r.w *= 0.5;
                r.x += r.w
            }
            Edge::Top => r.h *= 0.5,
            Edge::Bottom => {
                r.h *= 0.5;
                r.y += r.h
            }
            _ => {}
        }
        r
    }
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            root: Node::one(Tab::Chat),
            focus: Tab::Chat,
            zoom: false,
        }
    }
}
impl Node {
    fn one(tab: Tab) -> Self {
        Self::Group {
            tabs: vec![tab],
            active: tab,
        }
    }
    fn has(&self, tab: Tab) -> bool {
        match self {
            Self::Group { tabs, .. } => tabs.contains(&tab),
            Self::Split { a, b, .. } => a.has(tab) || b.has(tab),
        }
    }
    fn group(&mut self, tab: Tab) -> Option<&mut Self> {
        match self {
            Self::Group { .. } => self.has(tab).then_some(self),
            Self::Split { a, b, .. } => a.group(tab).or_else(|| b.group(tab)),
        }
    }
    fn remove(self, tab: Tab) -> Option<Self> {
        match self {
            Self::Group {
                mut tabs,
                mut active,
            } => {
                if let Some(i) = tabs.iter().position(|t| *t == tab) {
                    tabs.remove(i);
                    if active == tab {
                        active = *tabs.get(i).or_else(|| tabs.last())?
                    }
                }
                Some(Self::Group { tabs, active })
            }
            Self::Split {
                vertical,
                ratio,
                a,
                b,
            } => match (a.remove(tab), b.remove(tab)) {
                (Some(a), Some(b)) => Some(Self::Split {
                    vertical,
                    ratio,
                    a: Box::new(a),
                    b: Box::new(b),
                }),
                (a, b) => a.or(b),
            },
        }
    }
    fn minimum(&self, height: bool) -> f32 {
        match self {
            Self::Group { .. } => {
                if height {
                    178.
                } else {
                    268.
                }
            }
            Self::Split { vertical, a, b, .. } => {
                let (first, second) = (a.minimum(height), b.minimum(height));
                if height == *vertical {
                    first + GAP + second
                } else {
                    first.max(second)
                }
            }
        }
    }
    fn arrange(&self, r: Rect, plan: &mut Plan, path: &mut Vec<bool>, motion: f32) {
        match self {
            Self::Group { tabs, active } => plan.groups.push(Group {
                bounds: r,
                tabs: tabs.clone(),
                active: *active,
            }),
            Self::Split {
                vertical,
                ratio,
                a,
                b,
            } => {
                let span = if *vertical { r.h } else { r.w } - GAP;
                let (lo, hi) = (a.minimum(*vertical), span - b.minimum(*vertical));
                let fitted = if lo <= hi {
                    (span * ratio).clamp(lo, hi) / span
                } else {
                    *ratio
                };
                let share = if path.is_empty() && motion < 1. {
                    if a.has(Tab::Chat) {
                        1. - (1. - fitted) * motion
                    } else {
                        fitted * motion
                    }
                } else {
                    fitted
                };
                let (left, right, line) = r.parts(*vertical, share);
                plan.handles.push(Handle {
                    path: path.clone(),
                    area: r,
                    bounds: line,
                    vertical: *vertical,
                    ratio: *ratio,
                });
                path.push(false);
                a.arrange(left, plan, path, motion);
                path.pop();
                path.push(true);
                b.arrange(right, plan, path, motion);
                path.pop();
            }
        }
    }
}
impl Layout {
    pub fn has(&self, tab: Tab) -> bool {
        self.root.has(tab)
    }
    pub fn tabs(&self) -> Vec<Tab> {
        self.groups().into_iter().flat_map(|g| g.tabs).collect()
    }
    pub fn groups(&self) -> Vec<Group> {
        self.arrange(
            Rect {
                x: 0.,
                y: 0.,
                w: 4096.,
                h: 4096.,
            },
            1.,
        )
        .groups
    }
    pub fn split(&self) -> bool {
        matches!(self.root, Node::Split { .. })
    }
    fn arrange(&self, bounds: Rect, motion: f32) -> Plan {
        let mut p = Plan::default();
        self.root.arrange(bounds, &mut p, &mut Vec::new(), motion);
        p
    }
    pub fn plan(&self, bounds: Rect, compact: bool, motion: f32) -> Plan {
        let p = self.arrange(bounds, motion);
        if compact || self.zoom {
            let mut tabs = vec![];
            for g in &p.groups {
                if compact || g.tabs.contains(&self.focus) {
                    tabs.extend_from_slice(&g.tabs)
                }
            }
            return Plan {
                groups: vec![Group {
                    tabs,
                    active: self.focus,
                    bounds,
                }],
                handles: vec![],
            };
        }
        p
    }
    pub fn activate(&mut self, tab: Tab) {
        if let Some(Node::Group { active, .. }) = self.root.group(tab) {
            *active = tab;
            self.focus = tab
        }
    }
    pub fn close(&mut self, tab: Tab) {
        if tab == Tab::Chat || !self.has(tab) {
            return;
        }
        let peer = self
            .groups()
            .into_iter()
            .find(|g| g.tabs.contains(&tab))
            .and_then(|g| g.tabs.into_iter().find(|t| *t != tab));
        self.root = self.root.clone().remove(tab).expect("chat remains");
        if self.focus == tab {
            let next = peer
                .and_then(|t| {
                    self.groups()
                        .iter()
                        .find(|g| g.tabs.contains(&t))
                        .map(|g| g.active)
                })
                .unwrap_or(Tab::Chat);
            self.activate(next);
        }
        if !self.split() {
            self.zoom = false
        }
    }
    pub fn open(&mut self, tab: Tab, anchor: Option<Tab>, ratio: f32) {
        if self.has(tab) {
            self.activate(tab);
            return;
        }
        let peer = anchor.or_else(|| {
            self.groups()
                .into_iter()
                .find(|g| !g.tabs.contains(&Tab::Chat))
                .map(|g| g.active)
        });
        if let Some(target) = peer
            && let Some(Node::Group { tabs, .. }) = self.root.group(target)
        {
            tabs.push(tab)
        } else {
            self.root = Node::Split {
                vertical: false,
                ratio: (1. - ratio).clamp(0.1, 0.9),
                a: Box::new(self.root.clone()),
                b: Box::new(Node::one(tab)),
            }
        }
        self.zoom = false;
        self.activate(tab)
    }
    pub fn relocate(&mut self, tab: Tab, target: Tab, edge: Edge) -> bool {
        let Some(g) = self.groups().into_iter().find(|g| g.tabs.contains(&target)) else {
            return false;
        };
        if !self.has(tab) {
            return false;
        }
        let Some(anchor) = g.tabs.iter().find(|t| **t != tab).copied() else {
            return false;
        };
        let mut root = self.root.clone().remove(tab).expect("destination exists");
        let Some(node) = root.group(anchor) else {
            return false;
        };
        match edge {
            Edge::Before(_) | Edge::Center => {
                let Node::Group { tabs, .. } = node else {
                    return false;
                };
                let at = if let Edge::Before(i) = edge {
                    g.tabs.iter().take(i).filter(|t| **t != tab).count()
                } else {
                    tabs.len()
                };
                tabs.insert(at.min(tabs.len()), tab);
            }
            _ => {
                let mut a = node.clone();
                let mut b = Node::one(tab);
                if matches!(edge, Edge::Top | Edge::Left) {
                    std::mem::swap(&mut a, &mut b)
                }
                *node = Node::Split {
                    vertical: matches!(edge, Edge::Top | Edge::Bottom),
                    ratio: 0.5,
                    a: Box::new(a),
                    b: Box::new(b),
                }
            }
        }
        self.root = root;
        self.zoom = false;
        self.activate(tab);
        true
    }
    pub fn resize(&mut self, path: &[bool], value: f32) {
        let mut node = &mut self.root;
        for next in path {
            let Node::Split { a, b, .. } = node else {
                return;
            };
            node = if *next { b } else { a };
        }
        if let Node::Split { ratio, .. } = node
            && value.is_finite()
        {
            *ratio = value.clamp(0.1, 0.9)
        }
    }
    pub fn saved(&self) -> Self {
        let mut s = self.clone();
        s.zoom = false;
        for tab in self.tabs() {
            if tab.temporary() {
                s.close(tab)
            }
        }
        s
    }
    pub fn valid(&self) -> bool {
        let groups = self.groups();
        let tabs = self.tabs();
        self.has(Tab::Chat)
            && groups.iter().any(|g| g.active == self.focus)
            && groups.iter().all(|g| g.tabs.contains(&g.active))
            && tabs.iter().enumerate().all(|(i, t)| !tabs[..i].contains(t))
    }
}
#[cfg(test)]
mod tests {
    use super::{Edge::*, Tab::*, *};
    #[test]
    fn three_columns_share_space_before_falling_back_to_tabs() {
        let mut d = Layout::default();
        d.open(Settings, None, 0.5);
        d.open(Inbox, None, 0.5);
        d.relocate(Inbox, Chat, Right);
        let p = d.plan(
            Rect {
                w: 860.,
                h: 660.,
                ..Default::default()
            },
            false,
            1.,
        );
        assert_eq!(p.groups.len(), 3);
        assert!(p.groups.iter().all(|g| g.bounds.w >= 268.));
        assert_eq!(
            p.groups.iter().map(|g| g.bounds.w).sum::<f32>() + 2. * GAP,
            860.
        );
    }
    fn sample() -> Layout {
        let mut d = Layout::default();
        d.open(Files, None, 0.45);
        d.open(Terminal, None, 0.45);
        d.open(Changes, None, 0.45);
        d
    }
    #[test]
    fn reorder_split_merge_and_last_close() {
        let mut d = sample();
        assert!(d.relocate(Changes, Files, Before(0)));
        assert_eq!(d.groups()[1].tabs, [Changes, Files, Terminal]);
        assert!(d.relocate(Terminal, Files, Bottom));
        assert_eq!(d.groups().len(), 3);
        assert!(d.relocate(Files, Chat, Center));
        assert_eq!(d.groups()[0].tabs, [Chat, Files]);
        d.close(Chat);
        d.close(Changes);
        d.close(Terminal);
        assert!(!d.split());
        d.close(Files);
        assert_eq!(d, Layout::default());
    }
    #[test]
    fn quarter_edges_and_header_midpoints() {
        let g = Group {
            bounds: Rect {
                x: 20.,
                y: 10.,
                w: 400.,
                h: 434.,
            },
            active: Chat,
            tabs: vec![Chat, Files],
        };
        for (x, y, e) in [
            (30., 12., Before(0)),
            (110., 13., Before(1)),
            (418., 15., Before(2)),
            (21., 190., Left),
            (399., 180., Right),
            (150., 45., Top),
            (140., 440., Bottom),
            (120., 144., Center),
        ] {
            assert_eq!(g.target(x, y), e);
        }
    }
    #[test]
    fn close_preserves_layout_and_never_duplicates_a_pane() {
        let mut d = sample();
        for i in 0..300 {
            let tabs = d.tabs();
            let from = tabs[i % 4];
            let to = tabs[(i * 3 + 1) % 4];
            d.relocate(
                from,
                to,
                [Left, Right, Top, Bottom, Center, Before(1)][i % 6],
            );
            assert!(d.valid());
            assert_eq!(d.tabs().len(), 4);
        }
        let old = d.clone();
        assert!(!d.relocate(Inbox, Chat, Center));
        assert_eq!(old, d);
    }
    #[test]
    fn zoom_and_compact_never_change_tree() {
        let mut d = sample();
        let full = d.clone();
        d.zoom = true;
        let r = Rect {
            x: 0.,
            y: 0.,
            w: 980.,
            h: 660.,
        };
        assert_eq!(d.plan(r, false, 1.).groups.len(), 1);
        assert_eq!(d.plan(r, true, 1.).groups[0].tabs.len(), 4);
        d.zoom = false;
        assert_eq!(d, full);
        d.open(Document(1), None, 0.5);
        d.open(Result, None, 0.5);
        let restore: Layout =
            serde_json::from_str(&serde_json::to_string(&d.saved()).unwrap()).unwrap();
        assert!(!restore.has(Document(1)) && !restore.has(Result));
        assert!(restore.valid());
    }
    #[test]
    fn resize_is_local_and_bounded() {
        let mut d = sample();
        d.relocate(Terminal, Files, Bottom);
        d.resize(&[true], 1.);
        d.resize(&[], 0.);
        let p = d.plan(
            Rect {
                x: 0.,
                y: 0.,
                w: 1400.,
                h: 900.,
            },
            false,
            1.,
        );
        assert_eq!(p.handles[0].ratio, 0.1);
        assert_eq!(p.handles[1].ratio, 0.9);
        assert!(p.handles[1].vertical);
        assert!(
            p.groups
                .iter()
                .all(|g| g.bounds.contains(g.bounds.x, g.bounds.y))
        );
        assert!(p.groups[1].highlight(Left).w < p.groups[1].bounds.w);
    }
}
