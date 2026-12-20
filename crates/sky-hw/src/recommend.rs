//! Memory estimates, fit classification and speed bounds for local models.
//!
//! These are *planning* estimates. Weights are exact when the file size is
//! known; the KV cache is exact when the architecture is known (Ollama's
//! `/api/show` reports it) and a conservative heuristic otherwise; the
//! runtime's compute buffers are approximated. The benchmark tool compares
//! the estimate with the memory a running server reports so the error is
//! measured, not assumed.

use serde_json::Value;

use crate::detect::HardwareProfile;

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Element type of the K/V cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KvType {
    F16,
    Q8_0,
    Q4_0,
}

impl KvType {
    /// Bytes per cached element, including block scales.
    pub fn bytes_per_element(self) -> f64 {
        match self {
            Self::F16 => 2.0,
            Self::Q8_0 => 34.0 / 32.0,
            Self::Q4_0 => 18.0 / 32.0,
        }
    }
}

/// Approximate bits per weight of common GGUF quantisation names.
pub fn bits_per_weight(quant: &str) -> Option<f64> {
    let q = quant.to_ascii_uppercase();
    const TABLE: &[(&str, f64)] = &[
        ("F32", 32.0),
        ("BF16", 16.0),
        ("F16", 16.0),
        ("Q8_0", 8.5),
        ("Q6_K", 6.56),
        ("Q5_K_M", 5.69),
        ("Q5_K_S", 5.54),
        ("Q5_0", 5.5),
        ("Q4_K_M", 4.85),
        ("Q4_K_S", 4.58),
        ("Q4_K", 4.85),
        ("Q4_1", 5.0),
        ("Q4_0", 4.5),
        ("MXFP4", 4.25),
        ("IQ4_XS", 4.25),
        ("IQ4_NL", 4.5),
        ("Q3_K_L", 4.27),
        ("Q3_K_M", 3.89),
        ("Q3_K_S", 3.5),
        ("IQ3_M", 3.66),
        ("IQ3_XS", 3.3),
        ("Q2_K", 2.96),
        ("IQ2_M", 2.7),
        ("IQ2_XS", 2.31),
    ];
    TABLE.iter().find(|(k, _)| q.contains(k)).map(|&(_, v)| v)
}

/// Parses sizes such as `"14B"`, `"8.0B"`, `"70.6B"`, `"500M"` into billions.
pub fn parse_param_billions(s: &str) -> Option<f64> {
    let s = s.trim().to_ascii_uppercase();
    let (num, unit) = s.split_at(s.find(|c: char| c.is_ascii_alphabetic())?);
    let n: f64 = num.trim().parse().ok()?;
    match unit.trim() {
        "B" => Some(n),
        "M" => Some(n / 1000.0),
        "T" => Some(n * 1000.0),
        _ => None,
    }
}

/// Transformer shape needed for an exact KV cache size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelArch {
    pub layers: u32,
    pub kv_heads: u32,
    pub head_dim: u32,
    /// Trained context length.
    pub max_context: u32,
}

impl ModelArch {
    /// Reads the architecture from the `model_info` object of Ollama's
    /// `/api/show` response (keys are prefixed by the architecture name,
    /// e.g. `llama.block_count`).
    pub fn from_ollama_model_info(info: &Value) -> Option<Self> {
        let obj = info.as_object()?;
        // Keys are `<arch>.<field>`; vision towers add `<arch>.vision.<field>`,
        // so look up the exact key of the text model's architecture.
        let arch = obj.get("general.architecture")?.as_str()?;
        let find = |suffix: &str| -> Option<u32> {
            obj.get(&format!("{arch}{suffix}"))
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
        };
        let layers = find(".block_count")?;
        let heads = find(".attention.head_count")?;
        let kv_heads = find(".attention.head_count_kv").unwrap_or(heads);
        let embedding = find(".embedding_length");
        let head_dim = find(".attention.key_length").or_else(|| Some(embedding? / heads.max(1)))?;
        // Without a trained length the model is not described well enough.
        let max_context = find(".context_length")?;
        Some(Self {
            layers,
            kv_heads,
            head_dim,
            max_context,
        })
    }

    /// Bytes of K and V per token across all layers.
    pub fn kv_bytes_per_token(&self, kv: KvType) -> f64 {
        2.0 * f64::from(self.layers)
            * f64::from(self.kv_heads)
            * f64::from(self.head_dim)
            * kv.bytes_per_element()
    }
}

/// KV bytes per token when the architecture is unknown, at the given type.
///
/// Grouped-query models need about 14 KiB per billion parameters at f16 from
/// 8B upward, but small models need far more per parameter (Llama 3.2 3B:
/// 112 KiB, 1B: about 32 KiB). A floor of 112 KiB keeps the estimate on the
/// safe side for small models; it is still an estimate and must be labelled.
pub fn kv_bytes_per_token_heuristic(params_b: f64, kv: KvType) -> f64 {
    let f16 = (14.0 * 1024.0 * params_b).max(112.0 * 1024.0);
    f16 * kv.bytes_per_element() / 2.0
}

/// Inputs describing one model.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSpec {
    pub weights_bytes: u64,
    pub params_b: Option<f64>,
    /// Parameters used per token for mixture-of-experts models.
    pub active_params_b: Option<f64>,
    pub arch: Option<ModelArch>,
}

impl ModelSpec {
    /// Builds a spec from the size and name fields a provider reports.
    pub fn from_listing(
        size_bytes: Option<u64>,
        parameter_size: Option<&str>,
        quantization: Option<&str>,
        arch: Option<ModelArch>,
    ) -> Option<Self> {
        let params_b = parameter_size.and_then(parse_param_billions);
        let weights = match (size_bytes, params_b, quantization.and_then(bits_per_weight)) {
            (Some(b), _, _) => b,
            (None, Some(p), Some(bits)) => (p * 1e9 * bits / 8.0) as u64,
            _ => return None,
        };
        Some(Self {
            weights_bytes: weights,
            params_b,
            active_params_b: None,
            arch,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemoryEstimate {
    pub weights: u64,
    pub kv_cache: u64,
    pub overhead: u64,
}

impl MemoryEstimate {
    pub fn total(&self) -> u64 {
        self.weights + self.kv_cache + self.overhead
    }
}

/// Estimated memory of `model` with `context` tokens and `parallel` sequences.
pub fn estimate_memory(
    model: &ModelSpec,
    context: u32,
    kv: KvType,
    parallel: u32,
) -> MemoryEstimate {
    let per_token = match (&model.arch, model.params_b) {
        (Some(a), _) => a.kv_bytes_per_token(kv),
        (None, Some(p)) => kv_bytes_per_token_heuristic(p, kv),
        // Neither shape nor size: assume a 7B-class model.
        (None, None) => kv_bytes_per_token_heuristic(7.0, kv),
    };
    let kv_cache = (per_token * f64::from(context) * f64::from(parallel.max(1))) as u64;
    // Compute buffers: a fixed part plus a share of the weights.
    let overhead = (300.0 * 1024.0 * 1024.0 + 0.02 * model.weights_bytes as f64) as u64;
    MemoryEstimate {
        weights: model.weights_bytes,
        kv_cache,
        overhead,
    }
}

/// Where a model will run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fit {
    /// Everything fits in accelerator memory.
    Gpu,
    /// Part of the layers run on the accelerator. `gpu_fraction` in `(0, 1)`.
    Partial { gpu_fraction: f64 },
    /// Runs from system RAM on the CPU.
    Cpu,
    /// Does not fit anywhere.
    TooLarge,
}

pub fn classify_fit(est: &MemoryEstimate, hw: &HardwareProfile) -> Fit {
    let total = est.total();
    if let Some(gpu_budget) = hw.accelerator_budget_bytes() {
        if total <= gpu_budget {
            return Fit::Gpu;
        }
        let gpu_fraction =
            gpu_budget.saturating_sub(est.overhead) as f64 / (est.weights + est.kv_cache) as f64;
        // Below a quarter of the layers the transfer and split overhead
        // outweigh the gain; treat it as CPU.
        if gpu_fraction >= 0.25 && total <= gpu_budget + hw.cpu_budget_bytes() {
            return Fit::Partial { gpu_fraction };
        }
    }
    if total <= hw.cpu_budget_bytes() {
        Fit::Cpu
    } else {
        Fit::TooLarge
    }
}

/// Default CPU memory bandwidth in GB/s when none was measured:
/// a conservative dual-channel DDR4 figure.
pub const DEFAULT_CPU_BANDWIDTH_GBPS: f64 = 35.0;

/// Upper bound of the decode speed in tokens per second.
///
/// Token generation is memory bound: each token reads all active weights and
/// the whole KV cache once, so `speed <= bandwidth / bytes_read`. A real
/// runtime reaches a fraction of that (`efficiency`); 0.6 on GPUs and 0.5 on
/// CPUs are typical but must be validated by measurement. Returns `None` when
/// the bandwidth is unknown.
pub fn decode_speed_bound(
    model: &ModelSpec,
    est: &MemoryEstimate,
    fit: Fit,
    hw: &HardwareProfile,
    cpu_bandwidth_gbps: Option<f64>,
) -> Option<f64> {
    let active_fraction = match (model.params_b, model.active_params_b) {
        (Some(total), Some(active)) if total > 0.0 => (active / total).clamp(0.01, 1.0),
        _ => 1.0,
    };
    let bytes = model.weights_bytes as f64 * active_fraction + est.kv_cache as f64;
    let cpu_bw = cpu_bandwidth_gbps.unwrap_or(DEFAULT_CPU_BANDWIDTH_GBPS) * 1e9 * 0.5;
    let gpu_bw = hw
        .best_gpu()
        .and_then(|g| g.bandwidth_gbps)
        .map(|b| b * 1e9 * 0.6);
    match fit {
        Fit::Gpu => Some(gpu_bw? / bytes),
        Fit::Cpu => Some(cpu_bw / bytes),
        Fit::Partial { gpu_fraction } => {
            let t = bytes * gpu_fraction / gpu_bw? + bytes * (1.0 - gpu_fraction) / cpu_bw;
            Some(1.0 / t)
        }
        Fit::TooLarge => None,
    }
}

/// Largest context (tokens, multiple of 256, capped at the trained maximum)
/// that keeps the whole model inside `budget_bytes`. `None` if even 256
/// tokens do not fit.
pub fn max_context_for_budget(
    model: &ModelSpec,
    kv: KvType,
    parallel: u32,
    budget_bytes: u64,
) -> Option<u32> {
    let cap = model.arch.map_or(131_072, |a| a.max_context);
    let fixed = estimate_memory(model, 0, kv, parallel);
    let free = budget_bytes.checked_sub(fixed.weights + fixed.overhead)? as f64;
    let one = estimate_memory(model, 1, kv, parallel).kv_cache.max(1) as f64;
    let tokens = (free / one) as u64;
    let rounded = (tokens / 256 * 256).min(u64::from(cap)) as u32;
    (rounded >= 256).then_some(rounded)
}

/// Most parallel sequences that fit in `budget_bytes` at `context` tokens each.
pub fn max_parallel_slots(model: &ModelSpec, context: u32, kv: KvType, budget_bytes: u64) -> u32 {
    let mut n = 0;
    while n < 16 && estimate_memory(model, context, kv, n + 1).total() <= budget_bytes {
        n += 1;
    }
    n
}

/// Human readable size, for logs and docs.
pub fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / GIB)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::{parse_cpuinfo, parse_nvidia_smi};
    use serde_json::json;

    const G: u64 = 1024 * 1024 * 1024;

    fn hw12(ram_gib: u64) -> HardwareProfile {
        HardwareProfile {
            os: "linux".into(),
            arch: "x86_64".into(),
            cpu: parse_cpuinfo(""),
            ram_total_bytes: ram_gib * G,
            ram_available_bytes: Some(ram_gib * G * 3 / 4),
            gpus: parse_nvidia_smi("NVIDIA GeForce RTX 4070, 12282, 11800"),
        }
    }

    fn qwen14() -> ModelSpec {
        // 14.8B parameters at Q4_K_M, 40 layers, 8 KV heads, head dim 128
        ModelSpec {
            weights_bytes: (14.8e9 * 4.85 / 8.0) as u64,
            params_b: Some(14.8),
            active_params_b: None,
            arch: Some(ModelArch {
                layers: 40,
                kv_heads: 8,
                head_dim: 128,
                max_context: 40960,
            }),
        }
    }

    #[test]
    fn quant_table_and_param_parsing() {
        assert_eq!(bits_per_weight("Q4_K_M"), Some(4.85));
        assert_eq!(bits_per_weight("q8_0"), Some(8.5));
        assert_eq!(bits_per_weight("unknown"), None);
        assert_eq!(parse_param_billions("14B"), Some(14.0));
        assert_eq!(parse_param_billions("8.0B"), Some(8.0));
        assert_eq!(parse_param_billions("500M"), Some(0.5));
        assert_eq!(parse_param_billions("x"), None);
    }

    #[test]
    fn arch_from_ollama_model_info() {
        let info = json!({
            "general.architecture": "qwen3",
            "qwen3.block_count": 40,
            "qwen3.attention.head_count": 40,
            "qwen3.attention.head_count_kv": 8,
            "qwen3.embedding_length": 5120,
            "qwen3.attention.key_length": 128,
            "qwen3.context_length": 40960
        });
        let a = ModelArch::from_ollama_model_info(&info).unwrap();
        assert_eq!(
            a,
            ModelArch {
                layers: 40,
                kv_heads: 8,
                head_dim: 128,
                max_context: 40960
            }
        );
        // 2 * 40 * 8 * 128 * 2 bytes
        assert_eq!(a.kv_bytes_per_token(KvType::F16), 163_840.0);
        assert!(ModelArch::from_ollama_model_info(&json!({})).is_none());
    }

    #[test]
    fn head_dim_falls_back_to_embedding_over_heads() {
        let info = json!({"general.architecture": "llama", "llama.block_count": 32,
            "llama.attention.head_count": 32, "llama.embedding_length": 4096,
            "llama.context_length": 8192});
        let a = ModelArch::from_ollama_model_info(&info).unwrap();
        assert_eq!((a.head_dim, a.kv_heads), (128, 32));
        let mut no_ctx = info.clone();
        no_ctx
            .as_object_mut()
            .unwrap()
            .remove("llama.context_length");
        assert!(
            ModelArch::from_ollama_model_info(&no_ctx).is_none(),
            "no invented 4096"
        );
    }

    #[test]
    fn vision_tower_keys_are_ignored() {
        // A vision key sorts before the text key; the exact arch key wins.
        let info = json!({"general.architecture": "mllama",
            "mllama.vision.block_count": 8, "mllama.block_count": 40,
            "mllama.attention.head_count": 32, "mllama.attention.head_count_kv": 8,
            "mllama.attention.key_length": 128, "mllama.context_length": 131072});
        assert_eq!(ModelArch::from_ollama_model_info(&info).unwrap().layers, 40);
    }

    #[test]
    fn heuristic_has_a_floor_for_small_models() {
        assert_eq!(
            kv_bytes_per_token_heuristic(1.0, KvType::F16),
            112.0 * 1024.0
        );
        assert_eq!(
            kv_bytes_per_token_heuristic(14.0, KvType::F16),
            14.0 * 1024.0 * 14.0
        );
    }

    #[test]
    fn quantised_kv_is_smaller() {
        let a = qwen14().arch.unwrap();
        assert!(a.kv_bytes_per_token(KvType::Q8_0) < a.kv_bytes_per_token(KvType::F16) * 0.55);
        assert!(a.kv_bytes_per_token(KvType::Q4_0) < a.kv_bytes_per_token(KvType::Q8_0));
    }

    #[test]
    fn fourteen_b_q4_fits_12gb_with_moderate_context() {
        let hw = hw12(32);
        let m = qwen14();
        let est = estimate_memory(&m, 8192, KvType::F16, 1);
        assert!(est.total() < 11 * G, "{}", gib(est.total()));
        assert_eq!(classify_fit(&est, &hw), Fit::Gpu);
    }

    #[test]
    fn long_context_pushes_14b_off_the_gpu() {
        let hw = hw12(32);
        let m = qwen14();
        let est = estimate_memory(&m, 32_768, KvType::F16, 1);
        assert!(
            matches!(classify_fit(&est, &hw), Fit::Partial { .. }),
            "{}",
            gib(est.total())
        );
        // quantising the cache brings it back
        let est8 = estimate_memory(&m, 32_768, KvType::Q8_0, 1);
        assert!(est8.total() < est.total());
    }

    #[test]
    fn thirty_two_b_needs_a_gpu_cpu_split() {
        let m = ModelSpec {
            weights_bytes: (32.8e9 * 4.85 / 8.0) as u64,
            params_b: Some(32.8),
            active_params_b: None,
            arch: Some(ModelArch {
                layers: 64,
                kv_heads: 8,
                head_dim: 128,
                max_context: 32768,
            }),
        };
        let est = estimate_memory(&m, 4096, KvType::F16, 1);
        let small = hw12(8);
        assert_eq!(classify_fit(&est, &small), Fit::TooLarge);
        // 16 GB RAM + 12 GB VRAM can hold it split across both
        assert!(matches!(classify_fit(&est, &hw12(16)), Fit::Partial { .. }));
        let big = hw12(64);
        assert!(matches!(
            classify_fit(&est, &big),
            Fit::Partial { .. } | Fit::Cpu
        ));
    }

    #[test]
    fn speed_bound_in_plausible_range_for_4070() {
        let hw = hw12(32);
        let m = qwen14();
        let est = estimate_memory(&m, 4096, KvType::F16, 1);
        let tps = decode_speed_bound(&m, &est, Fit::Gpu, &hw, None).unwrap();
        // 504 GB/s * 0.6 / ~9.5 GB is about 32 tokens/s
        assert!((25.0..45.0).contains(&tps), "{tps}");
        let cpu = decode_speed_bound(&m, &est, Fit::Cpu, &hw, None).unwrap();
        assert!(cpu < 3.0);
    }

    #[test]
    fn moe_uses_active_parameters() {
        let mut m = qwen14();
        let est = estimate_memory(&m, 4096, KvType::F16, 1);
        let dense = decode_speed_bound(&m, &est, Fit::Cpu, &hw12(32), None).unwrap();
        m.active_params_b = Some(3.0);
        let moe = decode_speed_bound(&m, &est, Fit::Cpu, &hw12(32), None).unwrap();
        assert!(moe > dense * 3.0);
    }

    #[test]
    fn unknown_bandwidth_gives_no_gpu_speed() {
        let mut hw = hw12(32);
        hw.gpus[0].bandwidth_gbps = None;
        let m = qwen14();
        let est = estimate_memory(&m, 4096, KvType::F16, 1);
        assert_eq!(decode_speed_bound(&m, &est, Fit::Gpu, &hw, None), None);
    }

    #[test]
    fn max_context_respects_budget_and_trained_limit() {
        let m = qwen14();
        let budget = hw12(32).accelerator_budget_bytes().unwrap();
        let c = max_context_for_budget(&m, KvType::F16, 1, budget).unwrap();
        assert!(c.is_multiple_of(256) && (4096..40960).contains(&c), "{c}");
        let est = estimate_memory(&m, c, KvType::F16, 1);
        assert!(est.total() <= budget);
        let est_over = estimate_memory(&m, c + 256, KvType::F16, 1);
        assert!(est_over.total() > budget);
        assert_eq!(max_context_for_budget(&m, KvType::F16, 1, 4 * G), None);
    }

    #[test]
    fn parallel_slots_shrink_with_context() {
        let m = qwen14();
        let budget = hw12(32).accelerator_budget_bytes().unwrap();
        let short = max_parallel_slots(&m, 2048, KvType::F16, budget);
        let long = max_parallel_slots(&m, 8_192, KvType::F16, budget);
        assert_eq!(max_parallel_slots(&m, 32_768, KvType::F16, budget), 0);
        assert!(short > long && long >= 1, "{short} {long}");
    }

    #[test]
    fn listing_without_size_uses_params_and_quant() {
        let s = ModelSpec::from_listing(None, Some("8B"), Some("Q4_K_M"), None).unwrap();
        assert!((s.weights_bytes as f64 - 8e9 * 4.85 / 8.0).abs() < 1.0);
        assert!(ModelSpec::from_listing(None, None, None, None).is_none());
    }
}
