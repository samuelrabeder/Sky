#![allow(dead_code)]

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use sky_memory::{ConfigPatch, MemoryEngine, MemoryKind, NewMemory};

pub const T0: i64 = 1_700_000_000;

/// An engine in a temporary folder with memory switched on and a clock the
/// test controls.
pub struct Fixture {
    pub dir: tempfile::TempDir,
    pub engine: MemoryEngine,
    pub clock: Arc<AtomicI64>,
}

pub fn patch_on() -> ConfigPatch {
    ConfigPatch {
        enabled: Some(true),
        ..ConfigPatch::default()
    }
}

pub fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(AtomicI64::new(T0));
    let c = clock.clone();
    let opened =
        MemoryEngine::open_with_clock(dir.path(), Arc::new(move || c.load(Ordering::SeqCst)));
    assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
    let engine = opened.engine;
    engine.update_config(patch_on()).unwrap();
    Fixture { dir, engine, clock }
}

impl Fixture {
    pub fn advance_days(&self, days: i64) {
        self.clock.fetch_add(days * 86_400, Ordering::SeqCst);
    }

    pub fn remember(&self, kind: MemoryKind, text: &str) -> String {
        self.engine
            .add(NewMemory::new(kind, text))
            .unwrap()
            .memory()
            .uid
            .clone()
    }

    /// Reopens the engine on the same folder (a restart).
    pub fn reopen(self) -> Fixture {
        let Fixture { dir, engine, clock } = self;
        drop(engine);
        let c = clock.clone();
        let opened =
            MemoryEngine::open_with_clock(dir.path(), Arc::new(move || c.load(Ordering::SeqCst)));
        Fixture {
            dir,
            engine: opened.engine,
            clock,
        }
    }
}

/// Tiny deterministic generator.
pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

pub fn vocabulary(size: usize) -> Vec<String> {
    const SYL: [&str; 24] = [
        "ba", "ko", "ri", "tu", "me", "lo", "sa", "ni", "pe", "du", "fa", "go", "hi", "ju", "ke",
        "la", "mo", "ne", "po", "qu", "ra", "so", "ti", "ve",
    ];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    while out.len() < size {
        let n = 2 + rng.below(3);
        let w: String = (0..n).map(|_| SYL[rng.below(SYL.len())]).collect();
        if seen.insert(w.clone()) {
            out.push(w);
        }
    }
    out
}

/// A sentence of `words` words drawn with a skewed distribution.
pub fn sentence(rng: &mut Rng, vocab: &[String], words: usize) -> String {
    let mut s = String::new();
    for i in 0..words {
        let r = rng.below(vocab.len());
        // Square the draw to favour the front of the vocabulary (Zipf-like).
        let idx = r * r / vocab.len();
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&vocab[idx]);
    }
    s
}
