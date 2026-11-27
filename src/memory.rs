use std::{collections::{HashMap, HashSet}, mem::size_of};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },

        Threading::{GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // Only handles obtained from Toolhelp or OpenProcess are stored here.
        unsafe { let _ = CloseHandle(self.0); }
    }
}

pub fn private_working_set() -> Option<u64> {
    let pid = std::process::id();
    let mut total = process_bytes(unsafe { GetCurrentProcess() })?;
    for child in webview_children(pid, process_snapshot()?) {
        // A child can exit after the snapshot, so a failed query is skipped.
        if let Ok(handle) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, child) } {
            let handle = OwnedHandle(handle);
            if let Some(bytes) = process_bytes(handle.0) {
                total = total.saturating_add(bytes);
            }
        }
    }
    Some(total)
}

fn process_bytes(process: HANDLE) -> Option<u64> {
    use windows::Wdk::System::{
        SystemServices::VM_COUNTERS_EX2,
        Threading::{NtQueryInformationProcess, ProcessVmCounters},
    };
    let mut counters = VM_COUNTERS_EX2::default();
    let size = size_of::<VM_COUNTERS_EX2>() as u32;
    let mut returned = 0;
    // The typed buffer and both output pointers remain valid for this call.
    let status = unsafe {
        NtQueryInformationProcess(process, ProcessVmCounters,
            std::ptr::addr_of_mut!(counters).cast(), size, &mut returned)
    };
    (status.0 >= 0 && returned == size).then_some(counters.PrivateWorkingSetSize as u64)
}

fn process_snapshot() -> Option<Vec<(u32, u32, bool)>> {
    let snapshot = OwnedHandle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    unsafe { Process32FirstW(snapshot.0, &mut entry) }.ok()?;
    let mut processes = Vec::new();
    loop {
        let end = entry.szExeFile.iter().position(|ch| *ch == 0).unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
        processes.push((
            entry.th32ProcessID,
            entry.th32ParentProcessID,
            name.eq_ignore_ascii_case("msedgewebview2.exe"),
        ));
        if unsafe { Process32NextW(snapshot.0, &mut entry) }.is_err() {
            return Some(processes);
        }
    }
}

fn webview_children(root: u32, processes: Vec<(u32, u32, bool)>) -> Vec<u32> {
    let mut by_parent = HashMap::<u32, Vec<(u32, bool)>>::new();
    for (pid, parent, is_webview) in processes {
        by_parent.entry(parent).or_default().push((pid, is_webview));
    }
    let mut pending = vec![root];
    let mut visited = HashSet::from([root]);
    let mut result = Vec::new();
    while let Some(parent) = pending.pop() {
        if let Some(children) = by_parent.remove(&parent) {
            for (pid, is_webview) in children {
                if visited.insert(pid) {
                    pending.push(pid);
                    if is_webview {
                        result.push(pid);
                    }
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolates_the_silent_process_tree() {
        let processes = vec![
            (10, 1, false),
            (11, 10, true),
            (12, 11, true),
            (13, 10, false),
            (14, 13, true),
            (20, 1, false),
            (21, 20, true),
        ];
        let mut children = webview_children(10, processes);
        children.sort_unstable();
        assert_eq!(children, [11, 12, 14]);
    }

    #[test]
    fn samples_real_private_working_set() {
        let allocation = vec![0xa5_u8; 12 * 1024 * 1024];
        std::hint::black_box(&allocation);
        let own = process_bytes(unsafe { GetCurrentProcess() }).unwrap();
        let total = private_working_set().unwrap();
        assert!(own >= allocation.len() as u64, "process memory: {own} bytes");
        assert!(total >= allocation.len() as u64, "total memory: {total} bytes");
    }
}
