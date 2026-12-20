//! Detection of credentials and obvious identifiers, so they are never
//! stored automatically.
//!
//! This reduces risk, it does not remove it. Detected: private key blocks,
//! well-known API key formats, labelled secrets and passwords, bearer tokens,
//! JSON web tokens, passwords inside URLs, payment card numbers (Luhn),
//! IBANs (mod 97), US social security numbers and long high-entropy tokens.
//! Not detected: free-form sensitive facts (health, religion, politics),
//! names, addresses, e-mail addresses, phone numbers, one-time codes and
//! secrets in unknown formats. Findings carry byte ranges for redaction but
//! never copy the matched value.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SensitiveKind {
    PrivateKey,
    ApiKey,
    Password,
    BearerToken,
    Jwt,
    UrlPassword,
    CardNumber,
    Iban,
    PersonalId,
}

impl SensitiveKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::PrivateKey => "privateKey",
            Self::ApiKey => "apiKey",
            Self::Password => "password",
            Self::BearerToken => "bearerToken",
            Self::Jwt => "jwt",
            Self::UrlPassword => "urlPassword",
            Self::CardNumber => "cardNumber",
            Self::Iban => "iban",
            Self::PersonalId => "personalId",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub kind: SensitiveKind,
    /// Byte range of the secret value inside the scanned text.
    pub range: Range<usize>,
}

struct Rules {
    private_key: Regex,
    api_key: Regex,
    labelled_secret: Regex,
    labelled_password: Regex,
    spoken_password: Regex,
    bearer: Regex,
    jwt: Regex,
    url_password: Regex,
    card: Regex,
    iban: Regex,
    ssn: Regex,
    long_token: Regex,
}

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| {
        let re = |p: &str| Regex::new(p).expect("built-in pattern is valid");
        Rules {
            private_key: re(r"-----BEGIN [A-Z0-9 ]{0,30}PRIVATE KEY(?: BLOCK)?-----"),
            api_key: re(concat!(
                r"\b(?:sk-[A-Za-z0-9_\-]{20,}|AKIA[0-9A-Z]{16}|ASIA[0-9A-Z]{16}",
                r"|gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{40,}",
                r"|xox[baprs]-[A-Za-z0-9\-]{10,}|AIza[0-9A-Za-z_\-]{35}",
                r"|glpat-[A-Za-z0-9_\-]{20,}|npm_[A-Za-z0-9]{30,}|hf_[A-Za-z0-9]{30,}",
                r"|gsk_[A-Za-z0-9]{30,}|pplx-[A-Za-z0-9]{30,}|[sr]k_live_[A-Za-z0-9]{20,}",
                r"|whsec_[A-Za-z0-9]{20,}|SG\.[A-Za-z0-9_\-]{20,}\.[A-Za-z0-9_\-]{20,})\b"
            )),
            // `api_key: value`, `secret = value`, `export TOKEN=value`.
            labelled_secret: re(
                r#"(?i)\b(?:api[_ \-]?key|secret|token|access[_ \-]?token|auth[_ \-]?token|refresh[_ \-]?token|client[_ \-]?secret|private[_ \-]?key|[a-z_]*(?:key|token|secret)[a-z_]*)\s*[:=]\s*["']?([^\s"',;]{8,})"#,
            ),
            labelled_password: re(
                r#"(?i)\b(?:password|passwort|passwd|pwd|kennwort|passphrase|pin)\s*[:=]\s*["']?([^\s"',;]{4,})"#,
            ),
            // "my password is hunter2", "Passwort ist Geheim#1"
            spoken_password: re(
                r#"(?i)\b(?:password|passwort|passwd|kennwort|passphrase)\s+(?:is|ist|lautet)\s+["']?([^\s"',;]{6,})"#,
            ),
            bearer: re(r"(?i)\bbearer\s+([A-Za-z0-9._~+/\-]{20,}=*)"),
            jwt: re(r"\beyJ[A-Za-z0-9_\-]{8,}\.eyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}"),
            url_password: re(r"(?i)\b[a-z][a-z0-9+.\-]*://[^\s/:@]+:([^\s/@]+)@"),
            card: re(r"\b\d(?:[ \-]?\d){12,18}\b"),
            iban: re(r"\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]{4}){2,7}(?: ?[A-Z0-9]{1,4})?\b"),
            ssn: re(r"\b(\d{3})-(\d{2})-(\d{4})\b"),
            long_token: re(r"\b[A-Za-z0-9+/_\-]{40,}={0,2}"),
        }
    })
}

fn luhn_ok(digits: &[u8]) -> bool {
    let mut sum = 0u32;
    for (i, d) in digits.iter().rev().enumerate() {
        let mut v = u32::from(*d);
        if i % 2 == 1 {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    sum.is_multiple_of(10)
}

fn iban_ok(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !(15..=34).contains(&compact.len()) {
        return false;
    }
    let rearranged = format!("{}{}", &compact[4..], &compact[..4]);
    let mut rem = 0u32;
    for c in rearranged.chars() {
        let Some(v) = c.to_digit(36) else {
            return false;
        };
        rem = if v >= 10 {
            (rem * 100 + v) % 97
        } else {
            (rem * 10 + v) % 97
        };
    }
    rem == 1
}

fn entropy(s: &str) -> f64 {
    let mut counts = [0u32; 256];
    let bytes = s.as_bytes();
    for b in bytes {
        counts[*b as usize] += 1;
    }
    let n = bytes.len() as f64;
    counts
        .iter()
        .filter(|c| **c > 0)
        .map(|c| {
            let p = f64::from(*c) / n;
            -p * p.log2()
        })
        .sum()
}

/// Values that look like prose or placeholders, not secrets.
fn placeholder(value: &str) -> bool {
    let v = value
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    v.starts_with("your")
        || v.starts_with("redacted")
        || v.contains("xxxx")
        || v.contains("****")
        || matches!(
            v.as_str(),
            "none" | "null" | "string" | "required" | "optional"
        )
}

/// All findings in `text`, sorted by position, overlaps merged.
pub fn scan(text: &str) -> Vec<Finding> {
    let r = rules();
    let mut out: Vec<Finding> = Vec::new();

    for m in r.private_key.find_iter(text) {
        // Redact from the header to the matching footer, or to the end.
        let end = text[m.end()..]
            .find("-----END ")
            .and_then(|i| {
                let from = m.end() + i;
                text[from..]
                    .find("-----\n")
                    .or(text[from..].rfind("-----"))
                    .map(|j| {
                        let tail = from + j + 5;
                        tail.min(text.len())
                    })
            })
            .unwrap_or(text.len());
        out.push(Finding {
            kind: SensitiveKind::PrivateKey,
            range: m.start()..end.max(m.end()),
        });
    }
    for m in r.api_key.find_iter(text) {
        out.push(Finding {
            kind: SensitiveKind::ApiKey,
            range: m.range(),
        });
    }
    for c in r.labelled_secret.captures_iter(text) {
        let v = c.get(1).expect("group 1 exists");
        if !placeholder(v.as_str()) {
            out.push(Finding {
                kind: SensitiveKind::ApiKey,
                range: v.range(),
            });
        }
    }
    for c in r.labelled_password.captures_iter(text) {
        let v = c.get(1).expect("group 1 exists");
        if !placeholder(v.as_str()) {
            out.push(Finding {
                kind: SensitiveKind::Password,
                range: v.range(),
            });
        }
    }
    for c in r.spoken_password.captures_iter(text) {
        let v = c.get(1).expect("group 1 exists");
        let s = v.as_str();
        // "password is required" is prose; a secret has a digit, a symbol or
        // mixed case.
        let looks_secret = s.chars().any(|ch| !ch.is_alphabetic())
            || (s.chars().any(char::is_uppercase) && s.chars().any(char::is_lowercase));
        if looks_secret && !placeholder(s) {
            out.push(Finding {
                kind: SensitiveKind::Password,
                range: v.range(),
            });
        }
    }
    for c in r.bearer.captures_iter(text) {
        let v = c.get(1).expect("group 1 exists");
        out.push(Finding {
            kind: SensitiveKind::BearerToken,
            range: v.range(),
        });
    }
    for m in r.jwt.find_iter(text) {
        out.push(Finding {
            kind: SensitiveKind::Jwt,
            range: m.range(),
        });
    }
    for c in r.url_password.captures_iter(text) {
        let v = c.get(1).expect("group 1 exists");
        out.push(Finding {
            kind: SensitiveKind::UrlPassword,
            range: v.range(),
        });
    }
    for m in r.card.find_iter(text) {
        let digits: Vec<u8> = m
            .as_str()
            .bytes()
            .filter(u8::is_ascii_digit)
            .map(|b| b - b'0')
            .collect();
        if (13..=19).contains(&digits.len()) && luhn_ok(&digits) {
            out.push(Finding {
                kind: SensitiveKind::CardNumber,
                range: m.range(),
            });
        }
    }
    for m in r.iban.find_iter(text) {
        if iban_ok(m.as_str()) {
            out.push(Finding {
                kind: SensitiveKind::Iban,
                range: m.range(),
            });
        }
    }
    for c in r.ssn.captures_iter(text) {
        let area: u32 = c[1].parse().unwrap_or(0);
        let group: u32 = c[2].parse().unwrap_or(0);
        let serial: u32 = c[3].parse().unwrap_or(0);
        if area != 0 && area != 666 && area < 900 && group != 0 && serial != 0 {
            let m = c.get(0).expect("whole match");
            out.push(Finding {
                kind: SensitiveKind::PersonalId,
                range: m.range(),
            });
        }
    }
    for m in r.long_token.find_iter(text) {
        let s = m.as_str();
        let has_digit = s.bytes().any(|b| b.is_ascii_digit());
        let has_alpha = s.bytes().any(|b| b.is_ascii_alphabetic());
        let hex_only = s.bytes().all(|b| b.is_ascii_hexdigit());
        if has_digit && has_alpha && !hex_only && entropy(s) >= 4.2 {
            out.push(Finding {
                kind: SensitiveKind::ApiKey,
                range: m.range(),
            });
        }
    }
    merge(out)
}

fn merge(mut findings: Vec<Finding>) -> Vec<Finding> {
    findings.sort_by_key(|f| (f.range.start, std::cmp::Reverse(f.range.end)));
    let mut out: Vec<Finding> = Vec::with_capacity(findings.len());
    for f in findings {
        match out.last_mut() {
            Some(last) if f.range.start < last.range.end => {
                if f.range.end > last.range.end {
                    last.range.end = f.range.end;
                }
            }
            _ => out.push(f),
        }
    }
    out
}

/// The distinct kinds found, in a stable order.
pub fn kinds(findings: &[Finding]) -> Vec<SensitiveKind> {
    findings
        .iter()
        .map(|f| f.kind)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// `text` with every finding replaced by `[redacted: <kind>]`.
pub fn redact(text: &str, findings: &[Finding]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for f in findings {
        if f.range.start < pos || f.range.end > text.len() {
            continue;
        }
        out.push_str(&text[pos..f.range.start]);
        out.push_str("[redacted: ");
        out.push_str(f.kind.name());
        out.push(']');
        pos = f.range.end;
    }
    out.push_str(&text[pos..]);
    out
}

/// Convenience: the kinds found in `text` (empty when it is clean).
pub fn detect(text: &str) -> Vec<SensitiveKind> {
    kinds(&scan(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has(text: &str, kind: SensitiveKind) -> bool {
        detect(text).contains(&kind)
    }

    #[test]
    fn finds_well_known_credentials() {
        assert!(has(
            concat!("key sk", "-proj-abcdefghijklmnopqrstuvwx"),
            SensitiveKind::ApiKey
        ));
        assert!(has(
            concat!("AK", "IAABCDEFGHIJKLMNOP"),
            SensitiveKind::ApiKey
        ));
        assert!(has(
            concat!("gh", "p_abcdefghijklmnopqrstuvwxyz0123456789"),
            SensitiveKind::ApiKey
        ));
        assert!(has("api_key: abcd1234efgh5678", SensitiveKind::ApiKey));
        assert!(has(
            "export OPENAI_API_KEY=abcd1234efgh5678",
            SensitiveKind::ApiKey
        ));
        assert!(has("password: hunter22", SensitiveKind::Password));
        assert!(has("Mein Passwort ist Geheim#1", SensitiveKind::Password));
        assert!(has("my password is hunter2xyz", SensitiveKind::Password));
        assert!(has(
            "Authorization: Bearer abcdefghijklmnopqrstuvwxyz012345",
            SensitiveKind::BearerToken
        ));
        assert!(has(
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dBjftJeZ4CVPmB92K27uhbUJU1p1r_wW1gFWFOEjXk",
            SensitiveKind::Jwt
        ));
        assert!(has(
            "postgres://bob:s3cret@db.local/x",
            SensitiveKind::UrlPassword
        ));
        assert!(has(
            "-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----",
            SensitiveKind::PrivateKey
        ));
    }

    #[test]
    fn finds_cards_ibans_and_ids_only_when_checksums_match() {
        assert!(has("card 4111 1111 1111 1111", SensitiveKind::CardNumber));
        assert!(!has("order 4111 1111 1111 1112", SensitiveKind::CardNumber));
        assert!(has("DE89 3704 0044 0532 0130 00", SensitiveKind::Iban));
        assert!(!has("DE89 3704 0044 0532 0130 01", SensitiveKind::Iban));
        assert!(has("ssn 123-45-6789", SensitiveKind::PersonalId));
        assert!(!has("000-12-3456", SensitiveKind::PersonalId));
    }

    #[test]
    fn ordinary_text_is_clean() {
        for text in [
            "I prefer dark mode and the Vim keybindings.",
            "The password field must be at least 8 characters.",
            "Password is required.",
            "token: string",
            "api_key: YOUR_API_KEY",
            "Meeting on 2026-01-15 at 10:30 with Anna.",
            "sha256 5d41402abc4b2a76b9719d911017c592",
            "Call me at +43 660 1234567 or mail anna@example.org",
        ] {
            assert!(detect(text).is_empty(), "false positive: {text}");
        }
    }

    #[test]
    fn redaction_replaces_values_and_keeps_context() {
        let text = "use password: hunter22 for the router";
        let f = scan(text);
        assert_eq!(
            redact(text, &f),
            "use password: [redacted: password] for the router"
        );
        assert!(detect(&redact(text, &f)).is_empty());
    }

    #[test]
    fn findings_do_not_copy_the_value() {
        let f = scan("secret = abcdefgh12345678");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].range, 9..25);
    }

    #[test]
    fn long_high_entropy_tokens_are_found_but_hashes_and_words_are_not() {
        let token = "q8Zk3Lm9Xp2Vb7Nc5Jd1Hs4Gf6Tw0Ry8Eu3Io5Pa7Sx2Cz9";
        assert!(has(token, SensitiveKind::ApiKey));
        let hex = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        assert!(!has(hex, SensitiveKind::ApiKey));
        assert!(!has(&"a".repeat(60), SensitiveKind::ApiKey));
    }

    #[test]
    fn adversarial_input_is_fast() {
        let text = "1 ".repeat(50_000) + &"A".repeat(50_000);
        let start = std::time::Instant::now();
        let _ = scan(&text);
        assert!(start.elapsed().as_secs() < 5);
    }
}
