//! What a person does with the browser, topic by topic.
mod downloads;
mod engine;
mod keyboard;
mod library;
mod lifecycle;
mod pages;
mod session;
mod web;

use crate::Case;

pub const ALL: &[Case] = &[
    ("engine-probe", engine::probe),
    ("engine-sandbox", engine::sandbox),
    ("pages-travel", pages::travel),
    ("pages-failure", pages::failure),
    ("pages-links", pages::links),
    ("keyboard-page", keyboard::page),
    ("keyboard-menus", keyboard::menus),
    ("keyboard-find", keyboard::find),
    ("keyboard-address", keyboard::address),
    ("session-layouts", session::layouts),
    ("session-restore", session::restore),
    ("session-settings", session::settings),
    ("session-storage", session::storage),
    ("lifecycle-hidden", lifecycle::hidden),
    ("library-files", library::files),
    ("lifecycle-freeze", lifecycle::freeze),
    ("lifecycle-rest", lifecycle::rest),
    ("lifecycle-protect", lifecycle::protect),
    ("lifecycle-free", lifecycle::free),
    ("lifecycle-sleep", lifecycle::sleep),
    ("lifecycle-forms", lifecycle::forms),
    ("lifecycle-unload", lifecycle::unload),
    ("downloads-names", downloads::names),
    ("downloads-control", downloads::control),
    ("downloads-danger", downloads::danger),
    ("downloads-place", downloads::place),
    ("downloads-leave", downloads::leave),
    ("web-menus", web::menus),
    ("web-fullscreen", web::fullscreen),
    ("web-tools", web::tools),
];
