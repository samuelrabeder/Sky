//! Embeddings: the [`Embedder`] trait, a built-in lexical embedder and the
//! compact vector encoding used on disk.
//!
//! Real semantic search needs an embedding model (for example one served by
//! Ollama) behind the [`Embedder`] trait. The built-in [`HashingEmbedder`] is
//! fully offline and has no model download, but it only measures word and
//! sub-word overlap; it finds "editor" for "editors" and tolerates typos, it
//! does not know that "car" and "automobile" are related. It reports
//! `is_semantic() == false` so callers and the UI can say so.

use crate::text;

/// Turns text into fixed-size vectors. Implementations must be
/// deterministic for a given `model_id` (changing the model changes the id).
pub trait Embedder: Send + Sync {
    /// Stable identifier; vectors from different ids are never compared.
    fn model_id(&self) -> &str;
    fn dim(&self) -> usize;
    /// True for models that capture meaning, false for lexical embedders.
    fn is_semantic(&self) -> bool;
    /// One vector of length [`dim`](Self::dim) per input text.
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String>;
    /// Memory the embedder currently holds (a loaded model, for example), in
    /// bytes. Used for resource reporting; `0` when it holds nothing.
    fn resident_bytes(&self) -> u64 {
        0
    }
    /// Releases a loaded model. The next [`embed`](Self::embed) may reload it.
    fn unload(&self) {}
}

/// Offline feature-hashing embedder over words, word pairs and character
/// trigrams. See the module documentation for what it can and cannot do.
#[derive(Debug, Clone)]
pub struct HashingEmbedder {
    dim: usize,
    id: String,
}

impl HashingEmbedder {
    pub const DEFAULT_DIM: usize = 256;

    pub fn new(dim: usize) -> Self {
        let dim = dim.clamp(32, 4096);
        Self {
            dim,
            id: format!("sky-hash-lexical-v1-{dim}"),
        }
    }

    fn add(&self, v: &mut [f32], feature: &str, weight: f32) {
        let h = fnv1a(feature.as_bytes());
        let slot = (h % self.dim as u64) as usize;
        let sign = if (h >> 63) & 1 == 0 { 1.0 } else { -1.0 };
        v[slot] += sign * weight;
    }

    fn embed_one(&self, input: &str) -> Vec<f32> {
        let mut v = vec![0.0f32; self.dim];
        let words = text::tokens(input);
        let mut seen: Vec<&str> = Vec::new();
        for (i, w) in words.iter().enumerate() {
            let stop = text::is_stopword(w);
            // Sub-linear term frequency: repeats add less and less.
            let repeats = seen.iter().filter(|s| **s == w.as_str()).count();
            seen.push(w);
            let tf = 1.0 / (1.0 + repeats as f32);
            let weight = if stop { 0.15 } else { 1.0 } * tf;
            self.add(&mut v, w, weight);
            if let Some(next) = words.get(i + 1) {
                self.add(&mut v, &format!("{w} {next}"), 0.5 * weight);
            }
            if !stop {
                let padded: Vec<char> = std::iter::once('^')
                    .chain(w.chars())
                    .chain(std::iter::once('$'))
                    .collect();
                if padded.len() >= 4 {
                    for win in padded.windows(3) {
                        let tri: String = win.iter().collect();
                        self.add(&mut v, &tri, 0.6 * weight);
                    }
                }
            }
        }
        normalize(&mut v);
        v
    }
}

impl Default for HashingEmbedder {
    fn default() -> Self {
        Self::new(Self::DEFAULT_DIM)
    }
}

impl Embedder for HashingEmbedder {
    fn model_id(&self) -> &str {
        &self.id
    }
    fn dim(&self) -> usize {
        self.dim
    }
    fn is_semantic(&self) -> bool {
        false
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        Ok(texts.iter().map(|t| self.embed_one(t)).collect())
    }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    // Final avalanche so the high bit (sign) and low bits (slot) are independent.
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h
}

pub(crate) fn normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

#[cfg(test)]
pub(crate) fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

/// A unit-length vector stored as signed bytes plus one scale factor
/// (a quarter of the size of `f32`). The error per component is at most
/// `scale / 2`, so cosine similarities are accurate to about 0.01.
pub(crate) struct Quantized {
    pub scale: f32,
    pub bytes: Vec<u8>,
}

pub(crate) fn quantize(v: &[f32]) -> Quantized {
    let mut unit = v.to_vec();
    normalize(&mut unit);
    let max = unit.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let scale = if max > 0.0 { max / 127.0 } else { 1.0 };
    let bytes = unit
        .iter()
        .map(|x| ((x / scale).round().clamp(-127.0, 127.0) as i8) as u8)
        .collect();
    Quantized { scale, bytes }
}

/// Cosine similarity of a unit-length `query` and a stored vector.
pub(crate) fn dot_quantized(query: &[f32], scale: f32, stored: &[u8]) -> f32 {
    if query.len() != stored.len() {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for (q, b) in query.iter().zip(stored) {
        sum += q * f32::from(*b as i8);
    }
    sum * scale
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sim(e: &HashingEmbedder, a: &str, b: &str) -> f32 {
        let v = e.embed(&[a.to_string(), b.to_string()]).unwrap();
        cosine(&v[0], &v[1])
    }

    #[test]
    fn identical_text_has_similarity_one_and_unit_norm() {
        let e = HashingEmbedder::default();
        let v = e.embed(&["The quick brown fox".into()]).unwrap();
        assert_eq!(v[0].len(), 256);
        let norm: f32 = v[0].iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4);
        assert!(sim(&e, "The quick brown fox", "the QUICK brown fox!") > 0.999);
    }

    #[test]
    fn related_text_scores_above_unrelated_text() {
        let e = HashingEmbedder::default();
        let related = sim(
            &e,
            "preferred code editor is Neovim",
            "which editors do I use for code",
        );
        let unrelated = sim(
            &e,
            "preferred code editor is Neovim",
            "grandmother's birthday cake recipe",
        );
        assert!(related > unrelated + 0.1, "{related} vs {unrelated}");
    }

    #[test]
    fn typos_and_inflections_still_match() {
        let e = HashingEmbedder::default();
        let typo = sim(&e, "keyboard shortcuts", "keyboad shortcut");
        let other = sim(&e, "keyboard shortcuts", "tomato soup recipe");
        assert!(typo > 0.4 && typo > other + 0.3);
    }

    #[test]
    fn quantized_cosine_is_close_to_exact() {
        let e = HashingEmbedder::default();
        let v = e
            .embed(&[
                "alpha beta gamma delta".into(),
                "alpha beta epsilon zeta".into(),
            ])
            .unwrap();
        let exact = cosine(&v[0], &v[1]);
        let q = quantize(&v[1]);
        let approx = dot_quantized(&v[0], q.scale, &q.bytes);
        assert!((exact - approx).abs() < 0.02, "{exact} vs {approx}");
    }

    #[test]
    fn empty_text_embeds_to_the_zero_vector_without_panicking() {
        let e = HashingEmbedder::default();
        let v = e.embed(&["".into()]).unwrap();
        assert!(v[0].iter().all(|x| *x == 0.0));
        assert_eq!(cosine(&v[0], &v[0]), 0.0);
        let q = quantize(&v[0]);
        assert_eq!(q.bytes.len(), 256);
    }
}
