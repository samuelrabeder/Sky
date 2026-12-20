//! Resource profiles and the model plan derived from them.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sky_hw::recommend::{self, Fit, KvType, ModelSpec};
use sky_hw::HardwareProfile;

use crate::governor::Usage;

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

/// User-selected profile. `Balanced` is the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Profile {
    /// Small footprint: one model, short context, quick unloading.
    Eco,
    #[default]
    Balanced,
    /// Uses most of the machine: larger context, more models kept warm.
    Performance,
    /// User-set budgets; everything else as in `Balanced`.
    #[serde(rename_all = "camelCase")]
    Custom {
        ram_budget_mb: Option<u64>,
        vram_budget_mb: Option<u64>,
        idle_unload_secs: Option<u64>,
    },
}

/// RAM assumed when the operating system did not report it. Deliberately
/// small so that plans made from it are safe; `Limits::ram_assumed` tells the
/// UI to label them.
pub const ASSUMED_RAM_BYTES: u64 = 8 * GIB;

/// Concrete limits after resolving a profile against the hardware.
#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    /// RAM all Sky components together may use (models on CPU included).
    pub ram_budget: u64,
    /// Accelerator memory budget; 0 without a usable GPU.
    pub vram_budget: u64,
    /// Unload a model or speech/embedding runtime after this much idle time.
    /// `None`: keep loaded until memory is needed.
    pub idle_unload: Option<Duration>,
    /// Enforced by the governor, which unloads the least recently used model.
    pub max_loaded_models: u32,
    /// Upper bound for the context window requested from the server.
    pub context_cap: u32,
    /// KV cache type the inference server is configured with. Ollama sets it
    /// server-wide (`OLLAMA_KV_CACHE_TYPE`), so Sky cannot change it per
    /// request; the plan only estimates with it and may recommend Q8.
    pub kv: KvType,
    /// Parallel sequences per loaded model, also a server-wide setting in
    /// Ollama (`OLLAMA_NUM_PARALLEL`); used for estimates only.
    pub parallel: u32,
    /// Allow splitting a model between GPU and CPU (slower, but runs).
    pub allow_partial_offload: bool,
    /// The OS did not report installed RAM; budgets derive from
    /// [`ASSUMED_RAM_BYTES`] and must be shown as estimates.
    pub ram_assumed: bool,
}

const MB_LIMIT: u64 = u64::MAX / MIB;

impl Profile {
    pub fn resolve(self, hw: &HardwareProfile) -> Limits {
        let ram_assumed = hw.ram_total_bytes == 0;
        let ram = if ram_assumed {
            ASSUMED_RAM_BYTES
        } else {
            hw.ram_total_bytes
        };
        let gpu = hw.accelerator_budget_bytes().unwrap_or(0);
        // On unified memory the GPU budget is carved out of RAM; keep the
        // two budgets consistent.
        let unified = hw.best_gpu().is_some_and(|g| g.unified_memory);
        let pct = |v: u64, p: u64| v / 100 * p;
        // Floors keep small machines usable but never exceed installed RAM.
        let floor = |v: u64, f: u64| v.max(f).min(ram);
        let mut limits = match self {
            Profile::Eco => Limits {
                ram_budget: floor(pct(ram, 25), 2 * GIB),
                vram_budget: pct(gpu, 50),
                idle_unload: Some(Duration::from_secs(120)),
                max_loaded_models: 1,
                context_cap: 4096,
                kv: KvType::F16,
                parallel: 1,
                allow_partial_offload: false,
                ram_assumed,
            },
            Profile::Balanced | Profile::Custom { .. } => Limits {
                ram_budget: floor(pct(ram, 50), 3 * GIB),
                vram_budget: pct(gpu, 90),
                idle_unload: Some(Duration::from_secs(600)),
                max_loaded_models: if gpu >= 20 * GIB { 2 } else { 1 },
                context_cap: 16_384,
                kv: KvType::F16,
                parallel: 1,
                allow_partial_offload: true,
                ram_assumed,
            },
            Profile::Performance => Limits {
                ram_budget: floor(pct(ram, 75), 4 * GIB),
                vram_budget: gpu,
                idle_unload: Some(Duration::from_secs(3600)),
                max_loaded_models: if gpu >= 20 * GIB || unified && ram >= 32 * GIB {
                    3
                } else {
                    2
                },
                context_cap: 65_536,
                kv: KvType::F16,
                parallel: 1,
                allow_partial_offload: true,
                ram_assumed,
            },
        };
        if let Profile::Custom {
            ram_budget_mb,
            vram_budget_mb,
            idle_unload_secs,
        } = self
        {
            if let Some(mb) = ram_budget_mb {
                limits.ram_budget = (mb.min(MB_LIMIT) * MIB).clamp(GIB.min(ram), ram);
            }
            if let Some(mb) = vram_budget_mb {
                limits.vram_budget = (mb.min(MB_LIMIT) * MIB).min(gpu);
            }
            if let Some(s) = idle_unload_secs {
                limits.idle_unload = (s > 0).then(|| Duration::from_secs(s));
            }
        }
        if unified {
            limits.vram_budget = limits.vram_budget.min(limits.ram_budget);
        }
        limits
    }
}

/// Something the user should be told because a limit changed the outcome.
/// Sizes are in MiB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Notice {
    /// The context window is smaller than the profile allows.
    #[serde(rename_all = "camelCase")]
    ContextReduced { requested: u32, granted: u32 },
    /// The model is split between GPU and CPU; replies are slower.
    #[serde(rename_all = "camelCase")]
    PartialOffload { gpu_percent: u32 },
    /// The model runs on the CPU only.
    CpuOnly,
    /// The model does not fit the budgets; a smaller one is needed.
    #[serde(rename_all = "camelCase")]
    TooLarge { needed_mib: u64, budget_mib: u64 },
    /// A Q8 KV cache (a server setting) would allow a longer context or a
    /// full GPU fit. Sky does not change server settings by itself.
    #[serde(rename_all = "camelCase")]
    KvQuantisationWouldHelp { context_with_q8: u32 },
    /// Installed RAM is unknown; the plan uses an assumed amount.
    RamUnknown,
}

/// Server options for one model under the active limits.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelPlan {
    pub fit: Fit,
    /// Ollama `num_ctx` (per sequence).
    pub context: u32,
    /// KV type the estimate assumes (the server's configured type).
    pub kv: KvType,
    /// Ollama `num_gpu` / llama.cpp `--n-gpu-layers`. `None` = all layers
    /// (or let the server decide when the layer count is unknown).
    pub gpu_layers: Option<u32>,
    pub parallel: u32,
    pub estimate: recommend::MemoryEstimate,
    pub notices: Vec<Notice>,
}

/// Smallest context Sky plans with before it calls a model unusable.
const MIN_CONTEXT: u32 = 2048;

/// Largest context `<= wanted` (and `>= min`) that fits `budget`.
fn fit_context(
    model: &ModelSpec,
    kv: KvType,
    parallel: u32,
    budget: u64,
    wanted: u32,
    min: u32,
) -> Option<u32> {
    recommend::max_context_for_budget(model, kv, parallel, budget)
        .map(|c| c.min(wanted))
        .filter(|c| *c >= min)
}

/// Plans `model` with a wished-for context of `wanted_context` tokens.
///
/// `held` is the memory other loaded components already use; it is taken
/// out of the budgets so that several loaded models together stay inside
/// them (otherwise the governor would unload them again).
pub fn plan_model(
    model: &ModelSpec,
    wanted_context: u32,
    limits: &Limits,
    hw: &HardwareProfile,
    held: Usage,
) -> ModelPlan {
    let mut notices = Vec::new();
    if limits.ram_assumed {
        notices.push(Notice::RamUnknown);
    }
    let trained = model.arch.map_or(u32::MAX, |a| a.max_context);
    let wanted = wanted_context
        .min(limits.context_cap)
        .min(trained)
        .max(512.min(trained));
    let min = MIN_CONTEXT.min(wanted);
    let kv = limits.kv;
    let parallel = limits.parallel.max(1);
    let vram = limits.vram_budget.saturating_sub(held.vram_bytes);
    // CPU-side budget: the profile's RAM budget, but never more than the
    // RAM that is actually free (unless the OS reported nothing at all).
    let cpu_free = if limits.ram_assumed {
        limits.ram_budget
    } else {
        hw.cpu_budget_bytes()
    };
    let ram = limits
        .ram_budget
        .min(cpu_free)
        .saturating_sub(held.ram_bytes);

    let q8_hint = |budget: u64, granted: u32, notices: &mut Vec<Notice>| {
        if kv == KvType::F16 {
            if let Some(c) = fit_context(model, KvType::Q8_0, parallel, budget, wanted, min) {
                if c > granted {
                    notices.push(Notice::KvQuantisationWouldHelp { context_with_q8: c });
                }
            }
        }
    };
    let reduced = |context: u32, notices: &mut Vec<Notice>| {
        if context < wanted {
            notices.push(Notice::ContextReduced {
                requested: wanted,
                granted: context,
            });
        }
    };

    // 1. Everything on the GPU.
    if vram > 0 {
        if let Some(context) = fit_context(model, kv, parallel, vram, wanted, min) {
            reduced(context, &mut notices);
            if context < wanted {
                q8_hint(vram, context, &mut notices);
            }
            return ModelPlan {
                fit: Fit::Gpu,
                context,
                kv,
                gpu_layers: None,
                parallel,
                estimate: recommend::estimate_memory(model, context, kv, parallel),
                notices,
            };
        }
    }

    // 2. Split between GPU and CPU: the RAM share must fit the RAM budget.
    if limits.allow_partial_offload && vram > 0 {
        if let Some(context) =
            fit_context(model, kv, parallel, vram.saturating_add(ram), wanted, min)
        {
            let estimate = recommend::estimate_memory(model, context, kv, parallel);
            let frac = vram.saturating_sub(estimate.overhead) as f64
                / (estimate.weights + estimate.kv_cache).max(1) as f64;
            let cpu_share = ((estimate.weights + estimate.kv_cache) as f64 * (1.0 - frac)) as u64;
            if frac >= 0.25 && cpu_share <= ram {
                reduced(context, &mut notices);
                let gpu_layers = model
                    .arch
                    .map(|a| ((f64::from(a.layers) * frac).floor() as u32).min(a.layers));
                notices.push(Notice::PartialOffload {
                    gpu_percent: (frac * 100.0).round().min(99.0) as u32,
                });
                return ModelPlan {
                    fit: Fit::Partial { gpu_fraction: frac },
                    context,
                    kv,
                    gpu_layers,
                    parallel,
                    estimate,
                    notices,
                };
            }
        }
    }

    // 3. CPU only, shrinking the context to the RAM budget if needed.
    if let Some(context) = fit_context(model, kv, parallel, ram, wanted, min) {
        reduced(context, &mut notices);
        if context < wanted {
            q8_hint(ram, context, &mut notices);
        }
        notices.push(Notice::CpuOnly);
        return ModelPlan {
            fit: Fit::Cpu,
            context,
            kv,
            gpu_layers: Some(0),
            parallel,
            estimate: recommend::estimate_memory(model, context, kv, parallel),
            notices,
        };
    }

    let estimate = recommend::estimate_memory(model, min, kv, parallel);
    let budget = if limits.allow_partial_offload {
        vram.saturating_add(ram)
    } else {
        vram.max(ram)
    };
    notices.push(Notice::TooLarge {
        needed_mib: estimate.total() / MIB,
        budget_mib: budget / MIB,
    });
    ModelPlan {
        fit: Fit::TooLarge,
        context: min,
        kv,
        gpu_layers: None,
        parallel,
        estimate,
        notices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_hw::detect::{parse_cpuinfo, parse_nvidia_smi};
    use sky_hw::ModelArch;

    fn hw(ram_gib: u64, gpu: Option<&str>) -> HardwareProfile {
        HardwareProfile {
            os: "linux".into(),
            arch: "x86_64".into(),
            cpu: parse_cpuinfo(""),
            ram_total_bytes: ram_gib * GIB,
            ram_available_bytes: Some(ram_gib * GIB * 3 / 4),
            gpus: gpu.map(parse_nvidia_smi).unwrap_or_default(),
        }
    }

    const RTX12: &str = "NVIDIA GeForce RTX 4070, 12282, 11800";

    fn model(params: f64, layers: u32) -> ModelSpec {
        ModelSpec {
            weights_bytes: (params * 1e9 * 4.85 / 8.0) as u64,
            params_b: Some(params),
            active_params_b: None,
            arch: Some(ModelArch {
                layers,
                kv_heads: 8,
                head_dim: 128,
                max_context: 131_072,
            }),
        }
    }

    #[test]
    fn profiles_are_ordered() {
        let h = hw(32, Some(RTX12));
        let eco = Profile::Eco.resolve(&h);
        let bal = Profile::Balanced.resolve(&h);
        let perf = Profile::Performance.resolve(&h);
        assert!(eco.ram_budget < bal.ram_budget && bal.ram_budget < perf.ram_budget);
        assert!(eco.vram_budget < bal.vram_budget && bal.vram_budget <= perf.vram_budget);
        assert!(eco.context_cap < bal.context_cap && bal.context_cap < perf.context_cap);
        assert!(eco.idle_unload < bal.idle_unload && bal.idle_unload < perf.idle_unload);
        assert!(
            eco.max_loaded_models <= bal.max_loaded_models
                && bal.max_loaded_models < perf.max_loaded_models
        );
        assert!(!eco.allow_partial_offload && perf.allow_partial_offload);
    }

    #[test]
    fn custom_overrides_and_clamps() {
        let h = hw(16, Some(RTX12));
        let c = Profile::Custom {
            ram_budget_mb: Some(1_000_000),
            vram_budget_mb: Some(4096),
            idle_unload_secs: Some(0),
        }
        .resolve(&h);
        assert_eq!(c.ram_budget, 16 * GIB, "clamped to installed RAM");
        assert_eq!(c.vram_budget, 4 * GIB);
        assert_eq!(c.idle_unload, None, "0 = never unload by idle time");
        let tiny = Profile::Custom {
            ram_budget_mb: Some(10),
            vram_budget_mb: None,
            idle_unload_secs: None,
        }
        .resolve(&h);
        assert_eq!(tiny.ram_budget, GIB, "at least 1 GiB");
    }

    #[test]
    fn no_gpu_means_zero_vram_budget() {
        let l = Profile::Performance.resolve(&hw(16, None));
        assert_eq!(l.vram_budget, 0);
    }

    #[test]
    fn eight_b_on_12gb_fits_gpu_at_full_balanced_context() {
        let h = hw(32, Some(RTX12));
        let l = Profile::Balanced.resolve(&h);
        let p = plan_model(&model(8.0, 36), 16_384, &l, &h, Usage::default());
        assert_eq!(p.fit, Fit::Gpu);
        assert_eq!(p.context, 16_384);
        assert!(p.notices.is_empty(), "{:?}", p.notices);
    }

    #[test]
    fn fourteen_b_long_context_reduces_context_and_suggests_q8() {
        let h = hw(32, Some(RTX12));
        let l = Profile::Performance.resolve(&h);
        let p = plan_model(&model(14.8, 40), 65_536, &l, &h, Usage::default());
        assert_eq!(p.fit, Fit::Gpu);
        assert_eq!(
            p.kv,
            KvType::F16,
            "server KV type is not changed per request"
        );
        assert!(p.notices.iter().any(|n| matches!(
            n,
            Notice::ContextReduced {
                requested: 65_536,
                ..
            }
        )));
        let q8 = p.notices.iter().find_map(|n| match n {
            Notice::KvQuantisationWouldHelp { context_with_q8 } => Some(*context_with_q8),
            _ => None,
        });
        assert!(q8.is_some_and(|c| c > p.context), "{:?}", p.notices);
        assert!(p.context >= 2048 && p.context < 65_536, "{}", p.context);
        assert!(p.estimate.total() <= l.vram_budget);
    }

    #[test]
    fn thirty_two_b_splits_on_balanced_and_is_refused_on_eco() {
        let h = hw(32, Some(RTX12));
        let m = model(32.8, 64);
        let p = plan_model(
            &m,
            8192,
            &Profile::Balanced.resolve(&h),
            &h,
            Usage::default(),
        );
        match p.fit {
            Fit::Partial { gpu_fraction } => {
                assert!(gpu_fraction > 0.4 && gpu_fraction < 0.7, "{gpu_fraction}")
            }
            other => panic!("{other:?}"),
        }
        let layers = p.gpu_layers.unwrap();
        assert!(layers > 20 && layers < 50, "{layers}");
        assert!(matches!(
            p.notices.last(),
            Some(Notice::PartialOffload { .. })
        ));

        let eco = plan_model(&m, 8192, &Profile::Eco.resolve(&h), &h, Usage::default());
        assert_eq!(eco.fit, Fit::TooLarge, "Eco allows no split and 8 GiB RAM");
        assert!(matches!(eco.notices.last(), Some(Notice::TooLarge { .. })));
    }

    #[test]
    fn cpu_only_machine_plans_cpu_with_notice() {
        let h = hw(32, None);
        let p = plan_model(
            &model(8.0, 36),
            8192,
            &Profile::Balanced.resolve(&h),
            &h,
            Usage::default(),
        );
        assert_eq!(p.fit, Fit::Cpu);
        assert_eq!(p.gpu_layers, Some(0));
        assert_eq!(p.notices, [Notice::CpuOnly]);
    }

    #[test]
    fn small_cpu_machine_shrinks_context_instead_of_refusing() {
        let h = hw(8, None);
        let l = Profile::Balanced.resolve(&h);
        let p = plan_model(&model(4.0, 36), 16_384, &l, &h, Usage::default());
        assert_eq!(p.fit, Fit::Cpu);
        assert!(p.context >= 2048 && p.context < 16_384, "{}", p.context);
        assert!(p.estimate.total() <= l.ram_budget);
        assert!(p.notices.contains(&Notice::CpuOnly));
        assert!(p
            .notices
            .iter()
            .any(|n| matches!(n, Notice::ContextReduced { .. })));
    }

    #[test]
    fn cpu_plan_respects_free_ram() {
        let mut h = hw(32, None);
        h.ram_available_bytes = Some(2 * GIB);
        let p = plan_model(
            &model(8.0, 36),
            8192,
            &Profile::Balanced.resolve(&h),
            &h,
            Usage::default(),
        );
        assert_eq!(p.fit, Fit::TooLarge, "only 1 GiB usable after headroom");
    }

    #[test]
    fn held_memory_is_taken_out_of_the_budget() {
        let h = hw(32, Some(RTX12));
        let l = Profile::Balanced.resolve(&h);
        let alone = plan_model(&model(8.0, 36), 16_384, &l, &h, Usage::default());
        assert_eq!(alone.fit, Fit::Gpu);
        let held = Usage {
            ram_bytes: 0,
            vram_bytes: 8 * GIB,
        };
        let second = plan_model(&model(8.0, 36), 16_384, &l, &h, held);
        assert_ne!(second.fit, Fit::Gpu, "{:?}", second.fit);
    }

    #[test]
    fn unknown_ram_uses_assumed_amount_and_says_so() {
        let mut h = hw(16, None);
        h.ram_total_bytes = 0;
        h.ram_available_bytes = None;
        let l = Profile::Balanced.resolve(&h);
        assert!(l.ram_assumed);
        assert!(l.ram_budget.abs_diff(ASSUMED_RAM_BYTES / 2) < MIB);
        let p = plan_model(&model(1.0, 16), 4096, &l, &h, Usage::default());
        assert_eq!(p.notices.first(), Some(&Notice::RamUnknown));
    }

    #[test]
    fn huge_custom_budget_does_not_overflow() {
        let h = hw(16, Some(RTX12));
        let c = Profile::Custom {
            ram_budget_mb: Some(u64::MAX),
            vram_budget_mb: Some(u64::MAX),
            idle_unload_secs: None,
        }
        .resolve(&h);
        assert_eq!(c.ram_budget, 16 * GIB);
        assert_eq!(c.vram_budget, h.accelerator_budget_bytes().unwrap());
    }

    #[test]
    fn floors_never_exceed_installed_ram() {
        let l = Profile::Performance.resolve(&hw(2, None));
        assert!(l.ram_budget <= 2 * GIB);
    }

    #[test]
    fn context_never_exceeds_trained_length_or_cap() {
        let h = hw(64, Some(RTX12));
        let mut m = model(3.0, 28);
        m.arch.as_mut().unwrap().max_context = 8192;
        let p = plan_model(
            &m,
            100_000,
            &Profile::Performance.resolve(&h),
            &h,
            Usage::default(),
        );
        assert_eq!(p.context, 8192);
        let e = plan_model(&m, 100_000, &Profile::Eco.resolve(&h), &h, Usage::default());
        assert_eq!(e.context, 4096);
        m.arch.as_mut().unwrap().max_context = 256;
        let tiny = plan_model(&m, 100_000, &Profile::Eco.resolve(&h), &h, Usage::default());
        assert_eq!(tiny.context, 256, "never above the trained length");
    }

    #[test]
    fn profile_serialises_for_settings() {
        let s = serde_json::to_string(&Profile::Custom {
            ram_budget_mb: Some(2048),
            vram_budget_mb: None,
            idle_unload_secs: Some(300),
        })
        .unwrap();
        assert_eq!(
            s,
            r#"{"kind":"custom","ramBudgetMb":2048,"vramBudgetMb":null,"idleUnloadSecs":300}"#
        );
        let back: Profile = serde_json::from_str(r#"{"kind":"eco"}"#).unwrap();
        assert_eq!(back, Profile::Eco);
    }
}
