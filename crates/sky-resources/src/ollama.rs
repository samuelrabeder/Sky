//! Inference memory as reported by an Ollama server.
//!
//! The HTTP calls belong to the provider layer (`sky-providers`, core area).
//! This module only turns `GET /api/ps` into component reports and builds the
//! request bodies the provider sends, so the governor's view and the
//! provider's actions use the same model names and units.

use std::time::Duration;

use serde_json::{json, Value};

use crate::governor::{Category, ComponentReport, Usage};
use crate::profile::{Limits, ModelPlan};

/// Components for every model in an `/api/ps` reply. `idle_for(name)` comes
/// from the app, which knows when it last used each model.
pub fn components_from_ps(
    ps: &Value,
    idle_for: &dyn Fn(&str) -> Option<Duration>,
    in_use: &dyn Fn(&str) -> bool,
) -> Vec<ComponentReport> {
    ps.get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let name = m
                .get("name")
                .or_else(|| m.get("model"))
                .and_then(Value::as_str)?;
            let size = m.get("size").and_then(Value::as_u64).unwrap_or(0);
            let vram = m
                .get("size_vram")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(size);
            Some(ComponentReport {
                id: name.to_owned(),
                category: Category::Inference,
                usage: Usage {
                    ram_bytes: size - vram,
                    vram_bytes: vram,
                },
                in_use: in_use(name),
                unloadable: true,
                idle_for: idle_for(name),
            })
        })
        .collect()
}

/// `keep_alive` value for chat requests: the profile's idle timeout in
/// seconds, or `-1` (keep loaded) when idle unloading is off. Sky's governor
/// also unloads explicitly, so this is the server-side safety net.
pub fn keep_alive(limits: &Limits) -> Value {
    match limits.idle_unload {
        Some(d) => json!(format!("{}s", d.as_secs().max(1))),
        None => json!(-1),
    }
}

/// Body of `POST /api/generate` that unloads `model` immediately.
pub fn unload_body(model: &str) -> Value {
    json!({ "model": model, "keep_alive": 0 })
}

/// The `options` object for `/api/chat` derived from a model plan.
pub fn chat_options(plan: &ModelPlan) -> Value {
    let mut o = json!({ "num_ctx": plan.context });
    if let Some(n) = plan.gpu_layers {
        o["num_gpu"] = json!(n);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Profile;

    #[test]
    fn ps_reply_becomes_components() {
        let ps = json!({"models": [
            {"name": "qwen3:14b", "model": "qwen3:14b", "size": 11_000_000_000u64, "size_vram": 9_000_000_000u64},
            {"name": "tiny:1b", "size": 1_000_000_000u64, "size_vram": 0},
            {"size": 5}
        ]});
        let c = components_from_ps(
            &ps,
            &|n| (n == "tiny:1b").then(|| Duration::from_secs(90)),
            &|n| n == "qwen3:14b",
        );
        assert_eq!(c.len(), 2);
        assert_eq!(
            c[0].usage,
            Usage {
                ram_bytes: 2_000_000_000,
                vram_bytes: 9_000_000_000
            }
        );
        assert!(c[0].in_use && c[0].idle_for.is_none());
        assert_eq!(c[1].usage.vram_bytes, 0);
        assert_eq!(c[1].idle_for, Some(Duration::from_secs(90)));
        assert!(components_from_ps(&json!({}), &|_| None, &|_| false).is_empty());
    }

    #[test]
    fn keep_alive_and_unload() {
        let hw = sky_hw::HardwareProfile {
            os: "linux".into(),
            arch: "x86_64".into(),
            cpu: sky_hw::detect::parse_cpuinfo(""),
            ram_total_bytes: 16 << 30,
            ram_available_bytes: None,
            gpus: Vec::new(),
        };
        assert_eq!(keep_alive(&Profile::Eco.resolve(&hw)), json!("120s"));
        let never = Profile::Custom {
            ram_budget_mb: None,
            vram_budget_mb: None,
            idle_unload_secs: Some(0),
        }
        .resolve(&hw);
        assert_eq!(keep_alive(&never), json!(-1));
        assert_eq!(unload_body("m"), json!({"model": "m", "keep_alive": 0}));
    }
}
