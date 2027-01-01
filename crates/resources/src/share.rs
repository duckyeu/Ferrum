//! Divides measured processes between the tabs that use them.
use crate::Process;
use ferrum_contract::{Cost, Reading, TabId};
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

/// A process that only one tab uses is measured for that tab. A shared one is divided
/// evenly, which is an estimate. Processes that vanished make a tab unavailable only if
/// none is left.
pub fn costs<S: BuildHasher>(
    owners: &HashMap<TabId, HashSet<u32>, S>,
    processes: &[Process],
) -> HashMap<TabId, Cost> {
    let known: HashMap<u32, &Process> = processes.iter().map(|p| (p.id, p)).collect();
    let mut users: HashMap<u32, u32> = HashMap::new();
    for id in owners.values().flatten() {
        *users.entry(*id).or_default() += 1;
    }
    let cost = |ids: &HashSet<u32>| {
        let live = || {
            ids.iter()
                .filter_map(|id| Some((*known.get(id)?, users[id])))
        };
        let shared = live().any(|(_, users)| users > 1);
        let bytes = live().map(|(p, users)| match p.private_bytes {
            Reading::Measured(v) => Some(v / u64::from(users)),
            _ => None,
        });
        let cpu = live().map(|(p, users)| match p.cpu_percent {
            Reading::Measured(v) => Some(v / f64::from(users)),
            _ => None,
        });
        let any = live().next().is_some();
        Cost {
            private_bytes: reading(any, shared, bytes.sum()),
            cpu_percent: reading(any, shared, cpu.sum()),
            shared,
        }
    };
    owners.iter().map(|(&tab, ids)| (tab, cost(ids))).collect()
}

fn reading<T>(any: bool, shared: bool, sum: Option<T>) -> Reading<T> {
    match sum {
        Some(v) if any && shared => Reading::Estimated(v),
        Some(v) if any => Reading::Measured(v),
        _ => Reading::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Reading::*;

    #[test]
    fn shared_processes_are_divided_and_marked() {
        let process = |id, bytes, cpu| Process {
            id,
            private_bytes: bytes,
            cpu_percent: cpu,
        };
        let processes = [
            process(1, Measured(100), Measured(4.0)),
            process(2, Measured(30), Measured(1.0)),
            process(3, Measured(50), Unavailable),
            process(9, Measured(999), Measured(9.0)),
        ];
        let owners: HashMap<_, _> = [
            (1, vec![1, 2]),
            (2, vec![1]),
            (3, vec![3, 77]),
            (4, vec![77]),
            (5, vec![]),
        ]
        .map(|(tab, ids)| (TabId(tab), HashSet::from_iter(ids)))
        .into();
        let costs = costs(&owners, &processes);
        let of = |tab| &costs[&TabId(tab)];
        assert_eq!(of(1).private_bytes, Estimated(80));
        assert_eq!(of(1).cpu_percent, Estimated(3.0));
        assert_eq!(of(2).private_bytes, Estimated(50));
        assert!(of(1).shared && of(2).shared && !of(3).shared);
        assert_eq!(of(3).private_bytes, Measured(50));
        assert_eq!(of(3).cpu_percent, Unavailable);
        assert_eq!(*of(4), Cost::default());
        assert_eq!(*of(5), Cost::default());
    }
}
