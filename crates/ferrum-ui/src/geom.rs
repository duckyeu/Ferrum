//! Geometry in device-independent pixels (1/96 inch), origin top left.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

pub const fn point(x: f32, y: f32) -> Point {
    Point { x, y }
}

pub const fn size(w: f32, h: f32) -> Size {
    Size { w, h }
}

pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn center(self) -> Point {
        point(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn is_empty(self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    /// Grows by `d` on every side; shrinks if negative.
    pub fn grow(self, d: f32) -> Self {
        rect(
            self.x - d,
            self.y - d,
            (self.w + d * 2.0).max(0.0),
            (self.h + d * 2.0).max(0.0),
        )
    }

    /// Grows only up and down.
    pub fn grow_y(self, d: f32) -> Self {
        rect(self.x, self.y - d, self.w, (self.h + d * 2.0).max(0.0))
    }

    pub fn offset(self, dx: f32, dy: f32) -> Self {
        rect(self.x + dx, self.y + dy, self.w, self.h)
    }

    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        rect(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }

    pub fn intersect(self, other: Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        rect(
            x,
            y,
            (self.right().min(other.right()) - x).max(0.0),
            (self.bottom().min(other.bottom()) - y).max(0.0),
        )
    }

    /// Moves every edge to the device pixel grid so hairlines stay one pixel wide
    /// at fractional scale factors.
    pub fn snap(self, scale: f32) -> Self {
        let snap = |v: f32| (v * scale).round() / scale;
        let (x, y) = (snap(self.x), snap(self.y));
        rect(x, y, snap(self.right()) - x, snap(self.bottom()) - y)
    }
}

impl Edges {
    pub const fn all(v: f32) -> Self {
        Self::xy(v, v)
    }

    pub const fn xy(x: f32, y: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x,
            bottom: y,
        }
    }

    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_operations_ignore_empty_rectangles() {
        let a = rect(10.0, 10.0, 20.0, 20.0);
        assert_eq!(a.union(Rect::default()), a);
        assert_eq!(Rect::default().union(a), a);
        assert!(a.intersect(rect(40.0, 0.0, 5.0, 5.0)).is_empty());
        assert_eq!(
            a.intersect(rect(20.0, 20.0, 50.0, 50.0)),
            rect(20.0, 20.0, 10.0, 10.0)
        );
    }

    #[test]
    fn snapping_keeps_neighbours_seamless() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.25] {
            let left = rect(0.3, 0.0, 33.35, 10.0).snap(scale);
            let right = rect(33.65, 0.0, 20.0, 10.0).snap(scale);
            assert!((left.right() - right.x).abs() < 1e-4, "gap at {scale}");
            let px = left.w * scale;
            assert!((px - px.round()).abs() < 1e-3);
        }
    }
}
