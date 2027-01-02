//! Vector outlines and Ferrum's icon set.
//!
//! Icons are drawn for Ferrum on a 16 unit grid with flat caps and mitred joins,
//! like lines scribed into metal. They are not taken from another icon font.
//! Straight lines run through pixel centres (x.5) so they stay sharp at 100 %.
use crate::geom::{Point, point};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Move(Point),
    Line(Point),
    Cubic(Point, Point, Point),
    /// Circular arc to a point: radius, take the longer way round, clockwise.
    Arc(f32, bool, bool, Point),
    Circle(Point, f32),
    Close,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape(pub Vec<Cmd>);

impl Shape {
    /// Reads a small subset of SVG path syntax with absolute coordinates:
    /// `M L H V C Z`, `A radius large clockwise x y` and `O x y radius` for circles.
    pub fn parse(data: &str) -> Self {
        let mut numbers = Vec::with_capacity(8);
        let mut commands = Vec::new();
        let mut current = Point::default();
        let mut op = None;
        let mut flush = |op: Option<char>, n: &mut Vec<f32>| {
            let Some(op) = op else { return };
            match (op, n.as_slice()) {
                ('M' | 'L', &[x, y]) => {
                    current = point(x, y);
                    commands.push(if op == 'M' {
                        Cmd::Move(current)
                    } else {
                        Cmd::Line(current)
                    });
                }
                ('H', &[x]) => {
                    current.x = x;
                    commands.push(Cmd::Line(current));
                }
                ('V', &[y]) => {
                    current.y = y;
                    commands.push(Cmd::Line(current));
                }
                ('C', &[a, b, c, d, x, y]) => {
                    current = point(x, y);
                    commands.push(Cmd::Cubic(point(a, b), point(c, d), current));
                }
                ('A', &[r, large, sweep, x, y]) => {
                    current = point(x, y);
                    commands.push(Cmd::Arc(r, large != 0.0, sweep != 0.0, current));
                }
                ('O', &[x, y, r]) => commands.push(Cmd::Circle(point(x, y), r)),
                ('Z', []) => commands.push(Cmd::Close),
                _ => debug_assert!(false, "bad path command {op} {n:?}"),
            }
            n.clear();
        };
        let mut rest = data;
        while let Some(ch) = rest.chars().next() {
            if ch.is_ascii_alphabetic() {
                flush(op.replace(ch), &mut numbers);
                rest = &rest[1..];
            } else if ch == ' ' {
                rest = &rest[1..];
            } else {
                let end = rest[1..]
                    .find(|c: char| !c.is_ascii_digit() && c != '.')
                    .map_or(rest.len(), |i| i + 1);
                numbers.push(rest[..end].parse().unwrap_or(0.0));
                rest = &rest[end..];
            }
        }
        flush(op, &mut numbers);
        Self(commands)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Paint {
    Stroke,
    Fill,
}

macro_rules! icons {
    ($($name:ident $paint:ident $data:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $($name),* }

        impl Icon {
            pub const ALL: &[Icon] = &[$(Icon::$name),*];

            pub(crate) fn data(self) -> (&'static str, Paint) {
                match self { $(Icon::$name => ($data, Paint::$paint)),* }
            }
        }
    };
}

icons! {
    Mark Fill "M3.5 14V2H13.5L11.3 4.9H6.8V6.9H11.2L9.2 9.7H6.8V14Z",
    Back Stroke "M13 7.5H3.5 M7.5 3.5L3.5 7.5L7.5 11.5",
    Forward Stroke "M3 7.5H12.5 M8.5 3.5L12.5 7.5L8.5 11.5",
    Reload Stroke "M13 8.5A5 1 1 11.4 4.8 M11.5 2V5H8.5",
    Close Stroke "M4 4L12 12 M12 4L4 12",
    Plus Stroke "M7.5 3V12 M3 7.5H12",
    Minus Stroke "M3 7.5H12",
    More Fill "O3.5 8 1.1O8 8 1.1O12.5 8 1.1",
    Search Stroke "O7 7 4.5 M10.2 10.2L13.5 13.5",
    Lock Stroke "M3.5 7.5H12.5V13.5H3.5Z M5.5 7.5V5A2.5 0 1 10.5 5V7.5",
    Key Stroke "O5 8 2.5 M7.5 8H13.5V10.5 M11 8V10",
    Eye Stroke "O8 8 2 M1.8 8C4.6 3.6 11.4 3.6 14.2 8C11.4 12.4 4.6 12.4 1.8 8Z",
    Warning Stroke "M7.5 2.5L13.5 13.5H1.5Z M7.5 6.5V9.8 M7.5 11V12.2",
    Globe Stroke "O7.5 7.5 5 M2.5 7.5H12.5 M7.5 2.5C4.6 5.5 4.6 9.5 7.5 12.5 M7.5 2.5C10.4 5.5 10.4 9.5 7.5 12.5",
    Star Stroke "M8.00 2.50L9.53 6.40L13.71 6.65L10.47 9.30L11.53 13.35L8.00 11.10L4.47 13.35L5.53 9.30L2.29 6.65L6.47 6.40Z",
    StarFilled Fill "M8.00 2.50L9.53 6.40L13.71 6.65L10.47 9.30L11.53 13.35L8.00 11.10L4.47 13.35L5.53 9.30L2.29 6.65L6.47 6.40Z",
    Pin Stroke "M5 2.5H10 M5.5 2.5V7L3.5 9.5H11.5L9.5 7V2.5 M7.5 9.5V13.5",
    Muted Stroke "M2.5 6.5H4.5L7.5 3.5V12.5L4.5 9.5H2.5Z M10 6L13.5 10 M13.5 6L10 10",
    Sound Stroke "M2.5 6.5H4.5L7.5 3.5V12.5L4.5 9.5H2.5Z M10 5.6A3.2 0 1 10 10.4 M11.8 3.6A6 0 1 11.8 12.4",
    TabsTop Stroke "M2.5 3.5H13.5V12.5H2.5Z M2.5 6.5H13.5 M7.5 3.5V6.5",
    TabsLeft Stroke "M2.5 3.5H13.5V12.5H2.5Z M6.5 3.5V12.5",
    TabsRight Stroke "M2.5 3.5H13.5V12.5H2.5Z M9.5 3.5V12.5",
    ChevronDown Stroke "M4 6L8 10L12 6",
    ChevronUp Stroke "M4 10L8 6L12 10",
    ChevronRight Stroke "M6 4L10 8L6 12",
    ChevronLeft Stroke "M10 4L6 8L10 12",
    Check Stroke "M3.5 8.5L6.5 11.5L12.5 4.5",
    Settings Stroke "M2 4.5H8.5 M11.5 4.5H14 M8.5 2.5V6.5H11.5V2.5Z M2 11.5H4.5 M7.5 11.5H14 M4.5 9.5V13.5H7.5V9.5Z",
    History Stroke "O7.5 7.5 5 M7.5 4.5V7.5H10.2",
    Bookmark Stroke "M4.5 2.5H11.5V13.2L8 10.4L4.5 13.2Z",
    Gauge Stroke "M3.2 11.8A5.8 1 1 12.8 11.8 M8 9L10.8 5.8",
    Download Stroke "M7.5 2.5V10 M4 6.5L7.5 10L11 6.5 M2.5 13.5H12.5",
    Copy Stroke "M5.5 5.5H13.5V13.5H5.5Z M10.5 5.5V2.5H2.5V10.5H5.5",
    Trash Stroke "M2.5 4.5H13.5 M5.5 4.5V2.5H10.5V4.5 M4 4.5L4.5 13.5H11.5L12 4.5 M6.5 7V11 M9.5 7V11",
    Frozen Stroke "M7.5 2V13 M2.7 4.7L12.3 10.3 M12.3 4.7L2.7 10.3",
    Discarded Stroke "M12.9 9.4A5.3 1 1 6.6 3.1A4.8 0 0 12.9 9.4Z",
    Private Stroke "M2.5 6.5C5 10.2 11 10.2 13.5 6.5 M8 9.4V12.2 M4.6 8.7L3.2 11 M11.4 8.7L12.8 11",
    Print Stroke "M4.5 5.5V2.5H11.5V5.5 M4.5 11.5H2.5V5.5H13.5V11.5H11.5 M4.5 9.5H11.5V13.5H4.5Z",
    Shield Stroke "M8 2.4L12.5 4V8C12.5 10.8 10.6 12.6 8 13.6C5.4 12.6 3.5 10.8 3.5 8V4Z",
    Info Stroke "O7.5 7.5 5 M7.5 7V10.5 M7.5 4.4V5.6",
    Chip Stroke "M4.5 4.5H11.5V11.5H4.5Z M6.5 2V4.5 M9.5 2V4.5 M6.5 11.5V14 M9.5 11.5V14 M2 6.5H4.5 M2 9.5H4.5 M11.5 6.5H14 M11.5 9.5H14",
    Appearance Stroke "O7.5 7.5 5 M7.5 2.5V12.5 M7.5 5.5H12 M7.5 7.5H12.5 M7.5 9.5H12",
    Reopen Stroke "M6 3L2.5 6.5L6 10 M2.5 6.5H10A3 0 1 10 12.5H6",
    Update Stroke "O7.5 7.5 5 M7.5 10.5V4.7 M5 7.2L7.5 4.7L10 7.2",
    Open Stroke "M9 2.5H13.5V7 M13.5 2.5L7.5 8.5 M11.5 9.5V13.5H2.5V4.5H6.5",
    Tabs Stroke "M2.5 5.5H10.5V13.5H2.5Z M5.5 5.5V2.5H13.5V10.5H10.5",
    Edit Stroke "M10.5 3L13 5.5L5.5 13H3V10.5Z M9 4.5L11.5 7",
    Window Stroke "M2.5 3.5H13.5V12.5H2.5Z M2.5 5.5H13.5",
    Pause Stroke "M5.5 3.5V12.5 M10.5 3.5V12.5",
    Play Stroke "M5 3L12.5 8L5 13Z",
    Folder Stroke "M2.5 12.5V3.5H6.5L8.5 5.5H13.5V12.5Z",
    Camera Stroke "M2.5 4.5H10.5V11.5H2.5Z M10.5 7L13.5 5V11L10.5 9",
    Microphone Stroke "M6 7.5V4.5A2 0 1 10 4.5V7.5A2 0 1 6 7.5Z M4 7.5A4 0 0 12 7.5 M8 11.5V13.5",
    Location Stroke "M8 13.5C5.5 10.5 4 8.6 4 6.5A4 0 1 12 6.5C12 8.6 10.5 10.5 8 13.5Z O8 6.5 1.5",
    Bell Stroke "M4.5 10.5V7A3.5 0 1 11.5 7V10.5L13 12.5H3Z M6.5 14H9.5",
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses_and_stays_on_its_grid() {
        for icon in Icon::ALL {
            let shape = Shape::parse(icon.data().0);
            assert!(
                matches!(shape.0.first(), Some(Cmd::Move(_) | Cmd::Circle(..))),
                "{icon:?} does not start a figure"
            );
            for cmd in &shape.0 {
                let points: Vec<Point> = match *cmd {
                    Cmd::Move(p) | Cmd::Line(p) | Cmd::Arc(.., p) => vec![p],
                    Cmd::Cubic(a, b, c) => vec![a, b, c],
                    Cmd::Circle(c, r) => vec![point(c.x - r, c.y - r), point(c.x + r, c.y + r)],
                    Cmd::Close => vec![],
                };
                for p in points {
                    assert!(
                        (1.4..=14.6).contains(&p.x) && (1.4..=14.6).contains(&p.y),
                        "{icon:?} leaves the grid at {p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn arcs_can_reach_their_end_points() {
        for icon in Icon::ALL {
            let mut at = Point::default();
            for cmd in Shape::parse(icon.data().0).0 {
                if let Cmd::Arc(r, _, _, to) = cmd {
                    let chord = (to.x - at.x).hypot(to.y - at.y);
                    assert!(chord <= r * 2.0 + 0.01, "{icon:?} arc is too small");
                }
                match cmd {
                    Cmd::Move(p) | Cmd::Line(p) | Cmd::Cubic(_, _, p) | Cmd::Arc(.., p) => at = p,
                    _ => {}
                }
            }
        }
    }
}
