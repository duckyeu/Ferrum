//! Engine-independent browser state. No renderer objects or native handles.
#![forbid(unsafe_code)]
pub mod files;
pub mod find;
pub mod navigation;
pub mod profile;
pub mod tabs;
pub mod visits;
