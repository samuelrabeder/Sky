//! Energy and GPU sampling where the platform exposes it without root.
//!
//! * CPU package energy: Linux RAPL counters in `/sys/class/powercap`
//!   (Intel and recent AMD). Often root-only since 2020; reported as
//!   unavailable then.
//! * NVIDIA: `nvidia-smi` power draw, utilisation and memory.
//! * AMD on Linux: `hwmon` `power1_average` (microwatts) of the amdgpu device.
//!
//! Apple silicon needs `powermetrics` (root) and is not sampled here.

use std::fs;
use std::time::Duration;

use sky_hw::detect::run_with_timeout;

/// Sum of all readable RAPL package counters in microjoules.
pub fn rapl_energy_uj() -> Option<u64> {
    let rd = fs::read_dir("/sys/class/powercap").ok()?;
    let mut total = None;
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        // top-level packages only (intel-rapl:0, not intel-rapl:0:0)
        if !(name.starts_with("intel-rapl:") && name.matches(':').count() == 1) {
            continue;
        }
        if let Some(v) = fs::read_to_string(e.path().join("energy_uj"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
        {
            *total.get_or_insert(0) += v;
        }
    }
    total
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct GpuSample {
    pub power_w: Option<f64>,
    pub util_pct: Option<f64>,
    pub mem_used_mib: Option<f64>,
}

/// Parses
/// `nvidia-smi --query-gpu=power.draw,utilization.gpu,memory.used --format=csv,noheader,nounits`.
pub fn parse_nvidia_sample(text: &str) -> Option<GpuSample> {
    let line = text.lines().next()?;
    let f: Vec<Option<f64>> = line
        .split(',')
        .map(|s| s.trim().parse::<f64>().ok())
        .collect();
    if f.len() < 3 {
        return None;
    }
    Some(GpuSample {
        power_w: f[0],
        util_pct: f[1],
        mem_used_mib: f[2],
    })
}

pub fn nvidia_sample() -> Option<GpuSample> {
    let out = run_with_timeout(
        "nvidia-smi",
        &[
            "--query-gpu=power.draw,utilization.gpu,memory.used",
            "--format=csv,noheader,nounits",
        ],
        Duration::from_secs(2),
    )?;
    parse_nvidia_sample(&out)
}

/// amdgpu average power in watts, first device found.
pub fn amdgpu_power_w() -> Option<f64> {
    let rd = fs::read_dir("/sys/class/hwmon").ok()?;
    for e in rd.flatten() {
        let name = fs::read_to_string(e.path().join("name")).unwrap_or_default();
        if name.trim() != "amdgpu" {
            continue;
        }
        if let Some(uw) = fs::read_to_string(e.path().join("power1_average"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
        {
            return Some(uw / 1e6);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvidia_sample_parsing() {
        let s = parse_nvidia_sample("115.32, 87, 9876\n").unwrap();
        assert_eq!(
            s,
            GpuSample {
                power_w: Some(115.32),
                util_pct: Some(87.0),
                mem_used_mib: Some(9876.0)
            }
        );
        let na = parse_nvidia_sample("[N/A], 3, 100").unwrap();
        assert_eq!(na.power_w, None);
        assert!(parse_nvidia_sample("").is_none());
    }
}
