//! Windows, painting and system services.
mod clipboard;
mod clock;
mod gfx;
mod ime;
mod paint;
mod proc;
pub mod shot;
mod stage;
pub mod system;
mod window;

pub use window::{Appearance, Options, Window};
pub use windows::core::w;

/// Lossless for the coordinates and sizes a window can have.
pub(crate) fn px(v: f32) -> i32 {
    v.round() as i32
}
