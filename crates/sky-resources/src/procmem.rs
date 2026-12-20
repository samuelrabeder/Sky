//! Process-tree memory sampling from `/proc` (Linux only).
//!
//! PSS (proportional set size) splits shared pages between the processes
//! that map them, so the PSS of a process tree adds up without counting a
//! shared library twice. That is the number to compare against Sky's budget;
//! RSS overstates multi-process apps such as WebKit-based ones.

use std::collections::HashMap;
use std::fs;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct ProcMem {
    pub pid: u32,
    pub name: String,
    pub rss_kb: u64,
    pub pss_kb: u64,
    /// Private (clean + dirty) memory: what would be freed if the process exited.
    pub uss_kb: u64,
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

/// `pid` and all its descendants that exist right now.
pub fn process_tree(root: u32) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    if let Ok(rd) = fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            if let Some((_, ppid, _, _)) = fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .as_deref()
                .and_then(parse_stat)
            {
                children.entry(ppid).or_default().push(pid);
            }
        }
    }
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        if let Some(c) = children.get(&out[i]) {
            out.extend(c);
        }
        i += 1;
    }
    out
}

/// Memory of one process, `None` if it exited or is not readable.
pub fn sample(pid: u32) -> Option<ProcMem> {
    let rollup = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (name, ..) = parse_stat(&stat)?;
    let mut m = parse_smaps_rollup(&rollup);
    m.pid = pid;
    m.name = name;
    Some(m)
}

/// Memory of a whole process tree.
pub fn sample_tree(root: u32) -> Vec<ProcMem> {
    process_tree(root).into_iter().filter_map(sample).collect()
}

/// CPU time (user + system) of a process tree in clock ticks.
pub fn cpu_ticks_tree(root: u32) -> u64 {
    process_tree(root)
        .into_iter()
        .filter_map(|p| fs::read_to_string(format!("/proc/{p}/stat")).ok())
        .filter_map(|s| parse_stat(&s).map(|(_, _, u, s)| u + s))
        .sum()
}

/// Reports Sky's own process tree: the root process as `Backend`, WebView
/// helper processes (WebKitGTK, WebView2, WKWebView names) as `WebView`.
/// Neither can be unloaded. Linux only; elsewhere it reports nothing yet.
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
            // PSS so shared libraries are not counted twice.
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

    // `/proc` sampling exists only on Linux; other platforms are not
    // implemented yet and report nothing (ADR 0021, open item).
    #[cfg(target_os = "linux")]
    #[test]
    fn self_reporter_reports_backend_on_linux() {
        use crate::governor::ResourceReporter;
        let r = SelfProcessReporter::current().report();
        assert!(r.iter().any(|c| c.id == "backend" && c.usage.ram_bytes > 0));
        assert!(r.iter().all(|c| !c.unloadable));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn self_reporter_reports_nothing_where_unsupported() {
        use crate::governor::ResourceReporter;
        assert!(SelfProcessReporter::current().report().is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn own_process_is_sampled() {
        let me = std::process::id();
        let m = sample(me).expect("own smaps_rollup readable");
        assert!(m.pss_kb > 0 && m.rss_kb >= m.pss_kb);
        assert!(sample_tree(me).iter().any(|p| p.pid == me));
    }
}
