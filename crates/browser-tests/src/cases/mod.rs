//! What a person does with the browser, topic by topic.
mod downloads;
mod engine;
mod keyboard;
mod library;
mod lifecycle;
mod pages;
mod privacy;
mod security;
mod session;
mod web;

use crate::Case;

pub const ALL: &[Case] = &[
    ("engine-probe", engine::probe),
    ("engine-sandbox", engine::sandbox),
    ("security-launch", security::launch),
    ("security-certificate", security::certificate),
    ("security-unload", security::unload),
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
    ("session-groups", session::groups),
    ("session-storage", session::storage),
    ("library-files", library::files),
    ("library-clear", library::clear),
    ("library-exit", library::exit),
    ("library-search", library::search),
    ("privacy-shield", privacy::shield),
    ("privacy-cookies", privacy::cookies),
    ("privacy-signal", privacy::signal),
    ("privacy-https", privacy::https),
    ("privacy-dns", privacy::dns),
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
