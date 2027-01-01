//! Keeps the promise that the tabs of a group follow each other. These functions only
//! see the snapshot; [`crate::tabs`] calls them around every edit.
use crate::navigation::clean_title;
use ferrum_contract::{Group, GroupColor, GroupId, Snapshot, Tab, TabId};
use std::collections::HashSet;
use std::sync::Arc;

pub const MAX_GROUPS: usize = 100;
const MAX_NAME: usize = 40;

pub fn clean_name(name: &str) -> String {
    clean_title(name).chars().take(MAX_NAME).collect()
}

/// Whether the tab is hidden in a collapsed group.
pub fn hidden(view: &Snapshot, tab: &Tab) -> bool {
    tab.group
        .is_some_and(|id| view.groups.iter().any(|g| g.id == id && g.collapsed))
}

/// The group a moved tab belongs to at its new place. `others` are all other tabs and
/// `old` is its group until now.
pub fn landing<'a>(
    mut others: impl Iterator<Item = &'a Tab> + Clone,
    to: usize,
    old: Option<GroupId>,
) -> Option<GroupId> {
    let single = others.clone().all(|t| t.group != old);
    let (before, after) = match to.checked_sub(1) {
        Some(i) => (others.nth(i), others.next()),
        None => (None, others.next()),
    };
    let (before, after) = (before.and_then(|t| t.group), after.and_then(|t| t.group));
    // Between two tabs of a group it joins. At the edge it stays what it was.
    if before == after && before.is_some() {
        before
    } else if single || before == old || after == old {
        old
    } else {
        None
    }
}

/// Drops memberships that break the promise, and groups without tabs.
pub fn repair(view: &mut Snapshot) {
    let known: HashSet<GroupId> = view.groups.iter().map(|g| g.id).collect();
    let mut seen = HashSet::new();
    let mut last = None;
    for tab in &mut view.tabs {
        let fits = |id: &GroupId| {
            !tab.pinned && known.contains(id) && (last == Some(*id) || seen.insert(*id))
        };
        tab.group = tab.group.filter(fits);
        last = tab.group;
    }
    if seen.len() != view.groups.len() {
        change(view, |list| list.retain(|g| seen.contains(&g.id)));
    }
}

fn change(view: &mut Snapshot, edit: impl FnOnce(&mut Vec<Group>)) {
    let mut list = view.groups.to_vec();
    edit(&mut list);
    view.groups = Arc::from(list);
}

/// Moves a tab behind the last one of a group.
fn behind(view: &mut Snapshot, tab: TabId, group: GroupId) -> Option<usize> {
    let from = view.tabs.iter().position(|t| t.id == tab)?;
    let tab = view.tabs.remove(from);
    let last = view.tabs.iter().rposition(|t| t.group == Some(group));
    // The last member of its own group stays where it is.
    let to = last.map_or(from, |i| i + 1);
    view.tabs.insert(to, tab);
    Some(to)
}

/// Puts a tab into a group or takes it out of its own.
pub fn assign(view: &mut Snapshot, tab: TabId, group: Option<GroupId>) {
    let Some(now) = view.tabs.iter().find(|t| t.id == tab) else {
        return;
    };
    if now.pinned || now.group == group {
        return;
    }
    let Some(edge) = group.or(now.group) else {
        return;
    };
    if let Some(at) = behind(view, tab, edge) {
        view.tabs[at].group = group;
    }
    repair(view);
}

/// Returns false if there are too many groups.
pub fn create(view: &mut Snapshot, tab: TabId, name: &str, color: GroupColor) -> bool {
    if view.groups.len() >= MAX_GROUPS {
        return false;
    }
    let last = view.groups.iter().map(|g| g.id.0).max().unwrap_or(0);
    let id = GroupId(last + 1);
    assign(view, tab, None);
    if let Some(tab) = view.tabs.iter_mut().find(|t| t.id == tab && !t.pinned) {
        tab.group = Some(id);
        change(view, |list| {
            list.push(Group {
                id,
                name: clean_name(name),
                color,
                collapsed: false,
            });
        });
    }
    true
}

pub fn edit(view: &mut Snapshot, id: GroupId, edit: impl FnOnce(&mut Group)) {
    change(view, |list| {
        if let Some(group) = list.iter_mut().find(|g| g.id == id) {
            edit(group);
        }
    });
}

/// The visible tab nearest to a place, if there is any outside of the given group.
pub fn nearest(view: &Snapshot, index: usize, without: Option<GroupId>) -> Option<TabId> {
    let shown = view
        .tabs
        .iter()
        .enumerate()
        .filter(|(_, t)| !hidden(view, t) && (without.is_none() || t.group != without));
    // To the right first, as after closing a tab.
    let far = |i: usize| {
        if i >= index {
            2 * (i - index)
        } else {
            2 * (index - i) + 1
        }
    };
    shown.min_by_key(|(i, _)| far(*i)).map(|(_, t)| t.id)
}

/// Moves a group past its neighbour, which can be a whole group too.
pub fn shift(view: &mut Snapshot, id: GroupId, forward: bool) {
    let inside = |t: &Tab| t.group == Some(id);
    let Some(start) = view.tabs.iter().position(inside) else {
        return;
    };
    let end = view.tabs.iter().rposition(inside).map_or(start, |i| i + 1);
    let next = if forward {
        Some(end)
    } else {
        start.checked_sub(1)
    };
    let Some(neighbour) = next.and_then(|i| view.tabs.get(i)).filter(|t| !t.pinned) else {
        return;
    };
    let same = |t: &&Tab| neighbour.group.is_some() && t.group == neighbour.group;
    let count = view.tabs.iter().filter(same).count().max(1);
    if forward {
        view.tabs[start..end + count].rotate_left(end - start);
    } else {
        view.tabs[start - count..end].rotate_left(count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A letter is a tab, its case decides nothing, digits before it name the group and
    /// `!` pins it.
    fn view(text: &str) -> Snapshot {
        let mut view = Snapshot::default();
        for (i, word) in text.split(' ').enumerate() {
            let pinned = word.starts_with('!');
            let word = word.trim_start_matches('!');
            let digits = word.trim_end_matches(char::is_alphabetic);
            let group = digits.parse().ok().map(GroupId);
            view.tabs.push(Tab {
                id: TabId(i as u64),
                title: word.trim_start_matches(digits).into(),
                group,
                pinned,
                ..Tab::default()
            });
            if let Some(id) = group
                && view.groups.iter().all(|g| g.id != id)
            {
                change(&mut view, |list| {
                    list.push(Group {
                        id,
                        name: String::new(),
                        color: GroupColor::Blue,
                        collapsed: false,
                    });
                });
            }
        }
        view
    }

    fn text(view: &Snapshot) -> String {
        let word = |t: &Tab| match t.group {
            Some(GroupId(n)) => format!("{n}{}", t.title),
            None => t.title.clone(),
        };
        view.tabs.iter().map(word).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn repairs_what_a_profile_cannot_promise() {
        let mut v = view("!1a 1b c 1d 2e 2f");
        repair(&mut v);
        assert_eq!(text(&v), "a 1b c d 2e 2f");
        assert_eq!(v.groups.len(), 2);
        v.tabs.truncate(4);
        repair(&mut v);
        assert_eq!(v.groups.len(), 1);
        v.groups = Arc::default();
        repair(&mut v);
        assert_eq!(text(&v), "a b c d");
    }

    #[test]
    fn members_join_at_the_end_and_leave_behind_it() {
        let mut v = view("a 1b 1c 1d e");
        assign(&mut v, TabId(0), Some(GroupId(1)));
        assert_eq!(text(&v), "1b 1c 1d 1a e");
        assign(&mut v, TabId(1), None);
        assert_eq!(text(&v), "1c 1d 1a b e");
        assert!(create(&mut v, TabId(2), " Work\n", GroupColor::Red));
        assert_eq!(text(&v), "1d 1a 2c b e");
        assert_eq!(v.groups[1].name, "Work");
        // The only member of a group can go to another one.
        assign(&mut v, TabId(2), Some(GroupId(1)));
        assert_eq!(text(&v), "1d 1a 1c b e");
        assert_eq!(v.groups.len(), 1);
        for id in [3, 0, 2] {
            assign(&mut v, TabId(id), None);
        }
        assert!(v.groups.is_empty());
        let mut v = view("!a b");
        create(&mut v, TabId(0), "", GroupColor::Red);
        assert!(v.groups.is_empty(), "a pinned tab has no group");
    }

    #[test]
    fn a_moved_tab_joins_between_members_and_leaves_beyond_them() {
        let v = view("a 1b 1c d 2e");
        let land = |id: u64, to: usize| {
            let old = v.tabs[id as usize].group;
            let others = v.tabs.iter().filter(move |t| t.id != TabId(id));
            landing(others, to, old).map_or(0, |g| g.0)
        };
        assert_eq!([0, 1, 2].map(|to| land(0, to)), [0, 1, 0]);
        // At the edge a member stays one.
        assert_eq!([0, 1, 2, 3, 4].map(|to| land(1, to)), [0, 1, 1, 0, 0]);
        // A group of one goes along, but not into another group.
        assert_eq!([0, 1, 2, 3].map(|to| land(4, to)), [2, 2, 1, 2]);
    }

    #[test]
    fn whole_groups_move_past_their_neighbours() {
        let mut v = view("!p 1a 1b c 2d 2e");
        shift(&mut v, GroupId(1), false);
        assert_eq!(text(&v), "p 1a 1b c 2d 2e");
        shift(&mut v, GroupId(1), true);
        assert_eq!(text(&v), "p c 1a 1b 2d 2e");
        shift(&mut v, GroupId(1), true);
        shift(&mut v, GroupId(1), true);
        assert_eq!(text(&v), "p c 2d 2e 1a 1b");
        shift(&mut v, GroupId(1), false);
        assert_eq!(text(&v), "p c 1a 1b 2d 2e");
    }

    #[test]
    fn the_nearest_visible_tab_is_outside_of_collapsed_groups() {
        let mut v = view("a 1b 1c d");
        assert_eq!(nearest(&v, 1, Some(GroupId(1))), Some(TabId(0)));
        assert_eq!(nearest(&v, 2, Some(GroupId(1))), Some(TabId(3)));
        edit(&mut v, GroupId(1), |g| g.collapsed = true);
        assert_eq!(nearest(&v, 2, None), Some(TabId(3)));
        assert!(hidden(&v, &v.tabs[1]) && !hidden(&v, &v.tabs[3]));
        let v = view("1b 1c");
        assert_eq!(nearest(&v, 0, Some(GroupId(1))), None);
    }
}
