//! Capability- and locality-aware model selection.
//!
//! The router never calls a model and never touches the network. Given a
//! description of the task, the installed candidates and the user's policy,
//! it returns a decision with a human-readable trace of why each candidate
//! was kept or dropped. Rules, in order of precedence:
//!
//! 1. **Hard filters.** A candidate is dropped if it lacks a required
//!    capability (an *unknown* capability counts as missing: capabilities are
//!    never inferred from names), if the prompt does not fit its context
//!    window, or if it is remote and the user has not consented to that
//!    provider.
//! 2. **Pins and role overrides** chosen by the user win over scoring.
//! 3. **Scoring** prefers local models, models that are already loaded (a
//!    cold load costs seconds), faster models for latency-sensitive work, and
//!    a model size that matches the task (small for trivial, large for
//!    reasoning and code).
//!
//! There is deliberately no automatic local-to-remote fallback: see
//! [`fallback`].

use std::collections::HashMap;

use sky_providers::ModelCapabilities;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskKind {
    /// Greetings, one-line lookups, yes/no questions.
    Trivial,
    Chat,
    Code,
    Reasoning,
    Vision,
    /// Multi-step tool use.
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locality {
    Local,
    Remote,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub provider: String,
    pub model: String,
    pub locality: Locality,
    pub caps: ModelCapabilities,
    pub params_b: Option<f64>,
    /// Already resident in memory on the server.
    pub loaded: bool,
    /// Expected decode speed (measured or estimated).
    pub tokens_per_second: Option<f64>,
}

impl Candidate {
    pub fn key(&self) -> (String, String) {
        (self.provider.clone(), self.model.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub kind: TaskKind,
    pub needs_vision: bool,
    pub needs_tools: bool,
    pub needs_structured_output: bool,
    pub prompt_tokens: u32,
    pub max_output_tokens: u32,
    /// Voice and quick replies: speed matters more than quality.
    pub latency_sensitive: bool,
}

impl Task {
    pub fn chat(prompt_tokens: u32) -> Self {
        Self {
            kind: TaskKind::Chat,
            needs_vision: false,
            needs_tools: false,
            needs_structured_output: false,
            prompt_tokens,
            max_output_tokens: 1024,
            latency_sensitive: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Policy {
    /// Remote candidates are considered only if `true`...
    pub allow_remote: bool,
    /// ...and only for providers listed here (explicit per-provider consent).
    pub consented_remote_providers: Vec<String>,
    /// Allow [`fallback`] to pick a remote model after a local failure.
    /// Off by default; needs its own consent.
    pub remote_fallback: bool,
    /// Treat a capability the server did not report as present.
    pub allow_unknown_capabilities: bool,
    /// The user picked this model for everything.
    pub pinned: Option<(String, String)>,
    /// Per-task choices, e.g. a vision model for `Vision`.
    pub role_overrides: HashMap<TaskKindKey, (String, String)>,
    pub prefer_loaded: bool,
}

/// `TaskKind` as a map key that survives serialisation of settings later.
pub type TaskKindKey = TaskKind;

#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    pub candidate: Candidate,
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub provider: String,
    pub model: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub chosen: Option<Scored>,
    pub ranked: Vec<Scored>,
    pub rejected: Vec<Rejected>,
    /// Ordered, human-readable steps. Suitable for a "why this model" view.
    pub trace: Vec<String>,
}

/// Guesses the task kind from the prompt. Cheap, deterministic and
/// explainable; it is a hint for scoring, not a gate, and the user's pin or
/// role override always wins. Covers English and German keywords.
pub fn classify_prompt(text: &str, has_images: bool, has_tools: bool) -> TaskKind {
    if has_images {
        return TaskKind::Vision;
    }
    let lower = text.to_lowercase();
    let words = lower.split_whitespace().count();
    let any = |keys: &[&str]| keys.iter().any(|k| lower.contains(k));
    if has_tools {
        return TaskKind::Agent;
    }
    if text.contains("```")
        || any(&[
            "stack trace",
            "compile error",
            "segfault",
            "refactor",
            "unit test",
            "regex",
            "fn ",
            "def ",
            "class ",
            "function(",
            "=> {",
            "traceback",
            "fehlermeldung",
            "kompilier",
        ])
    {
        return TaskKind::Code;
    }
    if any(&[
        "prove",
        "step by step",
        "derive",
        "analyse",
        "analyze",
        "trade-off",
        "compare",
        "beweise",
        "schritt für schritt",
        "leite her",
        "analysiere",
        "vergleiche",
        "abwäg",
    ]) || (words > 150 && lower.contains('?'))
    {
        return TaskKind::Reasoning;
    }
    if words <= 8 && !lower.contains("code") {
        return TaskKind::Trivial;
    }
    TaskKind::Chat
}

fn cap_ok(value: Option<bool>, allow_unknown: bool) -> Result<(), &'static str> {
    match value {
        Some(true) => Ok(()),
        Some(false) => Err("not supported"),
        None if allow_unknown => Ok(()),
        None => Err("not reported by the server"),
    }
}

fn eligibility(c: &Candidate, task: &Task, policy: &Policy) -> Result<(), String> {
    if c.locality == Locality::Remote {
        if !policy.allow_remote {
            return Err("remote models are not allowed".into());
        }
        if !policy.consented_remote_providers.contains(&c.provider) {
            return Err(format!("no consent for remote provider '{}'", c.provider));
        }
    }
    let unk = policy.allow_unknown_capabilities;
    if task.needs_vision {
        cap_ok(c.caps.vision, unk).map_err(|e| format!("vision {e}"))?;
    }
    if task.needs_tools {
        cap_ok(c.caps.tool_calling, unk).map_err(|e| format!("tool calling {e}"))?;
    }
    if task.needs_structured_output {
        cap_ok(c.caps.structured_output, unk).map_err(|e| format!("structured output {e}"))?;
    }
    if let Some(window) = c.caps.context_window {
        let need = task.prompt_tokens.saturating_add(task.max_output_tokens);
        if need > window {
            return Err(format!(
                "needs {need} tokens but the context window is {window}"
            ));
        }
    }
    Ok(())
}

fn score(c: &Candidate, task: &Task, policy: &Policy) -> f64 {
    let mut s = 0.0;
    if c.locality == Locality::Local {
        s += 2.0;
    }
    if policy.prefer_loaded && c.loaded {
        s += 1.5;
    }
    if let Some(p) = c.params_b.filter(|p| *p > 0.0) {
        // Target size in billions of parameters per task kind; the score
        // falls off with the distance on a log scale.
        let target: f64 = match task.kind {
            TaskKind::Trivial => 3.0,
            TaskKind::Chat | TaskKind::Vision => 8.0,
            TaskKind::Code | TaskKind::Agent => 14.0,
            TaskKind::Reasoning => 30.0,
        };
        let dist = (p / target).ln().abs();
        // Being too small hurts quality more than being too large hurts speed,
        // except for latency-sensitive work.
        let penalty = if p < target || task.latency_sensitive {
            1.0
        } else {
            0.6
        };
        s -= dist * penalty;
    }
    if let Some(tps) = c.tokens_per_second.filter(|t| *t > 0.0) {
        let weight = if task.latency_sensitive { 0.8 } else { 0.25 };
        s += (tps / 20.0).ln().clamp(-2.0, 2.0) * weight;
    }
    if task.kind == TaskKind::Reasoning && c.caps.reasoning == Some(true) {
        s += 1.0;
    }
    s
}

/// Chooses a model for `task` among `candidates`.
pub fn route(task: &Task, candidates: &[Candidate], policy: &Policy) -> Decision {
    let mut trace = Vec::new();
    let mut rejected = Vec::new();
    let mut ok: Vec<&Candidate> = Vec::new();
    trace.push(format!(
        "task {:?}, prompt {} tokens, output up to {}",
        task.kind, task.prompt_tokens, task.max_output_tokens
    ));
    for c in candidates {
        match eligibility(c, task, policy) {
            Ok(()) => ok.push(c),
            Err(reason) => {
                trace.push(format!("drop {}/{}: {reason}", c.provider, c.model));
                rejected.push(Rejected {
                    provider: c.provider.clone(),
                    model: c.model.clone(),
                    reason,
                });
            }
        }
    }

    let by_key = |key: &(String, String)| ok.iter().find(|c| c.key() == *key).copied();
    let forced = policy
        .role_overrides
        .get(&task.kind)
        .map(|k| ("role override", k))
        .or_else(|| policy.pinned.as_ref().map(|k| ("pinned model", k)));
    if let Some((why, key)) = forced {
        if let Some(c) = by_key(key) {
            trace.push(format!("use {}/{} ({why})", c.provider, c.model));
            let scored = Scored {
                candidate: c.clone(),
                score: f64::INFINITY,
            };
            return Decision {
                chosen: Some(scored.clone()),
                ranked: vec![scored],
                rejected,
                trace,
            };
        }
        trace.push(format!(
            "{why} {}/{} is not usable for this task; falling back to scoring",
            key.0, key.1
        ));
    }

    let mut ranked: Vec<Scored> = ok
        .iter()
        .map(|c| Scored {
            candidate: (*c).clone(),
            score: score(c, task, policy),
        })
        .collect();
    // Deterministic: score, then provider and model name.
    ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.candidate.key().cmp(&b.candidate.key()))
    });
    if let Some(top) = ranked.first() {
        trace.push(format!(
            "best: {}/{} (score {:.2}, {} candidate(s) considered)",
            top.candidate.provider,
            top.candidate.model,
            top.score,
            ranked.len()
        ));
    } else {
        trace.push("no usable model".into());
    }
    Decision {
        chosen: ranked.first().cloned(),
        ranked,
        rejected,
        trace,
    }
}

/// Picks a replacement after `failed` could not serve the request (server
/// down, out of memory). Local candidates are always eligible. A remote one
/// is returned only if `policy.remote_fallback` is set and the provider is
/// consented: the default never sends data off the machine because a local
/// model failed.
pub fn fallback<'a>(
    decision: &'a Decision,
    failed: &(String, String),
    policy: &Policy,
) -> Option<&'a Scored> {
    decision.ranked.iter().find(|s| {
        s.candidate.key() != *failed
            && (s.candidate.locality == Locality::Local
                || (policy.remote_fallback
                    && policy.allow_remote
                    && policy
                        .consented_remote_providers
                        .contains(&s.candidate.provider)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> ModelCapabilities {
        ModelCapabilities {
            vision: Some(false),
            tool_calling: Some(true),
            context_window: Some(32_768),
            ..ModelCapabilities::default()
        }
    }

    fn cand(model: &str, params: f64, loaded: bool, tps: f64) -> Candidate {
        Candidate {
            provider: "ollama".into(),
            model: model.into(),
            locality: Locality::Local,
            caps: caps(),
            params_b: Some(params),
            loaded,
            tokens_per_second: Some(tps),
        }
    }

    fn remote(model: &str) -> Candidate {
        Candidate {
            provider: "cloud".into(),
            model: model.into(),
            locality: Locality::Remote,
            caps: ModelCapabilities {
                vision: Some(true),
                tool_calling: Some(true),
                ..ModelCapabilities::default()
            },
            params_b: None,
            loaded: true,
            tokens_per_second: Some(80.0),
        }
    }

    fn set() -> Vec<Candidate> {
        vec![
            cand("small", 3.0, false, 90.0),
            cand("mid", 8.0, false, 45.0),
            cand("big", 32.0, false, 8.0),
        ]
    }

    fn task(kind: TaskKind) -> Task {
        Task {
            kind,
            ..Task::chat(500)
        }
    }

    #[test]
    fn size_matches_task() {
        let p = Policy::default();
        let pick = |k| route(&task(k), &set(), &p).chosen.unwrap().candidate.model;
        assert_eq!(pick(TaskKind::Trivial), "small");
        assert_eq!(pick(TaskKind::Chat), "mid");
        assert_eq!(pick(TaskKind::Reasoning), "big");
    }

    #[test]
    fn loaded_model_wins_close_calls() {
        let mut c = set();
        c[0].loaded = true;
        let p = Policy {
            prefer_loaded: true,
            ..Policy::default()
        };
        let d = route(&task(TaskKind::Chat), &c, &p);
        assert_eq!(d.chosen.unwrap().candidate.model, "small");
    }

    #[test]
    fn remote_requires_both_flags() {
        let mut c = set();
        c.push(remote("hosted"));
        let none = route(
            &Task {
                needs_vision: true,
                ..task(TaskKind::Vision)
            },
            &c,
            &Policy::default(),
        );
        assert!(none.chosen.is_none());
        assert!(none
            .rejected
            .iter()
            .any(|r| r.model == "hosted" && r.reason.contains("not allowed")));

        let allow = Policy {
            allow_remote: true,
            ..Policy::default()
        };
        let d = route(
            &Task {
                needs_vision: true,
                ..task(TaskKind::Vision)
            },
            &c,
            &allow,
        );
        assert!(d.chosen.is_none(), "needs per-provider consent too");
        assert!(d.rejected.iter().any(|r| r.reason.contains("no consent")));

        let consent = Policy {
            allow_remote: true,
            consented_remote_providers: vec!["cloud".into()],
            ..Policy::default()
        };
        let d = route(
            &Task {
                needs_vision: true,
                ..task(TaskKind::Vision)
            },
            &c,
            &consent,
        );
        assert_eq!(d.chosen.unwrap().candidate.model, "hosted");
    }

    #[test]
    fn local_preferred_over_remote_when_both_fit() {
        let mut c = set();
        c.push(remote("hosted"));
        let p = Policy {
            allow_remote: true,
            consented_remote_providers: vec!["cloud".into()],
            ..Policy::default()
        };
        let d = route(&task(TaskKind::Chat), &c, &p);
        assert_eq!(d.chosen.unwrap().candidate.locality, Locality::Local);
    }

    #[test]
    fn unknown_capability_is_not_assumed() {
        let mut c = set();
        c[1].caps.tool_calling = None;
        let t = Task {
            needs_tools: true,
            ..task(TaskKind::Agent)
        };
        let d = route(&t, &c, &Policy::default());
        assert!(d
            .rejected
            .iter()
            .any(|r| r.model == "mid" && r.reason.contains("not reported")));
        let lenient = Policy {
            allow_unknown_capabilities: true,
            ..Policy::default()
        };
        let d = route(&t, &c, &lenient);
        assert!(d.rejected.iter().all(|r| r.model != "mid"));
    }

    #[test]
    fn context_window_filters() {
        let mut c = set();
        c[2].caps.context_window = Some(2048);
        let t = Task {
            prompt_tokens: 10_000,
            ..task(TaskKind::Reasoning)
        };
        let d = route(&t, &c, &Policy::default());
        assert!(d
            .rejected
            .iter()
            .any(|r| r.model == "big" && r.reason.contains("context window")));
        assert_ne!(d.chosen.unwrap().candidate.model, "big");
    }

    #[test]
    fn pin_and_role_override() {
        let mut p = Policy {
            pinned: Some(("ollama".into(), "small".into())),
            ..Policy::default()
        };
        assert_eq!(
            route(&task(TaskKind::Reasoning), &set(), &p)
                .chosen
                .unwrap()
                .candidate
                .model,
            "small"
        );
        p.role_overrides
            .insert(TaskKind::Reasoning, ("ollama".into(), "big".into()));
        assert_eq!(
            route(&task(TaskKind::Reasoning), &set(), &p)
                .chosen
                .unwrap()
                .candidate
                .model,
            "big"
        );
        // an unusable pin falls back to scoring and says so
        p.pinned = Some(("ollama".into(), "gone".into()));
        p.role_overrides.clear();
        let d = route(&task(TaskKind::Chat), &set(), &p);
        assert!(d
            .trace
            .iter()
            .any(|l| l.contains("falling back to scoring")));
        assert!(d.chosen.is_some());
    }

    #[test]
    fn latency_sensitive_prefers_fast() {
        let t = Task {
            latency_sensitive: true,
            ..task(TaskKind::Chat)
        };
        let d = route(&t, &set(), &Policy::default());
        assert_ne!(d.chosen.unwrap().candidate.model, "big");
    }

    #[test]
    fn fallback_never_goes_remote_by_default() {
        let mut c = set();
        c.push(remote("hosted"));
        let p = Policy {
            allow_remote: true,
            consented_remote_providers: vec!["cloud".into()],
            ..Policy::default()
        };
        let d = route(&task(TaskKind::Chat), &c, &p);
        let failed = ("ollama".to_string(), "mid".to_string());
        let fb = fallback(&d, &failed, &p).unwrap();
        assert_eq!(fb.candidate.locality, Locality::Local);
        // all local models failed: no remote without the extra consent
        let only_remote = Decision {
            ranked: vec![Scored {
                candidate: remote("hosted"),
                score: 1.0,
            }],
            ..d.clone()
        };
        assert!(fallback(&only_remote, &failed, &p).is_none());
        let p2 = Policy {
            remote_fallback: true,
            ..p
        };
        assert!(fallback(&only_remote, &failed, &p2).is_some());
    }

    #[test]
    fn ranking_is_deterministic() {
        let a = route(&task(TaskKind::Chat), &set(), &Policy::default());
        let mut rev = set();
        rev.reverse();
        let b = route(&task(TaskKind::Chat), &rev, &Policy::default());
        let names = |d: &Decision| {
            d.ranked
                .iter()
                .map(|s| s.candidate.model.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&a), names(&b));
    }

    #[test]
    fn prompt_classification() {
        use TaskKind::*;
        assert_eq!(classify_prompt("hi", false, false), Trivial);
        assert_eq!(
            classify_prompt("what is on this screen", true, false),
            Vision
        );
        assert_eq!(classify_prompt("open the settings", false, true), Agent);
        assert_eq!(
            classify_prompt(
                "why does this fail?\n```rust\nfn main(){}\n```",
                false,
                false
            ),
            Code
        );
        assert_eq!(
            classify_prompt(
                "Beweise, dass die Wurzel aus 2 irrational ist",
                false,
                false
            ),
            Reasoning
        );
        assert_eq!(
            classify_prompt(
                "Tell me something nice about autumn weather in Vienna please",
                false,
                false
            ),
            Chat
        );
    }

    #[test]
    fn classification_accuracy_on_labelled_fixture() {
        use TaskKind::*;
        let fixture: &[(&str, TaskKind)] = &[
            ("hello", Trivial),
            ("danke", Trivial),
            ("what time is it", Trivial),
            ("Write a regex that matches ISO dates", Code),
            ("Fehlermeldung: cannot borrow as mutable, was tun?", Code),
            ("Refactor this function to use iterators", Code),
            ("Compare PostgreSQL and SQLite for a desktop app", Reasoning),
            (
                "Analysiere die Vor- und Nachteile von Tauri gegenüber Electron",
                Reasoning,
            ),
            ("Explain step by step how TCP slow start works", Reasoning),
            (
                "Give me three ideas for a weekend trip near Salzburg with kids",
                Chat,
            ),
            (
                "Summarise the plot of Hamlet in a paragraph for my class",
                Chat,
            ),
        ];
        let correct = fixture
            .iter()
            .filter(|(t, k)| classify_prompt(t, false, false) == *k)
            .count();
        assert!(
            correct as f64 / fixture.len() as f64 >= 0.9,
            "{correct}/{}",
            fixture.len()
        );
    }
}
