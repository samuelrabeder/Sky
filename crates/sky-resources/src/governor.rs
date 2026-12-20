//! Per-category accounting, idle unloading, budgets and pressure warnings.

use std::collections::HashMap;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::profile::Limits;

const MIB: u64 = 1024 * 1024;

/// Field selector, budget, unload reason and label for one budget check.
type Budget = (fn(&Usage) -> u64, u64, UnloadReason, &'static str);

/// What a component is, for accounting and for the settings panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    /// Sky's Rust process.
    Backend,
    /// WebView helper processes and the frontend they run.
    WebView,
    /// Language and vision-language models.
    Inference,
    SpeechToText,
    TextToSpeech,
    VisionOcr,
    Embeddings,
}

impl Category {
    /// Models and runtimes count against `max_loaded_models`.
    fn is_model(self) -> bool {
        matches!(self, Self::Inference)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub ram_bytes: u64,
    pub vram_bytes: u64,
}

impl Usage {
    fn add(&mut self, o: Usage) {
        self.ram_bytes += o.ram_bytes;
        self.vram_bytes += o.vram_bytes;
    }
}

/// One thing that holds memory: a loaded model, a speech runtime, a process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentReport {
    /// Stable id within its reporter, e.g. `ollama:qwen3:8b`.
    pub id: String,
    pub category: Category,
    pub usage: Usage,
    /// Serving a request right now; never unloaded while true.
    pub in_use: bool,
    /// The reporter can release it and reload it on demand.
    pub unloadable: bool,
    /// Time since last use; `None` if unknown (treated as just used).
    #[serde(skip)]
    pub idle_for: Option<Duration>,
}

/// Implemented by every module that holds memory. Reporters must be cheap to
/// query (the governor polls them) and must not unload anything on their own
/// initiative based on another module's usage.
///
/// Both methods are blocking. Call [`ResourceGovernor::tick`] from a blocking
/// context (e.g. `tokio::task::spawn_blocking`), never directly on an async
/// executor thread. Reporters that do not track last use report
/// `idle_for: None`, which the governor treats as "just used": such
/// components are never unloaded for idleness.
pub trait ResourceReporter: Send + Sync {
    /// Short name used in events, e.g. `ollama`, `voice`, `memory`.
    fn name(&self) -> &str;
    fn report(&self) -> Vec<ComponentReport>;
    /// Releases `component`. It must be reloadable on next use and must
    /// refuse (return `Err`) if the component started serving a request
    /// after the snapshot the decision was based on.
    fn unload(&self, component: &str) -> Result<(), String> {
        Err(format!("{} cannot unload {component}", self.name()))
    }
}

/// System-wide memory as seen by the OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMemory {
    /// Installed RAM; 0 if the OS did not report it.
    pub ram_total: u64,
    /// `None` if unknown; RAM pressure is then not evaluated.
    pub ram_available: Option<u64>,
    pub vram_total: Option<u64>,
    pub vram_free: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Pressure {
    Normal,
    Elevated,
    Critical,
}

impl SystemMemory {
    /// `None` when total or available RAM is unknown.
    pub fn ram_pressure(&self) -> Option<Pressure> {
        let a = self.ram_available?;
        if self.ram_total == 0 {
            return None;
        }
        Some(if a < self.ram_total / 20 || a < 512 * MIB {
            Pressure::Critical
        } else if a < self.ram_total / 10 || a < 1536 * MIB {
            Pressure::Elevated
        } else {
            Pressure::Normal
        })
    }

    pub fn vram_pressure(&self) -> Pressure {
        match (self.vram_total, self.vram_free) {
            (Some(t), Some(f)) if f < t / 20 || f < 256 * MIB => Pressure::Elevated,
            _ => Pressure::Normal,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedComponent {
    pub reporter: String,
    #[serde(flatten)]
    pub component: ComponentReport,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub by_category: BTreeMap<Category, Usage>,
    pub total: Usage,
    pub components: Vec<OwnedComponent>,
    pub system: SystemMemory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UnloadReason {
    Idle,
    TooManyModels,
    OverRamBudget,
    OverVramBudget,
    MemoryPressure,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Action {
    Unload {
        reporter: String,
        component: String,
        reason: UnloadReason,
    },
    Warn {
        /// Stable kind used to avoid repeating the same warning every tick.
        key: &'static str,
        pressure: Pressure,
        message: String,
    },
}

/// A warning of the same kind and pressure is repeated at most this often.
pub const WARNING_INTERVAL: Duration = Duration::from_secs(60);

/// Events for the app event bus (`resources.*` topics).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum ResourceEvent {
    Snapshot(Snapshot),
    Warning {
        pressure: Pressure,
        message: String,
    },
    Unloaded {
        reporter: String,
        component: String,
        reason: UnloadReason,
    },
    UnloadFailed {
        reporter: String,
        component: String,
        error: String,
    },
}

impl ResourceEvent {
    pub fn topic(&self) -> &'static str {
        match self {
            Self::Snapshot(_) => "resources.snapshot",
            Self::Warning { .. } => "resources.warning",
            Self::Unloaded { .. } => "resources.unloaded",
            Self::UnloadFailed { .. } => "resources.unloadFailed",
        }
    }
}

/// Not internally synchronised for `register`/`set_limits`: share it behind
/// a `Mutex` (or `RwLock`) when several tasks use it.
pub struct ResourceGovernor {
    limits: Limits,
    reporters: Vec<Arc<dyn ResourceReporter>>,
    warned: Mutex<HashMap<&'static str, (Pressure, Instant)>>,
}

impl ResourceGovernor {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            reporters: Vec::new(),
            warned: Mutex::new(HashMap::new()),
        }
    }

    pub fn register(&mut self, reporter: Arc<dyn ResourceReporter>) {
        self.reporters.push(reporter);
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Takes effect at the next [`ResourceGovernor::tick`].
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    pub fn snapshot(&self, system: SystemMemory) -> Snapshot {
        let mut by_category = BTreeMap::new();
        let mut total = Usage::default();
        let mut components = Vec::new();
        for r in &self.reporters {
            for c in r.report() {
                by_category
                    .entry(c.category)
                    .or_insert_with(Usage::default)
                    .add(c.usage);
                total.add(c.usage);
                components.push(OwnedComponent {
                    reporter: r.name().to_owned(),
                    component: c,
                });
            }
        }
        Snapshot {
            by_category,
            total,
            components,
            system,
        }
    }

    /// Decides what to unload and what to warn about. Pure: no side effects.
    pub fn evaluate(&self, s: &Snapshot) -> Vec<Action> {
        let l = &self.limits;
        let mut actions = Vec::new();
        let mut gone: HashSet<(String, String)> = HashSet::new();
        let key = |c: &OwnedComponent| (c.reporter.clone(), c.component.id.clone());
        let releasable = |c: &&OwnedComponent| c.component.unloadable && !c.component.in_use;
        let idle = |c: &OwnedComponent| c.component.idle_for.unwrap_or(Duration::ZERO);
        let unload =
            |c: &OwnedComponent, reason, actions: &mut Vec<Action>, gone: &mut HashSet<_>| {
                if gone.insert(key(c)) {
                    actions.push(Action::Unload {
                        reporter: c.reporter.clone(),
                        component: c.component.id.clone(),
                        reason,
                    });
                }
            };

        // Least recently used first; ties broken by id for determinism.
        let mut lru: Vec<&OwnedComponent> = s.components.iter().filter(releasable).collect();
        lru.sort_by(|a, b| idle(b).cmp(&idle(a)).then_with(|| key(a).cmp(&key(b))));

        // 1. Idle timeout.
        if let Some(limit) = l.idle_unload {
            for c in &lru {
                if c.component.idle_for.is_some_and(|d| d >= limit) {
                    unload(c, UnloadReason::Idle, &mut actions, &mut gone);
                }
            }
        }

        // 2. Too many models loaded.
        let loaded_models = s
            .components
            .iter()
            .filter(|c| c.component.category.is_model() && !gone.contains(&key(c)))
            .count() as u32;
        let mut excess = loaded_models.saturating_sub(l.max_loaded_models);
        for c in lru.iter().filter(|c| c.component.category.is_model()) {
            if excess == 0 {
                break;
            }
            if !gone.contains(&key(c)) {
                unload(c, UnloadReason::TooManyModels, &mut actions, &mut gone);
                excess -= 1;
            }
        }

        // 3. Budgets, RAM and VRAM separately.
        let remaining = |gone: &HashSet<(String, String)>, f: fn(&Usage) -> u64| -> u64 {
            s.components
                .iter()
                .filter(|c| !gone.contains(&key(c)))
                .map(|c| f(&c.component.usage))
                .sum()
        };
        let budgets: [Budget; 2] = [
            (
                |u| u.ram_bytes,
                l.ram_budget,
                UnloadReason::OverRamBudget,
                "RAM",
            ),
            (
                |u| u.vram_bytes,
                l.vram_budget,
                UnloadReason::OverVramBudget,
                "VRAM",
            ),
        ];
        let budget_key = |label: &str| {
            if label == "RAM" {
                "ramBudget"
            } else {
                "vramBudget"
            }
        };
        for (field, budget, reason, label) in budgets {
            for c in &lru {
                if remaining(&gone, field) <= budget {
                    break;
                }
                if field(&c.component.usage) > 0 {
                    unload(c, reason, &mut actions, &mut gone);
                }
            }
            let left = remaining(&gone, field);
            if left > budget {
                actions.push(Action::Warn {
                    key: budget_key(label),
                    pressure: Pressure::Elevated,
                    message: format!(
                        "Sky uses {} MiB of {label}, above the {} MiB budget, and nothing more can be unloaded right now",
                        left / MIB,
                        budget / MIB
                    ),
                });
            }
        }

        // 4. System pressure (other applications count too).
        let ram = s.system.ram_pressure();
        if ram == Some(Pressure::Critical) {
            for c in &lru {
                if c.component
                    .idle_for
                    .is_some_and(|d| d >= Duration::from_secs(30))
                {
                    unload(c, UnloadReason::MemoryPressure, &mut actions, &mut gone);
                }
            }
        }
        if let Some(pressure) = ram.filter(|p| *p > Pressure::Normal) {
            actions.push(Action::Warn {
                key: "systemRam",
                pressure,
                message: format!(
                    "Low system memory: {} MiB of {} MiB free",
                    s.system.ram_available.unwrap_or(0) / MIB,
                    s.system.ram_total / MIB
                ),
            });
        }
        if s.system.vram_pressure() > Pressure::Normal {
            actions.push(Action::Warn {
                key: "systemVram",
                pressure: Pressure::Elevated,
                message: format!(
                    "Low video memory: {} MiB free; models may spill to system RAM and run slower",
                    s.system.vram_free.unwrap_or(0) / MIB
                ),
            });
        }
        actions
    }

    /// Executes unload actions through their reporters and turns everything
    /// into events. Unknown reporters produce `UnloadFailed`, never a panic.
    ///
    /// Warnings of a kind already sent within [`WARNING_INTERVAL`] at the same
    /// or higher pressure are dropped. Before unloading, the reporter is asked
    /// again and an unload is skipped if the component is now in use.
    pub fn apply(&self, actions: Vec<Action>) -> Vec<ResourceEvent> {
        let now = Instant::now();
        let mut warned = self.warned.lock().unwrap_or_else(|e| e.into_inner());
        actions
            .into_iter()
            .filter_map(|a| match a {
                Action::Warn {
                    key,
                    pressure,
                    message,
                } => {
                    let repeat = warned.get(key).is_some_and(|(p, t)| {
                        *p >= pressure && now.duration_since(*t) < WARNING_INTERVAL
                    });
                    if repeat {
                        return None;
                    }
                    warned.insert(key, (pressure, now));
                    Some(ResourceEvent::Warning { pressure, message })
                }
                Action::Unload {
                    reporter,
                    component,
                    reason,
                } => {
                    let r = self.reporters.iter().find(|r| r.name() == reporter);
                    let busy =
                        r.is_some_and(|r| r.report().iter().any(|c| c.id == component && c.in_use));
                    if busy {
                        return Some(ResourceEvent::UnloadFailed {
                            reporter,
                            component,
                            error: "in use since the snapshot; kept loaded".into(),
                        });
                    }
                    Some(match r.map(|r| r.unload(&component)) {
                        Some(Ok(())) => ResourceEvent::Unloaded {
                            reporter,
                            component,
                            reason,
                        },
                        Some(Err(error)) => ResourceEvent::UnloadFailed {
                            reporter,
                            component,
                            error,
                        },
                        None => ResourceEvent::UnloadFailed {
                            reporter,
                            component,
                            error: "reporter not registered".into(),
                        },
                    })
                }
            })
            .collect()
    }

    /// One governor cycle: snapshot, decide, act. The snapshot event comes
    /// first so the UI shows the state the decisions were based on.
    pub fn tick(&self, system: SystemMemory) -> Vec<ResourceEvent> {
        let snap = self.snapshot(system);
        let actions = self.evaluate(&snap);
        let mut events = vec![ResourceEvent::Snapshot(snap)];
        events.extend(self.apply(actions));
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Profile;

    const GIB: u64 = 1024 * MIB;

    struct Fake {
        name: &'static str,
        comps: Mutex<Vec<ComponentReport>>,
        fail: bool,
    }

    impl Fake {
        fn new(name: &'static str, comps: Vec<ComponentReport>) -> Arc<Self> {
            Arc::new(Self {
                name,
                comps: Mutex::new(comps),
                fail: false,
            })
        }
    }

    impl ResourceReporter for Fake {
        fn name(&self) -> &str {
            self.name
        }
        fn report(&self) -> Vec<ComponentReport> {
            self.comps.lock().unwrap().clone()
        }
        fn unload(&self, component: &str) -> Result<(), String> {
            if self.fail {
                return Err("busy".into());
            }
            self.comps.lock().unwrap().retain(|c| c.id != component);
            Ok(())
        }
    }

    fn comp(id: &str, cat: Category, ram_mb: u64, vram_mb: u64, idle_s: u64) -> ComponentReport {
        ComponentReport {
            id: id.into(),
            category: cat,
            usage: Usage {
                ram_bytes: ram_mb * MIB,
                vram_bytes: vram_mb * MIB,
            },
            in_use: false,
            unloadable: !matches!(cat, Category::Backend | Category::WebView),
            idle_for: Some(Duration::from_secs(idle_s)),
        }
    }

    fn sys(avail_gib: u64) -> SystemMemory {
        SystemMemory {
            ram_total: 32 * GIB,
            ram_available: Some(avail_gib * GIB),
            vram_total: Some(12 * GIB),
            vram_free: Some(4 * GIB),
        }
    }

    fn limits() -> Limits {
        Limits {
            ram_budget: 8 * GIB,
            vram_budget: 11 * GIB,
            idle_unload: Some(Duration::from_secs(600)),
            max_loaded_models: 1,
            context_cap: 16_384,
            kv: sky_hw::KvType::F16,
            parallel: 1,
            allow_partial_offload: true,
            ram_assumed: false,
        }
    }

    fn unloads(actions: &[Action]) -> Vec<(String, UnloadReason)> {
        actions
            .iter()
            .filter_map(|a| match a {
                Action::Unload {
                    component, reason, ..
                } => Some((component.clone(), *reason)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn accounts_per_category() {
        let mut g = ResourceGovernor::new(limits());
        g.register(Fake::new(
            "shell",
            vec![
                comp("sky", Category::Backend, 70, 0, 0),
                comp("webkit", Category::WebView, 120, 0, 0),
            ],
        ));
        g.register(Fake::new(
            "ollama",
            vec![comp("qwen", Category::Inference, 500, 9000, 5)],
        ));
        g.register(Fake::new(
            "voice",
            vec![
                comp("whisper", Category::SpeechToText, 600, 0, 5),
                comp("tts", Category::TextToSpeech, 90, 0, 5),
            ],
        ));
        g.register(Fake::new(
            "memory",
            vec![comp("embed", Category::Embeddings, 150, 0, 5)],
        ));
        g.register(Fake::new(
            "screen",
            vec![comp("ocr", Category::VisionOcr, 40, 0, 5)],
        ));
        let s = g.snapshot(sys(20));
        assert_eq!(s.by_category.len(), 7);
        assert_eq!(s.by_category[&Category::Inference].vram_bytes, 9000 * MIB);
        assert_eq!(
            s.total.ram_bytes,
            (70 + 120 + 500 + 600 + 90 + 150 + 40) * MIB
        );
        assert!(
            g.evaluate(&s).is_empty(),
            "within budget, nothing idle long enough"
        );
    }

    #[test]
    fn idle_components_are_unloaded_and_busy_ones_never() {
        let mut busy = comp("busy", Category::SpeechToText, 600, 0, 9999);
        busy.in_use = true;
        let mut g = ResourceGovernor::new(limits());
        let voice = Fake::new(
            "voice",
            vec![
                comp("old", Category::TextToSpeech, 90, 0, 700),
                busy,
                comp("fresh", Category::Embeddings, 90, 0, 10),
            ],
        );
        g.register(voice.clone());
        let ev = g.tick(sys(20));
        assert_eq!(ev[0].topic(), "resources.snapshot");
        assert_eq!(
            ev[1],
            ResourceEvent::Unloaded {
                reporter: "voice".into(),
                component: "old".into(),
                reason: UnloadReason::Idle
            }
        );
        assert_eq!(ev.len(), 2);
        let left: Vec<_> = voice.report().into_iter().map(|c| c.id).collect();
        assert_eq!(left, ["busy", "fresh"]);
    }

    #[test]
    fn idle_unload_can_be_disabled() {
        let mut l = limits();
        l.idle_unload = None;
        let mut g = ResourceGovernor::new(l);
        g.register(Fake::new(
            "voice",
            vec![comp("old", Category::TextToSpeech, 90, 0, 99_999)],
        ));
        assert!(g.evaluate(&g.snapshot(sys(20))).is_empty());
    }

    #[test]
    fn extra_models_unloaded_least_recently_used_first() {
        let mut l = limits();
        l.max_loaded_models = 2;
        let mut g = ResourceGovernor::new(l);
        g.register(Fake::new(
            "ollama",
            vec![
                comp("a", Category::Inference, 100, 3000, 50),
                comp("b", Category::Inference, 100, 3000, 300),
                comp("c", Category::Inference, 100, 3000, 5),
            ],
        ));
        let a = g.evaluate(&g.snapshot(sys(20)));
        assert_eq!(
            unloads(&a),
            [("b".to_string(), UnloadReason::TooManyModels)]
        );
    }

    #[test]
    fn idle_unload_counts_towards_model_limit() {
        let mut g = ResourceGovernor::new(limits()); // max 1 model
        g.register(Fake::new(
            "ollama",
            vec![
                comp("old", Category::Inference, 100, 3000, 700),
                comp("new", Category::Inference, 100, 3000, 1),
            ],
        ));
        let a = g.evaluate(&g.snapshot(sys(20)));
        assert_eq!(unloads(&a), [("old".to_string(), UnloadReason::Idle)]);
    }

    #[test]
    fn over_ram_budget_unloads_until_under() {
        let mut l = limits();
        l.ram_budget = 2 * GIB;
        let mut g = ResourceGovernor::new(l);
        g.register(Fake::new(
            "shell",
            vec![comp("sky", Category::Backend, 200, 0, 0)],
        ));
        g.register(Fake::new(
            "voice",
            vec![
                comp("whisper", Category::SpeechToText, 1500, 0, 100),
                comp("tts", Category::TextToSpeech, 500, 0, 50),
            ],
        ));
        let a = g.evaluate(&g.snapshot(sys(20)));
        assert_eq!(
            unloads(&a),
            [("whisper".to_string(), UnloadReason::OverRamBudget)]
        );
        assert!(!a.iter().any(|x| matches!(x, Action::Warn { .. })));
    }

    #[test]
    fn over_budget_with_nothing_unloadable_warns_and_does_not_panic() {
        let mut l = limits();
        l.ram_budget = 100 * MIB;
        let mut g = ResourceGovernor::new(l);
        g.register(Fake::new(
            "shell",
            vec![comp("sky", Category::Backend, 200, 0, 0)],
        ));
        let a = g.evaluate(&g.snapshot(sys(20)));
        assert!(unloads(&a).is_empty());
        assert!(matches!(&a[0], Action::Warn { message, .. } if message.contains("RAM")));
    }

    #[test]
    fn vram_budget_enforced_separately() {
        let mut l = limits();
        l.vram_budget = 6 * GIB;
        l.max_loaded_models = 3;
        let mut g = ResourceGovernor::new(l);
        g.register(Fake::new(
            "ollama",
            vec![
                comp("llm", Category::Inference, 100, 5000, 20),
                comp("vlm", Category::Inference, 100, 3000, 40),
            ],
        ));
        let a = g.evaluate(&g.snapshot(sys(20)));
        assert_eq!(
            unloads(&a),
            [("vlm".to_string(), UnloadReason::OverVramBudget)]
        );
    }

    #[test]
    fn simulated_low_memory_warns_and_frees_idle_components() {
        let mut g = ResourceGovernor::new(limits());
        g.register(Fake::new(
            "voice",
            vec![
                comp("whisper", Category::SpeechToText, 600, 0, 45),
                comp("hot", Category::TextToSpeech, 90, 0, 2),
            ],
        ));
        let a = g.evaluate(&g.snapshot(sys(1)));
        assert_eq!(
            unloads(&a),
            [("whisper".to_string(), UnloadReason::MemoryPressure)]
        );
        assert!(a.iter().any(|x| matches!(
            x,
            Action::Warn {
                pressure: Pressure::Critical,
                ..
            }
        )));
        let elevated = g.evaluate(&g.snapshot(SystemMemory {
            ram_available: Some(3 * GIB),
            ..sys(0)
        }));
        assert!(unloads(&elevated).is_empty());
        assert!(elevated.iter().any(|x| matches!(
            x,
            Action::Warn {
                pressure: Pressure::Elevated,
                ..
            }
        )));
    }

    #[test]
    fn low_vram_warns() {
        let g = ResourceGovernor::new(limits());
        let s = g.snapshot(SystemMemory {
            vram_free: Some(100 * MIB),
            ..sys(20)
        });
        assert!(g.evaluate(&s).iter().any(
            |a| matches!(a, Action::Warn { message, .. } if message.contains("video memory"))
        ));
    }

    #[test]
    fn failed_or_unknown_unload_becomes_event() {
        let mut g = ResourceGovernor::new(limits());
        g.register(Arc::new(Fake {
            name: "voice",
            comps: Mutex::new(vec![comp("w", Category::SpeechToText, 600, 0, 9999)]),
            fail: true,
        }));
        let ev = g.tick(sys(20));
        assert!(matches!(&ev[1], ResourceEvent::UnloadFailed { error, .. } if error == "busy"));
        let ev = g.apply(vec![Action::Unload {
            reporter: "nobody".into(),
            component: "x".into(),
            reason: UnloadReason::Idle,
        }]);
        assert_eq!(ev[0].topic(), "resources.unloadFailed");
    }

    #[test]
    fn profile_switch_changes_decisions() {
        let comps = vec![comp("tts", Category::TextToSpeech, 90, 0, 300)];
        let h = sky_hw::HardwareProfile {
            os: "linux".into(),
            arch: "x86_64".into(),
            cpu: sky_hw::detect::parse_cpuinfo(""),
            ram_total_bytes: 32 * GIB,
            ram_available_bytes: Some(20 * GIB),
            gpus: Vec::new(),
        };
        let mut g = ResourceGovernor::new(Profile::Performance.resolve(&h));
        g.register(Fake::new("voice", comps));
        assert!(unloads(&g.evaluate(&g.snapshot(sys(20)))).is_empty());
        g.set_limits(Profile::Eco.resolve(&h));
        assert_eq!(unloads(&g.evaluate(&g.snapshot(sys(20)))).len(), 1);
    }

    #[test]
    fn events_serialise_with_camel_case() {
        let e = ResourceEvent::Unloaded {
            reporter: "ollama".into(),
            component: "m".into(),
            reason: UnloadReason::OverVramBudget,
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"type":"unloaded","reporter":"ollama","component":"m","reason":"overVramBudget"}"#
        );
    }

    #[test]
    fn unload_is_skipped_when_component_became_busy() {
        let f = Fake::new(
            "ollama",
            vec![comp("m", Category::Inference, 0, 1000, 9999)],
        );
        let mut g = ResourceGovernor::new(limits());
        g.register(f.clone());
        let actions = g.evaluate(&g.snapshot(sys(20)));
        assert!(!unloads(&actions).is_empty());
        f.comps.lock().unwrap()[0].in_use = true;
        let ev = g.apply(actions);
        assert!(ev
            .iter()
            .any(|e| matches!(e, ResourceEvent::UnloadFailed { .. })));
        assert_eq!(f.report().len(), 1, "still loaded");
    }

    #[test]
    fn repeated_warnings_are_debounced_but_escalation_is_not() {
        let g = ResourceGovernor::new(limits());
        let warn = |p| Action::Warn {
            key: "systemRam",
            pressure: p,
            message: "low".into(),
        };
        assert_eq!(g.apply(vec![warn(Pressure::Elevated)]).len(), 1);
        assert!(g.apply(vec![warn(Pressure::Elevated)]).is_empty());
        assert_eq!(g.apply(vec![warn(Pressure::Critical)]).len(), 1);
    }

    #[test]
    fn unknown_ram_is_not_reported_as_pressure() {
        let s = SystemMemory {
            ram_total: 0,
            ram_available: None,
            vram_total: None,
            vram_free: None,
        };
        assert_eq!(s.ram_pressure(), None);
        let g = ResourceGovernor::new(limits());
        assert!(g.evaluate(&g.snapshot(s)).is_empty());
    }
}
