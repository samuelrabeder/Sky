//! Load tests with large data sets.
//!
//! Sizes come from the environment so the same tests serve as a quick check
//! in CI and as a real benchmark:
//!
//! ```text
//! cargo test -p sky-memory --release --test load -- --nocapture                  # 20 000 memories
//! SKY_LOAD_MEMORIES=500000 SKY_LOAD_FILES=20000 \
//!   cargo test -p sky-memory --release --test load -- --nocapture --ignored      # heavy run
//! ```
//!
//! Timing assertions are generous and only apply to release builds; debug
//! builds check correctness at scale. Set `SKY_LOAD_REPORT=<file>` to append
//! the measurements as lines of text.

mod common;

use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use sky_memory::*;

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn report(line: String) {
    eprintln!("{line}");
    if let Ok(path) = std::env::var("SKY_LOAD_REPORT") {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn rss_mb() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse::<f64>().ok())
        .map_or(0.0, |kb| kb / 1024.0)
}

fn peak_rss_mb() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find(|l| l.starts_with("VmHWM:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse::<f64>().ok())
        .map_or(0.0, |kb| kb / 1024.0)
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    sorted[((sorted.len() as f64 - 1.0) * p).round() as usize]
}

struct Latency {
    p50: Duration,
    p95: Duration,
    max: Duration,
}

fn measure(mut f: impl FnMut(usize), runs: usize) -> Latency {
    let mut times: Vec<Duration> = (0..runs)
        .map(|i| {
            let t = Instant::now();
            f(i);
            t.elapsed()
        })
        .collect();
    times.sort();
    Latency {
        p50: percentile(&times, 0.5),
        p95: percentile(&times, 0.95),
        max: *times.last().unwrap(),
    }
}

/// Fails only in release builds, where the numbers mean something.
fn budget(what: &str, got: Duration, release_limit: Duration) {
    if !cfg!(debug_assertions) {
        assert!(
            got <= release_limit,
            "{what}: {got:?} exceeds the budget of {release_limit:?}"
        );
    }
}

fn fmt(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

fn size_mb(path: &std::path::Path) -> f64 {
    let mut total = 0u64;
    for suffix in ["", "-wal"] {
        let p = std::path::PathBuf::from(format!("{}{suffix}", path.display()));
        total += std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    }
    total as f64 / 1_048_576.0
}

struct Corpus {
    texts: Vec<String>,
}

fn build_corpus(n: usize, vocab: &[String]) -> Corpus {
    let mut rng = Rng(42);
    let texts = (0..n)
        .map(|i| {
            let words = 8 + rng.below(25);
            // A unique token per memory keeps near-duplicate detection honest.
            format!(
                "{} {}",
                sentence(&mut rng, vocab, words),
                vocab[(i * 7919) % vocab.len()]
            )
        })
        .collect();
    Corpus { texts }
}

fn kind_for(i: usize) -> MemoryKind {
    match i % 10 {
        0 => MemoryKind::Preference,
        1 | 2 => MemoryKind::Conversation,
        3 => MemoryKind::Project,
        4 => MemoryKind::Application,
        5 => MemoryKind::ShortTerm,
        _ => MemoryKind::LongTerm,
    }
}

fn bulk_insert(engine: &MemoryEngine, corpus: &Corpus) -> Duration {
    let t = Instant::now();
    for (b, chunk) in corpus.texts.chunks(1000).enumerate() {
        let items: Vec<NewMemory> = chunk
            .iter()
            .enumerate()
            .map(|(j, text)| {
                let i = b * 1000 + j;
                let mut n = NewMemory::new(kind_for(i), text.clone());
                n.scope = if matches!(
                    kind_for(i),
                    MemoryKind::Project | MemoryKind::Conversation | MemoryKind::Application
                ) {
                    format!("scope-{}", i % 50)
                } else {
                    String::new()
                };
                // Short-term memories would be capped; keep the load test about volume.
                if n.kind == MemoryKind::ShortTerm {
                    n.kind = MemoryKind::LongTerm;
                }
                n
            })
            .collect();
        for r in engine.add_many(items).unwrap() {
            // Random text can collide in rare cases; anything else is a bug.
            match r {
                Ok(_) | Err(MemoryError::Sensitive(_)) => {}
                Err(e) => panic!("{e}"),
            }
        }
    }
    t.elapsed()
}

fn open_enabled(dir: &std::path::Path, vectors: bool) -> MemoryEngine {
    let e = MemoryEngine::open(dir).engine;
    e.update_config(ConfigPatch {
        enabled: Some(true),
        vector_search: Some(vectors),
        max_short_term: Some(100_000),
        auto_backup_hours: Some(0),
        retention_days: Some(
            [
                (MemoryKind::Conversation, None),
                (MemoryKind::Application, None),
            ]
            .into(),
        ),
        ..Default::default()
    })
    .unwrap();
    if vectors {
        e.set_embedder(Some(Arc::new(HashingEmbedder::default())));
    }
    e
}

fn query_from(text: &str, rng: &mut Rng) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let n = 2 + rng.below(3);
    (0..n)
        .map(|_| words[rng.below(words.len())])
        .collect::<Vec<_>>()
        .join(" ")
}

fn run_memory_load(n: usize, vectors: bool) {
    let label = if vectors { "hybrid(vectors)" } else { "text" };
    let vocab = vocabulary(20_000);
    let corpus = build_corpus(n, &vocab);
    let dir = tempfile::tempdir().unwrap();
    let rss0 = rss_mb();
    let engine = open_enabled(dir.path(), vectors);

    let insert = bulk_insert(&engine, &corpus);
    let stats = engine.stats().unwrap();
    let db = dir.path().join("memory.db");
    report(format!(
        "[{label}] insert: {} memories in {:.1} s = {:.0}/s, db {:.1} MB, vectors {}, conflicts {}",
        stats.total,
        insert.as_secs_f64(),
        n as f64 / insert.as_secs_f64(),
        size_mb(&db),
        stats.with_embedding,
        stats.open_conflicts
    ));
    assert!(
        stats.total as usize >= n * 99 / 100,
        "{} of {n} stored",
        stats.total
    );
    if vectors {
        assert_eq!(stats.with_embedding, stats.total);
    }

    // Search latency and hit rate: queries built from words of a known memory.
    let mut rng = Rng(7);
    let mut queries: Vec<(String, usize)> = Vec::new();
    for _ in 0..300 {
        let i = rng.below(n);
        queries.push((query_from(&corpus.texts[i], &mut rng), i));
    }
    let mut found = 0;
    let lat = measure(
        |i| {
            let hits = engine
                .search(&SearchQuery {
                    limit: 10,
                    ..SearchQuery::new(queries[i].0.clone())
                })
                .unwrap();
            if hits
                .iter()
                .any(|h| h.memory.content == corpus.texts[queries[i].1])
            {
                found += 1;
            }
        },
        queries.len(),
    );
    let rate = found as f64 / queries.len() as f64;
    report(format!(
        "[{label}] search @{n}: p50 {} p95 {} max {}; source memory in top 10 for {:.0}% of {} queries",
        fmt(lat.p50), fmt(lat.p95), fmt(lat.max), rate * 100.0, queries.len()
    ));
    assert!(rate >= 0.85, "hit rate {rate}");
    budget(
        "search p95",
        lat.p95,
        Duration::from_millis(if vectors { 400 + n as u64 / 400 } else { 150 }),
    );

    // Filtered search and context building.
    let lat = measure(
        |i| {
            let q = SearchQuery {
                kinds: Some(vec![MemoryKind::Project]),
                scopes: Some(vec![format!("scope-{}", i % 50)]),
                ..SearchQuery::new(queries[i].0.clone())
            };
            engine.search(&q).unwrap();
        },
        100,
    );
    report(format!(
        "[{label}] filtered search: p50 {} p95 {}",
        fmt(lat.p50),
        fmt(lat.p95)
    ));
    let lat = measure(
        |i| {
            let block = engine
                .build_context(&ContextRequest {
                    remote: false,
                    query: queries[i].0.clone(),
                    token_budget: 600,
                    ..Default::default()
                })
                .unwrap();
            assert!(block.tokens <= 600);
        },
        100,
    );
    report(format!(
        "[{label}] build_context: p50 {} p95 {}",
        fmt(lat.p50),
        fmt(lat.p95)
    ));
    budget(
        "build_context p95",
        lat.p95,
        Duration::from_millis(if vectors { 500 + n as u64 / 400 } else { 200 }),
    );

    // Single adds (full duplicate and conflict checks) at this size.
    let extra = build_corpus(300, &vocab_shifted(&vocab));
    let lat = measure(
        |i| {
            engine
                .add(NewMemory::new(MemoryKind::LongTerm, extra.texts[i].clone()))
                .unwrap();
        },
        300,
    );
    report(format!(
        "[{label}] single add @{n}: p50 {} p95 {} max {}",
        fmt(lat.p50),
        fmt(lat.p95),
        fmt(lat.max)
    ));
    budget("add p95", lat.p95, Duration::from_millis(50));

    // Concurrent readers and a writer.
    let engine = Arc::new(engine);
    let stop = Arc::new(AtomicBool::new(false));
    let mut readers = Vec::new();
    for t in 0..3 {
        let (e, stop, qs) = (engine.clone(), stop.clone(), queries.clone());
        readers.push(std::thread::spawn(move || {
            let mut times = Vec::new();
            let mut i = t;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let s = Instant::now();
                e.search(&SearchQuery::new(qs[i % qs.len()].0.clone()))
                    .unwrap();
                times.push(s.elapsed());
                i += 3;
            }
            times
        }));
    }
    let writer_lat = measure(
        |i| {
            let text = format!("{} concurrent{i}", extra.texts[i % extra.texts.len()]);
            engine
                .add(NewMemory::new(MemoryKind::LongTerm, text))
                .unwrap();
        },
        200,
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut all: Vec<Duration> = readers
        .into_iter()
        .flat_map(|h| h.join().unwrap())
        .collect();
    all.sort();
    report(format!(
        "[{label}] concurrent: {} reads (p95 {}) while writing (p95 {})",
        all.len(),
        fmt(percentile(&all, 0.95)),
        fmt(writer_lat.p95)
    ));
    assert!(!all.is_empty());
    let engine = Arc::try_unwrap(engine).ok().unwrap();

    // Retention over a large set: expire everything older than a cutoff at once.
    if !vectors {
        let before = engine.stats().unwrap().total;
        engine
            .update_config(ConfigPatch {
                retention_days: Some([(MemoryKind::LongTerm, Some(1))].into()),
                ..Default::default()
            })
            .unwrap();
        engine.set_clock(|| sky_store_now() + 3 * 86_400);
        let t = Instant::now();
        let purged = engine.purge_expired().unwrap();
        let took = t.elapsed();
        report(format!(
            "[{label}] retention purge: {} of {before} memories in {:.2} s",
            purged.total(),
            took.as_secs_f64()
        ));
        assert!(purged.total() > 0);
        // Deleting is deliberately slow: FTS5 `secure-delete` overwrites the
        // index entries of every removed memory (about 40x the cost of a plain
        // delete in a stand-alone measurement). Budget: 2 ms per deleted memory.
        budget(
            "purge",
            took,
            Duration::from_millis(5_000 + 2 * purged.total()),
        );
        engine.set_clock(sky_store_now);
    }

    // Backup, export, import, reopen.
    let t = Instant::now();
    let backup = engine.create_backup().unwrap();
    report(format!(
        "[{label}] backup: {:.2} s, {:.1} MB",
        t.elapsed().as_secs_f64(),
        backup.size as f64 / 1_048_576.0
    ));
    budget(
        "backup",
        t.elapsed(),
        Duration::from_secs(5 + n as u64 / 10_000),
    );
    let export = dir.path().join("export.json");
    let t = Instant::now();
    let exported = engine
        .export_to_path(&export, &ExportOptions::default())
        .unwrap();
    let export_took = t.elapsed();
    report(format!(
        "[{label}] export: {exported} memories in {:.2} s, {:.1} MB",
        export_took.as_secs_f64(),
        std::fs::metadata(&export).unwrap().len() as f64 / 1_048_576.0
    ));
    let dir2 = tempfile::tempdir().unwrap();
    let other = open_enabled(dir2.path(), false);
    let t = Instant::now();
    let imported = other.import_from_path(&export, ImportMode::Merge).unwrap();
    report(format!(
        "[{label}] import: {} created, {} updated, {} existing, {} duplicate, {} sensitive, {} invalid in {:.2} s",
        imported.created,
        imported.updated,
        imported.skipped_existing,
        imported.skipped_duplicate,
        imported.skipped_sensitive,
        imported.skipped_invalid,
        t.elapsed().as_secs_f64()
    ));
    assert!(imported.created >= exported * 99 / 100);
    drop(other);
    drop(engine);
    let t = Instant::now();
    let reopened = MemoryEngine::open(dir.path());
    report(format!(
        "[{label}] reopen: {:.0} ms, warnings {:?}",
        t.elapsed().as_secs_f64() * 1000.0,
        reopened.warnings
    ));
    assert!(reopened.warnings.is_empty());
    budget("reopen", t.elapsed(), Duration::from_secs(2));
    report(format!(
        "[{label}] RSS {:.0} MB (before {:.0} MB), peak {:.0} MB",
        rss_mb(),
        rss0,
        peak_rss_mb()
    ));
}

fn sky_store_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// A different corpus with the same word statistics, so added memories are new.
fn vocab_shifted(vocab: &[String]) -> Vec<String> {
    vocab.iter().rev().cloned().collect()
}

#[test]
fn memories_text_search_at_scale() {
    run_memory_load(env_usize("SKY_LOAD_MEMORIES", 20_000), false);
}

#[test]
fn memories_hybrid_vector_search_at_scale() {
    run_memory_load(env_usize("SKY_LOAD_MEMORIES", 20_000) / 2, true);
}

#[test]
#[ignore = "heavy: set SKY_LOAD_MEMORIES and run with --ignored in release mode"]
fn memories_heavy_run() {
    run_memory_load(env_usize("SKY_LOAD_MEMORIES", 500_000), false);
    run_memory_load(env_usize("SKY_LOAD_MEMORIES", 500_000) / 5, true);
}

/// How well the 8-bit vector storage keeps the exact ranking.
#[test]
fn quantized_vector_search_matches_exact_ranking() {
    let n = env_usize("SKY_LOAD_MEMORIES", 20_000).min(20_000);
    let vocab = vocabulary(5_000);
    let corpus = build_corpus(n, &vocab);
    let dir = tempfile::tempdir().unwrap();
    let engine = open_enabled(dir.path(), true);
    bulk_insert(&engine, &corpus);
    let emb = HashingEmbedder::default();
    let exact: Vec<Vec<f32>> = corpus
        .texts
        .iter()
        .map(|t| emb.embed(std::slice::from_ref(t)).unwrap().remove(0))
        .collect();
    let mut rng = Rng(99);
    let (mut overlap, mut total) = (0usize, 0usize);
    for _ in 0..50 {
        let q = query_from(&corpus.texts[rng.below(n)], &mut rng);
        let qv = emb.embed(std::slice::from_ref(&q)).unwrap().remove(0);
        let mut scored: Vec<(f32, usize)> = exact
            .iter()
            .enumerate()
            .map(|(i, v)| (v.iter().zip(&qv).map(|(a, b)| a * b).sum::<f32>(), i))
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let truth: std::collections::HashSet<&str> = scored[..10]
            .iter()
            .map(|(_, i)| corpus.texts[*i].as_str())
            .collect();
        let hits = engine
            .search(&SearchQuery {
                mode: SearchMode::Vector,
                limit: 10,
                min_score: 0.0,
                ..SearchQuery::new(q)
            })
            .unwrap();
        overlap += hits
            .iter()
            .filter(|h| truth.contains(h.memory.content.as_str()))
            .count();
        total += 10;
    }
    let recall = overlap as f64 / total as f64;
    report(format!(
        "[vectors] top-10 overlap of 8-bit storage with exact cosine over {n} vectors: {:.1}%",
        recall * 100.0
    ));
    assert!(recall >= 0.9, "recall {recall}");
}

#[test]
fn document_index_at_scale() {
    let files = env_usize("SKY_LOAD_FILES", 2_000);
    let vocab = vocabulary(20_000);
    let mut rng = Rng(5);
    let root = tempfile::tempdir().unwrap();
    let mut total_bytes = 0usize;
    for i in 0..files {
        let sub = root.path().join(format!("d{}", i % 40));
        std::fs::create_dir_all(&sub).unwrap();
        let mut body = String::new();
        for para in 0..(3 + rng.below(6)) {
            body.push_str(&format!("# Section {para}\n"));
            let words = 80 + rng.below(120);
            body.push_str(&sentence(&mut rng, &vocab, words));
            body.push_str("\n\n");
        }
        body.push_str(&format!("uniquefilemarker{i}x\n"));
        total_bytes += body.len();
        std::fs::write(sub.join(format!("f{i}.md")), body).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let engine = open_enabled(dir.path(), false);
    engine
        .update_config(ConfigPatch {
            documents_enabled: Some(true),
            ..Default::default()
        })
        .unwrap();
    let folder = engine.grant_folder(root.path()).unwrap();
    let t = Instant::now();
    let r = engine
        .index_folder(
            folder.id,
            &IndexOptions {
                max_files: files + 10,
                ..Default::default()
            },
            &AtomicBool::new(false),
            &|_| {},
        )
        .unwrap();
    let took = t.elapsed();
    let stats = engine.document_stats().unwrap();
    report(format!(
        "[docs] indexed {} files ({:.1} MB text) into {} chunks in {:.1} s = {:.0} files/s; index {:.1} MB",
        r.indexed, total_bytes as f64 / 1_048_576.0, stats.chunks, took.as_secs_f64(), r.indexed as f64 / took.as_secs_f64(),
        size_mb(&dir.path().join("documents.db"))
    ));
    assert_eq!(r.indexed as usize, files, "{r:?}");
    assert_eq!(r.failed, 0);
    let mut hit = 0;
    let lat = measure(
        |i| {
            let want = (i * 37) % files;
            let hits = engine
                .search_documents(&DocumentQuery {
                    text: format!("uniquefilemarker{want}x"),
                    limit: 5,
                    ..Default::default()
                })
                .unwrap();
            if hits
                .first()
                .is_some_and(|h| h.file.ends_with(&format!("f{want}.md")))
            {
                hit += 1;
            }
        },
        200,
    );
    report(format!(
        "[docs] search: p50 {} p95 {}, exact-marker hit rate {}/200",
        fmt(lat.p50),
        fmt(lat.p95),
        hit
    ));
    assert!(hit >= 190);
    budget("document search p95", lat.p95, Duration::from_millis(100));
    let t = Instant::now();
    let again = engine
        .index_folder(
            folder.id,
            &IndexOptions {
                max_files: files + 10,
                ..Default::default()
            },
            &AtomicBool::new(false),
            &|_| {},
        )
        .unwrap();
    report(format!(
        "[docs] re-run with nothing changed: {:.2} s, {} unchanged",
        t.elapsed().as_secs_f64(),
        again.unchanged
    ));
    assert_eq!(again.unchanged as usize, files);
    budget(
        "unchanged re-run",
        t.elapsed(),
        Duration::from_secs(2 + files as u64 / 2_000),
    );
    report(format!(
        "[docs] RSS {:.0} MB, peak {:.0} MB",
        rss_mb(),
        peak_rss_mb()
    ));
}
