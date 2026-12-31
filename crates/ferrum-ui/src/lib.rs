//! Ferrum's native interface toolkit.
//!
//! It never owns a message loop. The host pumps Win32 messages and the toolkit reacts:
//! a view function rebuilds the element tree, [`layout`] places it, [`scene`] compares the
//! result with what is on screen and only the damaged part is painted. Nothing runs while
//! nothing changes.
//!
//! Everything above [`win`] is free of window handles and is tested without a desktop.
#![cfg(windows)]

pub mod access;
pub mod color;
pub mod editor;
pub mod element;
pub mod geom;
pub mod layout;
pub mod motion;
pub mod runtime;
pub mod scene;
pub mod shape;
pub mod text;
pub mod win;

/// Stable identity of an element across frames. Zero means anonymous.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub u64);

impl Id {
    pub const NONE: Self = Self(0);

    pub const fn new(name: &str) -> Self {
        let bytes = name.as_bytes();
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut i = 0;
        while i < bytes.len() {
            hash = (hash ^ bytes[i] as u64).wrapping_mul(0x0100_0000_01b3);
            i += 1;
        }
        Self(hash)
    }

    /// A distinct identity for one of many similar elements, such as a tab.
    pub const fn with(self, key: u64) -> Self {
        // SplitMix64 finalizer: neighbouring keys must not collide or cluster.
        let mut z = self.0 ^ key.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        Self(z ^ (z >> 31))
    }
}

#[cfg(test)]
mod tests {
    use super::Id;
    use std::collections::HashSet;

    #[test]
    fn derived_ids_are_distinct() {
        let roots = ["tab", "tab.close", "row"].map(Id::new);
        let ids: HashSet<_> = roots
            .iter()
            .flat_map(|id| (0..5000).map(|k| id.with(k)))
            .chain(roots)
            .collect();
        assert_eq!(ids.len(), 15_003);
        assert!(!ids.contains(&Id::NONE));
    }
}
