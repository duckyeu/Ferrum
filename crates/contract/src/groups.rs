//! Tabs that belong together.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GroupId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GroupColor {
    #[default]
    Blue,
    Green,
    Yellow,
    Orange,
    Red,
    Purple,
    Grey,
}

impl GroupColor {
    pub const ALL: [Self; 7] = [
        Self::Blue,
        Self::Green,
        Self::Yellow,
        Self::Orange,
        Self::Red,
        Self::Purple,
        Self::Grey,
    ];
}

/// Its tabs follow each other and are never pinned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: GroupId,
    /// May be empty.
    pub name: String,
    #[serde(default)]
    pub color: GroupColor,
    /// Shows only the name. The selected tab is never inside.
    #[serde(default)]
    pub collapsed: bool,
}
