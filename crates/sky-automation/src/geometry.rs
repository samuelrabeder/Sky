//! Screen geometry in the virtual-desktop coordinate space.
//!
//! All coordinates are global, in physical pixels, with the origin at the
//! top-left corner of the primary monitor. Monitors left of or above the
//! primary one have negative coordinates. Backends convert from their native
//! units (for example macOS points) before values reach the engine.

use serde::{Deserialize, Serialize};

/// A point on the virtual desktop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    /// Distance in pixels, rounded down.
    pub fn distance(self, other: Point) -> u32 {
        let dx = f64::from(self.x) - f64::from(other.x);
        let dy = f64::from(self.y) - f64::from(other.y);
        // Bounded by the i32 range, so the cast cannot overflow meaningfully.
        (dx * dx + dy * dy).sqrt() as u32
    }
}

/// An axis-aligned rectangle. `width` and `height` may be zero (an empty
/// rectangle contains no points).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Exclusive right edge.
    pub fn right(&self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }

    /// Exclusive bottom edge.
    pub fn bottom(&self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }

    pub fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    pub fn center(&self) -> Point {
        let cx = i64::from(self.x) + i64::from(self.width / 2);
        let cy = i64::from(self.y) + i64::from(self.height / 2);
        Point::new(clamp_i32(cx), clamp_i32(cy))
    }

    pub fn contains(&self, p: Point) -> bool {
        let (px, py) = (i64::from(p.x), i64::from(p.y));
        !self.is_empty()
            && px >= i64::from(self.x)
            && py >= i64::from(self.y)
            && px < self.right()
            && py < self.bottom()
    }

    /// The overlapping part of two rectangles, or `None` if they do not
    /// overlap.
    pub fn intersection(&self, other: &Rect) -> Option<Rect> {
        let left = i64::from(self.x).max(i64::from(other.x));
        let top = i64::from(self.y).max(i64::from(other.y));
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= left || bottom <= top {
            return None;
        }
        Some(Rect::new(
            clamp_i32(left),
            clamp_i32(top),
            clamp_u32(right - left),
            clamp_u32(bottom - top),
        ))
    }

    /// The smallest rectangle containing both. Empty inputs are ignored.
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let left = i64::from(self.x).min(i64::from(other.x));
        let top = i64::from(self.y).min(i64::from(other.y));
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Rect::new(
            clamp_i32(left),
            clamp_i32(top),
            clamp_u32(right - left),
            clamp_u32(bottom - top),
        )
    }

    /// True when every edge differs by at most `tolerance` pixels.
    pub fn approx_eq(&self, other: &Rect, tolerance: u32) -> bool {
        let t = i64::from(tolerance);
        (i64::from(self.x) - i64::from(other.x)).abs() <= t
            && (i64::from(self.y) - i64::from(other.y)).abs() <= t
            && (i64::from(self.width) - i64::from(other.width)).abs() <= t
            && (i64::from(self.height) - i64::from(other.height)).abs() <= t
    }
}

/// One physical display.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitor {
    /// Backend-defined, stable while the display configuration is unchanged.
    pub id: String,
    pub name: String,
    /// Position and size on the virtual desktop, in physical pixels.
    pub bounds: Rect,
    /// The usable area without task bars, docks and panels, when the
    /// platform reports it.
    pub work_area: Option<Rect>,
    /// Ratio of physical pixels to logical units (1.0, 1.25, 2.0, ...).
    pub scale_factor: f64,
    pub primary: bool,
}

/// Helpers over a list of monitors.
pub trait MonitorsExt {
    /// The bounding box of all monitors.
    fn virtual_desktop(&self) -> Option<Rect>;
    /// The monitor containing `p`.
    fn monitor_at(&self, p: Point) -> Option<&Monitor>;
    /// The monitor with the largest overlap with `r`.
    fn monitor_for_rect(&self, r: &Rect) -> Option<&Monitor>;
    /// True if `p` is on some monitor (the virtual desktop can have holes).
    fn is_on_screen(&self, p: Point) -> bool;
}

impl MonitorsExt for [Monitor] {
    fn virtual_desktop(&self) -> Option<Rect> {
        let mut it = self.iter().map(|m| m.bounds);
        let first = it.next()?;
        Some(it.fold(first, |acc, r| acc.union(&r)))
    }

    fn monitor_at(&self, p: Point) -> Option<&Monitor> {
        self.iter().find(|m| m.bounds.contains(p))
    }

    fn monitor_for_rect(&self, r: &Rect) -> Option<&Monitor> {
        self.iter()
            .filter_map(|m| m.bounds.intersection(r).map(|i| (m, i.area())))
            .max_by_key(|(_, area)| *area)
            .map(|(m, _)| m)
    }

    fn is_on_screen(&self, p: Point) -> bool {
        self.monitor_at(p).is_some()
    }
}

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn clamp_u32(v: i64) -> u32 {
    v.clamp(0, i64::from(u32::MAX)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(id: &str, bounds: Rect, primary: bool) -> Monitor {
        Monitor {
            id: id.into(),
            name: id.into(),
            bounds,
            work_area: None,
            scale_factor: 1.0,
            primary,
        }
    }

    #[test]
    fn rect_contains_is_half_open() {
        let r = Rect::new(10, 10, 5, 5);
        assert!(r.contains(Point::new(10, 10)));
        assert!(r.contains(Point::new(14, 14)));
        assert!(!r.contains(Point::new(15, 10)));
        assert!(!Rect::new(0, 0, 0, 10).contains(Point::new(0, 0)));
    }

    #[test]
    fn intersection_and_union() {
        let a = Rect::new(0, 0, 100, 100);
        let b = Rect::new(50, 50, 100, 100);
        assert_eq!(a.intersection(&b), Some(Rect::new(50, 50, 50, 50)));
        assert_eq!(a.union(&b), Rect::new(0, 0, 150, 150));
        assert_eq!(a.intersection(&Rect::new(100, 0, 10, 10)), None);
    }

    #[test]
    fn extreme_values_do_not_overflow() {
        let r = Rect::new(i32::MAX - 1, i32::MAX - 1, u32::MAX, u32::MAX);
        let _ = r.center();
        assert!(r.contains(Point::new(i32::MAX, i32::MAX)));
        let u = r.union(&Rect::new(i32::MIN, i32::MIN, 1, 1));
        assert_eq!(u.x, i32::MIN);
    }

    #[test]
    fn multi_monitor_lookup_with_negative_coordinates() {
        let mons = [
            mon("primary", Rect::new(0, 0, 1920, 1080), true),
            mon("left", Rect::new(-1280, 100, 1280, 1024), false),
        ];
        assert_eq!(
            mons.virtual_desktop(),
            Some(Rect::new(-1280, 0, 3200, 1124))
        );
        assert_eq!(mons.monitor_at(Point::new(-5, 500)).unwrap().id, "left");
        assert_eq!(mons.monitor_at(Point::new(5, 500)).unwrap().id, "primary");
        // The area above the left monitor is inside the bounding box but off screen.
        assert!(!mons.is_on_screen(Point::new(-100, 50)));
        let straddling = Rect::new(-100, 200, 400, 100);
        assert_eq!(mons.monitor_for_rect(&straddling).unwrap().id, "primary");
    }

    #[test]
    fn approx_eq_tolerance() {
        let a = Rect::new(10, 10, 100, 100);
        assert!(a.approx_eq(&Rect::new(12, 9, 101, 98), 2));
        assert!(!a.approx_eq(&Rect::new(13, 10, 100, 100), 2));
    }
}
