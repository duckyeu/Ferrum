use ferrum_contract::{Lifecycle, MemoryProfile, Metrics, Reading, TabId};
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

/// All fields must be freshly known false before recommending discard.
#[derive(Clone, Copy, Debug, Default)]
pub struct Protections {
    pub pinned: Option<bool>,
    pub loading: Option<bool>,
    pub audio: Option<bool>,
    pub capture: Option<bool>,
    pub transfer: Option<bool>,
    pub unsafe_to_restore: Option<bool>,
    pub other_critical_work: Option<bool>,
}

impl Protections {
    fn clear(self) -> bool {
        let Self {
            pinned,
            loading,
            audio,
            capture,
            transfer,
            unsafe_to_restore,
            other_critical_work,
        } = self;
        [
            pinned,
            loading,
            audio,
            capture,
            transfer,
            unsafe_to_restore,
            other_critical_work,
        ]
        .iter()
        .all(|v| *v == Some(false))
    }
}

/// Supply one entry per web tab. All times share a monotonic origin.
#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub id: TabId,
    pub lifecycle: Lifecycle,
    pub last_used: Duration,
    pub protections: Protections,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Recommendation {
    Disabled,
    InsufficientPressure,
    Cooldown,
    NoEligibleTab,
    ConsiderDiscard {
        id: TabId,
        idle: Duration,
        pressure: Pressure,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub profile: MemoryProfile,
    pub min_idle: Duration,
    pub cooldown: Duration,
}

impl Policy {
    pub fn new(profile: MemoryProfile) -> Self {
        let (idle, cooldown) = match profile {
            MemoryProfile::Disabled => (0, 0),
            MemoryProfile::Conservative => (1800, 300),
            MemoryProfile::Balanced => (900, 120),
            MemoryProfile::Aggressive => (300, 30),
        };
        Self {
            profile,
            min_idle: Duration::from_secs(idle),
            cooldown: Duration::from_secs(cooldown),
        }
    }

    /// At most one proposal. The caller owns the last attempt and all capability checks.
    pub fn recommend(
        &self,
        now: Duration,
        last_attempt: Option<Duration>,
        pressure: Pressure,
        tabs: &[Candidate],
    ) -> Recommendation {
        use Recommendation::*;
        if self.profile == MemoryProfile::Disabled {
            return Disabled;
        }
        if !matches!(pressure, Pressure::Critical)
            && !(pressure == Pressure::High && self.profile != MemoryProfile::Conservative)
        {
            return InsufficientPressure;
        }
        if last_attempt.is_some_and(|t| {
            now.checked_sub(t)
                .is_none_or(|elapsed| elapsed < self.cooldown)
        }) {
            return Cooldown;
        }
        tabs.iter()
            .filter(|t| {
                matches!(
                    t.lifecycle,
                    Lifecycle::Background | Lifecycle::Throttled | Lifecycle::Frozen
                ) && t.protections.clear()
                    && now
                        .checked_sub(t.last_used)
                        .is_some_and(|idle| idle >= self.min_idle)
            })
            .min_by_key(|t| (t.last_used, t.id.0))
            .map_or(NoEligibleTab, |t| ConsiderDiscard {
                id: t.id,
                idle: now - t.last_used,
                pressure,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Duration as D;
    use Recommendation::*;
    fn tab(id: u64, used: u64) -> Candidate {
        Candidate {
            id: TabId(id),
            lifecycle: Lifecycle::Background,
            last_used: D::from_secs(used),
            protections: Protections {
                pinned: Some(false),
                loading: Some(false),
                audio: Some(false),
                capture: Some(false),
                transfer: Some(false),
                unsafe_to_restore: Some(false),
                other_critical_work: Some(false),
            },
        }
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
    fn profiles_and_boundaries() {
        let now = D::from_secs(2000);
        let decide = |profile, p| Policy::new(profile).recommend(now, None, p, &[tab(1, 0)]);
        assert_eq!(
            decide(MemoryProfile::Disabled, Pressure::Critical),
            Disabled
        );
        assert_eq!(
            decide(MemoryProfile::Conservative, Pressure::High),
            InsufficientPressure
        );
        assert_eq!(
            decide(MemoryProfile::Aggressive, Pressure::Unknown),
            InsufficientPressure
        );
        let p = Policy::new(MemoryProfile::Balanced);
        let check =
            |t, tabs: &[Candidate]| p.recommend(now, Some(D::from_secs(t)), Pressure::High, tabs);
        assert_eq!(check(1881, &[tab(1, 0)]), Cooldown);
        assert_eq!(check(2001, &[tab(1, 0)]), Cooldown);
        assert_eq!(check(1880, &[tab(1, 1101), tab(2, 2001)]), NoEligibleTab);
        assert_eq!(
            check(1880, &[tab(1, 1100)]),
            ConsiderDiscard {
                id: TabId(1),
                idle: p.min_idle,
                pressure: Pressure::High
            }
        );
    }
    #[test]
    fn protected_and_active_skipped_before_lru() {
        let mut tabs = [tab(1, 0), tab(2, 0), tab(3, 0), tab(4, 5), tab(5, 2)];
        tabs[0].protections.audio = None;
        tabs[1].protections.transfer = Some(true);
        tabs[2].lifecycle = Lifecycle::Active;
        assert!(matches!(
            Policy::new(MemoryProfile::Aggressive).recommend(
                D::from_secs(500),
                None,
                Pressure::Critical,
                &tabs
            ),
            ConsiderDiscard { id: TabId(5), .. }
        ));
    }
}
