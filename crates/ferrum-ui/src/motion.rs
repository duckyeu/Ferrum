//! Critically damped springs. They can be redirected at any moment and keep their
//! speed, so an interrupted animation never jumps and never has to finish first.
use crate::Id;
use std::collections::HashMap;

/// Angular frequency. The value covers 95 % of the distance after about 4.7 / ω seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion(pub f32);

/// Hover, press and focus: about 80 ms.
pub const QUICK: Motion = Motion(60.0);
/// Panels, tabs and indicators changing place: about 160 ms.
pub const SMOOTH: Motion = Motion(30.0);
/// Large surfaces: about 220 ms.
pub const CALM: Motion = Motion(21.0);

#[derive(Clone, Copy, Debug)]
struct Track {
    value: f32,
    speed: f32,
    target: f32,
    /// Distance at the start, which decides when the rest is too small to see.
    span: f32,
    frame: u64,
    stepped: u64,
}

impl Track {
    fn step(&mut self, motion: Motion, dt: f32) {
        let w = motion.0;
        let offset = self.value - self.target;
        let c = self.speed + w * offset;
        let decay = (-w * dt).exp();
        self.value = self.target + (offset + c * dt) * decay;
        self.speed = (self.speed - c * w * dt) * decay;
        // Never more than a fifth of a pixel, and invisible for opacities.
        let rest = (0.002 * self.span).clamp(0.002, 0.2);
        if (self.value - self.target).abs() < rest && self.speed.abs() < rest * w {
            self.value = self.target;
            self.speed = 0.0;
        }
    }
}

/// Holds one spring per element and channel. A spring that no view asked for in the
/// last frame belongs to an element that is gone and is dropped.
#[derive(Default)]
pub struct Animator {
    tracks: HashMap<(Id, u8), Track>,
    frame: u64,
    dt: f32,
    moving: bool,
    pub reduced: bool,
}

impl Animator {
    pub fn begin(&mut self, dt: f32) {
        self.frame += 1;
        self.dt = dt.clamp(0.0, 0.05);
        self.moving = false;
    }

    /// True while something still moves and another frame is needed.
    pub fn end(&mut self) -> bool {
        let frame = self.frame;
        self.tracks.retain(|_, t| t.frame == frame);
        self.moving
    }

    pub fn value(&mut self, id: Id, channel: u8, target: f32, motion: Motion) -> f32 {
        self.value_from(id, channel, target, target, motion)
    }

    /// `start` applies when the element appears for the first time.
    pub fn value_from(
        &mut self,
        id: Id,
        channel: u8,
        start: f32,
        target: f32,
        motion: Motion,
    ) -> f32 {
        let frame = self.frame;
        let track = self.tracks.entry((id, channel)).or_insert(Track {
            value: start,
            speed: 0.0,
            target,
            span: (target - start).abs(),
            frame,
            stepped: frame,
        });
        track.frame = frame;
        if track.target != target {
            track.target = target;
            track.span = (target - track.value).abs();
        }
        if self.reduced {
            track.value = target;
            track.speed = 0.0;
            return target;
        }
        if track.stepped != frame {
            track.stepped = frame;
            track.step(motion, self.dt);
        }
        self.moving |= track.value != target || track.speed != 0.0;
        track.value
    }

    /// Places a value without a transition, for things that follow the pointer.
    pub fn set(&mut self, id: Id, channel: u8, value: f32) -> f32 {
        let frame = self.frame;
        self.tracks.insert(
            (id, channel),
            Track {
                value,
                speed: 0.0,
                target: value,
                span: 0.0,
                frame,
                stepped: frame,
            },
        );
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 240.0;

    fn run(animator: &mut Animator, target: f32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|_| {
                animator.begin(DT);
                let v = animator.value_from(Id(1), 0, 0.0, target, SMOOTH);
                animator.end();
                v
            })
            .collect()
    }

    #[test]
    fn settles_exactly_and_then_asks_for_no_more_frames() {
        let mut a = Animator::default();
        let values = run(&mut a, 100.0, 240);
        assert!(values.windows(2).all(|w| w[1] >= w[0]), "overshoot");
        assert_eq!(*values.last().unwrap(), 100.0);
        a.begin(DT);
        a.value(Id(1), 0, 100.0, SMOOTH);
        assert!(!a.end(), "idle animator keeps the window awake");
    }

    #[test]
    fn redirecting_keeps_position_and_speed() {
        let mut a = Animator::default();
        let before = run(&mut a, 100.0, 12);
        let after = run(&mut a, 0.0, 2);
        let (last, step) = (before[11], before[11] - before[10]);
        assert!(after[0] > last - step.abs() * 2.0, "jumped when redirected");
        assert_eq!(*run(&mut a, 0.0, 400).last().unwrap(), 0.0);
    }

    #[test]
    fn frame_rate_does_not_change_the_path() {
        let end = |dt: f32, frames: usize| {
            let mut a = Animator::default();
            let mut v = 0.0;
            for i in 0..=frames {
                a.begin(if i == 0 { 0.0 } else { dt });
                v = a.value_from(Id(1), 0, 0.0, 1.0, SMOOTH);
                a.end();
            }
            v
        };
        assert!((end(1.0 / 60.0, 6) - end(1.0 / 240.0, 24)).abs() < 1e-3);
    }

    #[test]
    fn reduced_motion_arrives_at_once_and_gone_elements_are_forgotten() {
        let mut a = Animator {
            reduced: true,
            ..Default::default()
        };
        assert_eq!(run(&mut a, 40.0, 1), [40.0]);
        a.begin(DT);
        assert!(!a.end());
        assert!(a.tracks.is_empty());
    }
}
