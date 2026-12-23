//! Layout follows the coding app's rail and shared conversation column.
#[derive(Default)]
pub struct Navigation {
    visits: Vec<(String, String)>,
    index: usize,
}
impl Navigation {
    pub fn record(&mut self, project: &str, session: &str) {
        if project.is_empty() {
            return;
        }
        if self
            .visits
            .get(self.index)
            .is_some_and(|(p, s)| p == project && s == session)
        {
            return;
        }
        self.visits.truncate(self.index + 1);
        self.visits.push((project.into(), session.into()));
        self.index = self.visits.len() - 1;
    }
    pub fn can(&self, forward: bool) -> bool {
        if forward {
            self.index + 1 < self.visits.len()
        } else {
            self.index > 0
        }
    }
    pub fn step(&mut self, forward: bool) -> Option<(String, String)> {
        if !self.can(forward) {
            return None;
        }
        if forward {
            self.index += 1
        } else {
            self.index -= 1
        }
        self.visits.get(self.index).cloned()
    }
    pub fn forget(&mut self, id: &str) {
        let current = self.visits.get(self.index).cloned();
        self.visits.retain(|(_, s)| s != id);
        self.index = self
            .visits
            .iter()
            .position(|v| Some(v) == current.as_ref())
            .unwrap_or(self.visits.len().saturating_sub(1));
    }
}
pub fn inset(width: f32) -> f32 {
    ((width - 800.) / 2.).max(if width < 640. { 12. } else { 16. })
}
pub fn start_offset(height: f32) -> f32 {
    (height * 0.40 - 192.).max(24.)
}
pub fn rail_width(ideal: f32, window: f32, split: bool) -> f32 {
    let cap = (window - 840.).max(0.);
    if split && cap < 192. {
        return if cap >= 48. { 48. } else { 0. };
    }
    ideal.clamp(192., if split { cap.min(420.) } else { 420. })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation_keeps_project_and_discards_forward_branch() {
        let mut n = Navigation::default();
        n.record("a", "");
        n.record("a", "1");
        n.record("a", "1");
        n.record("b", "2");
        assert_eq!(n.step(false), Some(("a".into(), "1".into())));
        assert_eq!(n.step(true), Some(("b".into(), "2".into())));
        n.step(false);
        n.record("a", "3");
        assert!(!n.can(true));
        n.forget("1");
        assert_eq!(n.step(false), Some(("a".into(), "".into())));
        assert!(n.step(false).is_none());
    }
    #[test]
    fn reference_and_compact_layouts() {
        assert_eq!(rail_width(240., 1409., false), 240.);
        assert_eq!(inset(1409. - 240.), 184.5);
        assert!((start_offset(788.) + 192. - 315.2).abs() < 0.01);
        assert_eq!(rail_width(240., 980., true), 48.);
        assert_eq!(rail_width(240., 840., true), 0.);
        assert_eq!(inset(460.), 12.);
    }
}
