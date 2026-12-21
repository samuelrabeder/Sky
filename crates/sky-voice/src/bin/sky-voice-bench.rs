//! Reproducible benchmarks for the voice engine.
//!
//! ```text
//! sky-voice-bench env
//! sky-voice-bench stt  --engine <id> --models DIR --corpus DIR[,DIR] [--ggml DIR] [--threads N] [--limit N] [--out FILE]
//! sky-voice-bench vad  --models DIR --corpus DIR [--limit N] [--out FILE]
//! sky-voice-bench tts  --models DIR --check-model <stt-id> [--out FILE]
//! sky-voice-bench e2e  --models DIR --corpus DIR --stt <id> --tts <piper-de|kokoro> [--runs N] [--llm-first-token-ms N] [--llm-tps N] [--out FILE]
//!   endpoint tuning: [--end-silence-ms N] [--terminal-pause-pct N] [--reevaluate 0|1]
//! ```
//! Engine ids: `sherpa-whisper:tiny|base|small`, `sherpa-parakeet`, `whispercpp:tiny|base|small`.
//! Every result file records the machine, commit, thread count, model checksums and command
//! line so that a run can be compared and repeated. Nothing is simulated except where a
//! result says so (the end-to-end test uses a stand-in for the language model).

use serde_json::{json, Value};
use sky_voice::audio::{dbfs, resample_oneshot, rms};
use sky_voice::endpoint::EndpointConfig;
use sky_voice::engine::*;
use sky_voice::io::{CaptureEvent, CaptureSource, PlaybackSink, VirtualSpeaker};
use sky_voice::metrics::{mid_sentence_boundaries, percentile, word_errors};
use sky_voice::session::{Mode, SessionConfig};
use sky_voice::sherpa::*;
use sky_voice::stt::Recognizer;
use sky_voice::tts::{ChunkSink, EspeakPhonemizer, SpeakOptions, Synthesizer, Voice};
use sky_voice::types::{Language, Transcript};
use sky_voice::vad::{EnergyVad, Vad};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

// ------------------------------------------------------------------ args

struct Args(HashMap<String, String>);

impl Args {
    fn parse(rest: &[String]) -> Args {
        let mut m = HashMap::new();
        let mut i = 0;
        while i < rest.len() {
            if let Some(k) = rest[i].strip_prefix("--") {
                let v = rest.get(i + 1).cloned().unwrap_or_default();
                m.insert(k.to_string(), v);
                i += 2;
            } else {
                i += 1;
            }
        }
        Args(m)
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.0.get(k).map(String::as_str)
    }
    fn req(&self, k: &str) -> Res<&str> {
        self.get(k).ok_or_else(|| format!("missing --{k}").into())
    }
    fn num<T: std::str::FromStr>(&self, k: &str, default: T) -> T {
        self.get(k).and_then(|v| v.parse().ok()).unwrap_or(default)
    }
}

// ------------------------------------------------------------------ environment and resources

fn sha256_file(p: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    if let Ok(mut f) = std::fs::File::open(p) {
        let _ = std::io::copy(&mut f, &mut h);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn command_output(cmd: &str, args: &[&str]) -> Option<String> {
    let o = std::process::Command::new(cmd).args(args).output().ok()?;
    if o.status.success() {
        Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
    } else {
        None
    }
}

fn env_info(threads: usize) -> Value {
    let mut sys = System::new();
    sys.refresh_cpu_all();
    sys.refresh_memory();
    let cpu = sys
        .cpus()
        .first()
        .map(|c| c.brand().to_string())
        .unwrap_or_default();
    let gpu = command_output(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.total,driver_version",
            "--format=csv,noheader",
        ],
    );
    json!({
        "os": System::long_os_version().unwrap_or_default(),
        "kernel": System::kernel_version().unwrap_or_default(),
        "cpu": cpu,
        "logical_cores": sys.cpus().len(),
        "ram_total_mb": sys.total_memory() / 1_048_576,
        "gpu": gpu.unwrap_or_else(|| "none detected (nvidia-smi not available); GPU numbers not measured".into()),
        "threads_used": threads,
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "git_commit": command_output("git", &["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".into()),
        "sherpa_onnx": "2.0.4 (CPU, ONNX Runtime, static)",
    })
}

/// Samples process memory and CPU time on a helper thread.
struct Sampler {
    stop: Arc<AtomicBool>,
    peak: Arc<Mutex<u64>>,
    handle: Option<std::thread::JoinHandle<()>>,
    started: Instant,
    cpu_start_ms: u64,
}

fn proc_stats(sys: &mut System, pid: Pid) -> (u64, u64) {
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::everything(),
    );
    sys.process(pid)
        .map(|p| (p.memory(), p.accumulated_cpu_time()))
        .unwrap_or((0, 0))
}

impl Sampler {
    fn start() -> Sampler {
        let pid = Pid::from_u32(std::process::id());
        let stop = Arc::new(AtomicBool::new(false));
        let peak = Arc::new(Mutex::new(0u64));
        let mut sys = System::new();
        let (mem0, cpu0) = proc_stats(&mut sys, pid);
        *peak.lock().unwrap() = mem0;
        let (s, p) = (stop.clone(), peak.clone());
        let handle = std::thread::spawn(move || {
            let mut sys = System::new();
            while !s.load(Ordering::Relaxed) {
                let (m, _) = proc_stats(&mut sys, pid);
                let mut g = p.lock().unwrap();
                *g = (*g).max(m);
                drop(g);
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        Sampler {
            stop,
            peak,
            handle: Some(handle),
            started: Instant::now(),
            cpu_start_ms: cpu0,
        }
    }

    fn finish(mut self) -> Value {
        let pid = Pid::from_u32(std::process::id());
        let mut sys = System::new();
        let (mem, cpu) = proc_stats(&mut sys, pid);
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let wall = self.started.elapsed().as_secs_f64();
        let cpu_s = cpu.saturating_sub(self.cpu_start_ms) as f64 / 1000.0;
        let peak = (*self.peak.lock().unwrap()).max(mem);
        json!({
            "peak_rss_mb": peak / 1_048_576,
            "end_rss_mb": mem / 1_048_576,
            "cpu_seconds": round(cpu_s, 2),
            "wall_seconds": round(wall, 2),
            "avg_cores_busy": round(cpu_s / wall.max(1e-9), 2),
        })
    }
}

fn round(v: f64, digits: i32) -> f64 {
    let f = 10f64.powi(digits);
    (v * f).round() / f
}

fn rss_mb() -> u64 {
    let mut sys = System::new();
    proc_stats(&mut sys, Pid::from_u32(std::process::id())).0 / 1_048_576
}

fn write_result(args: &Args, v: &Value) -> Res<()> {
    let json = serde_json::to_string_pretty(v)?;
    if let Some(p) = args.get("out") {
        std::fs::write(p, &json)?;
        eprintln!("result written to {p}");
    } else {
        println!("{json}");
    }
    Ok(())
}

// ------------------------------------------------------------------ corpus

struct Item {
    audio: Vec<f32>,
    reference: String,
    language: Language,
    file: String,
}

fn load_corpus(dirs: &str, limit: usize) -> Res<(Vec<Item>, Vec<Value>)> {
    let mut items = Vec::new();
    let mut info = Vec::new();
    for dir in dirs.split(',') {
        let dir = PathBuf::from(dir);
        let mpath = dir.join("manifest.json");
        let manifest: Value = serde_json::from_slice(&std::fs::read(&mpath)?)?;
        info.push(json!({"name": manifest["name"], "manifest_sha256": sha256_file(&mpath), "source": manifest["source"]}));
        for it in manifest["items"]
            .as_array()
            .ok_or("manifest.items")?
            .iter()
            .take(limit)
        {
            let file = it["file"].as_str().ok_or("file")?;
            let path = dir.join(file);
            let wav = sherpa_onnx::Wave::read(path.to_str().ok_or("path")?)
                .ok_or_else(|| format!("cannot read {file}"))?;
            let audio = resample_oneshot(wav.samples(), wav.sample_rate() as u32, 16_000)?;
            items.push(Item {
                audio,
                reference: it["reference"].as_str().unwrap_or("").to_string(),
                language: Language::from_tag(it["language"].as_str().unwrap_or("auto")),
                file: file.to_string(),
            });
        }
    }
    Ok((items, info))
}

// ------------------------------------------------------------------ recognizers

struct Loaded {
    rec: Box<dyn Recognizer>,
    id: String,
    files: Vec<PathBuf>,
}

fn load_recognizer(id: &str, args: &Args, threads: i32) -> Res<Loaded> {
    let models = PathBuf::from(args.req("models")?);
    let (kind, tail) = id.split_once(':').unwrap_or((id, ""));
    match kind {
        "sherpa-whisper" => {
            let dir = models.join(format!("sherpa-onnx-whisper-{tail}"));
            let files = vec![
                dir.join(format!("{tail}-encoder.int8.onnx")),
                dir.join(format!("{tail}-decoder.int8.onnx")),
            ];
            let r = SherpaRecognizer::load(
                &dir,
                &RecognizerKind::Whisper {
                    prefix: tail.into(),
                    int8: true,
                },
                threads,
            )?;
            Ok(Loaded {
                rec: Box::new(r),
                id: id.into(),
                files,
            })
        }
        "sherpa-parakeet" => {
            let dir = models.join("sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8");
            let files = ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx"]
                .iter()
                .map(|f| dir.join(f))
                .collect();
            let r = SherpaRecognizer::load(&dir, &RecognizerKind::Parakeet, threads)?;
            Ok(Loaded {
                rec: Box::new(r),
                id: id.into(),
                files,
            })
        }
        #[cfg(feature = "whispercpp")]
        "whispercpp" => {
            let ggml = PathBuf::from(args.req("ggml")?).join(format!("ggml-{tail}.bin"));
            let r = sky_voice::whispercpp::WhisperCppRecognizer::load(&ggml, threads)?;
            Ok(Loaded {
                rec: Box::new(r),
                id: id.into(),
                files: vec![ggml],
            })
        }
        other => Err(format!("unknown engine {other}").into()),
    }
}

fn file_sums(files: &[PathBuf]) -> Value {
    json!(files
        .iter()
        .map(|f| json!({"file": f.file_name().and_then(|n| n.to_str()), "sha256": sha256_file(f)}))
        .collect::<Vec<_>>())
}

// ------------------------------------------------------------------ stt benchmark

fn bench_stt(args: &Args) -> Res<Value> {
    let threads: i32 = args.num("threads", 4);
    let limit: usize = args.num("limit", usize::MAX);
    let (items, corpus_info) = load_corpus(args.req("corpus")?, limit)?;
    let id = args.req("engine")?;
    let rss0 = rss_mb();
    let t_load = Instant::now();
    let mut loaded = load_recognizer(id, args, threads)?;
    let load_ms = t_load.elapsed().as_millis() as u64;
    let rss_loaded = rss_mb();
    // Warm-up so one-time allocations do not distort the first item.
    let warm = items.first().ok_or("empty corpus")?;
    let _ = loaded.rec.transcribe(&warm.audio, &warm.language)?;

    let sampler = Sampler::start();
    let mut per_lang: HashMap<String, (usize, usize, f64, f64, Vec<f64>)> = HashMap::new();
    let mut details = Vec::new();
    for it in &items {
        let t: Transcript = loaded.rec.transcribe(&it.audio, &it.language)?;
        let (err, words) = word_errors(&it.reference, &t.text);
        let rtf = t.decode_ms as f64 / t.audio_ms.max(1) as f64;
        let e = per_lang
            .entry(it.language.model_code().unwrap_or("auto").to_string())
            .or_default();
        e.0 += err;
        e.1 += words;
        e.2 += t.decode_ms as f64;
        e.3 += t.audio_ms as f64;
        e.4.push(rtf);
        details.push(json!({"file": it.file, "audio_ms": t.audio_ms, "decode_ms": t.decode_ms, "errors": err, "ref_words": words, "hyp": t.text}));
    }
    let res = sampler.finish();
    let langs: Value = per_lang
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                json!({
                    "utterances": v.4.len(),
                    "wer_pooled": round(v.0 as f64 / v.1.max(1) as f64, 4),
                    "rtf_total": round(v.2 / v.3.max(1.0), 3),
                    "rtf_p50": percentile(&v.4, 50.0).map(|x| round(x, 3)),
                    "rtf_p95": percentile(&v.4, 95.0).map(|x| round(x, 3)),
                    "audio_minutes": round(v.3 / 60_000.0, 1),
                }),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    Ok(json!({
        "benchmark": "stt",
        "engine": loaded.id,
        "model_files": file_sums(&loaded.files),
        "corpus": corpus_info,
        "load_ms": load_ms,
        "rss_before_load_mb": rss0,
        "rss_after_load_mb": rss_loaded,
        "decode_run": res,
        "per_language": langs,
        "details": details,
        "command": std::env::args().collect::<Vec<_>>(),
        "env": env_info(threads as usize),
    }))
}

// ------------------------------------------------------------------ vad benchmark

fn xorshift(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    ((*seed >> 11) as f32 / (1u64 << 53) as f32) * 2.0 - 1.0
}

fn make_noise(kind: &str, n: usize, babble: &[&Item], seed: u64) -> Vec<f32> {
    let mut s = seed;
    match kind {
        "white" => (0..n).map(|_| xorshift(&mut s)).collect(),
        "pink" => {
            // Paul Kellet's economy pink-noise filter.
            let (mut b0, mut b1, mut b2) = (0.0f32, 0.0f32, 0.0f32);
            (0..n)
                .map(|_| {
                    let w = xorshift(&mut s);
                    b0 = 0.99765 * b0 + w * 0.0990460;
                    b1 = 0.96300 * b1 + w * 0.2965164;
                    b2 = 0.57000 * b2 + w * 1.0526913;
                    b0 + b1 + b2 + w * 0.1848
                })
                .collect()
        }
        _ => {
            // Babble: several other utterances overlaid at fixed offsets.
            let mut out = vec![0.0f32; n];
            for (k, it) in babble.iter().enumerate() {
                let off = (k * 7919 + (seed as usize % 5000)) % it.audio.len().max(1);
                for (i, o) in out.iter_mut().enumerate() {
                    *o += it.audio[(off + i) % it.audio.len()];
                }
            }
            out
        }
    }
}

fn scale_to_rms(x: &mut [f32], target: f32) {
    let r = rms(x).max(1e-9);
    let g = target / r;
    x.iter_mut().for_each(|s| *s *= g);
}

fn run_vad(v: &mut dyn Vad, audio: &[f32]) -> Vec<bool> {
    v.reset();
    audio
        .chunks_exact(160)
        .map(|f| v.process(f).unwrap_or(false))
        .collect()
}

fn bench_vad(args: &Args) -> Res<Value> {
    let limit: usize = args.num("limit", 20);
    let (items, corpus_info) = load_corpus(args.req("corpus")?, limit)?;
    let models = PathBuf::from(args.req("models")?);
    let silero_path = models.join("silero_vad.onnx");
    let mut results = Vec::new();
    let babble: Vec<&Item> = items.iter().rev().take(6).collect();
    for noise_kind in ["quiet", "white", "pink", "babble"] {
        for snr in [20.0f32, 10.0, 5.0, 0.0] {
            if noise_kind == "quiet" && snr != 20.0 {
                continue;
            }
            let mut agg: HashMap<&str, (usize, usize, usize, usize, f64, usize)> = HashMap::new();
            for (idx, it) in items.iter().enumerate().take(limit) {
                let clip_rms = rms(&it.audio).max(1e-6);
                let pad = 16_000 * 2;
                let total = pad * 2 + it.audio.len();
                let mut noise = if noise_kind == "quiet" {
                    make_noise("white", total, &babble, 99 + idx as u64)
                } else {
                    make_noise(noise_kind, total, &babble, 99 + idx as u64)
                };
                let target = if noise_kind == "quiet" {
                    clip_rms * 0.003
                } else {
                    clip_rms / 10f32.powf(snr / 20.0)
                };
                scale_to_rms(&mut noise, target);
                let mut mix = noise;
                for (i, s) in it.audio.iter().enumerate() {
                    mix[pad + i] += *s;
                }
                let first = pad / 160;
                let last = (pad + it.audio.len()) / 160;
                for (name, mk) in [("silero", 0), ("energy", 1)] {
                    let flags = if mk == 0 {
                        let mut v = SileroVad::load(&silero_path, 0.5, 100)?;
                        let t = Instant::now();
                        let f = run_vad(&mut v, &mix);
                        let us = t.elapsed().as_micros() as f64 / f.len() as f64;
                        agg.entry(name).or_default().4 += us;
                        f
                    } else {
                        let mut v = EnergyVad::new();
                        let t = Instant::now();
                        let f = run_vad(&mut v, &mix);
                        let us = t.elapsed().as_micros() as f64 / f.len() as f64;
                        agg.entry(name).or_default().4 += us;
                        f
                    };
                    let a = agg.entry(name).or_default();
                    // False positives: flagged frames in the padding, leaving 300 ms for hangover.
                    let guard_start = first.saturating_sub(5);
                    a.0 += flags[..guard_start].iter().filter(|b| **b).count();
                    a.1 += guard_start;
                    let tail_from = (last + 40).min(flags.len());
                    a.0 += flags[tail_from..].iter().filter(|b| **b).count();
                    a.1 += flags.len() - tail_from;
                    // Coverage: flagged share of the clip (pauses inside speech lower it for every VAD).
                    a.2 += flags[first..last.min(flags.len())]
                        .iter()
                        .filter(|b| **b)
                        .count();
                    a.3 += last.min(flags.len()) - first;
                    a.5 += 1;
                }
            }
            for (name, a) in &agg {
                results.push(json!({
                    "noise": noise_kind,
                    "snr_db": if noise_kind == "quiet" { Value::Null } else { json!(snr) },
                    "detector": name,
                    "false_positive_rate_in_padding": round(a.0 as f64 / a.1.max(1) as f64, 4),
                    "clip_coverage": round(a.2 as f64 / a.3.max(1) as f64, 4),
                    "cost_us_per_10ms_frame": round(a.4 / a.5.max(1) as f64, 1),
                    "clips": a.5,
                }));
            }
        }
    }
    results.sort_by_key(|r| {
        (
            r["noise"].as_str().unwrap_or("").to_string(),
            r["snr_db"].to_string(),
            r["detector"].as_str().unwrap_or("").to_string(),
        )
    });
    Ok(json!({
        "benchmark": "vad",
        "note": "Padding (2 s before and after each clip) is noise only, so any flagged frame there is a false positive. Coverage is the flagged share of the clip frames; natural pauses make 100 % unreachable.",
        "model": {"file": "silero_vad.onnx", "sha256": sha256_file(&silero_path)},
        "corpus": corpus_info,
        "results": results,
        "command": std::env::args().collect::<Vec<_>>(),
        "env": env_info(1),
    }))
}

// ------------------------------------------------------------------ tts benchmark

const TTS_DE: &[&str] = &[
    "Guten Morgen, ich bin bereit. Wie kann ich dir helfen?",
    "Das Wetter ist heute schön und die Sonne scheint.",
    "Bitte schalte das Licht im Wohnzimmer ein.",
    "Morgen habe ich einen Termin beim Zahnarzt um halb drei.",
    "Die Besprechung wurde auf Donnerstag verschoben, weil mehrere Kollegen krank sind.",
];
const TTS_EN: &[&str] = &[
    "Good morning, I am ready. How can I help you?",
    "The weather is lovely today and the sun is shining.",
    "Please turn on the light in the living room.",
    "Tomorrow I have an appointment at the dentist at half past two.",
    "The meeting has been moved to Thursday because several colleagues are sick.",
];

fn load_synth(
    id: &str,
    models: &Path,
    threads: i32,
) -> Res<(SherpaSynth, &'static [&'static str], Language, Vec<PathBuf>)> {
    match id {
        "piper-de" => {
            let dir = models.join("vits-piper-de_DE-thorsten-medium");
            let kind = SynthKind::Piper {
                onnx: "de_DE-thorsten-medium.onnx".into(),
                espeak_voice: "de".into(),
                espeak_program: "espeak-ng".into(),
                language: "de-DE".into(),
            };
            let files = vec![dir.join("de_DE-thorsten-medium.onnx")];
            Ok((
                SherpaSynth::load(&dir, &kind, "piper-de_DE-thorsten-medium", threads)?,
                TTS_DE,
                Language::German,
                files,
            ))
        }
        "piper-en" => {
            let dir = models.join("vits-piper-en_US-amy-low");
            let kind = SynthKind::Piper {
                onnx: "en_US-amy-low.onnx".into(),
                espeak_voice: "en-us".into(),
                espeak_program: "espeak-ng".into(),
                language: "en-US".into(),
            };
            let files = vec![dir.join("en_US-amy-low.onnx")];
            Ok((
                SherpaSynth::load(&dir, &kind, "piper-en_US-amy-low", threads)?,
                TTS_EN,
                Language::English,
                files,
            ))
        }
        "kokoro" => {
            let dir = models.join("kokoro-multi-lang-v1_0");
            let files = vec![dir.join("model.onnx"), dir.join("voices.bin")];
            Ok((
                SherpaSynth::load(&dir, &SynthKind::Kokoro, "kokoro-multi-lang-v1_0", threads)?,
                TTS_EN,
                Language::English,
                files,
            ))
        }
        other => Err(format!("unknown tts {other}").into()),
    }
}

fn collect_tts(s: &mut SherpaSynth, text: &str, opts: &SpeakOptions) -> Res<(Vec<f32>, u64, u64)> {
    let buf = Arc::new(Mutex::new(Vec::<f32>::new()));
    let first = Arc::new(Mutex::new(None::<Instant>));
    let (b, f) = (buf.clone(), first.clone());
    let t0 = Instant::now();
    s.synthesize(
        text,
        opts,
        Box::new(move |c| {
            f.lock().unwrap().get_or_insert_with(Instant::now);
            b.lock().unwrap().extend_from_slice(c);
            true
        }),
    )?;
    let total = t0.elapsed().as_millis() as u64;
    let ttfc = first
        .lock()
        .unwrap()
        .map(|t| t.duration_since(t0).as_millis() as u64)
        .unwrap_or(total);
    let out = buf.lock().unwrap().clone();
    Ok((out, ttfc, total))
}

fn bench_tts(args: &Args) -> Res<Value> {
    let threads: i32 = args.num("threads", 4);
    let models = PathBuf::from(args.req("models")?);
    let checker_id = args.get("check-model").unwrap_or("sherpa-parakeet");
    let mut checker = load_recognizer(checker_id, args, threads)?;
    let mut results = Vec::new();
    for id in args
        .get("voices")
        .unwrap_or("piper-de,piper-en,kokoro")
        .split(',')
    {
        let rss0 = rss_mb();
        let t = Instant::now();
        let (mut s, texts, lang, files) = match load_synth(id, &models, threads) {
            Ok(v) => v,
            Err(e) => {
                results.push(json!({"voice": id, "error": e.to_string()}));
                continue;
            }
        };
        let load_ms = t.elapsed().as_millis() as u64;
        let rss_loaded = rss_mb();
        let rate = s.sample_rate();
        let opts = SpeakOptions {
            speaker: if id == "kokoro" { 3 } else { 0 },
            speed: 1.0,
        };
        let _ = collect_tts(&mut s, texts[0], &opts)?; // warm-up
        let sampler = Sampler::start();
        let mut rtfs = Vec::new();
        let mut ttfcs = Vec::new();
        let (mut errs, mut words) = (0, 0);
        for text in texts {
            let (audio, ttfc, total) = collect_tts(&mut s, text, &opts)?;
            let dur_ms = audio.len() as f64 * 1000.0 / rate as f64;
            rtfs.push(total as f64 / dur_ms.max(1.0));
            ttfcs.push(ttfc as f64);
            let a16 = resample_oneshot(&audio, rate, 16_000)?;
            let h = checker.rec.transcribe(&a16, &lang)?;
            let (e, w) = word_errors(text, &h.text);
            errs += e;
            words += w;
        }
        results.push(json!({
            "voice": id,
            "model_files": file_sums(&files),
            "sample_rate": rate,
            "load_ms": load_ms,
            "rss_after_load_mb": rss_loaded,
            "rss_before_load_mb": rss0,
            "run": sampler.finish(),
            "rtf_mean": round(rtfs.iter().sum::<f64>() / rtfs.len() as f64, 3),
            "time_to_first_audio_ms_p50": percentile(&ttfcs, 50.0),
            "sentences": texts.len(),
            "intelligibility_wer_via": checker_id,
            "intelligibility_wer": round(errs as f64 / words.max(1) as f64, 4),
        }));
    }
    Ok(json!({
        "benchmark": "tts",
        "note": "RTF = synthesis time / audio duration (lower is faster). WER is a round trip through a recognizer: a proxy for intelligibility, not for naturalness. Mean opinion scores were not measured.",
        "espeak_ng": command_output("espeak-ng", &["--version"]),
        "results": results,
        "command": std::env::args().collect::<Vec<_>>(),
        "env": env_info(threads as usize),
    }))
}

// ------------------------------------------------------------------ end-to-end benchmark

#[derive(Clone)]
struct SharedRec(Arc<Mutex<Box<dyn Recognizer>>>);
impl Recognizer for SharedRec {
    fn name(&self) -> &str {
        "shared"
    }
    fn transcribe(&mut self, a: &[f32], l: &Language) -> sky_voice::Result<Transcript> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .transcribe(a, l)
    }
}
struct SharedSynth(Arc<Mutex<SherpaSynth>>);
impl Synthesizer for SharedSynth {
    fn name(&self) -> &str {
        "shared"
    }
    fn sample_rate(&self) -> u32 {
        self.0.lock().unwrap().sample_rate()
    }
    fn voices(&self) -> Vec<Voice> {
        self.0.lock().unwrap().voices()
    }
    fn synthesize(&mut self, t: &str, o: &SpeakOptions, s: ChunkSink) -> sky_voice::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .synthesize(t, o, s)
    }
}
struct SharedVad(Arc<Mutex<SileroVad>>);
impl Vad for SharedVad {
    fn process(&mut self, f: &[f32]) -> sky_voice::Result<bool> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).process(f)
    }
    fn reset(&mut self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).reset()
    }
}

/// Paced microphone fed by the benchmark; records when the last speech frame was delivered.
struct TimedMic {
    rx: std::sync::mpsc::Receiver<Vec<f32>>,
    on: bool,
}
impl CaptureSource for TimedMic {
    fn start(&mut self) -> sky_voice::Result<()> {
        self.on = true;
        Ok(())
    }
    fn stop(&mut self) {
        self.on = false;
    }
    fn next_frame(&mut self, t: Duration) -> sky_voice::Result<CaptureEvent> {
        Ok(match self.rx.recv_timeout(t) {
            Ok(f) => CaptureEvent::Frame(f),
            Err(_) => CaptureEvent::Timeout,
        })
    }
}

fn signed_ms(later: Instant, earlier: Instant) -> i64 {
    if later >= earlier {
        later.duration_since(earlier).as_millis() as i64
    } else {
        -(earlier.duration_since(later).as_millis() as i64)
    }
}

fn bench_e2e(args: &Args) -> Res<Value> {
    let threads: i32 = args.num("threads", 4);
    let runs: usize = args.num("runs", 5);
    let llm_first: u64 = args.num("llm-first-token-ms", 0);
    let llm_tps: f64 = args.num("llm-tps", 30.0);
    let models = PathBuf::from(args.req("models")?);
    let (items, corpus_info) = load_corpus(args.req("corpus")?, args.num("clips", 3))?;
    let stt_id = args.req("stt")?;
    let tts_id = args.get("tts").unwrap_or("piper-de");
    let rec = SharedRec(Arc::new(Mutex::new(
        load_recognizer(stt_id, args, threads)?.rec,
    )));
    let (synth, _, _, _) = load_synth(tts_id, &models, threads)?;
    let synth = Arc::new(Mutex::new(synth));
    let vad = Arc::new(Mutex::new(SileroVad::load(
        &models.join("silero_vad.onnx"),
        0.5,
        100,
    )?));
    let answer = if tts_id == "kokoro" || tts_id == "piper-en" {
        "It is half past two in the afternoon. Is there anything else I can do for you?"
    } else {
        "Es ist halb drei am Nachmittag. Kann ich sonst noch etwas für dich tun?"
    };
    let speaker_rate = 22_050;
    let mut turns = Vec::new();
    let sampler = Sampler::start();
    for run in 0..runs {
        let it = &items[run % items.len()];
        let speaker = VirtualSpeaker::start(speaker_rate)?;
        let (tx, rx) = std::sync::mpsc::channel::<Vec<f32>>();
        let cfg = EngineConfig {
            session: SessionConfig {
                mode: Mode::HandsFree,
                language: it.language.clone(),
                endpoint: EndpointConfig {
                    end_silence_ms: args.num("end-silence-ms", 600),
                    terminal_pause_pct: args.num("terminal-pause-pct", 100),
                    reevaluate_during_pause: args.num::<u32>("reevaluate", 1) != 0,
                    ..EndpointConfig::default()
                },
                ..SessionConfig::default()
            },
            echo_filter_ms: Some(250),
            denoise_for_vad: false,
            ..EngineConfig::default()
        };
        let engine = Engine::start(
            EngineParts {
                capture: Box::new(TimedMic { rx, on: false }),
                playback: speaker.sink(),
                vad: Box::new(SharedVad(vad.clone())),
                recognizer: Box::new(rec.clone()),
                synthesizer: Some(Box::new(SharedSynth(synth.clone()))),
            },
            cfg,
        )?;
        // Feed: 0.6 s silence, the clip, then silence, in real time.
        let mut samples = vec![0.0f32; 9_600];
        samples.extend(&it.audio);
        // The "end of speech" is the last frame the VAD flags in the clip itself, not the end of
        // the file: FLEURS clips carry up to a few hundred milliseconds of trailing silence, and
        // measuring from the file end made normal turns look cut off.
        let speech_end_in_clip = {
            let mut v = vad.lock().map_err(|_| "vad lock poisoned")?;
            v.reset();
            let mut last = 0usize;
            for (i, f) in it.audio.chunks(160).enumerate() {
                let mut fr = f.to_vec();
                fr.resize(160, 0.0);
                if v.process(&fr)? {
                    last = i + 1;
                }
            }
            v.reset();
            last
        };
        let clip_end_frame = 9_600 / 160 + speech_end_in_clip;
        samples.extend(vec![0.0f32; 16_000 * 6]);
        let feeder = std::thread::spawn({
            let samples = samples.clone();
            move || {
                let start = Instant::now();
                let mut end_instant = start;
                for (i, f) in samples.chunks(160).enumerate() {
                    let due = start + Duration::from_millis(10 * i as u64);
                    if due > Instant::now() {
                        std::thread::sleep(due - Instant::now());
                    }
                    if i == clip_end_frame {
                        end_instant = Instant::now();
                    }
                    let mut v = f.to_vec();
                    v.resize(160, 0.0);
                    if tx.send(v).is_err() {
                        break;
                    }
                }
                end_instant
            }
        });
        let mut t_submit = None;
        let mut t_audio = None;
        let mut transcript = String::new();
        let mut submits = 0usize;
        let mut submit_texts: Vec<String> = Vec::new();
        let mut eng_latency = None;
        let deadline = Instant::now() + Duration::from_secs(40);
        let debug_events = std::env::var_os("SKY_BENCH_DEBUG_EVENTS").is_some();
        let run_start = Instant::now();
        let mut llm_started = false;
        while Instant::now() < deadline
            && !(t_audio.is_some() && eng_latency.is_some() && feeder.is_finished())
        {
            if let Ok(ev) = engine.events().recv_timeout(Duration::from_millis(1)) {
                if debug_events {
                    eprintln!("[{:>6} ms] {ev:?}", run_start.elapsed().as_millis());
                }
                match ev {
                    EngineEvent::Submit(t) => {
                        // The first submit is the turn; any later one means the engine ended the
                        // utterance early and the rest of the clip became a second turn.
                        submits += 1;
                        submit_texts.push(t.clone());
                        if t_submit.is_none() {
                            t_submit = Some(Instant::now());
                        }
                        if !transcript.is_empty() {
                            transcript.push(' ');
                        }
                        transcript.push_str(&t);
                        if !llm_started {
                            llm_started = true;
                            // Stand-in for the language model: fixed first-token delay, then words at llm_tps.
                            let words: Vec<String> =
                                answer.split_inclusive(' ').map(str::to_string).collect();
                            let h = engine.handle();
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(llm_first));
                                for w in words {
                                    h.assistant_delta(&w);
                                    std::thread::sleep(Duration::from_secs_f64(1.0 / llm_tps));
                                }
                                h.assistant_done();
                            });
                        }
                    }
                    EngineEvent::Latency(l) => eng_latency = Some(l),
                    _ => {}
                }
            }
            if t_audio.is_none() && speaker.sink().stats().played_samples > 0 {
                t_audio = Some(Instant::now());
            }
        }
        let clip_end = feeder.join().map_err(|_| "feeder panicked")?;
        engine.stop();
        engine.shutdown();
        turns.push(json!({
            "clip": it.file,
            "transcript": transcript,
            "submits": submits,
            "submit_texts": submit_texts,
            "boundaries_inside_a_sentence": mid_sentence_boundaries(&it.reference, &submit_texts, 2),
            "wer": round(word_errors(&it.reference, &transcript).0 as f64 / word_errors(&it.reference, &transcript).1.max(1) as f64, 3),
            // Signed: negative means the engine ended the utterance before the clip was over.
            "end_of_speech_to_submit_ms": t_submit.map(|t| signed_ms(t, clip_end)),
            "end_of_speech_to_first_audio_ms": t_audio.map(|t| signed_ms(t, clip_end)),
            "engine_view_from_vad_end": eng_latency.map(|l| json!({
                "transcript_ms": l.transcript_ms, "first_token_ms": l.first_token_ms,
                "first_sentence_ms": l.first_sentence_ms, "audio_start_ms": l.audio_start_ms})),
        }));
    }
    let res = sampler.finish();
    // Only turns in which the engine waited for the whole clip are comparable; the others were
    // cut off by a pause inside the sentence and are counted separately.
    // A turn is cut when the engine ended it inside a sentence (a boundary at a sentence end of
    // the reference is a correct turn end for a multi-sentence clip), or when the only submit
    // came before the speech was over and the text is incomplete.
    let is_cut = |t: &Value| {
        t["boundaries_inside_a_sentence"]
            .as_u64()
            .is_some_and(|n| n > 0)
            || (t["submits"].as_u64() == Some(1)
                && t["end_of_speech_to_submit_ms"]
                    .as_i64()
                    .is_some_and(|v| v < 0)
                && t["wer"].as_f64().is_some_and(|w| w > 0.3))
    };
    // Latency is only comparable for clips that produced exactly one submit, after the speech.
    let complete: Vec<&Value> = turns
        .iter()
        .filter(|t| {
            t["submits"].as_u64() == Some(1)
                && !is_cut(t)
                && t["end_of_speech_to_submit_ms"]
                    .as_i64()
                    .is_some_and(|v| v >= 0)
                && t["end_of_speech_to_first_audio_ms"].as_i64().is_some()
        })
        .collect();
    let cut_off = turns.iter().filter(|t| is_cut(t)).count();
    let split_at_sentence_end = turns
        .iter()
        .filter(|t| t["submits"].as_u64().is_some_and(|n| n > 1) && !is_cut(t))
        .count();
    let vals = |k: &str| -> Vec<f64> {
        complete
            .iter()
            .filter_map(|t| t[k].as_i64().map(|v| v as f64))
            .collect()
    };
    let first_audio = vals("end_of_speech_to_first_audio_ms");
    let submit = vals("end_of_speech_to_submit_ms");
    let _ = dbfs(0.0);
    Ok(json!({
        "benchmark": "end-to-end",
        "endpoint": {"end_silence_ms": args.num::<u64>("end-silence-ms", 600), "terminal_pause_pct": args.num::<u64>("terminal-pause-pct", 100), "reevaluate_during_pause": args.num::<u32>("reevaluate", 1) != 0},
        "description": "Microphone frames are paced in real time into the engine (hands-free mode, Silero VAD, endpoint pause as recorded under \"endpoint\"); the language model is a stand-in with the stated first-token delay and speed; speaker is a virtual device. Latency is measured on the wall clock from the last frame the VAD flags as speech in the clip (the file's trailing silence is not counted) to the first audio sample reaching the speaker queue consumer.",
        "stt": stt_id,
        "tts": tts_id,
        "llm_standin": {"first_token_ms": llm_first, "tokens_per_second_words": llm_tps},
        "corpus": corpus_info,
        "runs": runs,
        "complete_turns": complete.len(),
        "turns_cut_off_by_pause_inside_sentence": cut_off,
        "turns_split_at_a_sentence_end": split_at_sentence_end,
        "turns_with_word_error_rate_above_0_3": turns.iter().filter(|t| t["wer"].as_f64().is_some_and(|w| w > 0.3)).count(),
        "end_of_speech_to_submit_ms": {"p50": percentile(&submit, 50.0), "p95": percentile(&submit, 95.0)},
        "end_of_speech_to_first_audio_ms": {"p50": percentile(&first_audio, 50.0), "p95": percentile(&first_audio, 95.0), "min": percentile(&first_audio, 0.0), "max": percentile(&first_audio, 100.0)},
        "resources": res,
        "turns": turns,
        "command": std::env::args().collect::<Vec<_>>(),
        "env": env_info(threads as usize),
        "espeak_available": EspeakPhonemizer::available("espeak-ng"),
    }))
}

fn main() -> Res<()> {
    let argv: Vec<String> = std::env::args().collect();
    let Some(cmd) = argv.get(1) else {
        eprintln!("usage: sky-voice-bench <env|stt|vad|tts|e2e> [--key value ...]");
        std::process::exit(2);
    };
    let args = Args::parse(&argv[2..]);
    let result = match cmd.as_str() {
        "env" => env_info(args.num("threads", 4)),
        "stt" => bench_stt(&args)?,
        "vad" => bench_vad(&args)?,
        "tts" => bench_tts(&args)?,
        "e2e" => bench_e2e(&args)?,
        other => return Err(format!("unknown command {other}").into()),
    };
    write_result(&args, &result)
}
