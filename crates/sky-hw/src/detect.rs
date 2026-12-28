//! Hardware profile of the machine and parsers for the tools that report it.
//!
//! Parsers are pure functions over text so they can be tested with captured
//! output. [`detect`] glues them to the real tools. What was run on which
//! platform is listed in `docs/research/HARDWARE.md`.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GpuInfo {
    pub vendor: GpuVendor,
    pub name: String,
    /// Dedicated video memory. `None` when the OS does not report it.
    pub vram_total_bytes: Option<u64>,
    pub vram_free_bytes: Option<u64>,
    /// Shares system RAM (Apple silicon, most integrated GPUs).
    pub unified_memory: bool,
    /// Peak memory bandwidth in GB/s if known from a specification or a
    /// measurement. Never guessed for unknown devices.
    pub bandwidth_gbps: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuInfo {
    pub model: String,
    pub logical_cores: u32,
    /// Instruction set extensions relevant to inference.
    pub features: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HardwareProfile {
    pub os: String,
    pub arch: String,
    pub cpu: CpuInfo,
    pub ram_total_bytes: u64,
    pub ram_available_bytes: Option<u64>,
    pub gpus: Vec<GpuInfo>,
}

const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;

impl HardwareProfile {
    /// Memory a model may occupy on the accelerator: free VRAM minus a
    /// reserve for the desktop compositor and driver, or a share of RAM on
    /// unified memory systems. `None` without a usable accelerator.
    pub fn accelerator_budget_bytes(&self) -> Option<u64> {
        let gpu = self.best_gpu()?;
        if gpu.unified_memory {
            // Metal's default working-set limit is roughly two thirds of RAM
            // on smaller machines and three quarters on larger ones.
            let share = if self.ram_total_bytes > 36 * GIB {
                0.75
            } else {
                0.66
            };
            return Some((self.ram_total_bytes as f64 * share) as u64);
        }
        // Total, not free: memory held by models that Sky itself loaded must
        // not shrink the budget. Free VRAM is only used for pressure warnings.
        let vram = gpu.vram_total_bytes.or(gpu.vram_free_bytes)?;
        Some(vram.saturating_sub(512 * MIB))
    }

    /// Memory a CPU-only run may use: available RAM minus headroom for the OS
    /// and Sky itself.
    pub fn cpu_budget_bytes(&self) -> u64 {
        let avail = self.ram_available_bytes.unwrap_or(self.ram_total_bytes / 2);
        avail.saturating_sub(GIB)
    }

    /// The GPU with the most memory (discrete before integrated).
    pub fn best_gpu(&self) -> Option<&GpuInfo> {
        self.gpus
            .iter()
            .max_by_key(|g| (!g.unified_memory, g.vram_total_bytes.unwrap_or(0)))
    }
}

/// Peak memory bandwidth (GB/s) from public specifications, by name fragment.
/// Deliberately short: it only covers common 12 GB class cards and Apple
/// silicon base chips. Unknown devices return `None`; measure instead.
pub fn known_bandwidth_gbps(gpu_name: &str) -> Option<f64> {
    let n = gpu_name.to_ascii_lowercase();
    const TABLE: &[(&str, f64)] = &[
        ("rtx 3060 ti", 448.0),
        ("rtx 3060", 360.0),
        ("rtx 3080 ti", 912.0),
        ("rtx 3090", 936.0),
        ("rtx 4060 ti", 288.0),
        ("rtx 4070 ti super", 672.0),
        ("rtx 4070 ti", 504.0),
        ("rtx 4070 super", 504.0),
        ("rtx 4070", 504.0),
        ("rtx 4080", 717.0),
        ("rtx 4090", 1008.0),
        ("rtx 5070 ti", 896.0),
        ("rtx 5070", 672.0),
        ("rx 7700 xt", 432.0),
        ("rx 7800 xt", 624.0),
        ("rx 6700 xt", 384.0),
        ("apple m1", 68.0),
        ("apple m2", 100.0),
        ("apple m3", 100.0),
        ("apple m4", 120.0),
    ];
    // Pro, Max and Ultra variants differ by 2-8x from the base chip; they are
    // not in the table, so report them as unknown instead of guessing.
    if n.contains("apple") && ["pro", "max", "ultra"].iter().any(|v| n.contains(v)) {
        return None;
    }
    TABLE.iter().find(|(k, _)| n.contains(k)).map(|&(_, v)| v)
}

/// Parses `/proc/meminfo`: `(total, available)` in bytes.
pub fn parse_meminfo(text: &str) -> Option<(u64, Option<u64>)> {
    let field = |key: &str| -> Option<u64> {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|rest| {
                rest.trim()
                    .trim_end_matches("kB")
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
            .map(|kb| kb * 1024)
    };
    Some((field("MemTotal:")?, field("MemAvailable:")))
}

/// Parses `/proc/cpuinfo` (x86 and ARM layouts).
pub fn parse_cpuinfo(text: &str) -> CpuInfo {
    let mut model = String::new();
    let mut logical = 0u32;
    let mut flags = String::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "processor" => logical += 1,
            "model name" | "Model" | "Hardware" if model.is_empty() => model = v.to_owned(),
            "flags" | "Features" if flags.is_empty() => flags = v.to_owned(),
            _ => {}
        }
    }
    let interesting = [
        "avx",
        "avx2",
        "avx512f",
        "avx512_vnni",
        "avx_vnni",
        "fma",
        "f16c",
        "amx_tile",
        "neon",
        "asimd",
        "sve",
        "fphp",
        "asimddp",
        "i8mm",
    ];
    let features = flags
        .split_whitespace()
        .filter(|f| interesting.contains(f))
        .map(str::to_owned)
        .collect();
    CpuInfo {
        model: if model.is_empty() {
            "unknown".into()
        } else {
            model
        },
        logical_cores: logical.max(1),
        features,
    }
}

/// Parses
/// `nvidia-smi --query-gpu=name,memory.total,memory.free --format=csv,noheader,nounits`
/// (values in MiB).
pub fn parse_nvidia_smi(text: &str) -> Vec<GpuInfo> {
    text.lines()
        .filter_map(|l| {
            let parts: Vec<&str> = l.split(',').map(str::trim).collect();
            if parts.len() < 3 {
                return None;
            }
            let total = parts[1].parse::<u64>().ok()? * MIB;
            let free = parts[2].parse::<u64>().ok()? * MIB;
            let mut bandwidth_gbps = known_bandwidth_gbps(parts[0]);
            // The 8 GB RTX 3060 variant has a narrower bus than the 12 GB one.
            if parts[0].to_ascii_lowercase().contains("rtx 3060")
                && !parts[0].to_ascii_lowercase().contains("ti")
                && total < 10 * GIB
            {
                bandwidth_gbps = Some(240.0);
            }
            Some(GpuInfo {
                vendor: GpuVendor::Nvidia,
                name: parts[0].to_owned(),
                vram_total_bytes: Some(total),
                vram_free_bytes: Some(free),
                unified_memory: false,
                bandwidth_gbps,
            })
        })
        .collect()
}

/// Builds an AMD GPU entry from the amdgpu sysfs files
/// `mem_info_vram_total` and `mem_info_vram_used`.
pub fn amd_gpu_from_sysfs(name: &str, vram_total: &str, vram_used: &str) -> Option<GpuInfo> {
    let total: u64 = vram_total.trim().parse().ok()?;
    let used: u64 = vram_used.trim().parse().ok()?;
    Some(GpuInfo {
        vendor: GpuVendor::Amd,
        name: name.to_owned(),
        vram_total_bytes: Some(total),
        vram_free_bytes: Some(total.saturating_sub(used)),
        unified_memory: false,
        bandwidth_gbps: known_bandwidth_gbps(name),
    })
}

/// Builds the Apple silicon GPU entry from `sysctl -n machdep.cpu.brand_string`.
pub fn apple_gpu_from_brand(brand: &str) -> Option<GpuInfo> {
    let b = brand.trim();
    if !b.starts_with("Apple") {
        return None;
    }
    Some(GpuInfo {
        vendor: GpuVendor::Apple,
        name: b.to_owned(),
        vram_total_bytes: None,
        vram_free_bytes: None,
        unified_memory: true,
        bandwidth_gbps: known_bandwidth_gbps(b),
    })
}

/// Runs `program` and returns stdout, or `None` on failure or timeout.
pub fn run_with_timeout(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    /// Upper bound for captured output; detection tools print a few KiB.
    const MAX_OUTPUT: u64 = 1024 * 1024;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Drain stdout while the child runs, so a chatty tool cannot block on a
    // full pipe and run into the timeout.
    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("sky-hw-read".into())
        .spawn(move || {
            let mut out = Vec::new();
            let res =
                std::io::Read::read_to_end(&mut std::io::Read::take(stdout, MAX_OUTPUT), &mut out);
            let _ = tx.send(res.ok().map(|_| out));
        })
        .ok()?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    // A grandchild may keep the pipe open after the child exited; never wait
    // past the overall timeout for the rest of the output.
    let left = timeout
        .saturating_sub(start.elapsed())
        .max(Duration::from_millis(100));
    let bytes = rx.recv_timeout(left).ok()??;
    String::from_utf8(bytes).ok()
}

/// Whether this computer certainly has no GPU a model could run on. Any
/// doubt (an unreadable folder, a system other than Linux) means `false`,
/// because an empty [`HardwareProfile::gpus`] can also mean that a card was
/// not recognised.
pub fn certainly_no_gpu() -> bool {
    cfg!(target_os = "linux") && no_gpu_devices(std::path::Path::new("/dev"))
}

/// Looks for render nodes (`dri/renderD128` and up), NVIDIA's own devices,
/// which exist without render nodes in containers, and the WSL GPU.
fn no_gpu_devices(dev: &std::path::Path) -> bool {
    let found = |dir: &std::path::Path, prefix: &str| match std::fs::read_dir(dir) {
        Ok(entries) => entries.into_iter().any(|e| {
            e.map_or(true, |e| {
                e.file_name().to_string_lossy().starts_with(prefix)
            })
        }),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    !found(&dev.join("dri"), "renderD") && !found(dev, "nvidia") && !found(dev, "dxg")
}

/// Installed and currently available RAM in bytes, cheap enough to call
/// regularly. `None` when the OS did not answer.
///
/// macOS reports the installed amount only: it has no single "available"
/// figure, and a wrong one would trigger false low-memory warnings.
pub fn system_memory() -> Option<(u64, Option<u64>)> {
    #[cfg(target_os = "linux")]
    {
        parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
    }
    #[cfg(target_os = "macos")]
    {
        // Installed RAM does not change, so the tool runs only once.
        static TOTAL: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
        let total = *TOTAL.get_or_init(|| {
            run_with_timeout("sysctl", &["-n", "hw.memsize"], Duration::from_secs(3))?
                .trim()
                .parse()
                .ok()
        });
        total.map(|t| (t, None))
    }
    #[cfg(windows)]
    {
        win::memory().map(|(total, available)| (total, Some(available)))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        None
    }
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    /// Total and available physical memory in bytes.
    pub fn memory() -> Option<(u64, u64)> {
        // SAFETY: MEMORYSTATUSEX is plain data, so all zeroes is a valid value.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: the pointer is valid for the call and `dwLength` is set.
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        (ok != 0).then_some((status.ullTotalPhys, status.ullAvailPhys))
    }

    /// Processor name from the registry, where Windows itself stores it.
    pub fn cpu_name() -> Option<String> {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let key = wide(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
        let value = wide("ProcessorNameString");
        let mut buf = [0u16; 256];
        let mut bytes = size_of_val(&buf) as u32;
        // SAFETY: both names are null-terminated, `buf` is writable for
        // `bytes` bytes, and the type out-pointer may be null.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        let name = String::from_utf16_lossy(&buf[..len]).trim().to_owned();
        (!name.is_empty()).then_some(name)
    }
}

/// Detects the hardware of this machine. Never fails: missing tools simply
/// produce fewer GPUs.
pub fn detect() -> HardwareProfile {
    let timeout = Duration::from_secs(3);
    let mut gpus = Vec::new();
    if let Some(out) = run_with_timeout(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.total,memory.free",
            "--format=csv,noheader,nounits",
        ],
        timeout,
    ) {
        gpus.extend(parse_nvidia_smi(&out));
    }

    #[cfg(target_os = "linux")]
    {
        use std::fs;
        let cpu = fs::read_to_string("/proc/cpuinfo")
            .map(|t| parse_cpuinfo(&t))
            .unwrap_or_else(|_| parse_cpuinfo(""));
        let (total, avail) = system_memory().unwrap_or((0, None));
        if let Ok(rd) = fs::read_dir("/sys/class/drm") {
            for e in rd.flatten() {
                let dev = e.path().join("device");
                let vendor = fs::read_to_string(dev.join("vendor")).unwrap_or_default();
                if vendor.trim() != "0x1002" {
                    continue;
                }
                let t = fs::read_to_string(dev.join("mem_info_vram_total"));
                let u = fs::read_to_string(dev.join("mem_info_vram_used"));
                if let (Ok(t), Ok(u)) = (t, u) {
                    let name = fs::read_to_string(dev.join("product_name"))
                        .map(|s| s.trim().to_owned())
                        .unwrap_or_else(|_| "AMD GPU".into());
                    if let Some(g) = amd_gpu_from_sysfs(&name, &t, &u) {
                        gpus.push(g);
                    }
                }
            }
        }
        HardwareProfile {
            os: "linux".into(),
            arch: std::env::consts::ARCH.into(),
            cpu,
            ram_total_bytes: total,
            ram_available_bytes: avail,
            gpus,
        }
    }

    #[cfg(target_os = "macos")]
    {
        let brand = run_with_timeout("sysctl", &["-n", "machdep.cpu.brand_string"], timeout)
            .unwrap_or_default();
        let (mem, _) = system_memory().unwrap_or((0, None));
        let ncpu = run_with_timeout("sysctl", &["-n", "hw.logicalcpu"], timeout)
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(1);
        gpus.extend(apple_gpu_from_brand(&brand));
        HardwareProfile {
            os: "macos".into(),
            arch: std::env::consts::ARCH.into(),
            cpu: CpuInfo {
                model: brand.trim().to_owned(),
                logical_cores: ncpu,
                features: Vec::new(),
            },
            ram_total_bytes: mem,
            ram_available_bytes: None,
            gpus,
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        // GPUs other than NVIDIA are not detected here yet.
        let (total, avail) = system_memory().unwrap_or((0, None));
        #[cfg(windows)]
        let model = win::cpu_name();
        #[cfg(not(windows))]
        let model: Option<String> = None;
        HardwareProfile {
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            cpu: CpuInfo {
                model: model.unwrap_or_else(|| "unknown".into()),
                logical_cores: std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
                features: Vec::new(),
            },
            ram_total_bytes: total,
            ram_available_bytes: avail,
            gpus,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_pro_max_ultra_bandwidth_is_unknown() {
        assert_eq!(known_bandwidth_gbps("Apple M2"), Some(100.0));
        assert_eq!(known_bandwidth_gbps("Apple M3 Max"), None);
        assert_eq!(
            known_bandwidth_gbps("NVIDIA GeForce RTX 5070 Ti"),
            Some(896.0)
        );
    }

    #[test]
    fn meminfo() {
        let t = "MemTotal:       16473000 kB\nMemFree:  100 kB\nMemAvailable:   12000000 kB\n";
        assert_eq!(
            parse_meminfo(t),
            Some((16473000 * 1024, Some(12000000 * 1024)))
        );
        assert_eq!(parse_meminfo("nothing"), None);
    }

    #[test]
    fn cpuinfo_x86() {
        let t = "processor\t: 0\nmodel name\t: AMD Ryzen 5 5600\nflags\t\t: fpu sse avx avx2 fma f16c bmi\n\nprocessor\t: 1\nmodel name\t: AMD Ryzen 5 5600\nflags\t\t: fpu avx avx2\n";
        let c = parse_cpuinfo(t);
        assert_eq!(c.model, "AMD Ryzen 5 5600");
        assert_eq!(c.logical_cores, 2);
        assert_eq!(c.features, ["avx", "avx2", "fma", "f16c"]);
    }

    #[test]
    fn nvidia_smi_12gb_card() {
        let g = parse_nvidia_smi("NVIDIA GeForce RTX 3060, 12288, 11000\n");
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].vram_total_bytes, Some(12 * GIB));
        assert_eq!(g[0].vram_free_bytes, Some(11000 * MIB));
        assert_eq!(g[0].bandwidth_gbps, Some(360.0));
    }

    #[test]
    fn rtx_3060_8gb_has_lower_bandwidth() {
        let g = parse_nvidia_smi("NVIDIA GeForce RTX 3060, 8192, 7000\n");
        assert_eq!(g[0].bandwidth_gbps, Some(240.0));
    }

    #[test]
    fn nvidia_smi_garbage_is_ignored() {
        assert!(parse_nvidia_smi("No devices were found\n").is_empty());
        assert!(parse_nvidia_smi("a, b, c\n").is_empty());
    }

    #[test]
    fn budgets() {
        let hw = HardwareProfile {
            os: "linux".into(),
            arch: "x86_64".into(),
            cpu: parse_cpuinfo(""),
            ram_total_bytes: 32 * GIB,
            ram_available_bytes: Some(24 * GIB),
            gpus: parse_nvidia_smi("NVIDIA GeForce RTX 4070, 12282, 11800"),
        };
        let b = hw.accelerator_budget_bytes().unwrap();
        assert_eq!(b, 12282 * MIB - 512 * MIB, "total VRAM, not free");
        assert_eq!(hw.cpu_budget_bytes(), 23 * GIB);
    }

    #[test]
    fn apple_unified_budget() {
        let gpu = apple_gpu_from_brand("Apple M2 Pro").unwrap();
        assert!(gpu.unified_memory);
        let hw = HardwareProfile {
            os: "macos".into(),
            arch: "aarch64".into(),
            cpu: parse_cpuinfo(""),
            ram_total_bytes: 16 * GIB,
            ram_available_bytes: None,
            gpus: vec![gpu],
        };
        let b = hw.accelerator_budget_bytes().unwrap();
        assert!(b > 10 * GIB && b < 11 * GIB);
        assert!(apple_gpu_from_brand("Intel(R) Core(TM) i7").is_none());
    }

    #[test]
    fn amd_sysfs() {
        let g = amd_gpu_from_sysfs("Radeon RX 7700 XT", "12868124672\n", "1000000000\n").unwrap();
        assert_eq!(g.vram_free_bytes, Some(12868124672 - 1000000000));
        assert_eq!(g.bandwidth_gbps, Some(432.0));
    }

    #[test]
    fn discrete_gpu_preferred_over_integrated() {
        let mk = |name: &str, vram: u64, unified| GpuInfo {
            vendor: GpuVendor::Other,
            name: name.into(),
            vram_total_bytes: Some(vram),
            vram_free_bytes: Some(vram),
            unified_memory: unified,
            bandwidth_gbps: None,
        };
        let hw = HardwareProfile {
            os: "linux".into(),
            arch: "x86_64".into(),
            cpu: parse_cpuinfo(""),
            ram_total_bytes: 16 * GIB,
            ram_available_bytes: None,
            gpus: vec![mk("igpu", 16 * GIB, true), mk("dgpu", 8 * GIB, false)],
        };
        assert_eq!(hw.best_gpu().unwrap().name, "dgpu");
    }

    #[test]
    fn missing_program_returns_none() {
        assert!(run_with_timeout(
            "definitely-not-a-program-xyz",
            &[],
            Duration::from_millis(200)
        )
        .is_none());
    }

    /// R-27: output larger than a pipe buffer (64 KiB on Linux) must not
    /// stall the child until the timeout.
    #[cfg(unix)]
    #[test]
    fn large_output_is_drained_while_the_child_runs() {
        let out = run_with_timeout(
            "sh",
            &["-c", "head -c 300000 /dev/zero | tr '\\0' x"],
            Duration::from_secs(5),
        )
        .expect("command finishes before the timeout");
        assert_eq!(out.len(), 300_000);
    }

    #[cfg(unix)]
    #[test]
    fn slow_program_hits_the_timeout() {
        let t0 = Instant::now();
        assert!(run_with_timeout("sleep", &["5"], Duration::from_millis(200)).is_none());
        assert!(t0.elapsed() < Duration::from_secs(3));
    }

    /// Runs against the real system on every platform Sky ships for.
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn system_memory_is_plausible() {
        let (total, available) = system_memory().expect("the OS reports its memory");
        assert!(total >= GIB / 2, "total {total}");
        assert_eq!(available.is_none(), cfg!(target_os = "macos"));
        if let Some(a) = available {
            assert!(a > 0 && a <= total, "available {a} of {total}");
        }
        let hw = detect();
        assert_eq!(hw.ram_total_bytes, total);
        assert!(hw.cpu.logical_cores >= 1);
        #[cfg(any(target_os = "macos", windows))]
        assert!(!hw.cpu.model.is_empty() && hw.cpu.model != "unknown");
    }

    #[test]
    fn detect_does_not_panic() {
        let hw = detect();
        assert!(hw.cpu.logical_cores >= 1);
    }

    #[test]
    fn a_missing_gpu_is_only_reported_without_any_device() {
        let base = std::env::temp_dir().join(format!("sky-hw-dev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("dri")).unwrap();
        std::fs::write(base.join("dri/card0"), "").unwrap();
        assert!(no_gpu_devices(&base), "a display-only device is no GPU");
        for device in ["dri/renderD128", "nvidia0", "dxg"] {
            let path = base.join(device);
            std::fs::write(&path, "").unwrap();
            assert!(!no_gpu_devices(&base), "{device}");
            std::fs::remove_file(&path).unwrap();
        }
        assert!(
            !no_gpu_devices(&base.join("dri/card0")),
            "an unreadable folder is no proof"
        );
        std::fs::remove_dir_all(&base).unwrap();
    }
}
