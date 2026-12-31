//! Windows chrome for the browser. Owns HWNDs, never engine objects.
#![cfg(windows)]

mod layout;
#[cfg(test)]
mod layout_tests;
mod menu;
mod pages;
mod paint;
mod platform;
mod scene;
mod window;
pub use window::Window;
