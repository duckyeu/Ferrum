//! The display list. Views produce it, the painter consumes it, and comparing two
//! lists tells which part of a surface has to be drawn again.
use crate::color::Color;
use crate::geom::{Point, Rect, point, rect};
use crate::shape::{Icon, Shape};
use crate::text::TextLayout;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Premultiplied BGRA pixels. The id identifies the content for caches.
#[derive(Debug)]
pub struct Image {
    id: u64,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Image {
    pub fn new(width: u32, height: u32, bgra: Vec<u8>) -> Option<Arc<Self>> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        (expected > 0 && bgra.len() == expected).then(|| {
            Arc::new(Self {
                id: NEXT.fetch_add(1, Ordering::Relaxed),
                width,
                height,
                bgra,
            })
        })
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Top,
    Right,
    Bottom,
}

impl Side {
    /// The strip of `width` along this side, inside the rectangle.
    pub fn edge(self, r: Rect, width: f32) -> Rect {
        match self {
            Self::Left => rect(r.x, r.y, width, r.h),
            Self::Top => rect(r.x, r.y, r.w, width),
            Self::Right => rect(r.right() - width, r.y, width, r.h),
            Self::Bottom => rect(r.x, r.bottom() - width, r.w, width),
        }
    }

    /// The rectangle made longer on this side.
    pub(crate) fn extend(self, r: Rect, by: f32) -> Rect {
        match self {
            Self::Left => rect(r.x - by, r.y, r.w + by, r.h),
            Self::Top => rect(r.x, r.y - by, r.w, r.h + by),
            Self::Right => rect(r.x, r.y, r.w + by, r.h),
            Self::Bottom => rect(r.x, r.y, r.w, r.h + by),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shadow {
    pub blur: f32,
    pub drop: f32,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    /// `flat` is a side without rounding.
    Fill {
        rect: Rect,
        radius: f32,
        flat: Option<Side>,
        color: Color,
    },
    /// Drawn inside `rect`, and open towards the flat side.
    Stroke {
        rect: Rect,
        radius: f32,
        flat: Option<Side>,
        width: f32,
        color: Color,
    },
    Shadow {
        rect: Rect,
        radius: f32,
        shadow: Shadow,
    },
    Text {
        layout: Rc<TextLayout>,
        at: Point,
        color: Color,
        /// Fades out towards this right edge instead of cutting the text.
        fade: Option<f32>,
    },
    Icon {
        icon: Icon,
        rect: Rect,
        color: Color,
        /// Clockwise turns, for progress and disclosure.
        turn: f32,
    },
    Shape {
        shape: Rc<Shape>,
        bounds: Rect,
        color: Color,
        stroke: Option<f32>,
    },
    Image {
        image: Arc<Image>,
        rect: Rect,
        opacity: f32,
        gray: bool,
    },
    /// Everything up to the matching `Pop` is clipped and blended with `opacity`.
    Push {
        rect: Rect,
        radius: f32,
        opacity: f32,
    },
    Pop,
}

impl Prim {
    /// The area this primitive can touch, a little generous for antialiasing.
    pub(crate) fn bounds(&self) -> Rect {
        match self {
            Self::Fill { rect, .. }
            | Self::Stroke { rect, .. }
            | Self::Icon { rect, .. }
            | Self::Image { rect, .. }
            | Self::Push { rect, .. } => rect.grow(1.0),
            Self::Shape { bounds, .. } => bounds.grow(2.0),
            Self::Shadow { rect, shadow, .. } => rect
                .grow(shadow.blur + 1.0)
                .union(rect.offset(0.0, shadow.drop).grow(shadow.blur + 1.0)),
            Self::Text { layout, at, .. } => layout.ink(*at),
            Self::Pop => Rect::default(),
        }
    }
}

/// The smallest rectangle covering everything that differs, or `None` when the lists
/// draw the same picture.
pub fn damage(old: &[Prim], new: &[Prim]) -> Option<Rect> {
    let mut area = Rect::default();
    if old.len() == new.len() {
        for (a, b) in old.iter().zip(new).filter(|(a, b)| a != b) {
            area = area.union(a.bounds()).union(b.bounds());
        }
    } else {
        let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let tail = old[head..]
            .iter()
            .rev()
            .zip(new[head..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        for prim in old[head..old.len() - tail]
            .iter()
            .chain(&new[head..new.len() - tail])
        {
            area = area.union(prim.bounds());
        }
    }
    (!area.is_empty()).then_some(area)
}

/// Direct drawing for charts and other custom elements.
pub struct Canvas<'a> {
    pub(crate) prims: &'a mut Vec<Prim>,
}

impl Canvas<'_> {
    pub fn fill(&mut self, rect: Rect, radius: f32, color: Color) {
        if color.a > 0.0 && !rect.is_empty() {
            self.prims.push(Prim::Fill {
                rect,
                radius,
                flat: None,
                color,
            });
        }
    }

    pub fn stroke(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        if color.a > 0.0 && !rect.is_empty() {
            self.prims.push(Prim::Stroke {
                rect,
                radius,
                flat: None,
                width,
                color,
            });
        }
    }

    /// Covers what lies outside of a round corner. `at` is the corner and the signs of
    /// `dx` and `dy` point into the rounded shape.
    pub fn corner(&mut self, at: Point, dx: f32, dy: f32, color: Color) {
        use crate::shape::Cmd;
        let to = [point(at.x + dx, at.y), point(at.x, at.y + dy)];
        let bounds = rect(at.x.min(to[0].x), at.y.min(to[1].y), dx.abs(), dy.abs());
        let clockwise = dx * dy < 0.0;
        let path = vec![
            Cmd::Move(at),
            Cmd::Line(to[0]),
            Cmd::Arc(dx.abs(), false, clockwise, to[1]),
            Cmd::Close,
        ];
        self.shape(Shape(path), bounds, color, None);
    }

    pub fn text(&mut self, layout: Rc<TextLayout>, at: Point, color: Color) {
        self.prims.push(Prim::Text {
            layout,
            at,
            color,
            fade: None,
        });
    }

    pub fn icon(&mut self, icon: Icon, rect: Rect, color: Color, turn: f32) {
        self.prims.push(Prim::Icon {
            icon,
            rect,
            color,
            turn,
        });
    }

    pub fn shape(&mut self, shape: Shape, bounds: Rect, color: Color, stroke: Option<f32>) {
        if color.a > 0.0 && !shape.0.is_empty() {
            self.prims.push(Prim::Shape {
                shape: Rc::new(shape),
                bounds,
                color,
                stroke,
            });
        }
    }

    pub fn polyline(&mut self, points: &[Point], width: f32, color: Color) {
        use crate::shape::Cmd;
        let Some((first, rest)) = points.split_first() else {
            return;
        };
        let bounds = points
            .iter()
            .fold(rect(first.x, first.y, 0.1, 0.1), |r, p| {
                r.union(rect(p.x, p.y, 0.1, 0.1))
            });
        let commands = std::iter::once(Cmd::Move(*first))
            .chain(rest.iter().map(|p| Cmd::Line(point(p.x, p.y))))
            .collect();
        self.shape(Shape(commands), bounds.grow(width), color, Some(width));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(x: f32, color: u32) -> Prim {
        Prim::Fill {
            rect: rect(x, 0.0, 10.0, 10.0),
            radius: 0.0,
            flat: None,
            color: Color::hex(color),
        }
    }

    #[test]
    fn identical_lists_need_no_paint() {
        let list = [fill(0.0, 1), fill(20.0, 2), Prim::Pop];
        assert_eq!(damage(&list, &list.clone()), None);
        assert_eq!(damage(&[], &[]), None);
    }

    #[test]
    fn a_hover_change_repaints_only_that_element() {
        let old: Vec<_> = (0..50).map(|i| fill(i as f32 * 20.0, 1)).collect();
        let mut new = old.clone();
        new[30] = fill(600.0, 2);
        assert_eq!(damage(&old, &new), Some(rect(599.0, -1.0, 12.0, 12.0)));
    }

    #[test]
    fn insertion_and_removal_cover_the_changed_middle() {
        let old = [fill(0.0, 1), fill(20.0, 1), fill(40.0, 1)];
        let new = [fill(0.0, 1), fill(40.0, 1)];
        assert_eq!(damage(&old, &new), Some(rect(19.0, -1.0, 12.0, 12.0)));
        assert_eq!(damage(&new, &old), damage(&old, &new));
    }

    #[test]
    fn moving_an_element_covers_where_it_was_and_where_it_is() {
        let area = damage(&[fill(0.0, 1)], &[fill(100.0, 1)]).unwrap();
        assert_eq!((area.x, area.right()), (-1.0, 111.0));
    }

    #[test]
    fn images_reject_wrong_buffer_sizes() {
        assert!(Image::new(2, 2, vec![0; 16]).is_some());
        assert!(Image::new(2, 2, vec![0; 15]).is_none());
        assert!(Image::new(0, 2, vec![]).is_none());
        assert!(Image::new(u32::MAX, u32::MAX, vec![0; 4]).is_none());
    }
}
