//! What Windows knows about the browser's processes. Command lines are only compared,
//! never printed, because they can hold private details.
use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::Security::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::core::{Owned, Result};

fn open(id: u32, rights: PROCESS_ACCESS_RIGHTS) -> Result<Owned<HANDLE>> {
    // SAFETY: The handle is closed by its owner.
    unsafe { OpenProcess(rights, false, id).map(|h| Owned::new(h)) }
}

fn born(process: HANDLE) -> Result<u64> {
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: Outputs are live locals.
    unsafe { GetProcessTimes(process, created, exited, kernel, user)? };
    Ok(u64::from(times[0].dwHighDateTime) << 32 | u64::from(times[0].dwLowDateTime))
}

/// The process and everything it started. A reused process number is older or younger
/// than a real child could be, so creation times are compared as well.
pub fn tree(root: u32) -> Vec<u32> {
    let mut parents = Vec::new();
    // SAFETY: The snapshot is closed by its owner and the entry carries its size.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(|h| Owned::new(h))
        else {
            return vec![root];
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(*snapshot, &mut entry).is_ok();
        while more {
            parents.push((entry.th32ProcessID, entry.th32ParentProcessID));
            more = Process32NextW(*snapshot, &mut entry).is_ok();
        }
    }
    let birth = |id| born(*open(id, PROCESS_QUERY_LIMITED_INFORMATION)?);
    let mut known: HashMap<u32, u64> = HashMap::from([(root, birth(root).unwrap_or(0))]);
    loop {
        let before = known.len();
        for &(id, parent) in &parents {
            if let Some(&since) = known.get(&parent)
                && !known.contains_key(&id)
                && let Ok(at) = birth(id)
                && at >= since
            {
                known.insert(id, at);
            }
        }
        if known.len() == before {
            return known.into_keys().collect();
        }
    }
}

/// Private memory of all processes together.
pub fn private_bytes(ids: &[u32]) -> u64 {
    ids.iter()
        .filter_map(|&id| {
            let process = open(id, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
            let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
            let size = size_of_val(&counters) as u32;
            // SAFETY: The structure is live and larger than the base type it extends.
            unsafe { GetProcessMemoryInfo(*process, (&raw mut counters).cast(), size) }.ok()?;
            Some(counters.PrivateUsage as u64)
        })
        .sum()
}

pub fn command_line(id: u32) -> Result<String> {
    // SAFETY: Windows fills the buffer with a UNICODE_STRING followed by its text and
    // reports the size it needs. The text is copied while the buffer is alive.
    unsafe {
        let process = open(id, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut buffer = vec![0u64; 8192];
        query_command_line(*process, &mut buffer)
    }
}

/// # Safety
/// `process` must be open with the right to query limited information.
unsafe fn query_command_line(process: HANDLE, buffer: &mut [u64]) -> Result<String> {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(
            process: HANDLE,
            class: u32,
            data: *mut std::ffi::c_void,
            size: u32,
            needed: *mut u32,
        ) -> NTSTATUS;
    }
    const COMMAND_LINE: u32 = 60;
    let mut needed = 0;
    // SAFETY: The buffer is aligned for a pointer and its size is passed in bytes.
    unsafe {
        NtQueryInformationProcess(
            process,
            COMMAND_LINE,
            buffer.as_mut_ptr().cast(),
            size_of_val(buffer) as u32,
            &mut needed,
        )
        .ok()?;
        let text = &*buffer.as_ptr().cast::<UNICODE_STRING>();
        let units = std::slice::from_raw_parts(text.Buffer.0, usize::from(text.Length) / 2);
        Ok(String::from_utf16_lossy(units))
    }
}

/// Integrity level of a process whose token Windows restricts, or `None`.
pub fn sandbox(id: u32) -> Result<Option<u32>> {
    // SAFETY: Handles are closed by their owners. The label is read from an aligned
    // buffer that Windows filled for this call.
    unsafe {
        let process = open(id, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut token = HANDLE::default();
        OpenProcessToken(*process, TOKEN_QUERY, &mut token)?;
        let token = Owned::new(token);
        let mut buffer = [0u64; 32];
        let mut used = 0;
        GetTokenInformation(
            *token,
            TokenIntegrityLevel,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut used,
        )?;
        let label = &*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
        let level = *GetSidSubAuthority(label.Label.Sid, 0);
        Ok(IsTokenRestricted(*token).is_ok().then_some(level))
    }
}

/// Ports on which the process or one of its children waits for connections.
pub fn listening(root: u32) -> Vec<u16> {
    let tree = tree(root);
    let mut ports = Vec::new();
    for (family, words, port, owner) in [(AF_INET, 6, 2, 5), (AF_INET6, 14, 5, 13)] {
        let mut size = 0;
        let mut table: Vec<u32> = Vec::new();
        for _ in 0..4 {
            let room = (!table.is_empty()).then(|| table.as_mut_ptr().cast());
            // SAFETY: The buffer has at least the size that the call is told.
            let status = unsafe {
                GetExtendedTcpTable(
                    room,
                    &mut size,
                    false,
                    family.0.into(),
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                )
            };
            if status == 0 && room.is_some() {
                break;
            }
            table = vec![0; size as usize / 4 + 64];
            size = table.len() as u32 * 4;
        }
        // A count, then rows of 32-bit values. Ports are in network byte order.
        let count = table.first().copied().unwrap_or(0) as usize;
        for row in table[1..].chunks_exact(words).take(count) {
            if tree.contains(&row[owner]) {
                ports.push(u16::from_be(row[port] as u16));
            }
        }
    }
    ports
}
