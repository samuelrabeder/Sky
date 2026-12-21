//! Quality and latency metrics used by the benchmark tool.

/// Normalizes text for error-rate computation: lower-case, punctuation removed, German
/// umlauts and ß folded, whitespace collapsed. Digits are kept as written.
pub fn normalize_for_wer(text: &str) -> Vec<String> {
    crate::commands::normalize(text)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

fn edit_distance<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Word error rate in `[0, ∞)`: `(substitutions + deletions + insertions) / reference words`.
/// Both strings are normalized first. An empty reference gives `0` for an empty hypothesis
/// and `1` otherwise.
pub fn wer(reference: &str, hypothesis: &str) -> f64 {
    let r = normalize_for_wer(reference);
    let h = normalize_for_wer(hypothesis);
    if r.is_empty() {
        return if h.is_empty() { 0.0 } else { 1.0 };
    }
    edit_distance(&r, &h) as f64 / r.len() as f64
}

/// Character error rate on normalized text (spaces included).
pub fn cer(reference: &str, hypothesis: &str) -> f64 {
    let r: Vec<char> = normalize_for_wer(reference).join(" ").chars().collect();
    let h: Vec<char> = normalize_for_wer(hypothesis).join(" ").chars().collect();
    if r.is_empty() {
        return if h.is_empty() { 0.0 } else { 1.0 };
    }
    edit_distance(&r, &h) as f64 / r.len() as f64
}

/// Total errors and reference length, so corpus WER can be pooled correctly
/// (sum of errors over sum of words, not the mean of per-file rates).
pub fn word_errors(reference: &str, hypothesis: &str) -> (usize, usize) {
    let r = normalize_for_wer(reference);
    let h = normalize_for_wer(hypothesis);
    (edit_distance(&r, &h), r.len())
}

/// Number of turn boundaries that fall inside a sentence of the reference text.
///
/// `submits` are the texts the engine handed on, in order. A boundary after submit `i` is fine
/// when the words submitted so far (all submits up to and including `i`) end within `tolerance`
/// words of a sentence end of the reference (`.`, `!`, `?` followed by space or the end).
/// Boundaries elsewhere cut a sentence in two. The last submit has no boundary after it.
/// Limits: abbreviations with a full stop ("z. B.") count as sentence ends in the reference.
pub fn mid_sentence_boundaries(reference: &str, submits: &[String], tolerance: usize) -> usize {
    let mut ends = Vec::new();
    let mut words = 0usize;
    let mut sentence = String::new();
    let chars: Vec<char> = reference.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        sentence.push(*c);
        let next_is_break = chars.get(i + 1).is_none_or(|n| n.is_whitespace());
        if matches!(c, '.' | '!' | '?') && next_is_break {
            words += normalize_for_wer(&sentence).len();
            ends.push(words);
            sentence.clear();
        }
    }
    let mut bad = 0;
    let mut spoken = 0usize;
    for text in submits.iter().take(submits.len().saturating_sub(1)) {
        spoken += normalize_for_wer(text).len();
        if !ends.iter().any(|e| e.abs_diff(spoken) <= tolerance) {
            bad += 1;
        }
    }
    bad
}

/// Percentile with linear interpolation. `p` in `[0, 100]`; empty input gives `None`.
pub fn percentile(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let rank = (p.clamp(0.0, 100.0) / 100.0) * (v.len() - 1) as f64;
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    Some(v[lo] + (v[hi] - v[lo]) * (rank - lo as f64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wer_basic_cases() {
        assert_eq!(wer("the cat sat", "the cat sat"), 0.0);
        assert!((wer("the cat sat", "the cat") - 1.0 / 3.0).abs() < 1e-9);
        assert!((wer("the cat sat", "the dog sat down") - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(wer("", ""), 0.0);
        assert_eq!(wer("", "x"), 1.0);
    }

    #[test]
    fn wer_ignores_case_punctuation_and_umlaut_spelling() {
        assert_eq!(wer("Wie spät ist es?", "wie spaet ist es"), 0.0);
        assert_eq!(wer("Größe", "groesse"), 0.0);
    }

    #[test]
    fn cer_counts_characters() {
        assert!((cer("abc", "abd") - 1.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn pooled_errors() {
        assert_eq!(word_errors("a b c d", "a x c"), (2, 4));
    }

    #[test]
    fn percentile_interpolates() {
        let v = [10.0, 20.0, 30.0, 40.0];
        assert_eq!(percentile(&v, 0.0), Some(10.0));
        assert_eq!(percentile(&v, 100.0), Some(40.0));
        assert_eq!(percentile(&v, 50.0), Some(25.0));
        assert_eq!(percentile(&[], 50.0), None);
    }

    #[test]
    fn boundaries_at_sentence_ends_are_not_cuts() {
        let reference = "Eins zwei drei. Vier fünf sechs sieben.";
        let ok = vec![
            "Eins zwei drei.".to_string(),
            "Vier fünf sechs sieben.".to_string(),
        ];
        assert_eq!(mid_sentence_boundaries(reference, &ok, 1), 0);
        let cut = vec![
            "Eins zwei.".to_string(),
            "Drei vier fünf sechs sieben.".to_string(),
        ];
        assert_eq!(mid_sentence_boundaries(reference, &cut, 0), 1);
        // One word of recognition error is tolerated at the boundary.
        let near = vec![
            "Eins zwei drei vier".to_string(),
            "fünf sechs sieben".to_string(),
        ];
        assert_eq!(mid_sentence_boundaries(reference, &near, 1), 0);
        assert_eq!(mid_sentence_boundaries(reference, &near, 0), 1);
        // A single submit has no boundary.
        assert_eq!(
            mid_sentence_boundaries(reference, &["Eins".to_string()], 0),
            0
        );
    }
}
