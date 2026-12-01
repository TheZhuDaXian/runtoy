//! Pure geometry: no Windows calls, so it is unit tested everywhere.
//!
//! Multi-monitor layouts routinely produce negative coordinates (a monitor to
//! the left of the primary has negative x), so every helper here works in
//! signed i32 space and never clamps to zero.

/// A monitor or window rectangle in virtual-screen coordinates.
///
/// Coordinates may be negative: the primary monitor's top-left is (0, 0) and
/// secondary monitors extend in any direction from there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    /// Left edge, inclusive.
    pub left: i32,
    /// Top edge, inclusive.
    pub top: i32,
    /// Right edge, exclusive.
    pub right: i32,
    /// Bottom edge, exclusive.
    pub bottom: i32,
}

impl Rect {
    /// Build a rectangle from an origin plus a size.
    pub fn from_xywh(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            left: x,
            top: y,
            right: x.saturating_add(width),
            bottom: y.saturating_add(height),
        }
    }

    /// Width in pixels, never negative.
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    /// Height in pixels, never negative.
    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    /// True when both dimensions are positive.
    pub fn is_valid(&self) -> bool {
        self.width() > 0 && self.height() > 0
    }

    /// The point at the centre, rounded down.
    pub fn center(&self) -> (i32, i32) {
        (self.left + self.width() / 2, self.top + self.height() / 2)
    }

    /// True when the point lies inside the rectangle (right/bottom exclusive).
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    /// Shrink the rectangle by amount on every side, saturating at empty.
    pub fn shrink(&self, amount: i32) -> Self {
        let shrunk = Self {
            left: self.left.saturating_add(amount),
            top: self.top.saturating_add(amount),
            right: self.right.saturating_sub(amount),
            bottom: self.bottom.saturating_sub(amount),
        };
        if shrunk.is_valid() {
            shrunk
        } else {
            // Never hand back an inverted rectangle; an over-shrunk area is
            // better reported as empty than as negative dimensions.
            Self::from_xywh(self.left, self.top, 0, 0)
        }
    }
}

/// Where a panel of the given size should sit inside a work area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// Window left edge.
    pub x: i32,
    /// Window top edge.
    pub y: i32,
}

/// Centre a window of size (width, height) inside work_area.
///
/// Works with negative work-area origins, which is the normal case on a
/// multi-monitor setup with a monitor left of primary.
pub fn center_in(work_area: Rect, width: i32, height: i32) -> Placement {
    // .max(0) is required, not just saturating_sub: a window wider than the work
    // area would otherwise get a negative free space (-1200 for 2000 in 800),
    // halve it, and land the window left of the monitor instead of at its origin.
    // saturating_sub only clamps on i32 overflow, not on a negative result.
    let free_w = work_area.width().saturating_sub(width).max(0);
    let free_h = work_area.height().saturating_sub(height).max(0);
    Placement {
        x: work_area.left + free_w / 2,
        y: work_area.top + free_h / 2,
    }
}

/// Centre horizontally, but sit vertically at a fraction of the free space.
///
/// A spotlight palette looks wrong dead-centre vertically; the usual choice is
/// around 25% of the free space, i.e. weighted toward the top.
pub fn center_horizontally_weighted_down(
    work_area: Rect,
    width: i32,
    height: i32,
    permille: i32,
) -> Placement {
    let free_w = work_area.width().saturating_sub(width).max(0);
    let free_h = work_area.height().saturating_sub(height).max(0);
    let permille = permille.clamp(0, 1000);
    Placement {
        x: work_area.left + free_w / 2,
        y: work_area.top + (free_h as i64 * permille as i64 / 1000) as i32,
    }
}

/// Clamp a proposed size so the window fits inside the work area.
///
/// Returns a size no larger than the work area but never negative.
pub fn fit_into(work_area: Rect, width: i32, height: i32) -> (i32, i32) {
    (
        width.min(work_area.width()).max(0),
        height.min(work_area.height()).max(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wa(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect::from_xywh(x, y, w, h)
    }

    #[test]
    fn centers_on_the_primary_monitor() {
        let work = wa(0, 0, 1920, 1040);
        let p = center_in(work, 800, 500);
        assert_eq!(p.x, (1920 - 800) / 2);
        assert_eq!(p.y, (1040 - 500) / 2);
    }

    #[test]
    fn centers_on_a_monitor_with_negative_origin() {
        // A 1920x1080 monitor sitting to the LEFT of primary: left == -1920.
        let work = wa(-1920, 0, 1920, 1040);
        let p = center_in(work, 800, 500);
        assert_eq!(p.x, -1920 + (1920 - 800) / 2);
        assert_eq!(p.y, (1040 - 500) / 2);
        assert!(
            p.x < 0,
            "centring on a left-hand monitor must stay negative"
        );
    }

    #[test]
    fn centers_on_a_monitor_above_primary() {
        // A monitor placed above primary: top == -1080.
        let work = wa(0, -1080, 1920, 1080);
        let p = center_in(work, 600, 400);
        assert_eq!(p.y, -1080 + (1080 - 400) / 2);
    }

    #[test]
    fn center_of_window_with_odd_leftover_rounds_down() {
        let work = wa(0, 0, 1000, 1000);
        let p = center_in(work, 501, 501);
        assert_eq!(p.x, 249);
        assert_eq!(p.y, 249);
    }

    #[test]
    fn oversized_window_is_placed_at_the_work_area_origin() {
        let work = wa(100, 200, 800, 600);
        let p = center_in(work, 2000, 2000);
        // Negative offset would push the window off-screen; the free space is
        // clamped to 0 so the window starts at the work-area origin.
        assert_eq!(p.x, 100);
        assert_eq!(p.y, 200);
        assert_eq!(fit_into(work, 2000, 2000), (800, 600));
    }

    #[test]
    fn negative_coordinates_are_never_clamped() {
        let work = wa(-3840, -200, 1920, 1080);
        let p = center_in(work, 400, 300);
        assert!(p.x >= -3840 && p.x < -3840 + 1920);
        assert!(p.y >= -200);
    }

    #[test]
    fn weighted_placement_prefers_the_upper_part() {
        let work = wa(0, 0, 1920, 1000);
        let p = center_horizontally_weighted_down(work, 800, 400, 250);
        assert_eq!(p.x, (1920 - 800) / 2);
        // 600 free pixels, 25% down => 150.
        assert_eq!(p.y, 150);
        assert!(p.y < center_in(work, 800, 400).y);
    }

    #[test]
    fn weighted_placement_clamps_permille() {
        let work = wa(0, 0, 1000, 1000);
        let low = center_horizontally_weighted_down(work, 200, 200, -50);
        let high = center_horizontally_weighted_down(work, 200, 200, 5000);
        assert_eq!(low.y, 0);
        assert_eq!(high.y, 800);
    }

    #[test]
    fn rect_contains_uses_exclusive_edges() {
        let r = wa(10, 10, 100, 100);
        assert!(r.contains(10, 10));
        assert!(r.contains(109, 109));
        assert!(!r.contains(110, 109));
        assert!(!r.contains(9, 10));
    }

    #[test]
    fn shrink_never_produces_an_inverted_rect() {
        let r = wa(0, 0, 100, 100).shrink(10);
        assert_eq!(r, wa(10, 10, 80, 80));
        // Shrinking past the middle must collapse to an empty rect at the
        // original origin, never a negative-width one.
        let over = wa(0, 0, 100, 100).shrink(80);
        assert!(!over.is_valid());
        assert_eq!(over.width(), 0);
        assert_eq!(over.height(), 0);
        assert_eq!(over.left, 0);
    }

    #[test]
    fn zero_size_rect_reports_empty() {
        let r = Rect::default();
        assert_eq!(r.width(), 0);
        assert!(!r.is_valid());
        assert_eq!(r.center(), (0, 0));
    }
}
