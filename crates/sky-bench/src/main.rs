//! `sky-bench`: reproducible resource and latency measurements for Sky.
//!
//! ```text
//! sky-bench hw     [--params 14 --quant Q4_K_M --ctx 8192 --kv f16|q8_0|q4_0]
//! sky-bench engine [--reps 200]
//! sky-bench stream [--tokens 500 --interval-ms 10 --coalesce-ms 16 --runs 5]
//! sky-bench mem    --pid <pid> [--duration 60 --interval-ms 1000 --warmup 10]
//! sky-bench launch [--duration 30 --interval-ms 500 --window Sky] -- <command> [args...]
//! sky-bench power  [--duration 10]
//! sky-bench ollama --model <name> [--url http://127.0.0.1:11434 --runs 3 --ctx 4096]
//! sky-bench resources --pid <pid> [--profile eco|balanced|performance]
//! sky-bench latency --models <a,b,...> [--url http://127.0.0.1:11434 --runs 10 --max-tokens 64 --think on|off --timeout-secs 120 --out report.json]
//! ```
//!
//! Every command prints a human-readable report and, with `--json`, one JSON
//! object on the last line for scripts. Linux-only parts (`/proc`, RAPL,
//! hwmon) report "unavailable" elsewhere instead of failing.

mod mock;
mod power;
mod stats;

use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::{json, Value};
use sky_engine::{a11y, coalesce, context, routing, screen, tokens, voice};
use sky_hw::{detect as hardware, recommend};
use sky_providers::{ollama::OllamaProvider, ChatEvent, ChatMessage, ChatRequest, Provider, Role};
use sky_resources::procmem as procfs;

type Res<T> = Result<T, String>;

struct Args {
    flags: HashMap<String, String>,
    rest: Vec<String>,
}

impl Args {
    fn parse(raw: &[String]) -> Res<Self> {
        let mut flags = HashMap::new();
        let mut rest = Vec::new();
        let mut i = 0;
        while i < raw.len() {
            let a = &raw[i];
            if a == "--" {
                rest.extend_from_slice(&raw[i + 1..]);
                break;
            }
            if let Some(k) = a.strip_prefix("--") {
                if k == "json" || k == "allow-remote" {
                    flags.insert(k.to_owned(), "1".into());
                } else {
                    let v = raw
                        .get(i + 1)
                        .ok_or_else(|| format!("--{k} needs a value"))?;
                    flags.insert(k.to_owned(), v.clone());
                    i += 1;
                }
            } else {
                return Err(format!("unexpected argument '{a}'"));
            }
            i += 1;
        }
        Ok(Self { flags, rest })
    }

    fn get<T: std::str::FromStr>(&self, k: &str, default: T) -> Res<T> {
        match self.flags.get(k) {
            None => Ok(default),
            Some(v) => v
                .parse()
                .map_err(|_| format!("invalid value for --{k}: '{v}'")),
        }
    }

    fn opt<T: std::str::FromStr>(&self, k: &str) -> Res<Option<T>> {
        self.flags
            .get(k)
            .map(|v| {
                v.parse()
                    .map_err(|_| format!("invalid value for --{k}: '{v}'"))
            })
            .transpose()
    }

    fn json(&self) -> bool {
        self.flags.contains_key("json")
    }
}

fn emit(args: &Args, v: &Value) {
    if args.json() {
        println!("{v}");
    }
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = raw.first().cloned() else {
        eprintln!(
            "usage: sky-bench <hw|engine|stream|mem|launch|power|ollama|resources|latency> [options]"
        );
        std::process::exit(2);
    };
    let result = Args::parse(&raw[1..]).and_then(|args| match cmd.as_str() {
        "hw" => cmd_hw(&args),
        "engine" => cmd_engine(&args),
        "stream" => runtime()?.block_on(cmd_stream(&args)),
        "mem" => cmd_mem(&args),
        "launch" => cmd_launch(&args),
        "power" => cmd_power(&args),
        "ollama" => runtime()?.block_on(cmd_ollama(&args)),
        "resources" => cmd_resources(&args),
        "latency" => runtime()?.block_on(cmd_latency(&args)),
        other => Err(format!("unknown command '{other}'")),
    });
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn runtime() -> Res<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

fn kv_type(s: &str) -> Res<recommend::KvType> {
    match s.to_ascii_lowercase().as_str() {
        "f16" => Ok(recommend::KvType::F16),
        "q8_0" | "q8" => Ok(recommend::KvType::Q8_0),
        "q4_0" | "q4" => Ok(recommend::KvType::Q4_0),
        _ => Err(format!("unknown KV type '{s}' (f16, q8_0, q4_0)")),
    }
}

// ---------------------------------------------------------------- hw

fn cmd_hw(args: &Args) -> Res<()> {
    let hw = hardware::detect();
    println!("OS/arch     : {} {}", hw.os, hw.arch);
    println!(
        "CPU         : {} ({} logical, features: {})",
        hw.cpu.model,
        hw.cpu.logical_cores,
        hw.cpu.features.join(" ")
    );
    println!(
        "RAM         : {} total, {} available",
        recommend::gib(hw.ram_total_bytes),
        hw.ram_available_bytes
            .map_or("unknown".into(), recommend::gib)
    );
    if hw.gpus.is_empty() {
        println!("GPU         : none detected (CPU inference)");
    }
    for g in &hw.gpus {
        println!(
            "GPU         : {:?} {} vram={} free={} unified={} bandwidth={}",
            g.vendor,
            g.name,
            g.vram_total_bytes.map_or("unknown".into(), recommend::gib),
            g.vram_free_bytes.map_or("unknown".into(), recommend::gib),
            g.unified_memory,
            g.bandwidth_gbps
                .map_or("unknown".into(), |b| format!("{b} GB/s"))
        );
    }
    println!(
        "GPU budget  : {}",
        hw.accelerator_budget_bytes()
            .map_or("none".into(), recommend::gib)
    );
    println!("CPU budget  : {}", recommend::gib(hw.cpu_budget_bytes()));
    let mut report = json!({
        "os": hw.os, "arch": hw.arch, "cpu": hw.cpu.model, "logicalCores": hw.cpu.logical_cores,
        "ramTotal": hw.ram_total_bytes, "gpuBudget": hw.accelerator_budget_bytes(), "cpuBudget": hw.cpu_budget_bytes(),
    });

    let Some(params) = args.opt::<f64>("params")? else {
        emit(args, &report);
        return Ok(());
    };
    let quant: String = args.get("quant", "Q4_K_M".to_string())?;
    let ctx: u32 = args.get("ctx", 8192)?;
    let kv = kv_type(&args.get("kv", "f16".to_string())?)?;
    let arch = match (
        args.opt::<u32>("layers")?,
        args.opt::<u32>("kv-heads")?,
        args.opt::<u32>("head-dim")?,
    ) {
        (Some(layers), Some(kv_heads), Some(head_dim)) => Some(recommend::ModelArch {
            layers,
            kv_heads,
            head_dim,
            max_context: args.get("max-ctx", 131_072)?,
        }),
        _ => None,
    };
    let size = args.opt::<f64>("size-gb")?.map(|g| (g * 1e9) as u64);
    let mut spec =
        recommend::ModelSpec::from_listing(size, Some(&format!("{params}B")), Some(&quant), arch)
            .ok_or("unknown quantisation; pass --size-gb")?;
    spec.active_params_b = args.opt("active-params")?;
    let est = recommend::estimate_memory(&spec, ctx, kv, 1);
    let fit = recommend::classify_fit(&est, &hw);
    let tps = recommend::decode_speed_bound(&spec, &est, fit, &hw, args.opt("cpu-bw")?);
    let max_ctx = hw
        .accelerator_budget_bytes()
        .and_then(|b| recommend::max_context_for_budget(&spec, kv, 1, b));
    println!(
        "\nModel {params}B {quant}, context {ctx}, KV {kv:?}{}",
        if arch.is_none() {
            " (KV size heuristic: pass --layers/--kv-heads/--head-dim for exact)"
        } else {
            ""
        }
    );
    println!(
        "  weights {}  kv {}  overhead {}  total {}",
        recommend::gib(est.weights),
        recommend::gib(est.kv_cache),
        recommend::gib(est.overhead),
        recommend::gib(est.total())
    );
    println!("  fit {fit:?}");
    println!(
        "  decode upper bound {}",
        tps.map_or("unknown (bandwidth unknown)".into(), |t| format!(
            "{t:.1} tokens/s"
        ))
    );
    println!(
        "  largest context fully on GPU: {}",
        max_ctx.map_or("n/a".into(), |c| c.to_string())
    );
    report["model"] = json!({"params": params, "quant": quant, "ctx": ctx, "total": est.total(), "fit": format!("{fit:?}"), "tpsBound": tps, "maxGpuCtx": max_ctx});
    emit(args, &report);
    Ok(())
}

// ---------------------------------------------------------------- engine

fn time_op<F: FnMut()>(reps: usize, mut f: F) -> stats::Summary {
    f(); // warm-up
    let mut v = Vec::with_capacity(reps);
    for _ in 0..reps {
        let t = Instant::now();
        f();
        v.push(t.elapsed().as_secs_f64() * 1e6);
    }
    stats::summarize(&v).unwrap_or(stats::Summary {
        n: 0,
        min: 0.0,
        median: 0.0,
        p95: 0.0,
        max: 0.0,
    })
}

fn cmd_engine(args: &Args) -> Res<()> {
    let reps: usize = args.get("reps", 200)?;
    let mut rows: Vec<(&str, stats::Summary)> = Vec::new();

    let text = "The quick brown fox jumps over the lazy dog. Grüße aus Wien! 東京 ".repeat(1600); // ~100 KB
    rows.push((
        "tokens::estimate_tokens 100 KB",
        time_op(reps, || {
            std::hint::black_box(tokens::estimate_tokens(&text));
        }),
    ));

    let mut conv = vec![ChatMessage::new(Role::System, "You are Sky.")];
    for i in 0..200 {
        conv.push(ChatMessage::new(
            if i % 2 == 0 {
                Role::User
            } else {
                Role::Assistant
            },
            "word ".repeat(150),
        ));
    }
    let cfg = context::CompressionConfig::default();
    rows.push((
        "context::plan 200 msgs -> 4k",
        time_op(reps, || {
            std::hint::black_box(context::plan(&conv, 4096, &cfg).ok());
        }),
    ));

    let cands: Vec<routing::Candidate> = (0..50)
        .map(|i| routing::Candidate {
            provider: "ollama".into(),
            model: format!("m{i}"),
            locality: routing::Locality::Local,
            caps: sky_providers::ModelCapabilities {
                tool_calling: Some(i % 2 == 0),
                context_window: Some(32_768),
                ..Default::default()
            },
            params_b: Some(1.0 + i as f64),
            loaded: i == 7,
            tokens_per_second: Some(100.0 / (1.0 + i as f64 / 5.0)),
        })
        .collect();
    let task = routing::Task::chat(1000);
    let pol = routing::Policy {
        prefer_loaded: true,
        ..Default::default()
    };
    rows.push((
        "routing::route 50 candidates",
        time_op(reps, || {
            std::hint::black_box(routing::route(&task, &cands, &pol));
        }),
    ));

    for (w, h) in [(1920u32, 1080u32), (3840, 2160)] {
        let data = vec![90u8; (w * h * 4) as usize];
        let f = screen::Frame {
            width: w,
            height: h,
            stride: w as usize * 4,
            data: &data,
        };
        let label = if w == 1920 {
            "screen::signature 1920x1080"
        } else {
            "screen::signature 3840x2160"
        };
        rows.push((
            label,
            time_op(reps, || {
                std::hint::black_box(screen::signature(&f, 64, 36).ok());
            }),
        ));
    }

    let leaf = |i: usize| a11y::Node {
        role: if i.is_multiple_of(3) {
            "button".into()
        } else {
            "static text".into()
        },
        name: format!("item {i}"),
        bounds: (0, i as i32, 100, 20),
        visible: true,
        enabled: true,
        ..Default::default()
    };
    let tree = a11y::Node {
        role: "window".into(),
        name: "App".into(),
        bounds: (0, 0, 1920, 1080),
        visible: true,
        enabled: true,
        children: (0..100)
            .map(|g| a11y::Node {
                role: "group".into(),
                bounds: (0, 0, 10, 10),
                visible: true,
                enabled: true,
                children: (0..50).map(|i| leaf(g * 50 + i)).collect(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let opts = a11y::Options::default();
    rows.push((
        "a11y::compact 5000 nodes",
        time_op(reps.min(50), || {
            std::hint::black_box(a11y::compact(&tree, &opts));
        }),
    ));

    let frame: Vec<i16> = (0..320)
        .map(|i| ((i as f32 * 0.3).sin() * 3000.0) as i16)
        .collect();
    let mut ep = voice::Endpointer::new(voice::EndpointConfig::default());
    rows.push((
        "voice::Endpointer 20 ms frame",
        time_op(reps * 10, || {
            std::hint::black_box(ep.process(&frame));
        }),
    ));

    let mut co = coalesce::DeltaCoalescer::new(Duration::from_millis(16), 4096);
    rows.push((
        "coalesce::push",
        time_op(reps * 10, || {
            std::hint::black_box(co.push("tok ", Instant::now()));
        }),
    ));

    println!(
        "{:<34} {:>10} {:>10} {:>10}",
        "operation", "median µs", "p95 µs", "max µs"
    );
    for (name, s) in &rows {
        println!(
            "{name:<34} {:>10.2} {:>10.2} {:>10.2}",
            s.median, s.p95, s.max
        );
    }
    emit(
        args,
        &json!(rows
            .iter()
            .map(|(n, s)| json!({"op": n, "stats": s}))
            .collect::<Vec<_>>()),
    );
    Ok(())
}

// ---------------------------------------------------------------- stream

struct StreamRun {
    ttft_ms: f64,
    total_ms: f64,
    deltas: u32,
    batches: u32,
    cpu_ms: f64,
}

fn self_cpu_ms() -> f64 {
    // Ticks of procfs::TICKS_PER_SECOND (Linux assumes the usual 100 Hz
    // CLK_TCK), so the value is approximate.
    procfs::cpu_ticks_tree(std::process::id()) as f64 * 1000.0 / procfs::TICKS_PER_SECOND as f64
}

async fn one_stream(url: &str, coalesce_ms: u64) -> Res<StreamRun> {
    let provider = OllamaProvider::new(url).map_err(|e| e.to_string())?;
    let req = ChatRequest {
        model: "mock".into(),
        messages: vec![ChatMessage::new(Role::User, "benchmark")],
        temperature: None,
        max_tokens: None,
        think: None,
        tools: Vec::new(),
        response_format: None,
        runtime: None,
    };
    let cpu0 = self_cpu_ms();
    let t0 = Instant::now();
    let mut stream = provider.chat(req).await.map_err(|e| e.to_string())?;
    let mut co = coalesce::DeltaCoalescer::new(Duration::from_millis(coalesce_ms), 4096);
    let (mut ttft, mut deltas, mut batches) = (None, 0u32, 0u32);
    while let Some(ev) = stream.next().await {
        match ev.map_err(|e| e.to_string())? {
            ChatEvent::Delta { content } => {
                ttft.get_or_insert_with(|| t0.elapsed());
                deltas += 1;
                if coalesce_ms == 0 || co.push(&content, Instant::now()).is_some() {
                    batches += 1;
                }
            }
            ChatEvent::Done { .. } => break,
            _ => {}
        }
    }
    if co.flush(Instant::now()).is_some() {
        batches += 1;
    }
    Ok(StreamRun {
        ttft_ms: ttft.unwrap_or_default().as_secs_f64() * 1e3,
        total_ms: t0.elapsed().as_secs_f64() * 1e3,
        deltas,
        batches,
        cpu_ms: self_cpu_ms() - cpu0,
    })
}

async fn cmd_stream(args: &Args) -> Res<()> {
    let tokens: u32 = args.get("tokens", 500)?;
    let interval: u64 = args.get("interval-ms", 10)?;
    let coalesce_ms: u64 = args.get("coalesce-ms", 16)?;
    let runs: usize = args.get("runs", 5)?;
    let cfg = mock::MockConfig {
        tokens,
        interval: Duration::from_millis(interval),
        first_token_delay: Duration::from_millis(50),
    };
    let mut results = Vec::new();
    for mode in [0, coalesce_ms] {
        let mut ttft = Vec::new();
        let mut batches = Vec::new();
        let mut cpu = Vec::new();
        let mut overhead = Vec::new();
        for _ in 0..runs {
            let (url, _) = mock::start(cfg).await.map_err(|e| e.to_string())?;
            let r = one_stream(&url, mode).await?;
            if r.deltas != tokens {
                return Err(format!("expected {tokens} deltas, got {}", r.deltas));
            }
            ttft.push(r.ttft_ms - 50.0);
            batches.push(f64::from(r.batches));
            cpu.push(r.cpu_ms);
            overhead.push(r.total_ms - 50.0 - (tokens as f64 * interval as f64));
        }
        let label = if mode == 0 {
            "per-token events".to_string()
        } else {
            format!("coalesced {mode} ms")
        };
        let s = |v: &[f64]| stats::summarize(v).map(|s| s.median).unwrap_or(0.0);
        println!("{label:<20} ttft overhead {:>6.2} ms | UI events {:>6.0} | client CPU {:>6.1} ms | end overhead {:>6.1} ms",
            s(&ttft), s(&batches), s(&cpu), s(&overhead));
        results.push(json!({"mode": label, "ttftOverheadMs": s(&ttft), "events": s(&batches), "cpuMs": s(&cpu), "endOverheadMs": s(&overhead)}));
    }

    // Cancel latency: drop the stream after 50 tokens, time until the server
    // notices the closed connection.
    let mut cancel = Vec::new();
    for _ in 0..runs {
        let cfg = mock::MockConfig {
            tokens: 10_000,
            interval: Duration::from_millis(interval),
            first_token_delay: Duration::ZERO,
        };
        let (url, log) = mock::start(cfg).await.map_err(|e| e.to_string())?;
        let provider = OllamaProvider::new(&url).map_err(|e| e.to_string())?;
        let req = ChatRequest {
            model: "mock".into(),
            messages: vec![ChatMessage::new(Role::User, "x")],
            temperature: None,
            max_tokens: None,
            think: None,
            tools: Vec::new(),
            response_format: None,
            runtime: None,
        };
        let mut stream = provider.chat(req).await.map_err(|e| e.to_string())?;
        let mut n = 0;
        while let Some(Ok(_)) = stream.next().await {
            n += 1;
            if n == 50 {
                break;
            }
        }
        let t = Instant::now();
        drop(stream);
        let deadline = t + Duration::from_secs(2);
        let seen = loop {
            if let Some(at) = log
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .disconnected_at
            {
                break Some(at);
            }
            if Instant::now() > deadline {
                break None;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        };
        match seen {
            Some(at) => cancel.push(at.saturating_duration_since(t).as_secs_f64() * 1e3),
            None => return Err("server did not see the disconnect within 2 s".into()),
        }
    }
    let c = stats::summarize(&cancel).ok_or("no cancel samples")?;
    println!("cancel → server disconnect: median {:.1} ms, max {:.1} ms (bounded by the {interval} ms token interval)", c.median, c.max);
    emit(
        args,
        &json!({"tokens": tokens, "intervalMs": interval, "runs": runs, "modes": results, "cancelMs": c}),
    );
    Ok(())
}

// ---------------------------------------------------------------- mem / launch

#[derive(serde::Serialize)]
struct MemPoint {
    t_s: f64,
    pss_kb: u64,
    uss_kb: u64,
    rss_kb: u64,
    procs: usize,
}

fn sample_point(pid: u32, t0: Instant) -> Option<(MemPoint, Vec<procfs::ProcMem>)> {
    let tree = procfs::sample_tree(pid);
    if tree.is_empty() {
        return None;
    }
    Some((
        MemPoint {
            t_s: t0.elapsed().as_secs_f64(),
            pss_kb: tree.iter().map(|p| p.pss_kb).sum(),
            uss_kb: tree.iter().map(|p| p.uss_kb).sum(),
            rss_kb: tree.iter().map(|p| p.rss_kb).sum(),
            procs: tree.len(),
        },
        tree,
    ))
}

fn report_mem(
    args: &Args,
    points: &[MemPoint],
    last: &[procfs::ProcMem],
    warmup: f64,
    extra: Value,
) -> Res<()> {
    let pss: Vec<f64> = points.iter().map(|p| p.pss_kb as f64 / 1024.0).collect();
    let s = stats::summarize(&pss).ok_or("no samples (process gone or /proc not readable)")?;
    let steady: Vec<(f64, f64)> = points
        .iter()
        .filter(|p| p.t_s >= warmup)
        .map(|p| (p.t_s / 3600.0, p.pss_kb as f64 / 1024.0))
        .collect();
    // A trend over less than a minute says nothing about leaks.
    let span_s = steady.last().map_or(0.0, |l| (l.0 - steady[0].0) * 3600.0);
    let slope = if span_s >= 60.0 {
        stats::slope(&steady)
    } else {
        None
    };
    if slope.is_none() {
        println!(
            "{} trend: not computed (needs at least 60 s after warm-up)",
            procfs::METRIC
        );
    }
    println!(
        "samples {}  {} MB: min {:.1} median {:.1} max {:.1}",
        s.n,
        procfs::METRIC,
        s.min,
        s.median,
        s.max
    );
    if let Some(sl) = slope {
        println!(
            "{} trend after {warmup:.0} s warm-up: {sl:+.1} MB/h ({})",
            procfs::METRIC,
            if sl.abs() < 5.0 {
                "flat"
            } else if sl > 0.0 {
                "growing: investigate"
            } else {
                "shrinking"
            }
        );
    }
    println!("last sample by process:");
    for p in last {
        println!(
            "  {:>7} {:<24} {} {:>7.1} MB  USS {:>7.1} MB  RSS {:>7.1} MB",
            p.pid,
            p.name,
            procfs::METRIC,
            p.pss_kb as f64 / 1024.0,
            p.uss_kb as f64 / 1024.0,
            p.rss_kb as f64 / 1024.0
        );
    }
    // `pssMb` keeps its name for existing reports; `metric` says what it is on this platform.
    let mut v = json!({"metric": procfs::METRIC, "pssMb": s, "slopeMbPerHour": slope, "last": last, "points": points});
    if let (Value::Object(a), Value::Object(b)) = (&mut v, extra) {
        a.extend(b);
    }
    emit(args, &v);
    Ok(())
}

fn cmd_mem(args: &Args) -> Res<()> {
    let pid: u32 = args.opt("pid")?.ok_or("--pid is required")?;
    let duration: f64 = args.get("duration", 60.0)?;
    let interval: u64 = args.get("interval-ms", 1000)?;
    let warmup: f64 = args.get("warmup", 10.0)?;
    let t0 = Instant::now();
    let cpu0 = procfs::cpu_ticks_tree(pid);
    let mut points = Vec::new();
    let mut last = Vec::new();
    while t0.elapsed().as_secs_f64() < duration {
        match sample_point(pid, t0) {
            Some((p, tree)) => {
                points.push(p);
                last = tree;
            }
            None => break,
        }
        std::thread::sleep(Duration::from_millis(interval));
    }
    let cpu_s =
        (procfs::cpu_ticks_tree(pid).saturating_sub(cpu0)) as f64 / procfs::TICKS_PER_SECOND as f64;
    println!(
        "CPU time of tree: {cpu_s:.2} s over {:.0} s ({:.2} %)",
        t0.elapsed().as_secs_f64(),
        cpu_s / t0.elapsed().as_secs_f64() * 100.0
    );
    report_mem(args, &points, &last, warmup, json!({"cpuSeconds": cpu_s}))
}

/// Whether a visible window whose title matches `name` exists. Linux uses
/// `xdotool` (title as a regular expression); Windows enumerates top-level
/// windows (title contains `name`). `None` where it cannot be checked.
#[cfg(not(any(windows, target_os = "macos")))]
fn window_visible(name: &str) -> Option<bool> {
    Some(
        Command::new("xdotool")
            .args(["search", "--onlyvisible", "--name", name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success()),
    )
}

#[cfg(windows)]
fn window_visible(name: &str) -> Option<bool> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, IsWindowVisible,
    };

    struct Search {
        needle: String,
        found: bool,
    }

    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows_sys::core::BOOL {
        // SAFETY: `data` is the `Search` passed to EnumWindows below, alive for the call.
        let search = unsafe { &mut *(data as *mut Search) };
        // SAFETY: plain Win32 calls on a window handle EnumWindows gave us.
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }
        let mut buf = [0u16; 512];
        // SAFETY: the buffer holds `buf.len()` UTF-16 units.
        let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if n > 0 && String::from_utf16_lossy(&buf[..n as usize]).contains(&search.needle) {
            search.found = true;
            return 0;
        }
        1
    }

    let mut search = Search {
        needle: name.to_owned(),
        found: false,
    };
    // SAFETY: the callback only uses `search` during this call.
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    Some(search.found)
}

/// macOS needs Screen Recording permission to read window titles; not done here.
#[cfg(target_os = "macos")]
fn window_visible(_name: &str) -> Option<bool> {
    None
}

fn cmd_launch(args: &Args) -> Res<()> {
    let (program, rest) = args.rest.split_first().ok_or("missing command after --")?;
    let duration: f64 = args.get("duration", 30.0)?;
    let interval: u64 = args.get("interval-ms", 500)?;
    let warmup: f64 = args.get("warmup", 10.0)?;
    let window: Option<String> = args.opt("window")?;
    let t0 = Instant::now();
    let mut child = Command::new(program)
        .args(rest)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start {program}: {e}"))?;
    let pid = child.id();

    let mut time_to_window = None;
    if let Some(name) = &window {
        let deadline = t0 + Duration::from_secs_f64(duration.min(30.0));
        let mut supported = true;
        while Instant::now() < deadline {
            let Some(visible) = window_visible(name) else {
                supported = false;
                break;
            };
            if visible {
                time_to_window = Some(t0.elapsed().as_secs_f64() * 1e3);
                break;
            }
            if child.try_wait().map_err(|e| e.to_string())?.is_some() {
                return Err("process exited before its window appeared".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        match time_to_window {
            Some(ms) => {
                println!("time to visible window '{name}': {ms:.0} ms (includes polling, ±20 ms)")
            }
            None if !supported => {
                println!("time to window is not measured on this platform; --window ignored")
            }
            None if cfg!(windows) => println!("window '{name}' not seen"),
            None => println!("window '{name}' not seen (is xdotool installed and DISPLAY set?)"),
        }
    }

    let mut points = Vec::new();
    let mut last = Vec::new();
    while t0.elapsed().as_secs_f64() < duration {
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            break;
        }
        if let Some((p, tree)) = sample_point(pid, t0) {
            points.push(p);
            last = tree;
        }
        std::thread::sleep(Duration::from_millis(interval));
    }
    let cpu_s = procfs::cpu_ticks_tree(pid) as f64 / procfs::TICKS_PER_SECOND as f64;
    let _ = child.kill();
    let _ = child.wait();
    println!("CPU time of tree (whole run, incl. startup): {cpu_s:.2} s");
    report_mem(
        args,
        &points,
        &last,
        warmup,
        json!({"timeToWindowMs": time_to_window, "cpuSeconds": cpu_s}),
    )
}

// ---------------------------------------------------------------- power

fn cmd_power(args: &Args) -> Res<()> {
    let duration: f64 = args.get("duration", 10.0)?;
    let e0 = power::rapl_energy_uj();
    let t0 = Instant::now();
    let mut gpu_w = Vec::new();
    let mut amd_w = Vec::new();
    while t0.elapsed().as_secs_f64() < duration {
        if let Some(s) = power::nvidia_sample().and_then(|s| s.power_w) {
            gpu_w.push(s);
        }
        if let Some(w) = power::amdgpu_power_w() {
            amd_w.push(w);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let secs = t0.elapsed().as_secs_f64();
    let cpu_w = match (e0, power::rapl_energy_uj()) {
        (Some(a), Some(b)) if b >= a => Some((b - a) as f64 / 1e6 / secs),
        _ => None,
    };
    let avg = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
    println!(
        "CPU package (RAPL): {}",
        cpu_w.map_or("unavailable".into(), |w| format!("{w:.1} W"))
    );
    println!(
        "NVIDIA GPU        : {}",
        avg(&gpu_w).map_or("unavailable".into(), |w| format!("{w:.1} W"))
    );
    println!(
        "AMD GPU (hwmon)   : {}",
        avg(&amd_w).map_or("unavailable".into(), |w| format!("{w:.1} W"))
    );
    emit(
        args,
        &json!({"seconds": secs, "cpuW": cpu_w, "nvidiaW": avg(&gpu_w), "amdW": avg(&amd_w)}),
    );
    Ok(())
}

// ---------------------------------------------------------------- ollama (live)

async fn post_json(client: &reqwest::Client, url: String, body: Value) -> Res<Value> {
    let r = client
        .post(url)
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(format!("HTTP {}", r.status()));
    }
    r.json().await.map_err(|e| e.to_string())
}

/// Refuses a non-loopback `--url` unless `--allow-remote` is given.
fn require_loopback(args: &Args, url: &str) -> Res<()> {
    let host = reqwest::Url::parse(url)
        .map_err(|e| format!("invalid --url: {e}"))?
        .host_str()
        .unwrap_or_default()
        .to_owned();
    let loopback = host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if !loopback && !args.flags.contains_key("allow-remote") {
        return Err(format!(
            "--url {url} is not a loopback address; pass --allow-remote to benchmark a remote server"
        ));
    }
    Ok(())
}

async fn cmd_ollama(args: &Args) -> Res<()> {
    let model: String = args.opt("model")?.ok_or("--model is required")?;
    let url: String = args.get("url", "http://127.0.0.1:11434".to_string())?;
    let runs: usize = args.get("runs", 3)?;
    let ctx: u32 = args.get("ctx", 4096)?;
    require_loopback(args, &url)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;

    let show = post_json(&client, format!("{url}/api/show"), json!({"model": model})).await?;
    let arch = show
        .get("model_info")
        .and_then(recommend::ModelArch::from_ollama_model_info);
    let details = show.get("details").cloned().unwrap_or_default();
    println!("model {model}: arch {:?}, details {}", arch, details);

    let provider = OllamaProvider::new(&url).map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for i in 0..runs {
        let req = ChatRequest {
            model: model.clone(),
            messages: vec![ChatMessage::new(
                Role::User,
                "Write three sentences about the sea.",
            )],
            temperature: Some(0.0),
            max_tokens: Some(128),
            think: None,
            tools: Vec::new(),
            response_format: None,
            runtime: None,
        };
        let t0 = Instant::now();
        let mut s = provider.chat(req).await.map_err(|e| e.to_string())?;
        let mut ttft = None;
        let mut usage = None;
        while let Some(ev) = s.next().await {
            match ev.map_err(|e| e.to_string())? {
                ChatEvent::Delta { .. } => {
                    ttft.get_or_insert_with(|| t0.elapsed().as_secs_f64() * 1e3);
                }
                ChatEvent::Done { usage: u, .. } => usage = u,
                _ => {}
            }
        }
        let tps = usage
            .as_ref()
            .and_then(|u| Some(u.completion_tokens? as f64 / (u.eval_duration_ms? as f64 / 1e3)));
        println!(
            "run {i}: ttft {} ({}), decode {}",
            ttft.map_or("n/a".into(), |t| format!("{t:.0} ms")),
            if i == 0 {
                "may include model load"
            } else {
                "warm"
            },
            tps.map_or("n/a".into(), |t| format!("{t:.1} tokens/s"))
        );
        rows.push(json!({"ttftMs": ttft, "tps": tps}));
    }

    let ps: Value = client
        .get(format!("{url}/api/ps"))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let entry = ps.get("models").and_then(Value::as_array).and_then(|a| {
        a.iter()
            .find(|m| m.get("name").and_then(Value::as_str) == Some(model.as_str()))
            .cloned()
    });
    let (size, size_vram) = entry.as_ref().map_or((None, None), |e| {
        (
            e.get("size").and_then(Value::as_u64),
            e.get("size_vram").and_then(Value::as_u64),
        )
    });
    let tags = provider.list_models().await.map_err(|e| e.to_string())?;
    let info = tags.iter().find(|m| m.id == model);
    let spec = info.and_then(|m| {
        recommend::ModelSpec::from_listing(
            m.size_bytes,
            m.parameter_size.as_deref(),
            m.quantization.as_deref(),
            arch,
        )
    });
    let est = spec
        .as_ref()
        .map(|s| recommend::estimate_memory(s, ctx, recommend::KvType::F16, 1));
    println!(
        "server-reported memory: {} (VRAM {})",
        size.map_or("n/a".into(), recommend::gib),
        size_vram.map_or("n/a".into(), recommend::gib)
    );
    if let (Some(e), Some(sz)) = (est, size) {
        let err = (e.total() as f64 - sz as f64) / sz as f64 * 100.0;
        println!("estimate at ctx {ctx}: {} (error {err:+.1} %; Ollama's real num_ctx may differ from --ctx)", recommend::gib(e.total()));
    }
    emit(
        args,
        &json!({"model": model, "runs": rows, "serverSize": size, "serverVram": size_vram, "estimate": est.map(|e| e.total())}),
    );
    Ok(())
}

// ---------------------------------------------------------------- latency (V6-9)

/// One measured request.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LatencyRun {
    model: String,
    run: usize,
    /// `true` for the first request after the model was unloaded.
    cold: bool,
    /// Time from sending the request to the first answer text (ms).
    first_text_ms: Option<f64>,
    /// Time to the first reasoning chunk, if the model sent one (ms).
    first_reasoning_ms: Option<f64>,
    total_ms: f64,
    error: Option<String>,
}

/// Per-model summary: cold start plus warm median/p95, errors counted, never hidden.
fn summarize_latency(model: &str, runs: &[LatencyRun]) -> Value {
    let mine: Vec<&LatencyRun> = runs.iter().filter(|r| r.model == model).collect();
    let warm: Vec<f64> = mine
        .iter()
        .filter(|r| !r.cold && r.error.is_none())
        .filter_map(|r| r.first_text_ms)
        .collect();
    let cold = mine
        .iter()
        .find(|r| r.cold && r.error.is_none())
        .and_then(|r| r.first_text_ms);
    let errors = mine.iter().filter(|r| r.error.is_some()).count();
    let no_text = mine
        .iter()
        .filter(|r| r.error.is_none() && r.first_text_ms.is_none())
        .count();
    json!({
        "model": model,
        "requests": mine.len(),
        "coldFirstTextMs": cold,
        "warmFirstTextMs": stats::summarize(&warm),
        "errors": errors,
        "noText": no_text,
    })
}

async fn measure_once(
    provider: &OllamaProvider,
    model: &str,
    run: usize,
    cold: bool,
    (max_tokens, think): (u32, Option<bool>),
    timeout: Duration,
) -> LatencyRun {
    let req = ChatRequest {
        model: model.to_owned(),
        messages: vec![ChatMessage::new(
            Role::User,
            "Write three sentences about the sea.",
        )],
        temperature: Some(0.0),
        max_tokens: Some(max_tokens),
        think,
        tools: Vec::new(),
        response_format: None,
        runtime: None,
    };
    let t0 = Instant::now();
    let ms = |t0: Instant| t0.elapsed().as_secs_f64() * 1e3;
    let (mut first_text, mut first_reasoning) = (None, None);
    let outcome = tokio::time::timeout(timeout, async {
        let mut s = provider.chat(req).await.map_err(|e| e.to_string())?;
        while let Some(ev) = s.next().await {
            match ev.map_err(|e| e.to_string())? {
                ChatEvent::Delta { content } if !content.is_empty() => {
                    first_text.get_or_insert_with(|| ms(t0));
                }
                ChatEvent::Reasoning { content } if !content.is_empty() => {
                    first_reasoning.get_or_insert_with(|| ms(t0));
                }
                _ => {}
            }
        }
        Ok::<(), String>(())
    })
    .await;
    let error = match outcome {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e),
        Err(_) => Some(format!("timeout after {} s", timeout.as_secs())),
    };
    LatencyRun {
        model: model.to_owned(),
        run,
        cold,
        first_text_ms: first_text,
        first_reasoning_ms: first_reasoning,
        total_ms: ms(t0),
        error,
    }
}

async fn cmd_latency(args: &Args) -> Res<()> {
    let models: Vec<String> = args
        .opt::<String>("models")?
        .ok_or("--models is required (comma-separated)")?
        .split(',')
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .collect();
    if models.is_empty() {
        return Err("--models is empty".into());
    }
    let url: String = args.get("url", "http://127.0.0.1:11434".to_string())?;
    let runs: usize = args.get("runs", 10)?;
    if runs == 0 {
        return Err("--runs must be at least 1".into());
    }
    let timeout = Duration::from_secs(args.get("timeout-secs", 120)?);
    // A thinking model needs enough tokens to get past its reasoning.
    let max_tokens: u32 = args.get("max-tokens", 64)?;
    let think = match args.opt::<String>("think")?.as_deref() {
        None => None,
        Some("on") => Some(true),
        Some("off") => Some(false),
        Some(other) => return Err(format!("--think must be on or off, not '{other}'")),
    };
    let out: Option<String> = args.opt("out")?;
    require_loopback(args, &url)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;
    let provider = OllamaProvider::new(&url).map_err(|e| e.to_string())?;
    let version = client
        .get(format!("{url}/api/version"))
        .send()
        .await
        .ok()
        .and_then(|r| r.status().is_success().then_some(r));
    let version = match version {
        Some(r) => r
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| v.get("version").and_then(Value::as_str).map(str::to_owned)),
        None => None,
    };
    println!(
        "first text = request sent -> first non-empty answer chunk at the provider layer; excludes WebView rendering"
    );
    println!(
        "server {url} (Ollama {})",
        version.as_deref().unwrap_or("unknown")
    );

    let mut all = Vec::new();
    for model in &models {
        // Cold start: ask the server to release the model first. A failed unload is reported, not hidden.
        let unloaded = post_json(
            &client,
            format!("{url}/api/generate"),
            json!({"model": model, "keep_alive": 0}),
        )
        .await;
        if let Err(e) = &unloaded {
            println!("{model}: unload before the cold run failed ({e}); run 0 may be warm");
        }
        for i in 0..=runs {
            let r = measure_once(
                &provider,
                model,
                i,
                i == 0 && unloaded.is_ok(),
                (max_tokens, think),
                timeout,
            )
            .await;
            println!(
                "{model} run {i}{}: first text {}, total {:.0} ms{}",
                if r.cold { " (cold)" } else { "" },
                r.first_text_ms
                    .map_or("n/a".into(), |t| format!("{t:.0} ms")),
                r.total_ms,
                r.error
                    .as_deref()
                    .map_or(String::new(), |e| format!(", error: {e}"))
            );
            all.push(r);
        }
    }

    println!(
        "\n{:<28} {:>9} {:>11} {:>11} {:>7} {:>7}",
        "model", "cold ms", "median ms", "p95 ms", "n warm", "errors"
    );
    let mut summaries = Vec::new();
    for model in &models {
        let s = summarize_latency(model, &all);
        let warm = s.get("warmFirstTextMs");
        let f = |k: &str| {
            warm.and_then(|w| w.get(k))
                .and_then(Value::as_f64)
                .map_or("n/a".to_string(), |v| format!("{v:.0}"))
        };
        println!(
            "{:<28} {:>9} {:>11} {:>11} {:>7} {:>7}",
            model,
            s["coldFirstTextMs"]
                .as_f64()
                .map_or("n/a".into(), |v| format!("{v:.0}")),
            f("median"),
            f("p95"),
            warm.and_then(|w| w.get("n"))
                .and_then(Value::as_u64)
                .unwrap_or(0),
            s["errors"].as_u64().unwrap_or(0)
        );
        if let Some(n) = s["noText"].as_u64().filter(|n| *n > 0) {
            println!(
                "  {n} replies without text, for example only reasoning; try a larger --max-tokens"
            );
        }
        summaries.push(s);
    }
    let hw = hardware::detect();
    let report = json!({
        "scenario": "first-text",
        "url": url,
        "ollamaVersion": version,
        "runsPerModel": runs,
        "timeoutSecs": timeout.as_secs(),
        "maxTokens": max_tokens,
        "think": think,
        "hardware": {
            "os": hw.os,
            "arch": hw.arch,
            "cpu": hw.cpu.model,
            "logicalCores": hw.cpu.logical_cores,
            "ramTotalBytes": hw.ram_total_bytes,
            "gpu": hw.best_gpu().map(|g| g.name.clone()),
        },
        "summary": summaries,
        "raw": all,
    });
    if let Some(path) = out {
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?,
        )
        .map_err(|e| format!("cannot write {path}: {e}"))?;
        println!("raw data written to {path}");
    }
    emit(args, &report);
    Ok(())
}

// ---------------------------------------------------------------- resources

fn cmd_resources(args: &Args) -> Res<()> {
    use sky_resources::{procmem::SelfProcessReporter, Profile, ResourceGovernor, SystemMemory};
    let pid: u32 = args.get("pid", std::process::id())?;
    let profile = match args.get("profile", "balanced".to_string())?.as_str() {
        "eco" => Profile::Eco,
        "balanced" => Profile::Balanced,
        "performance" => Profile::Performance,
        other => return Err(format!("unknown profile '{other}'")),
    };
    let hw = hardware::detect();
    let limits = profile.resolve(&hw);
    println!("profile {profile:?}: RAM budget {}, VRAM budget {}, idle unload {:?}, max models {}, context cap {}, KV {:?}",
        recommend::gib(limits.ram_budget), recommend::gib(limits.vram_budget), limits.idle_unload,
        limits.max_loaded_models, limits.context_cap, limits.kv);
    let mut g = ResourceGovernor::new(limits);
    g.register(std::sync::Arc::new(SelfProcessReporter::new(pid)));
    let gpu = hw.best_gpu();
    let system = SystemMemory {
        ram_total: hw.ram_total_bytes,
        ram_available: hw.ram_available_bytes,
        vram_total: gpu.and_then(|g| g.vram_total_bytes),
        vram_free: gpu.and_then(|g| g.vram_free_bytes),
    };
    let events = g.tick(system);
    for e in &events {
        println!(
            "{} {}",
            e.topic(),
            serde_json::to_string(e).map_err(|e| e.to_string())?
        );
    }
    emit(args, &json!(events));
    Ok(())
}

#[cfg(test)]
mod latency_tests {
    use super::*;

    fn run(model: &str, cold: bool, ms: Option<f64>, error: Option<&str>) -> LatencyRun {
        LatencyRun {
            model: model.into(),
            run: 0,
            cold,
            first_text_ms: ms,
            first_reasoning_ms: None,
            total_ms: ms.unwrap_or(0.0),
            error: error.map(Into::into),
        }
    }

    #[test]
    fn summary_separates_cold_warm_and_errors() {
        let runs = vec![
            run("a", true, Some(900.0), None),
            run("a", false, Some(100.0), None),
            run("a", false, Some(120.0), None),
            run("a", false, None, Some("timeout after 1 s")),
            run("a", false, None, None),
            run("b", false, Some(5.0), None),
        ];
        let s = summarize_latency("a", &runs);
        assert_eq!(s["coldFirstTextMs"], 900.0);
        assert_eq!(s["warmFirstTextMs"]["n"], 2);
        assert_eq!(s["warmFirstTextMs"]["median"], 120.0);
        assert_eq!(s["errors"], 1);
        assert_eq!(s["noText"], 1);
        assert_eq!(s["requests"], 5);
    }

    #[test]
    fn failed_cold_run_is_not_reported_as_cold_time() {
        let runs = vec![run("a", true, None, Some("HTTP 404"))];
        let s = summarize_latency("a", &runs);
        assert!(s["coldFirstTextMs"].is_null());
        assert!(s["warmFirstTextMs"].is_null());
        assert_eq!(s["errors"], 1);
    }
}
