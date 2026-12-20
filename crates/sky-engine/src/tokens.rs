//! Token estimation without a tokenizer.
//!
//! Exact counts need the model's own tokenizer, which Sky does not ship. The
//! estimate below weights characters by script (English prose costs roughly a
//! quarter token per character, CJK close to one token per character) and is
//! then corrected per model with the real counts that servers report in
//! [`sky_providers::Usage`]. It is deliberately conservative: over-estimating
//! costs a little context, under-estimating makes a request fail.

use std::collections::HashMap;

/// Fixed per-message overhead (role markers, separators), in tokens.
pub const MESSAGE_OVERHEAD_TOKENS: u32 = 4;

/// Estimated tokens for `text`, rounded up.
pub fn estimate_tokens(text: &str) -> u32 {
    // Weights in milli-tokens per character.
    let mut milli: u64 = 0;
    for c in text.chars() {
        milli += match c {
            ' ' | '\n' | '\t' | '\r' => 150,
            c if c.is_ascii_alphabetic() => 260,
            c if c.is_ascii_digit() => 400,
            c if c.is_ascii() => 450, // punctuation and symbols tokenise poorly
            c if is_cjk(c) => 1000,
            c if is_emoji_like(c) => 1500,
            _ => 600, // other scripts and accented letters
        };
    }
    u32::try_from(milli.div_ceil(1000)).unwrap_or(u32::MAX)
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x9FFF | 0xA960..=0xA97F | 0xAC00..=0xD7FF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x2FFFF)
}

fn is_emoji_like(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF)
}

/// Estimated tokens for a chat message body including per-message overhead.
pub fn estimate_message_tokens(content: &str) -> u32 {
    estimate_tokens(content).saturating_add(MESSAGE_OVERHEAD_TOKENS)
}

/// Learns the ratio between real and estimated prompt tokens per model.
///
/// The ratio is an exponential moving average, clamped to `[0.5, 3.0]` so a
/// single odd sample (for example a request that hit a server-side prompt
/// cache and reported fewer tokens) cannot distort later estimates badly.
#[derive(Debug, Clone, Default)]
pub struct TokenCalibrator {
    ratios: HashMap<String, f64>,
}

impl TokenCalibrator {
    const ALPHA: f64 = 0.3;
    const MIN: f64 = 0.5;
    const MAX: f64 = 3.0;

    pub fn new() -> Self {
        Self::default()
    }

    /// Records one observation: the estimate made before the request and the
    /// prompt token count the server reported. Ignores zero values.
    pub fn observe(&mut self, model: &str, estimated: u32, actual: u64) {
        if estimated == 0 || actual == 0 {
            return;
        }
        let sample = (actual as f64 / f64::from(estimated)).clamp(Self::MIN, Self::MAX);
        let entry = self.ratios.entry(model.to_owned()).or_insert(sample);
        *entry = (1.0 - Self::ALPHA) * *entry + Self::ALPHA * sample;
    }

    /// Current correction factor for `model`; `1.0` until observed.
    pub fn ratio(&self, model: &str) -> f64 {
        self.ratios.get(model).copied().unwrap_or(1.0)
    }

    /// Estimate for `text` corrected for `model`.
    pub fn estimate(&self, model: &str, text: &str) -> u32 {
        let raw = f64::from(estimate_tokens(text));
        (raw * self.ratio(model)).ceil().min(f64::from(u32::MAX)) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_is_zero() {
        assert_eq!(estimate_tokens(""), 0);
    }

    #[test]
    fn english_is_about_a_quarter_token_per_char() {
        let text = "The quick brown fox jumps over the lazy dog. ".repeat(20);
        let t = estimate_tokens(&text);
        let chars = text.chars().count() as u32;
        // real tokenizers give ~9-11 tokens for this 45-char sentence
        assert!(t > chars / 6 && t < chars / 2, "t={t} chars={chars}");
    }

    #[test]
    fn cjk_costs_about_one_token_per_char() {
        let t = estimate_tokens("今日は天気がいいですね");
        assert!((9..=12).contains(&t), "t={t}");
    }

    #[test]
    fn non_latin_costs_more_than_latin() {
        let latin = estimate_tokens("hello world hello world");
        let cyr = estimate_tokens("привет мир привет мир а");
        assert!(cyr > latin);
    }

    #[test]
    fn digits_and_symbols_cost_more_than_letters() {
        assert!(estimate_tokens("1234567890") > estimate_tokens("abcdefghij"));
        assert!(estimate_tokens("{}[]();:<>") > estimate_tokens("abcdefghij"));
    }

    #[test]
    fn calibrator_converges_towards_observed_ratio() {
        let mut c = TokenCalibrator::new();
        assert_eq!(c.ratio("m"), 1.0);
        for _ in 0..20 {
            c.observe("m", 100, 150);
        }
        assert!((c.ratio("m") - 1.5).abs() < 0.01);
        assert_eq!(c.ratio("other"), 1.0);
        assert_eq!(
            c.estimate("m", &"a".repeat(400)),
            (104.0_f64 * 1.5).ceil() as u32
        );
    }

    #[test]
    fn calibrator_clamps_outliers_and_ignores_zero() {
        let mut c = TokenCalibrator::new();
        c.observe("m", 100, 10_000);
        assert!(c.ratio("m") <= 3.0);
        c.observe("z", 0, 10);
        c.observe("z", 10, 0);
        assert_eq!(c.ratio("z"), 1.0);
    }
}
