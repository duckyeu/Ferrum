//! Which background page rests next. A pure decision: the host proves that a page may
//! rest, carries the step out and reports what really happened.
use ferrum_contract::{Lifecycle, MemoryProfile, Metrics, Reading, Reason, TabId};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressure {
    Unknown,
    Normal,
    High,
    Critical,
}

impl Pressure {
    /// Physical availability heuristic. Never infer pressure from an estimate.
    pub fn from_metrics(m: &Metrics) -> Self {
        let (Reading::Measured(free), Reading::Measured(total)) =
            (&m.system_available_bytes, &m.system_total_bytes)
        else {
            return Self::Unknown;
        };
        if *total == 0 || free > total {
            Self::Unknown
        } else if *free <= total / 20 {
            Self::Critical
        } else if *free <= total / 10 {
            Self::High
        } else {
            Self::Normal
        }
    }
}

/// Why a page must not rest now. Empty only means that nothing is known against it: the
/// host still asks the page before it closes one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reasons(u16);

impl Reasons {
    pub fn set(&mut self, reason: Reason, on: bool) {
        let bit = 1 << reason as u16;
        self.0 = if on { self.0 | bit } else { self.0 & !bit };
    }

    pub fn has(self, reason: Reason) -> bool {
        self.0 & (1 << reason as u16) != 0
    }

    pub fn first(self) -> Option<Reason> {
        Reason::ALL.into_iter().find(|&r| self.has(r))
    }

    /// A frozen page keeps what was typed and can still answer questions later.
    pub fn allow_freeze(self) -> bool {
        Reason::ALL
            .into_iter()
            .all(|r| !self.has(r) || r.survives_freeze())
    }
}

impl FromIterator<Reason> for Reasons {
    fn from_iter<T: IntoIterator<Item = Reason>>(iter: T) -> Self {
        let mut all = Self::default();
        iter.into_iter().for_each(|r| all.set(r, true));
        all
    }
}

/// One per hidden web page that is alive. All times share a monotonic origin.
#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub id: TabId,
    pub lifecycle: Lifecycle,
    pub hidden_since: Duration,
    /// Nothing is tried before this time, after an attempt without an answer.
    pub not_before: Duration,
    pub reasons: Reasons,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Freeze(TabId),
    Discard(TabId),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// When the next step is due if nothing else happens.
    pub next: Option<Duration>,
}

/// A page that has just been left is likely to be needed again, even without memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    pub freeze: Duration,
    /// Unused this long, a page is closed even if there is memory.
    pub discard: Option<Duration>,
    /// Minimum time in the background when memory or the budget runs out.
    pub grace: Duration,
    /// Hidden pages that may stay alive.
    pub budget: usize,
}

const MINUTE: u64 = 60;

impl Rules {
    /// Nothing for a profile that never acts.
    pub fn new(profile: MemoryProfile, installed: Option<u64>) -> Option<Self> {
        // About one hidden page for every 1.5 GiB. Unknown memory counts as 8 GiB.
        let gib = installed.map_or(8, |bytes| bytes.div_ceil(1 << 30)) as usize;
        let pages = (gib * 2 / 3).clamp(3, 32);
        let (freeze, discard, grace, budget) = match profile {
            MemoryProfile::Disabled => return None,
            MemoryProfile::Conservative => (10, None, 15, pages * 2),
            MemoryProfile::Balanced => (5, Some(120), 10, pages),
            MemoryProfile::Aggressive => (1, Some(15), 2, pages.div_ceil(3)),
        };
        let minutes = |m: u64| Duration::from_secs(m * MINUTE);
        Some(Self {
            freeze: minutes(freeze),
            discard: discard.map(minutes),
            grace: minutes(grace),
            budget,
        })
    }

    pub fn plan(&self, now: Duration, pressure: Pressure, tabs: &[Candidate]) -> Plan {
        let mut plan = Plan::default();
        let mut due = |at: Duration| {
            if at > now {
                plan.next = Some(plan.next.map_or(at, |next| next.min(at)));
            }
            at <= now
        };
        let mut live: Vec<&Candidate> = tabs
            .iter()
            .filter(|t| matches!(t.lifecycle, Lifecycle::Background | Lifecycle::Frozen))
            .collect();
        live.sort_by_key(|t| (t.hidden_since, t.id.0));
        let short = matches!(pressure, Pressure::High | Pressure::Critical);
        let mut over = live.len().saturating_sub(self.budget);
        for tab in live {
            let after = |wait: Duration| (tab.hidden_since + wait).max(tab.not_before);
            if tab.reasons == Reasons::default() {
                let wait = if short || over > 0 {
                    Some(self.discard.map_or(self.grace, |d| d.min(self.grace)))
                } else {
                    self.discard
                };
                // Pages that rest because of the budget make room for the newer ones.
                over = over.saturating_sub(1);
                if wait.is_some_and(|wait| due(after(wait))) {
                    plan.steps.push(Step::Discard(tab.id));
                    continue;
                }
            }
            if tab.lifecycle == Lifecycle::Background
                && tab.reasons.allow_freeze()
                && due(after(self.freeze))
            {
                plan.steps.push(Step::Freeze(tab.id));
            }
        }
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Step::*;

    fn minutes(m: u64) -> Duration {
        Duration::from_secs(m * MINUTE)
    }

    fn tab(id: u64, hidden: u64) -> Candidate {
        Candidate {
            id: TabId(id),
            lifecycle: Lifecycle::Background,
            hidden_since: minutes(hidden),
            not_before: Duration::ZERO,
            reasons: Reasons::default(),
        }
    }

    fn balanced() -> Rules {
        Rules::new(MemoryProfile::Balanced, Some(16 << 30)).unwrap()
    }

    #[test]
    fn measured_only() {
        let mut m = Metrics {
            system_total_bytes: Reading::Measured(100),
            ..Default::default()
        };
        for (free, want) in [
            (Reading::Unavailable, Pressure::Unknown),
            (Reading::Estimated(0), Pressure::Unknown),
            (Reading::Measured(101), Pressure::Unknown),
            (Reading::Measured(5), Pressure::Critical),
            (Reading::Measured(10), Pressure::High),
            (Reading::Measured(11), Pressure::Normal),
        ] {
            m.system_available_bytes = free;
            assert_eq!(Pressure::from_metrics(&m), want);
        }
    }

    #[test]
    fn a_page_freezes_first_and_closes_much_later() {
        let rules = balanced();
        let mut page = tab(1, 10);
        let plan = rules.plan(minutes(14), Pressure::Normal, &[page]);
        assert_eq!((plan.steps, plan.next), (vec![], Some(minutes(15))));
        let plan = rules.plan(minutes(15), Pressure::Normal, &[page]);
        assert_eq!(plan.steps, [Freeze(TabId(1))]);
        page.lifecycle = Lifecycle::Frozen;
        let plan = rules.plan(minutes(15), Pressure::Normal, &[page]);
        assert_eq!((plan.steps, plan.next), (vec![], Some(minutes(130))));
        let plan = rules.plan(minutes(130), Pressure::Normal, &[page]);
        assert_eq!((plan.steps, plan.next), (vec![Discard(TabId(1))], None));
    }

    #[test]
    fn low_memory_closes_after_the_grace_time_only() {
        let rules = balanced();
        let pages = [tab(1, 0), tab(2, 5)];
        let plan = rules.plan(minutes(10), Pressure::High, &pages);
        assert_eq!(plan.steps, [Discard(TabId(1)), Freeze(TabId(2))]);
        assert_eq!(plan.next, Some(minutes(15)));
        // Pressure that nobody measured is no pressure.
        let plan = rules.plan(minutes(10), Pressure::Unknown, &pages);
        assert_eq!(plan.steps, [Freeze(TabId(1)), Freeze(TabId(2))]);
    }

    #[test]
    fn the_budget_closes_the_oldest_pages() {
        let rules = Rules {
            budget: 2,
            ..balanced()
        };
        let mut pages = [tab(4, 3), tab(3, 2), tab(2, 1), tab(1, 0)];
        for page in &mut pages {
            page.lifecycle = Lifecycle::Frozen;
        }
        let plan = rules.plan(minutes(60), Pressure::Normal, &pages);
        assert_eq!(plan.steps, [Discard(TabId(1)), Discard(TabId(2))]);
        // A page that must stay does not save the next one from the budget.
        pages[3].reasons.set(Reason::Typed, true);
        let plan = rules.plan(minutes(60), Pressure::Normal, &pages);
        assert_eq!(plan.steps, [Discard(TabId(2)), Discard(TabId(3))]);
    }

    #[test]
    fn reasons_protect_from_what_they_would_lose() {
        let rules = balanced();
        for reason in Reason::ALL {
            let mut page = tab(1, 0);
            page.reasons.set(reason, true);
            let steps = rules.plan(minutes(500), Pressure::Critical, &[page]).steps;
            if reason.survives_freeze() {
                assert_eq!(steps, [Freeze(TabId(1))], "{reason:?}");
            } else {
                assert_eq!(steps, [], "{reason:?}");
            }
            assert_eq!(page.reasons.first(), Some(reason));
        }
    }

    #[test]
    fn other_states_and_failed_attempts_wait() {
        let rules = balanced();
        for state in [
            Lifecycle::Active,
            Lifecycle::Discarded,
            Lifecycle::Restoring,
        ] {
            let page = Candidate {
                lifecycle: state,
                ..tab(1, 0)
            };
            let plan = rules.plan(minutes(500), Pressure::Critical, &[page]);
            assert_eq!(plan, Plan::default());
        }
        let page = Candidate {
            not_before: minutes(510),
            ..tab(1, 0)
        };
        let plan = rules.plan(minutes(500), Pressure::Critical, &[page]);
        assert_eq!((plan.steps, plan.next), (vec![], Some(minutes(510))));
    }

    #[test]
    fn profiles_differ_and_off_is_off() {
        let rules = |profile, gib: u64| Rules::new(profile, Some(gib << 30));
        assert_eq!(rules(MemoryProfile::Disabled, 8), None);
        let careful = rules(MemoryProfile::Conservative, 8).unwrap();
        let strong = rules(MemoryProfile::Aggressive, 8).unwrap();
        assert_eq!(careful.discard, None);
        assert!(strong.freeze < balanced().freeze && balanced().freeze < careful.freeze);
        assert!(strong.budget < balanced().budget);
        assert_eq!(rules(MemoryProfile::Balanced, 2).unwrap().budget, 3);
        assert_eq!(rules(MemoryProfile::Balanced, 512).unwrap().budget, 32);
    }
}
