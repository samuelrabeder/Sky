//! Memory and CPU time of a process tree, per platform.
//!
//! What "the memory of a process" means differs by system, so [`METRIC`]
//! names the number that [`ProcMem::pss_kb`] holds:
//!
//! * **Linux:** PSS (proportional set size) from `/proc/<pid>/smaps_rollup`.
//!   Shared pages are split between the processes that map them, so the PSS
//!   of a tree adds up without counting a shared library twice. RSS
//!   overstates multi-process apps such as WebKit-based ones.
//! * **Windows:** the private working set (`GetProcessMemoryInfo`,
//!   `PROCESS_MEMORY_COUNTERS_EX2`). Windows has no PSS; the private working
//!   set leaves shared DLL pages out, so a tree's sum does not count them
//!   twice, but it also leaves out Sky's share of them.
//! * **macOS:** the physical footprint (`proc_pid_rusage`), the number
//!   Activity Monitor shows as "Memory". WKWebView's helper processes are
//!   started by `launchd`, not by Sky, so they are not in Sky's process tree
//!   and are not counted.
//!
//! Other systems report nothing.

use std::collections::{HashMap, HashSet};
#[cfg(target_os = "linux")]
use std::fs;

/// The memory number in [`ProcMem::pss_kb`] on this platform.
#[cfg(target_os = "linux")]
pub const METRIC: &str = "PSS";
/// The memory number in [`ProcMem::pss_kb`] on this platform.
#[cfg(windows)]
pub const METRIC: &str = "private working set";
/// The memory number in [`ProcMem::pss_kb`] on this platform.
#[cfg(target_os = "macos")]
pub const METRIC: &str = "physical footprint";
/// The memory number in [`ProcMem::pss_kb`] on this platform.
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub const METRIC: &str = "unavailable";

/// CPU time counters of this module tick at this rate on every platform
/// (Linux's usual `CLK_TCK`; Windows and macOS values are converted).
pub const TICKS_PER_SECOND: u64 = 100;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct ProcMem {
    pub pid: u32,
    pub name: String,
    pub rss_kb: u64,
    /// The platform's comparable memory number, see [`METRIC`].
    pub pss_kb: u64,
    /// Private memory: what would be freed if the process exited (Linux:
    /// private clean + dirty; Windows: private working set; macOS: physical
    /// footprint).
    pub uss_kb: u64,
    /// Swapped-out memory (Linux only; 0 elsewhere).
    pub swap_kb: u64,
}

/// Parses `/proc/<pid>/smaps_rollup`.
pub fn parse_smaps_rollup(text: &str) -> ProcMem {
    let mut m = ProcMem::default();
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let (Some(key), Some(val)) = (it.next(), it.next()) else {
            continue;
        };
        let Ok(v) = val.parse::<u64>() else { continue };
        match key {
            "Rss:" => m.rss_kb = v,
            "Pss:" => m.pss_kb = v,
            "Private_Clean:" | "Private_Dirty:" => m.uss_kb += v,
            "Swap:" => m.swap_kb = v,
            _ => {}
        }
    }
    m
}

/// Parses the parent pid and process name from `/proc/<pid>/stat`.
/// The name is in parentheses and may itself contain spaces or parentheses.
pub fn parse_stat(text: &str) -> Option<(String, u32, u64, u64)> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close <= open {
        return None;
    }
    let name = text[open + 1..close].to_owned();
    let rest: Vec<&str> = text[close + 1..].split_whitespace().collect();
    // rest[0]=state, rest[1]=ppid, rest[11]=utime, rest[12]=stime (fields 14, 15)
    let ppid = rest.get(1)?.parse().ok()?;
    let utime = rest.get(11)?.parse().ok()?;
    let stime = rest.get(12)?.parse().ok()?;
    Some((name, ppid, utime, stime))
}

/// One entry of the system's process list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcEntry {
    pub pid: u32,
    pub ppid: u32,
    /// Start time in a platform unit, when known. Windows reuses process ids
    /// and keeps a dead parent's id in its children, so a process counts as
    /// a child only if it did not start before its parent.
    pub started: Option<u64>,
}

/// `root` and all its descendants in `entries`. Safe against cycles and
/// against parent ids that a younger process has taken over.
pub fn tree_from_entries(root: u32, entries: &[ProcEntry]) -> Vec<u32> {
    let started: HashMap<u32, Option<u64>> = entries.iter().map(|e| (e.pid, e.started)).collect();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for e in entries {
        if e.pid == e.ppid {
            continue;
        }
        let parent_start = started.get(&e.ppid).copied().flatten();
        if let (Some(child), Some(parent)) = (e.started, parent_start) {
            if child < parent {
                continue;
            }
        }
        children.entry(e.ppid).or_default().push(e.pid);
    }
    let mut out = vec![root];
    let mut seen = HashSet::from([root]);
    let mut i = 0;
    while i < out.len() {
        if let Some(c) = children.get(&out[i]) {
            for &pid in c {
                if seen.insert(pid) {
                    out.push(pid);
                }
            }
        }
        i += 1;
    }
    out
}

/// `pid` and all its descendants that exist right now.
pub fn process_tree(root: u32) -> Vec<u32> {
    tree_from_entries(root, &sys::entries())
}

/// Memory of one process, `None` if it exited, is not readable, or the
/// platform is not supported.
pub fn sample(pid: u32) -> Option<ProcMem> {
    sys::sample(pid)
}

/// Memory of a whole process tree.
pub fn sample_tree(root: u32) -> Vec<ProcMem> {
    process_tree(root).into_iter().filter_map(sample).collect()
}

/// CPU time (user + system) of a process tree in ticks of
/// [`TICKS_PER_SECOND`].
pub fn cpu_ticks_tree(root: u32) -> u64 {
    process_tree(root)
        .into_iter()
        .filter_map(sys::cpu_ticks)
        .sum()
}

#[cfg(target_os = "linux")]
mod sys {
    use super::{fs, parse_smaps_rollup, parse_stat, ProcEntry, ProcMem};

    pub fn entries() -> Vec<ProcEntry> {
        let Ok(rd) = fs::read_dir("/proc") else {
            return Vec::new();
        };
        rd.flatten()
            .filter_map(|e| e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()))
            .filter_map(|pid| {
                let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
                let (_, ppid, _, _) = parse_stat(&stat)?;
                // Linux re-parents orphans, so a parent id is never stale.
                Some(ProcEntry {
                    pid,
                    ppid,
                    started: None,
                })
            })
            .collect()
    }

    pub fn sample(pid: u32) -> Option<ProcMem> {
        let rollup = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (name, ..) = parse_stat(&stat)?;
        let mut m = parse_smaps_rollup(&rollup);
        m.pid = pid;
        m.name = name;
        Some(m)
    }

    pub fn cpu_ticks(pid: u32) -> Option<u64> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        parse_stat(&stat).map(|(_, _, u, s)| u + s)
    }
}

#[cfg(windows)]
mod sys {
    use super::{ProcEntry, ProcMem};
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    /// Closes the handle when dropped.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle came from a successful open call and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }

    fn open(pid: u32) -> Option<Handle> {
        // SAFETY: plain Win32 call; a null handle means failure.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!h.is_null()).then_some(Handle(h))
    }

    fn filetime(t: FILETIME) -> u64 {
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    }

    /// Creation, kernel and user time in 100 ns units.
    fn times(h: &Handle) -> Option<(u64, u64, u64)> {
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: all four out-pointers are valid for the call.
        let ok = unsafe { GetProcessTimes(h.0, &mut created, &mut exited, &mut kernel, &mut user) };
        (ok != 0).then(|| (filetime(created), filetime(kernel), filetime(user)))
    }

    /// Every process with its executable name.
    fn snapshot() -> Vec<(PROCESSENTRY32W, String)> {
        let mut out = Vec::new();
        // SAFETY: plain Win32 call; INVALID_HANDLE_VALUE means failure.
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return out;
        }
        let snap = Handle(snap);
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: `entry` is a PROCESSENTRY32W with `dwSize` set.
        let mut ok = unsafe { Process32FirstW(snap.0, &mut entry) };
        while ok != 0 {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            out.push((entry, String::from_utf16_lossy(&entry.szExeFile[..len])));
            // SAFETY: as above.
            ok = unsafe { Process32NextW(snap.0, &mut entry) };
        }
        out
    }

    pub fn entries() -> Vec<ProcEntry> {
        snapshot()
            .into_iter()
            .map(|(e, _)| ProcEntry {
                pid: e.th32ProcessID,
                ppid: e.th32ParentProcessID,
                started: open(e.th32ProcessID).and_then(|h| times(&h)).map(|t| t.0),
            })
            .collect()
    }

    pub fn sample(pid: u32) -> Option<ProcMem> {
        let h = open(pid)?;
        let mut c = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        // SAFETY: `c` is a PROCESS_MEMORY_COUNTERS_EX2 whose size is in `cb`;
        // the API takes the extended structure through the base pointer type.
        let ok = unsafe {
            GetProcessMemoryInfo(
                h.0,
                (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX2).cast::<PROCESS_MEMORY_COUNTERS>(),
                c.cb,
            )
        };
        if ok == 0 {
            return None;
        }
        let name = snapshot()
            .into_iter()
            .find(|(e, _)| e.th32ProcessID == pid)
            .map(|(_, n)| n)
            .unwrap_or_default();
        let private = (c.PrivateWorkingSetSize / 1024) as u64;
        Some(ProcMem {
            pid,
            name,
            rss_kb: (c.WorkingSetSize / 1024) as u64,
            pss_kb: private,
            uss_kb: private,
            swap_kb: 0,
        })
    }

    pub fn cpu_ticks(pid: u32) -> Option<u64> {
        let (_, kernel, user) = times(&open(pid)?)?;
        // 100 ns units to 1/100 s.
        Some((kernel + user) / 100_000)
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::{ProcEntry, ProcMem};
    use std::ffi::c_void;

    fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
        // SAFETY: all-zero is a valid value of this plain C structure.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: the buffer is valid and `size` bytes long.
        let n = unsafe {
            libc::proc_pidinfo(
                pid as i32,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast::<c_void>(),
                size,
            )
        };
        (n == size).then_some(info)
    }

    fn rusage(pid: u32) -> Option<libc::rusage_info_v2> {
        // SAFETY: all-zero is a valid value of this plain C structure.
        let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        // SAFETY: the buffer is a rusage_info_v2, matching the flavor.
        let rc = unsafe {
            libc::proc_pid_rusage(
                pid as i32,
                libc::RUSAGE_INFO_V2,
                (&mut info as *mut libc::rusage_info_v2).cast::<libc::rusage_info_t>(),
            )
        };
        (rc == 0).then_some(info)
    }

    fn c_name(raw: &[libc::c_char]) -> String {
        let bytes: Vec<u8> = raw
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub fn entries() -> Vec<ProcEntry> {
        // SAFETY: a null buffer asks for the number of processes.
        let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        if n <= 0 {
            return Vec::new();
        }
        // Room for processes started between the two calls.
        let mut pids = vec![0i32; n as usize + 64];
        let bytes = (pids.len() * std::mem::size_of::<i32>()) as i32;
        // SAFETY: the buffer holds `bytes` bytes.
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast::<c_void>(), bytes) };
        if n <= 0 {
            return Vec::new();
        }
        pids.truncate(n as usize);
        pids.into_iter()
            .filter(|&p| p > 0)
            .filter_map(|p| {
                let info = bsd_info(p as u32)?;
                Some(ProcEntry {
                    pid: p as u32,
                    ppid: info.pbi_ppid,
                    started: Some(
                        info.pbi_start_tvsec
                            .saturating_mul(1_000_000)
                            .saturating_add(info.pbi_start_tvusec),
                    ),
                })
            })
            .collect()
    }

    pub fn sample(pid: u32) -> Option<ProcMem> {
        let usage = rusage(pid)?;
        let name = bsd_info(pid)
            .map(|i| {
                let long = c_name(&i.pbi_name);
                if long.is_empty() {
                    c_name(&i.pbi_comm)
                } else {
                    long
                }
            })
            .unwrap_or_default();
        let footprint = usage.ri_phys_footprint / 1024;
        Some(ProcMem {
            pid,
            name,
            rss_kb: usage.ri_resident_size / 1024,
            pss_kb: footprint,
            uss_kb: footprint,
            swap_kb: 0,
        })
    }

    pub fn cpu_ticks(pid: u32) -> Option<u64> {
        let usage = rusage(pid)?;
        // The times are Mach absolute time units (nanoseconds on Intel, not
        // on Apple silicon): convert with the timebase.
        let mut tb = mach2::mach_time::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: valid out-pointer.
        if unsafe { mach2::mach_time::mach_timebase_info(&mut tb) } != 0 || tb.denom == 0 {
            return None;
        }
        let abs = u128::from(usage.ri_user_time) + u128::from(usage.ri_system_time);
        let nanos = abs * u128::from(tb.numer) / u128::from(tb.denom);
        u64::try_from(nanos / 10_000_000).ok()
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
mod sys {
    use super::{ProcEntry, ProcMem};

    pub fn entries() -> Vec<ProcEntry> {
        Vec::new()
    }

    pub fn sample(_pid: u32) -> Option<ProcMem> {
        None
    }

    pub fn cpu_ticks(_pid: u32) -> Option<u64> {
        None
    }
}

/// Reports Sky's own process tree: the root process as `Backend`, WebView
/// helper processes (WebKitGTK, WebView2, WKWebView names) as `WebView`.
/// Neither can be unloaded. Uses the platform's [`METRIC`]; on macOS the
/// WebView processes are outside Sky's tree, so `WebView` reads 0 there.
pub struct SelfProcessReporter {
    root: u32,
}

impl SelfProcessReporter {
    pub fn new(root: u32) -> Self {
        Self { root }
    }

    pub fn current() -> Self {
        Self::new(std::process::id())
    }
}

/// `true` for process names of WebView helpers.
pub fn is_webview_process(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("webkit") || n.contains("webview") || n.starts_with("com.apple.webkit")
}

impl crate::governor::ResourceReporter for SelfProcessReporter {
    fn name(&self) -> &str {
        "sky"
    }

    fn report(&self) -> Vec<crate::governor::ComponentReport> {
        use crate::governor::{Category, ComponentReport, Usage};
        let mut backend = 0u64;
        let mut webview = 0u64;
        for p in sample_tree(self.root) {
            // The platform's metric (PSS on Linux) so shared libraries are not counted twice.
            if is_webview_process(&p.name) {
                webview += p.pss_kb * 1024;
            } else {
                backend += p.pss_kb * 1024;
            }
        }
        let mk = |id: &str, category, ram_bytes| ComponentReport {
            id: id.into(),
            category,
            usage: Usage {
                ram_bytes,
                vram_bytes: 0,
            },
            in_use: true,
            unloadable: false,
            idle_for: None,
        };
        if backend == 0 && webview == 0 {
            return Vec::new();
        }
        vec![
            mk("backend", Category::Backend, backend),
            mk("webview", Category::WebView, webview),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollup() {
        let t = "55d0-7ff [rollup]\nRss:              120000 kB\nPss:               80000 kB\nPss_Anon: 1 kB\nPrivate_Clean:      1000 kB\nPrivate_Dirty:     60000 kB\nSwap:                  0 kB\n";
        let m = parse_smaps_rollup(t);
        assert_eq!(
            (m.rss_kb, m.pss_kb, m.uss_kb, m.swap_kb),
            (120000, 80000, 61000, 0)
        );
    }

    #[test]
    fn stat_with_spaces_in_name() {
        let t =
            "1234 (Web Content (x)) S 1000 1234 1234 0 -1 4194560 100 0 0 0 250 75 0 0 20 0 1 0";
        let (name, ppid, u, s) = parse_stat(t).unwrap();
        assert_eq!(
            (name.as_str(), ppid, u, s),
            ("Web Content (x)", 1000, 250, 75)
        );
        assert!(parse_stat("garbage").is_none());
    }

    #[test]
    fn webview_names() {
        assert!(is_webview_process("WebKitWebProcess"));
        assert!(is_webview_process("WebKitNetworkProcess"));
        assert!(is_webview_process("msedgewebview2.exe"));
        assert!(is_webview_process("com.apple.WebKit.WebContent"));
        assert!(!is_webview_process("sky-desktop"));
    }

    fn e(pid: u32, ppid: u32, started: Option<u64>) -> ProcEntry {
        ProcEntry { pid, ppid, started }
    }

    #[test]
    fn tree_collects_descendants_only() {
        let list = [
            e(1, 0, None),
            e(10, 1, None),
            e(11, 10, None),
            e(12, 11, None),
            e(20, 1, None),
        ];
        let mut t = tree_from_entries(10, &list);
        t.sort_unstable();
        assert_eq!(t, [10, 11, 12]);
        assert_eq!(tree_from_entries(99, &list), [99]);
    }

    #[test]
    fn tree_survives_cycles_and_self_parents() {
        let list = [e(5, 6, None), e(6, 5, None), e(7, 7, None)];
        let mut t = tree_from_entries(5, &list);
        t.sort_unstable();
        assert_eq!(t, [5, 6]);
        assert_eq!(tree_from_entries(7, &list), [7]);
    }

    #[test]
    fn a_reused_parent_id_does_not_adopt_older_processes() {
        // Process 30 started at t=100 and names 10 as parent, but the current
        // process 10 started later (t=500): 10's id was reused.
        let list = [
            e(10, 1, Some(500)),
            e(30, 10, Some(100)),
            e(31, 10, Some(600)),
        ];
        assert_eq!(tree_from_entries(10, &list), [10, 31]);
    }

    #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
    #[test]
    fn self_reporter_reports_the_backend() {
        use crate::governor::ResourceReporter;
        let r = SelfProcessReporter::current().report();
        assert!(r.iter().any(|c| c.id == "backend" && c.usage.ram_bytes > 0));
        assert!(r.iter().all(|c| !c.unloadable));
    }

    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    #[test]
    fn self_reporter_reports_nothing_where_unsupported() {
        use crate::governor::ResourceReporter;
        assert!(SelfProcessReporter::current().report().is_empty());
    }

    #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
    #[test]
    fn own_process_is_sampled() {
        let me = std::process::id();
        let m = sample(me).expect("own process readable");
        assert!(m.pss_kb > 0 && m.rss_kb > 0);
        assert!(sample_tree(me).iter().any(|p| p.pid == me));
    }

    #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
    #[test]
    fn a_child_process_is_in_the_tree_and_uses_cpu_time() {
        let me = std::process::id();
        // Burn a little CPU so the counter moves past one tick.
        let start = std::time::Instant::now();
        let mut x = 0u64;
        while start.elapsed() < std::time::Duration::from_millis(60) {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        }
        std::hint::black_box(x);
        assert!(cpu_ticks_tree(me) > 0, "own CPU time is counted");

        let mut child = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", "ping -n 3 127.0.0.1 >NUL"])
                .spawn()
        } else {
            std::process::Command::new("sleep").arg("2").spawn()
        }
        .expect("start a child process");
        let found = process_tree(me).contains(&child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert!(found, "the child is part of the tree");
    }
}
