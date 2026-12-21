/// An axis-aligned rectangle defined by position and size.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Rect {
    /// X coordinate of the left edge.
    pub x: f32,
    /// Y coordinate of the top edge.
    pub y: f32,
    /// Width extending rightward.
    pub width: f32,
    /// Height extending downward.
    pub height: f32,
}

impl Rect {
    /// Create a new rectangle.
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Scale origin and size by `s` (HiDPI logical -> physical pixels).
    pub fn scaled(self, s: f32) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
            width: self.width * s,
            height: self.height * s,
        }
    }

    /// Column-major 4x4 rotation about this rect's center (F-008), or
    /// `None` for a non-finite / zero angle (no rotation).
    pub fn rotation_about_center(&self, radians: f32) -> Option<[f32; 16]> {
        if !radians.is_finite() || radians.abs() <= f32::EPSILON {
            return None;
        }
        let (sin, cos) = radians.sin_cos();
        let cx = self.x + self.width * 0.5;
        let cy = self.y + self.height * 0.5;
        let mut m = [0.0f32; 16];
        m[0] = cos;
        m[1] = sin;
        m[4] = -sin;
        m[5] = cos;
        m[10] = 1.0;
        m[15] = 1.0;
        m[12] = cx - cos * cx + sin * cy;
        m[13] = cy - sin * cx - cos * cy;
        Some(m)
    }

    /// Left edge X.
    pub fn left(&self) -> f32 {
        self.x
    }

    /// Right edge X.
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// Top edge Y.
    pub fn top(&self) -> f32 {
        self.y
    }

    /// Bottom edge Y.
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// Check if point `(px, py)` lies inside the rectangle (inclusive).
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.width && py >= self.y && py <= self.y + self.height
    }

    pub fn intersect(&self, other: Self) -> Option<Self> {
        // Degenerate rectangles have no intersection; without this guard the
        // containment fast paths below would return an empty/negative rect
        // instead of `None`.
        if self.width <= 0.0
            || self.height <= 0.0
            || !(self.width.is_finite() && self.height.is_finite())
            || other.width <= 0.0
            || other.height <= 0.0
            || !(other.width.is_finite() && other.height.is_finite())
        {
            return None;
        }
        // Keep the exact rectangle when one contains the other: repeated
        // clipping must not accumulate floating-point drift in input regions,
        // damage rects or hit-test bounds.
        if self.x >= other.x
            && self.y >= other.y
            && self.right() <= other.right()
            && self.bottom() <= other.bottom()
        {
            return Some(*self);
        }
        if other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
        {
            return Some(other);
        }
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right > x && bottom > y {
            Some(Self::new(x, y, right - x, bottom - y))
        } else {
            None
        }
    }

    /// Whether every field is finite (animation validation).
    pub fn is_finite(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intersect_keeps_contained_rect_without_drift() {
        let outer = Rect::new(0.1, 0.2, 100.3, 50.7);
        let inner = Rect::new(10.0, 10.0, 20.0, 10.0);
        assert_eq!(inner.intersect(outer), Some(inner));
        assert_eq!(outer.intersect(inner), Some(inner));
        let mut r = inner;
        for _ in 0..100 {
            r = r.intersect(outer).unwrap();
        }
        assert_eq!(r, inner);
    }

    #[test]
    fn intersect_disjoint_is_none() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(10.0, 0.0, 10.0, 10.0);
        assert_eq!(a.intersect(b), None);
    }
}
