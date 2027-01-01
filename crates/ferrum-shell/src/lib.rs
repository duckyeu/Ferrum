//! Ferrum's window: tabs, address field, menus and local pages. It draws itself, knows
//! no engine objects and changes the browser only through commands.
#![cfg(windows)]
#![forbid(unsafe_code)]

mod app;
mod filter;
mod form;
mod groups;
mod menu;
mod omnibox;
mod overlay;
mod page_menu;
mod pages;
mod question;
mod shield;
mod sidebar;
mod siteinfo;
mod tabs;
mod tabsearch;
#[cfg(test)]
mod tests;
mod theme;
mod toolbar;
mod widgets;
mod window;

pub use window::Window;
