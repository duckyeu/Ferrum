//! A small flexible box solver.
//!
//! Every axis is solved the same way: natural sizes bottom-up, then final sizes and
//! positions top-down. Width is finished first so wrapped text knows its height.
use crate::geom::{Edges, Point, Rect, rect};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Len {
    /// As large as the content.
    #[default]
    Fit,
    Px(f32),
    /// Shares the remaining space by weight.
    Grow(f32),
}

pub const FILL: Len = Len::Grow(1.0);

impl From<f32> for Len {
    fn from(v: f32) -> Self {
        Self::Px(v)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flow {
    #[default]
    Row,
    Column,
    /// Children lie on top of each other.
    Stack,
}

/// Placement across the flow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    Start,
    #[default]
    Center,
    End,
    Stretch,
}

/// Distribution along the flow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    Between,
}

pub const X: usize = 0;
pub const Y: usize = 1;

/// Takes an element out of the flow and pins it to its parent: the anchor is a fraction
/// of the free space on each axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    pub anchor: Point,
    pub offset: Point,
}

pub(crate) const NONE: u32 = u32::MAX;

/// Sizes are indexed by axis.
#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub flow: Flow,
    pub len: [Len; 2],
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub pad: Edges,
    pub gap: f32,
    pub justify: Justify,
    pub align: Align,
    pub align_self: Option<Align>,
    pub pin: Option<Pin>,
    /// Moves the element and its children after layout, for transitions.
    pub shift: [f32; 2],
    /// Axis along which the children may be longer than the element, and the position.
    pub scroll: Option<usize>,
    pub offset: f32,
    /// Measured by the caller instead of from children.
    pub leaf: bool,

    pub parent: u32,
    pub first: u32,
    pub last: u32,
    pub next: u32,

    pub fit: [f32; 2],
    pub least: [f32; 2],
    /// Natural size of the children including padding.
    pub content: [f32; 2],
    pub pos: [f32; 2],
    pub dim: [f32; 2],
}

impl Default for Node {
    fn default() -> Self {
        Self {
            flow: Flow::Row,
            len: [Len::Fit; 2],
            min: [0.0; 2],
            max: [f32::INFINITY; 2],
            pad: Edges::default(),
            gap: 0.0,
            justify: Justify::Start,
            align: Align::Center,
            align_self: None,
            pin: None,
            shift: [0.0; 2],
            scroll: None,
            offset: 0.0,
            leaf: false,
            parent: NONE,
            first: NONE,
            last: NONE,
            next: NONE,
            fit: [0.0; 2],
            least: [0.0; 2],
            content: [0.0; 2],
            pos: [0.0; 2],
            dim: [0.0; 2],
        }
    }
}

impl Node {
    pub fn rect(&self) -> Rect {
        rect(self.pos[X], self.pos[Y], self.dim[X], self.dim[Y])
    }

    /// The part inside the padding.
    pub fn inner(&self) -> Rect {
        let (r, p) = (self.rect(), &self.pad);
        rect(
            r.x + p.left,
            r.y + p.top,
            (r.w - p.left - p.right).max(0.0),
            (r.h - p.top - p.bottom).max(0.0),
        )
    }

    fn along(&self, axis: usize) -> bool {
        self.flow == if axis == X { Flow::Row } else { Flow::Column }
    }

    fn pads(&self, axis: usize) -> (f32, f32) {
        if axis == X {
            (self.pad.left, self.pad.right)
        } else {
            (self.pad.top, self.pad.bottom)
        }
    }

    fn clamp(&self, axis: usize, v: f32) -> f32 {
        v.min(self.max[axis]).max(self.min[axis])
    }

    /// How far the content can scroll.
    pub fn overflow(&self) -> f32 {
        self.scroll
            .map_or(0.0, |axis| (self.content[axis] - self.dim[axis]).max(0.0))
    }
}

pub(crate) fn children(nodes: &[Node], parent: usize) -> impl Iterator<Item = usize> + '_ {
    let link = |i: u32| (i != NONE).then_some(i as usize);
    std::iter::successors(link(nodes[parent].first), move |&i| link(nodes[i].next))
}

/// Natural and smallest size of a leaf on one axis. The width is final when the height
/// is requested.
pub(crate) type Measure<'a> = dyn FnMut(usize, usize, f32) -> (f32, f32) + 'a;

/// Places `nodes[root..]`, which must hold exactly one tree in creation order. A size of
/// `None` fits the content.
pub(crate) fn solve(
    nodes: &mut [Node],
    root: usize,
    origin: Point,
    size: [Option<f32>; 2],
    measure: &mut Measure,
) {
    let mut scratch = Vec::new();
    for axis in [X, Y] {
        fit(nodes, root, axis, measure);
        let node = &mut nodes[root];
        node.dim[axis] = size[axis].unwrap_or(node.fit[axis]);
        node.pos[axis] = [origin.x, origin.y][axis] + node.shift[axis];
        for i in root..nodes.len() {
            arrange(nodes, i, axis, &mut scratch);
        }
    }
}

fn fit(nodes: &mut [Node], root: usize, axis: usize, measure: &mut Measure) {
    // Children always come after their parent, so a reverse walk is bottom-up.
    for i in (root..nodes.len()).rev() {
        let n = &nodes[i];
        let (mut fit, mut least) = (0.0f32, 0.0f32);
        if n.leaf {
            let width = n.dim[X] - n.pad.left - n.pad.right;
            let (lead, trail) = n.pads(axis);
            (fit, least) = measure(i, axis, width.max(0.0));
            fit += lead + trail;
            least += lead + trail;
        } else {
            let along = n.along(axis);
            let mut count = 0;
            for child in children(nodes, i) {
                let c = &nodes[child];
                if c.pin.is_some() {
                    continue;
                }
                if along {
                    fit += c.fit[axis];
                    least += c.least[axis];
                    count += 1;
                } else {
                    fit = fit.max(c.fit[axis]);
                    least = least.max(c.least[axis]);
                }
            }
            let (lead, trail) = n.pads(axis);
            let extra = lead + trail + n.gap * f32::from(u16::max(count, 1) - 1);
            fit += extra;
            least = if n.scroll == Some(axis) {
                extra
            } else {
                least + extra
            };
        }
        let sizes = match n.len[axis] {
            Len::Px(v) => (v, v),
            _ => (n.clamp(axis, fit), n.clamp(axis, least)),
        };
        let n = &mut nodes[i];
        n.content[axis] = fit;
        (n.fit[axis], n.least[axis]) = sizes;
    }
}

fn arrange(nodes: &mut [Node], i: usize, axis: usize, sizes: &mut Vec<(usize, f32)>) {
    if nodes[i].first == NONE {
        return;
    }
    let n = nodes[i].clone();
    let (lead, trail) = n.pads(axis);
    let inner = (n.dim[axis] - lead - trail).max(0.0);
    let scrolls = n.scroll == Some(axis);
    let start = n.pos[axis] + lead - if scrolls { n.offset } else { 0.0 };

    sizes.clear();
    sizes.extend(children(nodes, i).map(|c| (c, 0.0)));
    if n.along(axis) {
        sizes.retain(|&(c, _)| nodes[c].pin.is_none());
        let gaps = n.gap * (sizes.len().max(1) - 1) as f32;
        distribute(nodes, axis, sizes, (inner - gaps).max(0.0), scrolls);
        let free = (inner - gaps - sizes.iter().map(|s| s.1).sum::<f32>()).max(0.0);
        let (mut at, gap) = match n.justify {
            Justify::Start => (start, n.gap),
            Justify::Center => (start + free / 2.0, n.gap),
            Justify::End => (start + free, n.gap),
            Justify::Between if sizes.len() > 1 => (start, n.gap + free / (sizes.len() - 1) as f32),
            Justify::Between => (start, n.gap),
        };
        for &(c, dim) in sizes.iter() {
            let c = &mut nodes[c];
            c.dim[axis] = dim;
            c.pos[axis] = at + c.shift[axis];
            at += dim + gap;
        }
    } else {
        for &(c, _) in sizes.iter() {
            let c = &mut nodes[c];
            if c.pin.is_some() {
                continue;
            }
            let align = c.align_self.unwrap_or(n.align);
            let dim = match c.len[axis] {
                Len::Px(v) => v,
                Len::Fit if align != Align::Stretch => c.fit[axis].min(inner).max(c.least[axis]),
                _ => c.clamp(axis, inner),
            };
            let free = inner - dim;
            c.dim[axis] = dim;
            c.pos[axis] = start
                + c.shift[axis]
                + match align {
                    Align::Center => free / 2.0,
                    Align::End => free,
                    Align::Start | Align::Stretch => 0.0,
                };
        }
    }

    let mut child = n.first;
    while child != NONE {
        let c = &mut nodes[child as usize];
        child = c.next;
        let Some(pin) = c.pin else { continue };
        let (anchor, offset) = if axis == X {
            (pin.anchor.x, pin.offset.x)
        } else {
            (pin.anchor.y, pin.offset.y)
        };
        c.dim[axis] = match c.len[axis] {
            Len::Px(v) => v,
            Len::Fit => c.fit[axis],
            Len::Grow(_) => c.clamp(axis, n.dim[axis]),
        };
        c.pos[axis] = n.pos[axis] + anchor * (n.dim[axis] - c.dim[axis]) + offset + c.shift[axis];
    }
}

fn distribute(nodes: &[Node], axis: usize, sizes: &mut [(usize, f32)], space: f32, scrolls: bool) {
    let weight = |i: usize| match nodes[i].len[axis] {
        Len::Grow(w) => w,
        _ => 0.0,
    };
    let mut used = 0.0;
    let mut slack = 0.0;
    let mut weights = 0.0;
    for (i, dim) in sizes.iter_mut() {
        let n = &nodes[*i];
        if weight(*i) > 0.0 {
            *dim = n.least[axis];
            weights += weight(*i);
        } else {
            *dim = n.fit[axis];
            slack += *dim - n.least[axis];
        }
        used += *dim;
    }
    if used > space && !scrolls {
        if slack > 0.0 {
            let part = ((used - space) / slack).min(1.0);
            for (i, dim) in sizes.iter_mut().filter(|s| weight(s.0) == 0.0) {
                *dim -= (*dim - nodes[*i].least[axis]) * part;
            }
        }
        return;
    }
    if weights == 0.0 {
        return;
    }
    // Hand out the space by weight. An element that hits its limit keeps it and the
    // others share the difference.
    let fixed: f32 = sizes
        .iter()
        .filter(|s| weight(s.0) == 0.0)
        .map(|s| s.1)
        .sum();
    let mut free = space - fixed;
    let mut settled = vec![false; sizes.len()];
    loop {
        let mut limited = false;
        for (k, (i, dim)) in sizes.iter_mut().enumerate() {
            let w = weight(*i);
            if w == 0.0 || settled[k] {
                continue;
            }
            let share = free * w / weights;
            let limit = share.min(nodes[*i].max[axis]).max(nodes[*i].least[axis]);
            *dim = limit;
            if (limit - share).abs() > 0.01 {
                settled[k] = true;
                limited = true;
                free -= limit;
                weights -= w;
                break;
            }
        }
        if !limited || weights <= 0.0 {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::point;

    /// `(parent, configure)` pairs in creation order.
    fn tree(spec: Vec<(Option<usize>, Node)>) -> Vec<Node> {
        let mut nodes: Vec<Node> = Vec::new();
        for (parent, mut node) in spec {
            let i = nodes.len() as u32;
            if let Some(p) = parent {
                node.parent = p as u32;
                if nodes[p].first == NONE {
                    nodes[p].first = i;
                } else {
                    let last = nodes[p].last as usize;
                    nodes[last].next = i;
                }
                nodes[p].last = i;
            }
            nodes.push(node);
        }
        nodes
    }

    fn node(w: impl Into<Len>, h: impl Into<Len>) -> Node {
        Node {
            len: [w.into(), h.into()],
            ..Default::default()
        }
    }

    fn run(nodes: &mut [Node], w: f32, h: f32) {
        solve(
            nodes,
            0,
            point(0.0, 0.0),
            [Some(w), Some(h)],
            &mut |_, axis, width| {
                // A paragraph with 300 units of text on lines of 20.
                if axis == X {
                    (300.0, 0.0)
                } else {
                    let lines = (300.0 / width.max(1.0)).ceil() * 20.0;
                    (lines, lines)
                }
            },
        );
    }

    #[test]
    fn grow_shares_what_fixed_children_leave() {
        let mut n = tree(vec![
            (None, node(FILL, FILL)),
            (Some(0), node(40.0, 10.0)),
            (Some(0), node(Len::Grow(1.0), 10.0)),
            (Some(0), node(Len::Grow(3.0), 10.0)),
        ]);
        n[0].gap = 10.0;
        n[0].pad = Edges::xy(5.0, 0.0);
        run(&mut n, 270.0, 30.0);
        assert_eq!(n[1].rect(), rect(5.0, 10.0, 40.0, 10.0));
        assert_eq!(n[2].rect(), rect(55.0, 10.0, 50.0, 10.0));
        assert_eq!(n[3].rect(), rect(115.0, 10.0, 150.0, 10.0));
    }

    #[test]
    fn limits_are_respected_and_the_rest_is_redistributed() {
        let mut n = tree(vec![
            (None, node(FILL, FILL)),
            (Some(0), node(FILL, 10.0)),
            (Some(0), node(FILL, 10.0)),
            (Some(0), node(FILL, 10.0)),
        ]);
        n[1].max[X] = 20.0;
        n[2].min[X] = 150.0;
        run(&mut n, 300.0, 10.0);
        assert_eq!(
            [n[1].dim[X], n[2].dim[X], n[3].dim[X]],
            [20.0, 150.0, 130.0]
        );
    }

    #[test]
    fn text_gives_way_before_fixed_controls() {
        let text = Node {
            leaf: true,
            ..Default::default()
        };
        let mut n = tree(vec![
            (None, node(FILL, FILL)),
            (Some(0), text),
            (Some(0), node(30.0, 30.0)),
        ]);
        run(&mut n, 100.0, 40.0);
        assert_eq!((n[1].dim[X], n[2].dim[X]), (70.0, 30.0));
        run(&mut n, 400.0, 40.0);
        assert_eq!(n[1].dim[X], 300.0);
    }

    #[test]
    fn wrapped_text_decides_the_height_of_its_column() {
        let mut column = node(Len::Fit, Len::Fit);
        column.flow = Flow::Column;
        column.align = Align::Stretch;
        let leaf = Node {
            leaf: true,
            ..Default::default()
        };
        let mut n = tree(vec![
            (None, column),
            (Some(0), leaf),
            (Some(0), node(10.0, 15.0)),
        ]);
        solve(
            &mut n,
            0,
            point(0.0, 0.0),
            [Some(100.0), None],
            &mut |_, axis, width| {
                if axis == X {
                    (300.0, 0.0)
                } else {
                    let h = (300.0 / width).ceil() * 20.0;
                    (h, h)
                }
            },
        );
        assert_eq!(n[1].rect(), rect(0.0, 0.0, 100.0, 60.0));
        assert_eq!(n[2].pos[Y], 60.0);
        assert_eq!(n[0].dim[Y], 75.0);
    }

    #[test]
    fn scrolling_keeps_natural_sizes_and_reports_the_overflow() {
        let mut list = node(FILL, FILL);
        list.flow = Flow::Column;
        list.scroll = Some(Y);
        list.offset = 25.0;
        let mut spec = vec![(None, list)];
        spec.extend((0..10).map(|_| (Some(0), node(50.0, 40.0))));
        let mut n = tree(spec);
        run(&mut n, 100.0, 120.0);
        assert_eq!(n[0].overflow(), 280.0);
        assert_eq!(n[1].pos[Y], -25.0);
        assert_eq!(n[10].pos[Y], 335.0);
    }

    #[test]
    fn pinned_children_ignore_the_flow_and_follow_shifts() {
        let mut n = tree(vec![
            (None, node(FILL, FILL)),
            (Some(0), node(50.0, 50.0)),
            (Some(1), node(10.0, 10.0)),
            (Some(0), node(50.0, 50.0)),
        ]);
        n[2].pin = Some(Pin {
            anchor: point(1.0, 0.0),
            offset: point(4.0, -4.0),
        });
        n[1].shift = [100.0, 0.0];
        run(&mut n, 400.0, 50.0);
        assert_eq!(n[2].rect(), rect(144.0, -4.0, 10.0, 10.0));
        assert_eq!(n[3].pos[X], 50.0, "a shift must not move siblings");
    }

    #[test]
    fn justification() {
        for (justify, expected) in [
            (Justify::Start, [0.0, 10.0]),
            (Justify::Center, [40.0, 50.0]),
            (Justify::End, [80.0, 90.0]),
            (Justify::Between, [0.0, 90.0]),
        ] {
            let mut n = tree(vec![
                (None, node(FILL, FILL)),
                (Some(0), node(10.0, 10.0)),
                (Some(0), node(10.0, 10.0)),
            ]);
            n[0].justify = justify;
            run(&mut n, 100.0, 10.0);
            assert_eq!([n[1].pos[X], n[2].pos[X]], expected);
        }
    }

    #[test]
    fn padding_of_a_label_is_space_around_its_text() {
        let leaf = Node {
            leaf: true,
            pad: Edges::new(4.0, 20.0, 6.0, 8.0),
            ..Node::default()
        };
        let mut n = tree(vec![
            (
                None,
                Node {
                    flow: Flow::Column,
                    ..Node::default()
                },
            ),
            (Some(0), leaf),
        ]);
        let mut widths = Vec::new();
        solve(
            &mut n,
            0,
            point(0.0, 0.0),
            [None, None],
            &mut |_, axis, width| {
                if axis == Y {
                    widths.push(width);
                }
                ([50.0, 16.0][axis], 0.0)
            },
        );
        assert_eq!(n[1].rect(), rect(0.0, 0.0, 60.0, 44.0));
        assert_eq!(n[1].inner(), rect(4.0, 20.0, 50.0, 16.0));
        assert_eq!(widths, [50.0]);
    }
}
