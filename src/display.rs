//! Screen layout and edge routing; independent of Win32, networking and the GUI.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl Rect {
    pub fn valid(self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|n| n.is_finite())
            && self.width >= 1.0
            && self.height >= 1.0
            && self.width <= 1_000_000.0
            && self.height <= 1_000_000.0
            && self.x.abs() <= 100_000_000.0
            && self.y.abs() <= 100_000_000.0
    }
    pub fn right(self) -> f64 {
        self.x + self.width
    }
    pub fn bottom(self) -> f64 {
        self.y + self.height
    }
    pub fn contains(self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn overlap(self, other: Self) -> bool {
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }
    pub fn clamp(self, x: f64, y: f64) -> (f64, f64) {
        (
            x.clamp(self.x, self.right() - 1.0),
            y.clamp(self.y, self.bottom() - 1.0),
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Screen {
    pub owner: String,
    pub id: String,
    pub physical: Rect,
    pub area: Rect,
    pub primary: bool,
}
impl Screen {
    pub fn key(&self) -> String {
        format!("{}|{}", self.owner, self.id)
    }
    pub fn to_world(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.area.x + (x - self.physical.x) * self.area.width / self.physical.width,
            self.area.y + (y - self.physical.y) * self.area.height / self.physical.height,
        )
    }
    pub fn to_physical(&self, x: f64, y: f64) -> (i32, i32) {
        let (x, y) = self.area.clamp(x, y);
        (
            (self.physical.x + (x - self.area.x) * self.physical.width / self.area.width).round()
                as i32,
            (self.physical.y + (y - self.area.y) * self.physical.height / self.area.height).round()
                as i32,
        )
    }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Layout {
    pub screens: Vec<Screen>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}
#[derive(Clone, Debug)]
pub struct Crossing {
    pub screen: usize,
    pub x: f64,
    pub y: f64,
}

impl Layout {
    pub fn validate(&self) -> Result<(), String> {
        let mut keys = std::collections::HashSet::new();
        for screen in &self.screens {
            if screen.owner.is_empty()
                || screen.id.is_empty()
                || !screen.physical.valid()
                || !screen.area.valid()
                || !keys.insert(screen.key())
            {
                return Err("Некорректная или повторная геометрия экрана".into());
            }
        }
        Ok(())
    }
    pub fn physical_screen(&self, owner: &str, x: f64, y: f64) -> Option<usize> {
        self.screens
            .iter()
            .position(|s| s.owner == owner && s.physical.contains(x, y))
    }
    /// Merge fresh monitor geometry without discarding user positions or imposing a screen count.
    pub fn update_owner(&mut self, owner: &str, monitors: Vec<Screen>) -> Result<(), String> {
        let proposed = Self {
            screens: monitors.clone(),
        };
        proposed.validate()?;
        if monitors.iter().any(|s| s.owner != owner) {
            return Err("Неверный владелец экрана".into());
        }
        let mut fresh: std::collections::HashMap<_, _> =
            monitors.into_iter().map(|s| (s.id.clone(), s)).collect();
        self.screens.retain_mut(|screen| {
            if screen.owner != owner {
                return true;
            }
            if let Some(new) = fresh.remove(&screen.id) {
                *screen = new;
                true
            } else {
                false
            }
        });
        let mut added: Vec<_> = fresh.into_values().collect();
        added.sort_by(|a, b| {
            a.physical
                .x
                .total_cmp(&b.physical.x)
                .then(a.physical.y.total_cmp(&b.physical.y))
                .then(a.id.cmp(&b.id))
        });
        self.screens.extend(added);
        self.pack_row();
        self.validate()
    }
    /// The vector is the saved left-to-right order. No gaps, vertical offsets or overlaps.
    pub fn pack_row(&mut self) {
        let mut x = 0.;
        for s in &mut self.screens {
            s.area = Rect {
                x,
                y: 0.,
                width: s.physical.width,
                height: s.physical.height,
            };
            x += s.area.width;
        }
    }
    /// Migrates a free-form 0.5 layout once, keeping its visible horizontal order.
    pub fn migrate_row(&mut self) {
        self.screens.sort_by(|a, b| {
            a.area
                .x
                .total_cmp(&b.area.x)
                .then(a.area.y.total_cmp(&b.area.y))
        });
        self.pack_row();
    }
    pub fn reorder(&mut self, key: &str, target: usize) -> bool {
        let Some(index) = self.screens.iter().position(|s| s.key() == key) else {
            return false;
        };
        if target >= self.screens.len() || target == index {
            return false;
        }
        let screen = self.screens.remove(index);
        self.screens.insert(target, screen);
        self.pack_row();
        true
    }
    pub fn neighbor(
        &self,
        index: usize,
        edge: Edge,
        mut available: impl FnMut(usize) -> bool,
    ) -> Option<usize> {
        self.screens.get(index)?;
        match edge {
            Edge::Left => (0..index).rev().find(|i| available(*i)),
            Edge::Right => (index + 1..self.screens.len()).find(|i| available(*i)),
            _ => None,
        }
    }
    pub fn across(
        &self,
        index: usize,
        edge: Edge,
        y: f64,
        available: impl FnMut(usize) -> bool,
    ) -> Option<Crossing> {
        let source = self.screens.get(index)?.area;
        let screen = self.neighbor(index, edge, available)?;
        let target = self.screens[screen].area;
        let fraction = ((y - source.y) / (source.height - 1.).max(1.)).clamp(0., 1.);
        let x = if edge == Edge::Left {
            target.right() - 2.
        } else {
            target.x + 1.
        };
        let (x, y) = target.clamp(x, target.y + fraction * (target.height - 1.));
        Some(Crossing { screen, x, y })
    }
    pub fn edge(&self, index: usize, x: f64, y: f64, dx: f64, dy: f64) -> Option<Edge> {
        let area = self.screens.get(index)?.area;
        if x >= area.right() - 1.0 && dx > 0.0 {
            Some(Edge::Right)
        } else if x <= area.x && dx < 0.0 {
            Some(Edge::Left)
        } else if y >= area.bottom() - 1.0 && dy >= 0.0 {
            Some(Edge::Bottom)
        } else if y <= area.y && dy <= 0.0 {
            Some(Edge::Top)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(owner: &str, x: f64, y: f64, w: f64, h: f64) -> Screen {
        Screen {
            owner: owner.into(),
            id: "DISPLAY1".into(),
            physical: Rect {
                x: 0.0,
                y: 0.0,
                width: w,
                height: h,
            },
            area: Rect {
                x,
                y,
                width: w,
                height: h,
            },
            primary: true,
        }
    }
    #[test]
    fn row_reorders_without_overlap_and_maps_full_edge_between_resolutions() {
        let mut layout = Layout {
            screens: vec![
                screen("one", 0., 500., 1920., 1200.),
                screen("two", 1920., -900., 1366., 768.),
                screen("three", 3286., 0., 1920., 1080.),
            ],
        };
        layout.migrate_row();
        assert!(layout.screens.iter().all(|s| s.area.y == 0.));
        let next = layout.across(0, Edge::Right, 1199., |_| true).unwrap();
        assert_eq!(next.screen, 1);
        assert_eq!(next.y, 767.);
        assert!(layout.across(0, Edge::Top, 0., |_| true).is_none());
        assert!(layout.reorder("three|DISPLAY1", 0));
        assert_eq!(
            layout
                .screens
                .iter()
                .map(|s| s.owner.as_str())
                .collect::<Vec<_>>(),
            vec!["three", "one", "two"]
        );
        assert_eq!(
            layout.across(1, Edge::Left, 400., |_| true).unwrap().screen,
            0
        );
        for pair in layout.screens.windows(2) {
            assert_eq!(pair[0].area.right(), pair[1].area.x);
            assert!(!pair[0].area.overlap(pair[1].area));
        }
        layout
            .update_owner("one", vec![screen("one", 99., 99., 2560., 1440.)])
            .unwrap();
        assert_eq!(layout.screens[1].owner, "one");
        assert_eq!(layout.screens[2].area.x, 4480.);
    }
    #[test]
    fn forty_screens_keep_order_after_refresh() {
        let mut layout = Layout::default();
        for n in 0..40 {
            let owner = format!("pc{n}");
            layout
                .update_owner(&owner, vec![screen(&owner, 0., 0., 100., 100.)])
                .unwrap();
        }
        assert!(layout.reorder("pc39|DISPLAY1", 0));
        layout
            .update_owner("pc39", vec![screen("pc39", 0., 0., 200., 200.)])
            .unwrap();
        assert_eq!(layout.screens[0].owner, "pc39");
        assert_eq!(layout.screens.len(), 40);
        assert_eq!(
            layout
                .across(38, Edge::Right, 50., |_| true)
                .unwrap()
                .screen,
            39
        );
    }
    #[test]
    fn scaled_screen_maps_entry_to_physical_pixels_with_negative_origin() {
        let mut s = screen("pc", 0.0, 0.0, 1920.0, 1080.0);
        s.area.width = 960.0;
        s.area.height = 540.0;
        s.physical.x = -1920.0;
        assert_eq!(s.to_physical(480.0, 270.0), (-960, 540));
        assert_eq!(s.to_world(-960.0, 540.0), (480.0, 270.0));
    }
}
