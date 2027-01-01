use crate::Process;
use ferrum_contract::{
    Metrics,
    Reading::{Measured, Unavailable},
};
use std::{
    collections::{HashMap, HashSet},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, FILETIME, GetLastError, INVALID_HANDLE_VALUE, STILL_ACTIVE},
    System::{
        Diagnostics::ToolHelp::*, Power::*, ProcessStatus::*, SystemInformation::*, Threading::*,
    },
};

type Children = HashMap<u32, Vec<u32>>;
type Times = HashMap<(u32, u64), u64>;
pub(super) struct Baseline {
    at: Instant,
    times: Times,
    cores: u32,
}

#[derive(Default)]
struct Tree {
    times: Times,
    /// Private bytes of the processes that could be read.
    private: HashMap<u32, u64>,
}

impl Baseline {
    fn percent(&self, prior: &Self) -> Option<f64> {
        let seconds = self.at.checked_duration_since(prior.at)?.as_secs_f64();
        if seconds == 0.
            || self.cores == 0
            || prior.cores != self.cores
            || self.times.len() != prior.times.len()
        {
            return None;
        }
        let ticks = self.times.iter().try_fold(0u64, |sum, (key, now)| {
            sum.checked_add(now.checked_sub(*prior.times.get(key)?)?)
        })?;
        Some((ticks as f64 / 100_000. / seconds / self.cores as f64).min(100.))
    }

    fn percent_of(&self, prior: &Self, key: &(u32, u64)) -> Option<f64> {
        let seconds = self.at.checked_duration_since(prior.at)?.as_secs_f64();
        let ticks = self.times.get(key)?.checked_sub(*prior.times.get(key)?)?;
        let share = ticks as f64 / 100_000. / seconds / self.cores as f64;
        (share.is_finite() && prior.cores == self.cores).then_some(share.min(100.))
    }
}

fn snapshot() -> Option<Children> {
    // SAFETY: process-only snapshot ignores the PID argument.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: successful snapshot transfers one CloseHandle obligation.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut children = Children::new();
    // SAFETY: handle owns a live snapshot and entry is sized and writable.
    if unsafe { Process32FirstW(handle.as_raw_handle(), &mut entry) } == 0 {
        return None;
    }
    loop {
        children
            .entry(entry.th32ParentProcessID)
            .or_default()
            .push(entry.th32ProcessID);
        // SAFETY: same handle and buffer remain live through enumeration.
        if unsafe { Process32NextW(handle.as_raw_handle(), &mut entry) } == 0 {
            // SAFETY: read the calling thread's error immediately after failure.
            return (unsafe { GetLastError() } == ERROR_NO_MORE_FILES).then_some(children);
        }
    }
}

fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

struct Counters {
    born: u64,
    cpu: u64,
    memory: Option<(u64, u64)>,
}

fn read(pid: u32, parent: u64, cutoff: u64) -> Option<Counters> {
    // SAFETY: request query-only access to a candidate in the snapshot tree.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: OpenProcess returned an owned non-null kernel handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let [mut start, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: four distinct initialized output buffers and a live query handle.
    if unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &mut start,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return None;
    }
    let born = ticks(start);
    if born == 0 || born > cutoff {
        return None;
    }
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of_val(&counters) as u32;
    counters.cb = size;
    // SAFETY: EX extends the base counters and size describes the entire buffer.
    let memory = (born >= parent
        && unsafe {
            K32GetProcessMemoryInfo(handle.as_raw_handle(), (&raw mut counters).cast(), size)
        } != 0)
        .then_some((counters.PrivateUsage as u64, counters.WorkingSetSize as u64));
    // The exit FILETIME is undefined for running processes.
    let mut status = 0;
    // SAFETY: the same query handle is live and status is writable.
    if unsafe { GetExitCodeProcess(handle.as_raw_handle(), &mut status) } == 0
        || status != STILL_ACTIVE as u32
    {
        return None;
    }
    Some(Counters {
        born,
        cpu: ticks(kernel).checked_add(ticks(user))?,
        memory,
    })
}

fn aggregate(
    root: u32,
    children: Children,
    mut read: impl FnMut(u32, u64) -> Option<Counters>,
    m: &mut Metrics,
) -> Option<Tree> {
    let mut stack = vec![(root, 0)];
    let mut seen = HashSet::new();
    let Tree {
        mut times,
        mut private,
    } = Tree::default();
    let mut bytes = Some((0u64, 0u64));
    while let Some((pid, parent)) = stack.pop() {
        if !seen.insert(pid) {
            continue;
        }
        let p = read(pid, parent)?;
        // An older child belongs to a previous incarnation of the parent PID.
        if p.born < parent {
            continue;
        }
        times.insert((pid, p.born), p.cpu);
        if let Some((bytes, _)) = p.memory {
            private.insert(pid, bytes);
        }
        bytes = bytes.and_then(|(private, resident)| {
            let (a, b) = p.memory?;
            Some((private.checked_add(a)?, resident.checked_add(b)?))
        });
        if let Some(ids) = children.get(&pid) {
            stack.extend(ids.iter().map(|&id| (id, p.born)));
        }
    }
    m.process_count = Measured(times.len().try_into().ok()?);
    if let Some((private, resident)) = bytes {
        m.private_bytes = Measured(private);
        m.working_set_bytes = Measured(resident);
    }
    Some(Tree { times, private })
}

/// The process and its descendants.
pub(super) fn family(root: u32) -> Option<HashSet<u32>> {
    let mut cutoff = FILETIME::default();
    // SAFETY: As in `sample`.
    unsafe { GetSystemTimePreciseAsFileTime(&mut cutoff) };
    let tree = aggregate(
        root,
        snapshot()?,
        |pid, parent| read(pid, parent, ticks(cutoff)),
        &mut Metrics::default(),
    )?;
    Some(tree.times.into_keys().map(|key| key.0).collect())
}

pub(super) fn system_memory(m: &mut Metrics) {
    let mut ram = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: writable buffer includes the required structure size.
    if unsafe { GlobalMemoryStatusEx(&mut ram) } != 0
        && ram.ullTotalPhys > 0
        && ram.ullAvailPhys <= ram.ullTotalPhys
    {
        m.system_available_bytes = Measured(ram.ullAvailPhys);
        m.system_total_bytes = Measured(ram.ullTotalPhys);
    }
}

pub(super) fn sample(previous: &mut Option<Baseline>, m: &mut Metrics) -> Vec<Process> {
    system_memory(m);
    let mut power = SYSTEM_POWER_STATUS::default();
    // SAFETY: power is a writable status buffer.
    if unsafe { GetSystemPowerStatus(&mut power) } != 0 {
        match power.ACLineStatus {
            1 => m.on_battery = Measured(false),
            0 if power.BatteryFlag & 128 == 0 => m.on_battery = Measured(true),
            _ => {}
        }
    }
    let prior = previous.take();
    let mut cutoff = FILETIME::default();
    // SAFETY: writable timestamp. Reject identities born after enumeration began.
    unsafe { GetSystemTimePreciseAsFileTime(&mut cutoff) };
    let Some(children) = snapshot() else {
        return Vec::new();
    };
    let at = Instant::now();
    let Some(Tree { times, private }) = aggregate(
        std::process::id(),
        children,
        |pid, parent| read(pid, parent, ticks(cutoff)),
        m,
    ) else {
        return Vec::new();
    };
    // SAFETY: documented sentinel includes all processor groups.
    let cores = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    let now = Baseline { at, times, cores };
    if let Some(percent) = prior.as_ref().and_then(|old| now.percent(old)) {
        m.cpu_percent = Measured(percent)
    }
    let list = now.times.keys().map(|key| Process {
        id: key.0,
        private_bytes: private.get(&key.0).map_or(Unavailable, |&b| Measured(b)),
        cpu_percent: prior
            .as_ref()
            .and_then(|old| now.percent_of(old, key))
            .map_or(Unavailable, Measured),
    });
    let list = list.collect();
    *previous = Some(now);
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalized_and_identity_sensitive() {
        let at = Instant::now();
        let old = Baseline {
            at,
            times: HashMap::from([((5, 10), 0)]),
            cores: 4,
        };
        let mut current = Baseline {
            at: at + std::time::Duration::from_secs(1),
            times: HashMap::from([((5, 10), 10_000_000)]),
            cores: 4,
        };
        assert_eq!(current.percent(&old), Some(25.0));
        assert_eq!(current.percent_of(&old, &(5, 10)), Some(25.0));
        assert_eq!(current.percent_of(&old, &(6, 10)), None);
        current.times = HashMap::from([((5, 11), 15_000_000)]);
        assert_eq!(current.percent(&old), None);
        assert_eq!(old.percent(&old), None);
    }
    #[test]
    fn duplicate_cycle_stale_parent_and_failures() {
        let children = Children::from([(1, vec![2, 2, 3]), (2, vec![1]), (3, vec![4])]);
        for failure in 0..3 {
            let mut m = Metrics::default();
            let tree = aggregate(
                1,
                children.clone(),
                |id, _| {
                    assert_ne!(id, 4);
                    if id == 2 && failure == 1 {
                        return None;
                    }
                    Some(Counters {
                        born: if id == 3 { 5 } else { 10 },
                        cpu: 0,
                        memory: (id != 2 || failure != 2).then_some((5, 9)),
                    })
                },
                &mut m,
            );
            if failure == 1 {
                assert!(tree.is_none());
                assert_eq!(m.process_count, Unavailable);
            } else {
                assert_eq!(m.process_count, Measured(2));
                let known = tree.map(|t| t.private.len());
                assert_eq!(known, Some(if failure == 0 { 2 } else { 1 }));
            }
            assert_eq!(
                m.private_bytes,
                if failure == 0 {
                    Measured(10)
                } else {
                    Unavailable
                }
            );
            assert_eq!(
                m.working_set_bytes,
                if failure == 0 {
                    Measured(18)
                } else {
                    Unavailable
                }
            );
        }
    }
}
