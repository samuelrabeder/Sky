//! Secret redaction for requests that leave the machine (ADR 0006).
//!
//! The `chat` command runs [`apply_for_provider`] before a request reaches a
//! provider whose kind is [`ProviderKind::Remote`]. Matches are replaced with
//! `[redacted: <kind>]`; the local conversation is never changed. The log
//! writer ([`crate::logging`]) applies the same rules to every log line
//! through [`redact_text`].
//!
//! Detected kinds (see [`Kind`]):
//! - `privateKey`: PEM/PGP private key blocks (also an unterminated block
//!   whose base64 body, or legacy `Proc-Type:`/`DEK-Info:` headers, follow the
//!   header);
//! - `apiKey`: well-known token formats with a fixed prefix and a minimum
//!   length (`sk-`, `AKIA…`, `ghp_`, `gsk_`, `npm_`, `pplx-`, `whsec_`,
//!   `SG.`, Slack and Discord webhook URLs, …),
//!   and the value of `api_key`, `secret`, `token`, `client_secret`,
//!   `access_token`, `refresh_token`, `AccountKey`, `SharedAccessKey` lines and
//!   `export NAME=value` lines
//!   whose name contains KEY, TOKEN, SECRET or PASSWORD;
//! - `bearerToken`: the token of `Authorization: Bearer …` / `Bearer …`;
//! - `jwt`: JSON web tokens (`eyJ….eyJ….signature`);
//! - `urlPassword`: the password in `scheme://user:PASSWORD@host` (the user
//!   name and host stay);
//! - `cardNumber`: 13 to 19 digits that pass the Luhn check and look like a
//!   payment card (see [`card_spans`]);
//! - `password`: the value of `password`, `passwort`, `passwd`, `pwd` lines,
//!   and the credentials of an `Authorization: Basic …` header.
//!
//! # Rule for `key: value` lines
//!
//! The label may follow whitespace, a comma, `;`, `{`, `&` or `(` (so
//! `user=bob password=hunter2` works). A quoted value is replaced whole. An
//! unquoted value is a *single token* (it ends at whitespace, `,`, `;`, `&`,
//! a quote, `)`, `}` or `]`) and is replaced only when it looks like a secret rather than
//! prose, a type or a reference: it must be at least 8 characters long, or
//! contain a digit or a symbol. Labels `secret`, `token` and their variants
//! (`client_secret`, `access_token`, …) are weaker evidence than `password`
//! and need 8 characters or more. Bare type names (`str`, `string`, `int`,
//! `bool`, `Optional[…]`, `null`, …), references (`$VAR`, `<your-key>`,
//! `YOUR_API_KEY`, `process.env…`, `os.environ…`) and masks (`*****`) are
//! kept, as is a value that is exactly a `[redacted: …]` placeholder.
//!
//! This reduces risk, it does not remove it: one-time codes, names, addresses
//! and secrets in unknown formats are not detected, and a password that
//! contains whitespace or one of `,;&'")}]` is only replaced up to that
//! character.

use std::borrow::Cow;
use std::sync::OnceLock;

use regex::{Captures, Regex};
use sky_providers::{ChatEvent, ChatRequest, ProviderKind};

/// What was removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    ApiKey,
    BearerToken,
    CardNumber,
    Jwt,
    Password,
    PrivateKey,
    UrlPassword,
}

impl Kind {
    /// Name used in the placeholder and in [`ChatEvent::Redacted::kinds`].
    pub fn name(self) -> &'static str {
        match self {
            Kind::PrivateKey => "privateKey",
            Kind::ApiKey => "apiKey",
            Kind::BearerToken => "bearerToken",
            Kind::CardNumber => "cardNumber",
            Kind::Jwt => "jwt",
            Kind::Password => "password",
            Kind::UrlPassword => "urlPassword",
        }
    }

    fn placeholder(self) -> String {
        format!("[redacted: {}]", self.name())
    }
}

/// Outcome of redacting a set of messages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Redaction {
    /// Number of values replaced.
    pub count: u32,
    /// Sorted, unique kind names.
    pub kinds: Vec<String>,
}

impl Redaction {
    /// The event announcing the redaction, or `None` when nothing was
    /// replaced.
    pub fn into_event(self) -> Option<ChatEvent> {
        (self.count > 0).then_some(ChatEvent::Redacted {
            count: self.count,
            kinds: self.kinds,
        })
    }
}

#[derive(Default)]
struct Found(Vec<Kind>);

impl Found {
    fn add(&mut self, kind: Kind) {
        self.0.push(kind);
    }

    fn finish(self) -> Redaction {
        let count = u32::try_from(self.0.len()).unwrap_or(u32::MAX);
        let mut kinds: Vec<&'static str> = self.0.into_iter().map(Kind::name).collect();
        kinds.sort_unstable();
        kinds.dedup();
        Redaction {
            count,
            kinds: kinds.into_iter().map(str::to_owned).collect(),
        }
    }
}

/// Redacts every message of `request` in place when `kind` is
/// [`ProviderKind::Remote`]; local providers get the text unchanged. Returns
/// the event to send before anything else, if values were removed.
///
/// Only message text is scanned. Image attachments are passed through
/// untouched (they are user-chosen files; the UI warns before they leave).
///
/// This is CPU work proportional to the request size; async callers run it
/// through [`tauri::async_runtime::spawn_blocking`].
pub fn apply_for_provider(kind: ProviderKind, request: &mut ChatRequest) -> Option<ChatEvent> {
    if kind != ProviderKind::Remote {
        return None;
    }
    let mut found = Found::default();
    for message in &mut request.messages {
        if let Cow::Owned(redacted) = redact_into(&message.content, &mut found) {
            message.content = redacted;
        }
        if let Some(reasoning) = &mut message.reasoning {
            if let Cow::Owned(redacted) = redact_into(reasoning, &mut found) {
                *reasoning = redacted;
            }
        }
        // Tool-call arguments replay model output that may quote the user's
        // secrets; every string inside them gets the same rules.
        for call in &mut message.tool_calls {
            redact_json(&mut call.arguments, &mut found);
        }
    }
    found.finish().into_event()
}

/// Redacts every string (keys excluded) inside a JSON value in place.
/// Nesting is bounded by request validation (`MAX_JSON_DEPTH`).
fn redact_json(value: &mut serde_json::Value, found: &mut Found) {
    match value {
        serde_json::Value::String(text) => {
            if let Cow::Owned(redacted) = redact_into(text, found) {
                *text = redacted;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                redact_json(item, found);
            }
        }
        serde_json::Value::Object(map) => {
            for (_, item) in map.iter_mut() {
                redact_json(item, found);
            }
        }
        _ => {}
    }
}

/// Redacts one piece of text with the same rules, without counting what was
/// found. The log writer runs every formatted line through this, so secrets
/// never reach a log file or the terminal.
pub fn redact_text(text: &str) -> Cow<'_, str> {
    redact_into(text, &mut Found::default())
}

/// Feeds `cur` through `f`, keeping the borrowed text when `f` changed
/// nothing (so clean messages are never copied).
fn then<'a>(cur: Cow<'a, str>, f: impl FnOnce(&str) -> Cow<'_, str>) -> Cow<'a, str> {
    let next = match f(&cur) {
        Cow::Borrowed(_) => None,
        Cow::Owned(s) => Some(s),
    };
    next.map_or(cur, Cow::Owned)
}

fn redact_into<'a>(text: &'a str, found: &mut Found) -> Cow<'a, str> {
    let rules = rules();
    let out = Cow::Borrowed(text);
    let out = then(out, |t| replace_private_keys(rules, t, found));
    let out = then(out, |t| replace_tokens(rules, t, found));
    let out = then(out, |t| {
        replace_group(&rules.jwt, t, "tok", Kind::Jwt, found, |_| true)
    });
    let out = then(out, |t| {
        replace_group(
            &rules.bearer,
            t,
            "tok",
            Kind::BearerToken,
            found,
            looks_like_bearer_token,
        )
    });
    let out = then(out, |t| {
        replace_group(&rules.basic_auth, t, "tok", Kind::Password, found, |_| true)
    });
    let out = then(out, |t| {
        replace_group(
            &rules.url_password,
            t,
            "pw",
            Kind::UrlPassword,
            found,
            |pw| !is_reference(pw),
        )
    });
    let out = then(out, |t| replace_cards(rules, t, found));
    let out = then(out, |t| replace_secret_lines(rules, t, found));
    then(out, |t| replace_exports(rules, t, found))
}

struct TokenRule {
    regex: Regex,
    /// The token must contain a digit; keeps hyphenated words such as
    /// `sk-learn-style-names-like-this` from matching.
    needs_digit: bool,
}

struct Rules {
    key_block: Regex,
    key_unterminated: Regex,
    tokens: Vec<TokenRule>,
    jwt: Regex,
    bearer: Regex,
    basic_auth: Regex,
    url_password: Regex,
    digit_run: Regex,
    secret_line: Regex,
    export_line: Regex,
}

/// A value after `key:` / `key=`: a quoted string, a `[redacted: …]`
/// placeholder (possibly followed by more characters), or a single token.
const VALUE: &str =
    r#""[^"\r\n]*"|'[^'\r\n]*'|\[redacted: [A-Za-z]+\][^\s,;&'")}\]]*|[^\s,;&'")}\]]*"#;

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| {
        let re = |p: &str| Regex::new(p).expect("redaction pattern is valid");
        // A token must not continue an identifier on its left (`disk-…`),
        // but `_`, `=`, `:` and quotes in front of it are fine
        // (`key_sk-…`, `KEY=sk-…`).
        let token = |p: &str, needs_digit| TokenRule {
            regex: re(&format!("(?P<pre>^|[^A-Za-z0-9])(?P<tok>{p})")),
            needs_digit,
        };
        const KEY_LABEL: &str = r"(?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?";
        // One body line: base64, or a legacy encryption header.
        const KEY_LINE: &str =
            r"(?:[A-Za-z0-9+/=]{16,}|(?:Proc-Type|DEK-Info):[^\r\n]*)";
        Rules {
            key_block: re(&format!(
                r"(?s)-----BEGIN {KEY_LABEL}-----.*?-----END {KEY_LABEL}-----"
            )),
            // A header followed by at least one base64-looking line (or
            // legacy `Proc-Type:`/`DEK-Info:` header, with optional blank
            // lines between): a block whose end marker was cut off. A short
            // last line (the tail of a base64 body) is included when it
            // ends the text.
            key_unterminated: re(&format!(
                r"-----BEGIN {KEY_LABEL}-----(?:(?:[ \t]*\r?\n)+[ \t]*{KEY_LINE}[ \t]*)+(?:[ \t]*\r?\n[A-Za-z0-9+/=]{{1,15}}[ \t]*\z)?"
            )),
            tokens: vec![
                // Anthropic first; it also starts with `sk-`.
                token(r"sk-ant-[A-Za-z0-9_\-]{20,}", false),
                // OpenAI style, including `sk-proj-…` and `sk-svcacct-…`.
                token(r"sk-[A-Za-z0-9_\-]{20,}", true),
                token(r"(?:AKIA|ASIA)[A-Z0-9]{16}\b", false),
                token(r"gh[pousr]_[A-Za-z0-9]{36,}", false),
                token(r"github_pat_[A-Za-z0-9_]{36,}", false),
                token(r"xox[bpasr]-[A-Za-z0-9\-]{10,}", false),
                token(r"AIza[0-9A-Za-z_\-]{35,}", false),
                token(r"glpat-[A-Za-z0-9_\-]{20,}", false),
                token(r"[sr]k_(?:live|test)_[A-Za-z0-9]{16,}", false),
                token(r"hf_[A-Za-z0-9]{34,}", false),
                token(r"gsk_[A-Za-z0-9]{20,}", false),
                token(r"npm_[A-Za-z0-9]{36,}", false),
                token(r"pplx-[A-Za-z0-9]{32,}", false),
                token(r"whsec_[A-Za-z0-9+/=]{20,}", false),
                // SendGrid.
                token(r"SG\.[A-Za-z0-9_\-]{16,}\.[A-Za-z0-9_\-]{16,}", false),
                // Webhook URLs carry their secret in the path; the whole URL
                // is the credential.
                token(
                    r"https://hooks\.slack\.com/services/T[A-Za-z0-9]+/B[A-Za-z0-9]+/[A-Za-z0-9]{20,}",
                    false,
                ),
                token(
                    r"https://(?:ptb\.|canary\.)?discord(?:app)?\.com/api/webhooks/[0-9]+/[A-Za-z0-9_\-]{30,}",
                    false,
                ),
            ],
            jwt: re(
                r"(?P<pre>^|[^A-Za-z0-9])(?P<tok>eyJ[A-Za-z0-9_\-]{8,}\.eyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{10,})",
            ),
            bearer: re(
                r"(?i)(?P<pre>^|[^A-Za-z0-9])bearer[ \t]+(?P<tok>[A-Za-z0-9._~+/\-]{20,}={0,2})",
            ),
            // Only in a header, so prose such as "basic understanding" is
            // never touched.
            basic_auth: re(
                r"(?i)(?P<pre>authorization[ \t]*:[ \t]*)basic[ \t]+(?P<tok>[A-Za-z0-9+/]{8,}={0,2})",
            ),
            url_password: re(
                r"(?P<head>[A-Za-z][A-Za-z0-9+.\-]*://[^\s/:@]+:)(?P<pw>[^\s/@]+)@",
            ),
            digit_run: re(r"[0-9]+(?:(?:[ \t]{1,2}|[-.])[0-9]+)*"),
            secret_line: re(&format!(
                concat!(
                    r#"(?im)(?P<pre>^|[\s,;{{&(])(?P<lead>[ \t"'`*>-]*)"#,
                    r"(?P<key>[A-Za-z0-9_.\-]*(?:password|passwort|passwd|pwd|api[_-]?key|apikey|accountkey|sharedaccesskey|secret|token))",
                    r#"(?P<sep>["'`]?[ \t]*[:=][ \t]*)"#,
                    r"(?P<val>{value})",
                ),
                value = VALUE
            )),
            export_line: re(&format!(
                concat!(
                    r"(?im)(?P<pre>^|[\s;&(|])export[ \t]+(?P<name>[A-Za-z_][A-Za-z0-9_]*)=",
                    r"(?P<val>{value})",
                ),
                value = VALUE
            )),
        }
    })
}

fn replace_private_keys<'a>(rules: &Rules, text: &'a str, found: &mut Found) -> Cow<'a, str> {
    let placeholder = Kind::PrivateKey.placeholder();
    let mut count = 0;
    let out = rules.key_block.replace_all(text, |_: &Captures| {
        count += 1;
        placeholder.clone()
    });
    let out = match rules.key_unterminated.replace_all(&out, |_: &Captures| {
        count += 1;
        placeholder.clone()
    }) {
        Cow::Borrowed(_) => out,
        Cow::Owned(s) => Cow::Owned(s),
    };
    for _ in 0..count {
        found.add(Kind::PrivateKey);
    }
    out
}

/// Replaces regex group `group` of every match with the placeholder of
/// `kind` when `accept` approves its text; the rest of the match is kept.
fn replace_group<'a>(
    regex: &Regex,
    text: &'a str,
    group: &str,
    kind: Kind,
    found: &mut Found,
    accept: impl Fn(&str) -> bool,
) -> Cow<'a, str> {
    let placeholder = kind.placeholder();
    regex.replace_all(text, |caps: &Captures| {
        let whole = caps.get(0).expect("group 0 always exists");
        let target = caps.name(group).expect("group exists in the pattern");
        if !accept(target.as_str()) {
            return whole.as_str().to_owned();
        }
        found.add(kind);
        let head = &whole.as_str()[..target.start() - whole.start()];
        let tail = &whole.as_str()[target.end() - whole.start()..];
        format!("{head}{placeholder}{tail}")
    })
}

fn replace_tokens<'a>(rules: &Rules, text: &'a str, found: &mut Found) -> Cow<'a, str> {
    let mut out = Cow::Borrowed(text);
    for rule in &rules.tokens {
        out = then(out, |t| {
            replace_group(&rule.regex, t, "tok", Kind::ApiKey, found, |token| {
                !rule.needs_digit || token.bytes().any(|b| b.is_ascii_digit())
            })
        });
    }
    out
}

/// A bearer token is long and random: it contains a digit or both letter
/// cases. Keeps `Bearer authentication-scheme` style prose.
fn looks_like_bearer_token(token: &str) -> bool {
    token.bytes().any(|b| b.is_ascii_digit())
        || (token.bytes().any(|b| b.is_ascii_uppercase())
            && token.bytes().any(|b| b.is_ascii_lowercase()))
}

fn replace_cards<'a>(rules: &Rules, text: &'a str, found: &mut Found) -> Cow<'a, str> {
    let placeholder = Kind::CardNumber.placeholder();
    let mut out: Option<String> = None;
    let mut last = 0;
    for run in rules.digit_run.find_iter(text) {
        if run.len() < MIN_CARD_DIGITS || !is_isolated(text, run.start(), run.end()) {
            continue;
        }
        for (start, end) in card_spans(run.as_str()) {
            let out = out.get_or_insert_with(|| String::with_capacity(text.len()));
            out.push_str(&text[last..run.start() + start]);
            out.push_str(&placeholder);
            last = run.start() + end;
            found.add(Kind::CardNumber);
        }
    }
    match out {
        Some(mut out) => {
            out.push_str(&text[last..]);
            Cow::Owned(out)
        }
        None => Cow::Borrowed(text),
    }
}

/// A digit run that touches a letter, an underscore or a decimal fraction is
/// part of an identifier, hash or number, not a card number.
fn is_isolated(text: &str, start: usize, end: usize) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut before = text[..start].chars().rev();
    let mut after = text[end..].chars();
    match (before.next(), before.next()) {
        (Some(c), _) if word(c) => return false,
        (Some('.'), Some(d)) if d.is_ascii_digit() => return false,
        _ => {}
    }
    match (after.next(), after.next()) {
        (Some(c), _) if word(c) => return false,
        (Some('.'), Some(d)) if d.is_ascii_digit() => return false,
        _ => {}
    }
    true
}

/// One group of digits in a digit run and the separator that follows it
/// (`sep_end == end` for the last group).
#[derive(Clone, Copy)]
struct Group {
    start: usize,
    end: usize,
    sep_end: usize,
}

impl Group {
    fn at(run: &[u8], start: usize) -> Group {
        let mut end = start;
        while end < run.len() && run[end].is_ascii_digit() {
            end += 1;
        }
        let mut sep_end = end;
        while sep_end < run.len() && !run[sep_end].is_ascii_digit() {
            sep_end += 1;
        }
        Group {
            start,
            end,
            sep_end,
        }
    }

    fn len(self) -> usize {
        self.end - self.start
    }
}

/// Byte ranges inside `run` (digit groups joined by `-`, `.` or one or two
/// spaces/tabs) that are card numbers.
///
/// A window of groups must use one kind of separator, must not be glued to
/// further digits by a `.` (a decimal fraction), and, when it has several
/// groups, every group has at least three digits (`4111 1111 1111 1111`,
/// `3782 822463 10005`); this keeps lists of small numbers out.
///
/// To keep the scan linear (also for megabytes of `1 1 1 …`) a window whose
/// first digit is 0, 1, 7 or 8 (not used by payment networks) is rejected
/// before anything else is looked at, and no allocation happens per window.
/// The first-digit filter means 8-digit-prefixed or 1-prefixed numbers
/// (e.g. UnionPay-style or unusual test numbers) are not detected.
fn card_spans(run: &str) -> Vec<(usize, usize)> {
    let bytes = run.as_bytes();
    let mut spans = Vec::new();
    let mut first = Group::at(bytes, 0);
    let mut prev_sep: &[u8] = b"";
    loop {
        let mut next_first = first;
        if !matches!(bytes[first.start], b'0' | b'1' | b'7' | b'8') && prev_sep != b"." {
            if let Some(last) = best_window(bytes, first) {
                spans.push((first.start, last.end));
                next_first = last;
            }
        }
        if next_first.sep_end >= bytes.len() {
            break;
        }
        prev_sep = &bytes[next_first.end..next_first.sep_end];
        first = Group::at(bytes, next_first.sep_end);
    }
    spans
}

/// The longest card-number window starting at group `first`, as its last
/// group.
fn best_window(bytes: &[u8], first: Group) -> Option<Group> {
    let mut best = None;
    let mut digits = 0;
    let mut inner_sep: Option<&[u8]> = None;
    let mut cur = first;
    let mut idx = 0;
    loop {
        digits += cur.len();
        if digits > MAX_CARD_DIGITS || (idx > 0 && (cur.len() < 3 || first.len() < 3)) {
            break;
        }
        let sep_after = &bytes[cur.end..cur.sep_end];
        if digits >= MIN_CARD_DIGITS
            && sep_after != b"."
            && looks_like_card_bytes(&bytes[first.start..cur.end])
        {
            best = Some(cur);
        }
        if cur.sep_end >= bytes.len() {
            break;
        }
        match inner_sep {
            None => inner_sep = Some(sep_after),
            Some(sep) if sep != sep_after => break,
            Some(_) => {}
        }
        cur = Group::at(bytes, cur.sep_end);
        idx += 1;
    }
    best
}

const MIN_CARD_DIGITS: usize = 13;
const MAX_CARD_DIGITS: usize = 19;

/// Luhn-valid and plausible as a payment card. Numbers whose first digit is
/// 0, 1, 7 or 8 (not used by payment networks) or that start with 978/979
/// (ISBN-13) are rejected; this removes most chance matches such as
/// millisecond timestamps. Separators in `text` are ignored.
#[cfg(test)]
fn looks_like_card(text: &str) -> bool {
    looks_like_card_bytes(text.as_bytes())
}

fn looks_like_card_bytes(text: &[u8]) -> bool {
    let digits = || text.iter().copied().filter(u8::is_ascii_digit);
    let count = digits().count();
    if !(MIN_CARD_DIGITS..=MAX_CARD_DIGITS).contains(&count) {
        return false;
    }
    let mut lead = digits();
    let (d0, d1, d2) = (lead.next(), lead.next(), lead.next());
    if matches!(d0, Some(b'0' | b'1' | b'7' | b'8'))
        || (d0 == Some(b'9') && d1 == Some(b'7') && matches!(d2, Some(b'8' | b'9')))
    {
        return false;
    }
    if digits().all(|d| Some(d) == d0) {
        return false;
    }
    // Luhn, from the right, without collecting the digits.
    let sum: u32 = text
        .iter()
        .rev()
        .copied()
        .filter(u8::is_ascii_digit)
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0');
            if i % 2 == 1 {
                let doubled = d * 2;
                if doubled > 9 {
                    doubled - 9
                } else {
                    doubled
                }
            } else {
                d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

const TYPE_NAMES: &[&str] = &[
    "str",
    "string",
    "int",
    "integer",
    "bool",
    "boolean",
    "any",
    "none",
    "null",
    "nil",
    "undefined",
    "number",
    "float",
    "double",
    "char",
    "bytes",
    "object",
    "unknown",
    "void",
    "secretstr",
    "secretstring",
    "password",
    "passwd",
    "passwort",
    "secret",
    "token",
    "apikey",
    "api_key",
];

/// A bare type name, a type annotation such as `Optional[str]`, or a
/// placeholder word, not a value: `password: str`, `token: null`.
fn is_type_name(value: &str) -> bool {
    let v = value.trim_start_matches(['&', '*']).to_ascii_lowercase();
    TYPE_NAMES.contains(&v.as_str()) || v.starts_with("optional[") || v.starts_with("option<")
}

/// A reference to a secret rather than the secret: `$VAR`, `${VAR}`,
/// `<your-key>`, `{{ key }}`, `%s`, `YOUR_API_KEY`, `process.env.KEY`,
/// `os.environ[…]`, a mask such as `*****`.
fn is_reference(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    value.starts_with(['$', '<', '%', '{'])
        || (value.contains('_') && value.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'))
        || [
            "process.env",
            "os.environ",
            "os.getenv",
            "getenv",
            "getpass",
            "env.",
            "self.",
            "this.",
        ]
        .iter()
        .any(|p| lower.starts_with(p))
        || value
            .chars()
            .next()
            .is_some_and(|c| "*xX.•#-_".contains(c) && value.chars().all(|d| d == c))
}

/// Whether the unquoted `token` is worth redacting: see the module docs.
fn looks_like_secret(token: &str, weak_label: bool) -> bool {
    if is_type_name(token) || is_reference(token) {
        return false;
    }
    let long = token.chars().count() >= 8;
    if weak_label {
        return long;
    }
    long || token.chars().any(|c| !c.is_alphabetic())
}

/// `[redacted: <kind>]` exactly, nothing before or after.
fn is_placeholder(value: &str) -> bool {
    [
        Kind::ApiKey,
        Kind::BearerToken,
        Kind::CardNumber,
        Kind::Jwt,
        Kind::Password,
        Kind::PrivateKey,
        Kind::UrlPassword,
    ]
    .iter()
    .any(|k| value == k.placeholder())
}

/// Decides what to do with the value of an assignment: `None` keeps it,
/// `Some(quote)` replaces it (re-quoted with `quote` if it was quoted).
fn secret_value(val: &str, weak_label: bool) -> Option<Option<char>> {
    if val.is_empty() || is_placeholder(val) {
        return None;
    }
    if let Some(q @ ('"' | '\'')) = val.chars().next() {
        if val.len() >= 2 && val.ends_with(q) {
            let inner = &val[1..val.len() - 1];
            let keep = inner.is_empty()
                || is_placeholder(inner)
                || (weak_label && inner.chars().count() < 8);
            return (!keep).then_some(Some(q));
        }
    }
    // A placeholder followed by more characters is not a placeholder.
    (val.starts_with("[redacted:") || looks_like_secret(val, weak_label)).then_some(None)
}

/// Replaces the `val` group of each match for which `classify` returns the
/// kind and whether the label is weak evidence.
fn replace_assignments<'a>(
    regex: &Regex,
    text: &'a str,
    found: &mut Found,
    classify: impl Fn(&Captures) -> Option<(Kind, bool)>,
) -> Cow<'a, str> {
    regex.replace_all(text, |caps: &Captures| {
        let whole = caps.get(0).expect("group 0 always exists");
        let val = caps.name("val").expect("pattern has a val group");
        let keep = || whole.as_str().to_owned();
        let Some((kind, weak)) = classify(caps) else {
            return keep();
        };
        let Some(quote) = secret_value(val.as_str(), weak) else {
            return keep();
        };
        found.add(kind);
        let value = match quote {
            Some(q) => format!("{q}{}{q}", kind.placeholder()),
            None => kind.placeholder(),
        };
        format!("{}{value}", &whole.as_str()[..val.start() - whole.start()])
    })
}

fn replace_secret_lines<'a>(rules: &Rules, text: &'a str, found: &mut Found) -> Cow<'a, str> {
    replace_assignments(&rules.secret_line, text, found, |caps| {
        let key = caps["key"].to_ascii_lowercase();
        let password = ["password", "passwort", "passwd", "pwd"]
            .iter()
            .any(|k| key.contains(k));
        let api = key.contains("api");
        let kind = if password && !api {
            Kind::Password
        } else {
            Kind::ApiKey
        };
        // `secret` and `token` labels (also `client_secret`, …) are weaker
        // evidence than `password` or `api_key`.
        Some((kind, !(password || api)))
    })
}

/// `export NAME=value` where NAME contains KEY, TOKEN, SECRET or PASSWORD.
fn replace_exports<'a>(rules: &Rules, text: &'a str, found: &mut Found) -> Cow<'a, str> {
    replace_assignments(&rules.export_line, text, found, |caps| {
        let name = caps["name"].to_ascii_lowercase();
        if !["key", "token", "secret", "password", "passwd"]
            .iter()
            .any(|k| name.contains(k))
        {
            return None;
        }
        let kind = if name.contains("pass") {
            Kind::Password
        } else {
            Kind::ApiKey
        };
        Some((kind, false))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_providers::{ChatMessage, Role};

    /// Redacts one text. Returns the result and what was removed.
    fn redact_text(text: &str) -> (String, Redaction) {
        let mut found = Found::default();
        let out = redact_into(text, &mut found).into_owned();
        (out, found.finish())
    }

    fn unchanged(text: &str) {
        let (out, r) = redact_text(text);
        assert_eq!(out, text, "text changed");
        assert_eq!(r, Redaction::default(), "{text}");
    }

    // ----- private keys -----

    #[test]
    fn private_key_blocks_are_removed_entirely() {
        let pem = "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA1234567890abcdef\nZm9vYmFy+/==\n-----END RSA PRIVATE KEY-----";
        let (out, r) = redact_text(&format!("key:\n{pem}\nthanks"));
        assert_eq!(out, "key:\n[redacted: privateKey]\nthanks");
        assert_eq!(r.count, 1);
        assert_eq!(r.kinds, ["privateKey"]);
        for label in [
            "PRIVATE KEY",
            "ENCRYPTED PRIVATE KEY",
            "EC PRIVATE KEY",
            "OPENSSH PRIVATE KEY",
            "PGP PRIVATE KEY BLOCK",
        ] {
            let block = format!("-----BEGIN {label}-----\nabcd\n-----END {label}-----");
            assert_eq!(redact_text(&block).0, "[redacted: privateKey]", "{label}");
        }
    }

    #[test]
    fn two_blocks_count_twice_and_crlf_works() {
        let one = "-----BEGIN PRIVATE KEY-----\r\nAAAA\r\n-----END PRIVATE KEY-----";
        let (out, r) = redact_text(&format!("{one}\r\nand\r\n{one}"));
        assert_eq!(
            out,
            "[redacted: privateKey]\r\nand\r\n[redacted: privateKey]"
        );
        assert_eq!(r.count, 2);
        assert_eq!(r.kinds, ["privateKey"]);
    }

    #[test]
    fn unterminated_block_with_body_is_removed_but_prose_about_headers_is_kept() {
        let cut =
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU\nQyNTUxOQAAACD";
        assert_eq!(redact_text(cut).0, "[redacted: privateKey]");
        unchanged("A PEM file starts with -----BEGIN PRIVATE KEY----- and ends with a footer.");
        unchanged("-----BEGIN CERTIFICATE-----\nMIIDdzCCAl+gAwIBAgIEAgAAuTANBgkqhkiG9w0BAQUFADBa\n-----END CERTIFICATE-----");
        unchanged("-----BEGIN PUBLIC KEY-----\nMFwwDQYJKoZIhvcNAQEBBQADSwAwSAJBAL\n-----END PUBLIC KEY-----");
    }

    // ----- tokens -----

    #[test]
    fn prefixed_tokens_are_removed() {
        let cases: &[&str] = &[
            "sk-abcdefghij0123456789ABCDEFGH",
            concat!("sk", "-proj-Ab3dEfGhIjKlMnOpQrSt_uvWxYz-0123456789"),
            concat!("sk", "-ant-api03-AbCdEfGhIjKlMnOpQrStUvWx_yz-0123"),
            concat!("AK", "IAIOSFODNN7EXAMPLE"),
            concat!("AS", "IAIOSFODNN7EXAMPLE"),
            concat!("gh", "p_0123456789abcdefghijklmnopqrstuvwxyz"),
            concat!("gh", "o_0123456789abcdefghijklmnopqrstuvwxyz"),
            concat!(
                "gi",
                "thub_pat_11ABCDEFG0123456789_abcdefghijklmnopqrstuvwxyz"
            ),
            concat!("xo", "xb-123456789012-abcdefghijkl"),
            concat!("xo", "xp-123456789012-123456789012-abcdef"),
            concat!("AI", "zaSyA-0123456789abcdefghijklmnopqrstuv"),
            concat!("gl", "pat-abcdefghij0123456789"),
            concat!("sk", "_live_0123456789abcdefABCDEF"),
            concat!("hf", "_abcdefghijklmnopqrstuvwxyzABCDEFGH"),
        ];
        for token in cases {
            let (out, r) = redact_text(&format!("use {token} here"));
            assert_eq!(out, "use [redacted: apiKey] here", "{token}");
            assert_eq!(r.count, 1, "{token}");
            assert_eq!(r.kinds, ["apiKey"], "{token}");
        }
    }

    #[test]
    fn tokens_in_assignments_and_json_are_removed() {
        let (out, r) = redact_text(concat!(
            "OPENAI=sk-abcdefghij0123456789ABCDEFGH\n{\"k\":\"AK",
            "IAIOSFODNN7EXAMPLE\"}"
        ));
        assert_eq!(
            out,
            "OPENAI=[redacted: apiKey]\n{\"k\":\"[redacted: apiKey]\"}"
        );
        assert_eq!(r.count, 2);
    }

    #[test]
    fn short_or_unprefixed_lookalikes_are_kept() {
        for text in [
            "sk-learn is a library",
            "the task-force met; risk-adjusted returns",
            "sk-short",
            "sk-abcdefghijklmnopqrs", // 19 chars after the prefix
            "sk-learn-style-names-like-this-one", // no digit
            "AKIA is a prefix",
            concat!("AK", "IAIOSFODNN7EXAMPL"), // one char short
            concat!("AK", "IAIOSFODNN7EXAMPLES1"), // one char too long
            "ghp_short",
            concat!("xo", "xb-1"),
            "AIzaShort",
            concat!("gl", "pat-x"),
            "hf_ugging face",
            "disk-0123456789abcdefghijklmnopqrstuvwxyz",
            "https://example.com/sk-nothing",
        ] {
            unchanged(text);
        }
    }

    // ----- cards -----

    #[test]
    fn luhn_valid_cards_are_removed_in_common_notations() {
        for card in [
            "4111111111111111",
            "4111 1111 1111 1111",
            "4111-1111-1111-1111",
            "5500 0000 0000 0004",
            "3782 822463 10005", // Amex, 4-6-5 grouping
            "378282246310005",
            "4222222222222", // 13 digits
            "6011111111111117",
            "6200000000000005",
            "3530111333300000",    // JCB
            "30569309025904",      // 14 digits
            "4000000000000000006", // 19 digits
        ] {
            let (out, r) = redact_text(&format!("card {card}, thanks"));
            assert_eq!(out, "card [redacted: cardNumber], thanks", "{card}");
            assert_eq!(r.count, 1, "{card}");
            assert_eq!(r.kinds, ["cardNumber"], "{card}");
        }
    }

    #[test]
    fn isbn_prefixed_numbers_are_never_cards() {
        // Luhn-valid by construction, but they start like an ISBN-13.
        for text in ["9780000000008", "9790000000007"] {
            assert!(luhn_sum_ok(text), "{text} should pass Luhn");
            unchanged(text);
        }
    }

    fn luhn_sum_ok(digits: &str) -> bool {
        let sum: u32 = digits
            .bytes()
            .rev()
            .enumerate()
            .map(|(i, b)| {
                let d = u32::from(b - b'0');
                if i % 2 == 1 {
                    if d * 2 > 9 {
                        d * 2 - 9
                    } else {
                        d * 2
                    }
                } else {
                    d
                }
            })
            .sum();
        sum.is_multiple_of(10)
    }

    #[test]
    fn card_followed_by_other_numbers_is_still_found() {
        let (out, r) = redact_text("4111 1111 1111 1111 7 items");
        assert_eq!(out, "[redacted: cardNumber] 7 items");
        assert_eq!(r.count, 1);
        let (out, _) = redact_text("2 4111 1111 1111 1111");
        assert_eq!(out, "2 [redacted: cardNumber]");
        let (out, r) = redact_text("a 4111111111111111 b 5500000000000004 c");
        assert_eq!(out, "a [redacted: cardNumber] b [redacted: cardNumber] c");
        assert_eq!(r.count, 2);
    }

    #[test]
    fn non_luhn_and_non_card_digit_runs_are_kept() {
        for text in [
            "4111111111111112",       // fails Luhn
            "1234 5678 9012 3456",    // fails Luhn
            "ISBN 978-3-16-148410-0", // ISBN-13
            "ISBN 9780306406157",     // 13 digits, ISBN prefix
            "id 411111111111",        // 12 digits
            "12345678901234567890",   // 20 digits
            "1700000000000",          // millisecond timestamp
            "0000000000000000",       // all zeros passes Luhn
            "1111111111111",          // all ones
            "2024-01-15 12:30:45",
            "2024-01-15T12:30:45.123456Z",
            "20240115123045",
            "version 1.2.3 build 20240115",
            "pi is 3.14159265358979323846",
            "call +49 151 2345 6789",
            "uuid 123e4567-e89b-12d3-a456-426614174000",
            "sha deadbeef4111111111111111cafe",
            "item_4111111111111111",
            "0.4111111111111111",
            "price 4111111111111111.50",
        ] {
            unchanged(text);
        }
    }

    #[test]
    fn mixed_separators_do_not_form_a_card() {
        // Digits are Luhn-valid together, but joined by different separators.
        unchanged("4111-1111 1111-1111");
    }

    #[test]
    fn luhn_check() {
        assert!(looks_like_card("4111111111111111"));
        assert!(looks_like_card("378282246310005"));
        assert!(!looks_like_card("4111111111111112"));
        assert!(!looks_like_card("411111111111")); // too short
        assert!(!looks_like_card("41111111111111111111")); // too long
    }

    // ----- secret lines -----

    #[test]
    fn password_and_api_key_values_are_removed_but_the_label_stays() {
        let cases = [
            ("password: hunter2", "password: [redacted: password]"),
            ("Password = hunter2", "Password = [redacted: password]"),
            ("Passwort: geheim123", "Passwort: [redacted: password]"),
            ("DB_PASSWORD=s3cret!", "DB_PASSWORD=[redacted: password]"),
            (
                "- password: correct-horse-battery",
                "- password: [redacted: password]",
            ),
            (
                "  \"password\": \"hunter2\",",
                "  \"password\": \"[redacted: password]\",",
            ),
            (
                "{\"user\":\"bob\",\"password\":\"p w\"}",
                "{\"user\":\"bob\",\"password\":\"[redacted: password]\"}",
            ),
            ("api_key = abc123", "api_key = [redacted: apiKey]"),
            ("API-KEY: abc123", "API-KEY: [redacted: apiKey]"),
            ("OPENAI_API_KEY=abc123", "OPENAI_API_KEY=[redacted: apiKey]"),
            ("apikey: 'abc 123'", "apikey: '[redacted: apiKey]'"),
            (
                "user=bob password=hunter2",
                "user=bob password=[redacted: password]",
            ),
            (
                "my password: x9!secret",
                "my password: [redacted: password]",
            ),
            (
                "password: hunter2 and more words",
                "password: [redacted: password] and more words",
            ),
            ("PWD=abc123xy", "PWD=[redacted: password]"),
            ("passwd = Zx9", "passwd = [redacted: password]"),
            ("secret: abcdefgh", "secret: [redacted: apiKey]"),
            (
                "client_secret=abcdef0123",
                "client_secret=[redacted: apiKey]",
            ),
            (
                "access_token: tok_0123456789",
                "access_token: [redacted: apiKey]",
            ),
            (
                "refresh_token = 'abcdefgh'",
                "refresh_token = '[redacted: apiKey]'",
            ),
            (
                "\"token\": \"abcdef12345\"",
                "\"token\": \"[redacted: apiKey]\"",
            ),
            (
                "curl -d 'password=hunter2&user=bob'",
                "curl -d 'password=[redacted: password]&user=bob'",
            ),
            (
                "user: bob, password: hunter2",
                "user: bob, password: [redacted: password]",
            ),
        ];
        for (input, expected) in cases {
            let (out, r) = redact_text(input);
            assert_eq!(out, expected, "{input}");
            assert_eq!(r.count, 1, "{input}");
        }
        let (out, r) = redact_text("user: bob\npassword: hunter2\nnext line stays\napi_key=zzz9\n");
        assert_eq!(
            out,
            "user: bob\npassword: [redacted: password]\nnext line stays\napi_key=[redacted: apiKey]\n"
        );
        assert_eq!(r.count, 2);
        assert_eq!(r.kinds, ["apiKey", "password"]);
    }

    #[test]
    fn prose_about_passwords_is_kept() {
        for text in [
            "Please reset your password: follow the link in the email.",
            "Reset your password: follow the link",
            "Password: must be at least 8 chars",
            "def f(password: str, api_key: Optional[str] = None):",
            "  password: string;",
            "password: String,",
            "password: &str,",
            "password?: string",
            "let token: Option<String> = None;",
            "token: null",
            "api_key: YOUR_API_KEY",
            "api_key=<your key>",
            "password=${DB_PASSWORD}",
            "api_key: process.env.API_KEY",
            "password: \"\"",
            "password: *****",
            "max_tokens: 100",
            "token: 5 per request",
            "secret: ok",
            "I forgot my password",
            "The password is stored hashed.",
            "password:",
            "password:   ",
            "password: \"\"",
            "Use a long password; an api key should be rotated.",
            "passwords: are bad",
            "What is an API key?",
            "keypass: x",
        ] {
            unchanged(text);
        }
    }

    #[test]
    fn rules_do_not_double_count_and_redaction_is_idempotent() {
        let (out, r) = redact_text("password: sk-abcdefghij0123456789ABCDEFGH");
        assert_eq!(out, "password: [redacted: apiKey]");
        assert_eq!(r.count, 1);
        assert_eq!(r.kinds, ["apiKey"]);
        let input = "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\nsk-abcdefghij0123456789ABCDEFGH 4111111111111111\npassword: x9y\napi_key: y8z";
        let (once, first) = redact_text(input);
        assert_eq!(first.count, 5);
        assert_eq!(
            first.kinds,
            ["apiKey", "cardNumber", "password", "privateKey"]
        );
        let (twice, second) = redact_text(&once);
        assert_eq!(twice, once);
        assert_eq!(second, Redaction::default());
    }

    #[test]
    fn ordinary_text_is_untouched() {
        for text in [
            "",
            "Hello, how are you?",
            "Write a function that returns 42.\n```rust\nfn main() { println!(\"hi\"); }\n```",
            "Meeting at 10:30 on 2024-05-01, room 4.2, version v1.2.3.",
            "Der Schlüssel liegt unter der Matte.",
            "日本語のテキスト 123",
            "Call me at 555-1234.",
        ] {
            unchanged(text);
        }
    }

    // ----- additional secret shapes -----

    #[test]
    fn more_token_prefixes_are_removed() {
        for token in [
            "gsk_abcdefghijklmnopqrstuvwxyz0123",
            "npm_0123456789abcdefghijklmnopqrstuvwxyz",
            "pplx-0123456789abcdefghijklmnopqrstuvwxyzABCD",
            "whsec_0123456789abcdefghijklmnopqrstuv",
        ] {
            let (out, r) = redact_text(&format!("use {token} here"));
            assert_eq!(out, "use [redacted: apiKey] here", "{token}");
            assert_eq!(r.kinds, ["apiKey"], "{token}");
        }
        for text in ["gsk_short", "npm_x", "pplx-short", "whsec_abc"] {
            unchanged(text);
        }
    }

    #[test]
    fn tokens_are_found_after_underscores_and_punctuation_but_not_inside_words() {
        let key = "sk-abcdefghij0123456789ABCDEFGH";
        for (input, expected) in [
            (format!("key_{key}"), "key_[redacted: apiKey]"),
            (format!("my_openai_{key}!"), "my_openai_[redacted: apiKey]!"),
            (format!("KEY={key}"), "KEY=[redacted: apiKey]"),
            (format!("\"{key}\""), "\"[redacted: apiKey]\""),
            (key.to_string(), "[redacted: apiKey]"),
            (
                format!("a {key} b {key}"),
                "a [redacted: apiKey] b [redacted: apiKey]",
            ),
        ] {
            assert_eq!(redact_text(&input).0, expected, "{input}");
        }
        unchanged(&format!("disk{key}"));
        unchanged(&format!("0{key}"));
    }

    #[test]
    fn bearer_tokens_and_authorization_headers_are_removed() {
        let (out, r) = redact_text("Authorization: Bearer abcDEF0123456789abcdef012345\nnext");
        assert_eq!(out, "Authorization: Bearer [redacted: bearerToken]\nnext");
        assert_eq!(r.kinds, ["bearerToken"]);
        let (out, _) = redact_text("curl -H 'authorization: bearer ya29.a0AfH6SMBx-abc_def123'");
        assert_eq!(
            out,
            "curl -H 'authorization: bearer [redacted: bearerToken]'"
        );
        // Too short, or prose.
        unchanged("Bearer abc123");
        unchanged("Bearer internationalization-of-everything");
        unchanged("the bearer of this letter");
        // A recognised token format wins and is counted once.
        let (out, r) = redact_text("Bearer sk-abcdefghij0123456789ABCDEFGH");
        assert_eq!(out, "Bearer [redacted: apiKey]");
        assert_eq!(r.count, 1);
    }

    #[test]
    fn jwts_are_removed() {
        let jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4ifQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        let (out, r) = redact_text(&format!("token is {jwt}."));
        assert_eq!(out, "token is [redacted: jwt].");
        assert_eq!(r.kinds, ["jwt"]);
        let (out, r) = redact_text(&format!("Authorization: Bearer {jwt}"));
        assert_eq!(out, "Authorization: Bearer [redacted: jwt]");
        assert_eq!(r.count, 1);
        unchanged("eyJhbGciOi.short");
        unchanged("eyJhbGciOiJIUzI1NiIs is the start of a header");
    }

    #[test]
    fn url_passwords_are_removed_but_user_and_host_stay() {
        for (input, expected) in [
            (
                "postgres://bob:hunter2@db.example.com:5432/app",
                "postgres://bob:[redacted: urlPassword]@db.example.com:5432/app",
            ),
            (
                "clone https://user:p%40ss@github.com/x/y.git now",
                "clone https://user:[redacted: urlPassword]@github.com/x/y.git now",
            ),
            (
                "redis://:secret@host",
                "redis://:secret@host", // no user: not matched
            ),
        ] {
            assert_eq!(redact_text(input).0, expected, "{input}");
        }
        unchanged("https://example.com:8080/path@x");
        unchanged("mail me at bob@example.com");
        unchanged("http://user@host/");
        unchanged("postgres://bob:${DB_PASSWORD}@host/app");
        unchanged("postgres://bob:<password>@host/app");
        let (_, r) = redact_text("ftp://a:b1@h");
        assert_eq!(r.kinds, ["urlPassword"]);
    }

    #[test]
    fn export_lines_with_secret_names_are_redacted() {
        for (input, expected) in [
            (
                "export OPENAI_KEY=abc123",
                "export OPENAI_KEY=[redacted: apiKey]",
            ),
            (
                "export GITHUB_TOKEN=\"ghx 1\"",
                "export GITHUB_TOKEN=\"[redacted: apiKey]\"",
            ),
            (
                "$ export MY_SECRET=abcdefghij && run",
                "$ export MY_SECRET=[redacted: apiKey] && run",
            ),
            (
                "export DB_PASSWORD=s3cret!",
                "export DB_PASSWORD=[redacted: password]",
            ),
        ] {
            let (out, r) = redact_text(input);
            assert_eq!(out, expected, "{input}");
            assert_eq!(r.count, 1, "{input}");
        }
        unchanged("export PATH=/usr/bin:$PATH");
        unchanged("export HOME_ID=abc123");
        unchanged("export API_KEY=$OTHER");
        unchanged("export API_KEY=");
        unchanged("export API_KEY=YOUR_API_KEY");
    }

    #[test]
    fn placeholders_are_only_skipped_when_they_are_the_whole_value() {
        unchanged("password: [redacted: password]");
        unchanged("password: \"[redacted: password]\"");
        let (out, r) = redact_text("password: [redacted: password]hunter2");
        assert_eq!(out, "password: [redacted: password]");
        assert_eq!(r.count, 1);
        let (out, _) = redact_text("api_key: [redacted: apiKey]leaked-tail");
        assert_eq!(out, "api_key: [redacted: apiKey]");
        let (out, _) = redact_text("password: \"[redacted: password] and more\"");
        assert_eq!(out, "password: \"[redacted: password]\"");
    }

    #[test]
    fn unquoted_values_do_not_swallow_the_line() {
        let (out, _) = redact_text("password: hunter2 and then some prose, api_key: abc123");
        assert_eq!(
            out,
            "password: [redacted: password] and then some prose, api_key: [redacted: apiKey]"
        );
        let (out, _) = redact_text("connect(host, password=hunter2, port=5432)");
        assert_eq!(
            out,
            "connect(host, password=[redacted: password], port=5432)"
        );
        let (out, _) = redact_text("{password: hunter2}");
        assert_eq!(out, "{password: [redacted: password]}");
    }

    #[test]
    fn legacy_encrypted_key_headers_in_a_truncated_block_are_removed() {
        let cut = "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,0123456789ABCDEF0123456789ABCDEF\n\nMIIEowIBAAKCAQEA1234567890abcdef\nZm9v";
        let (out, r) = redact_text(&format!("see\n{cut}"));
        assert_eq!(out, "see\n[redacted: privateKey]");
        assert_eq!(r.count, 1);
        // Headers only (the body was cut before it started).
        let (out, _) = redact_text(
            "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,AB",
        );
        assert_eq!(out, "[redacted: privateKey]");
        unchanged("-----BEGIN RSA PRIVATE KEY-----\nplease keep this header out of logs");
    }

    // ----- cards: separators and performance -----

    #[test]
    fn dots_and_two_spaces_are_card_separators() {
        for card in [
            "4111.1111.1111.1111",
            "4111  1111  1111  1111",
            "4111\t1111\t1111\t1111",
            "3782.822463.10005",
        ] {
            let (out, r) = redact_text(&format!("card {card}, thanks"));
            assert_eq!(out, "card [redacted: cardNumber], thanks", "{card}");
            assert_eq!(r.count, 1, "{card}");
        }
        // Mixed, three spaces, or glued to a decimal fraction.
        unchanged("4111.1111 1111.1111");
        unchanged("4111  1111 1111  1111");
        unchanged("4111   1111   1111   1111");
        unchanged("1.4111.1111.1111.1111");
        unchanged("4111.1111.1111.1111.25");
    }

    #[test]
    fn many_small_numbers_are_not_a_card() {
        unchanged("3 4 5 6 7 8 9 2 3 4 5 6 7 8 9");
        unchanged("2024 01 15 12 30 45 123456");
    }

    fn timed(text: &str) -> std::time::Duration {
        let started = std::time::Instant::now();
        let (out, r) = redact_text(text);
        let elapsed = started.elapsed();
        eprintln!("{} bytes in {elapsed:?}", text.len());
        assert_eq!(r.count, 0);
        assert_eq!(out.len(), text.len());
        elapsed
    }

    #[test]
    fn digit_runs_of_one_stay_linear() {
        // First digit 1 is rejected before any window work.
        let spaced = "1 ".repeat(2 * 1024 * 1024);
        let dashed = "1-".repeat(2 * 1024 * 1024);
        for text in [&spaced, &dashed] {
            assert!(timed(text) < std::time::Duration::from_secs(5));
        }
    }

    /// Worst case for the window scan: every group may start a card. Slow in
    /// a debug build; run with `cargo test --release -- --ignored`.
    #[test]
    #[ignore = "timing test for release builds"]
    fn digit_runs_of_other_digits_stay_linear() {
        for text in [
            "4 ".repeat(2 * 1024 * 1024),
            "4-".repeat(2 * 1024 * 1024),
            "444 ".repeat(1024 * 1024),
            "4111 ".repeat(800_000),
        ] {
            assert!(timed(&text) < std::time::Duration::from_secs(5));
        }
    }

    // ----- request level -----

    fn request(contents: &[(Role, &str)]) -> ChatRequest {
        ChatRequest {
            model: "m".into(),
            messages: contents
                .iter()
                .map(|(r, c)| ChatMessage::new(*r, *c))
                .collect(),
            ..ChatRequest::default()
        }
    }

    #[test]
    fn tool_call_arguments_are_redacted_for_remote_providers() {
        let mut r = request(&[(Role::User, "hi"), (Role::Assistant, "")]);
        r.messages[1].tool_calls.push(sky_providers::ToolCall {
            id: "call_1".into(),
            name: "login".into(),
            arguments: serde_json::json!({
                "user": "sam",
                "nested": ["password=hunter2hunter2", {"key": concat!("sk", "-proj-abcdefghijklmnopqrstuvwxyz0123456789")}],
                "n": 3
            }),
            signature: None,
        });
        r.messages[1].reasoning = Some("The user said password=hunter2hunter2.".into());
        let event = apply_for_provider(ProviderKind::Remote, &mut r);
        let reasoning = r.messages[1].reasoning.as_deref().unwrap();
        assert!(!reasoning.contains("hunter2hunter2"), "{reasoning}");
        let args = r.messages[1].tool_calls[0].arguments.to_string();
        assert!(!args.contains("hunter2hunter2"), "{args}");
        assert!(
            !args.contains(concat!("sk", "-proj-abcdefghijklmnopqrstuvwxyz0123456789")),
            "{args}"
        );
        assert!(args.contains("\"user\":\"sam\""), "{args}");
        assert!(event.is_some());
    }

    #[test]
    fn remote_providers_get_redacted_text_including_the_system_prompt() {
        let mut r = request(&[
            (Role::System, "Rules.\napi_key: topsecret"),
            (
                Role::User,
                "my card 4111 1111 1111 1111 and sk-abcdefghij0123456789ABCDEFGH",
            ),
            (Role::Assistant, "fine"),
            (Role::User, "password: hunter2"),
        ]);
        let event = apply_for_provider(ProviderKind::Remote, &mut r).unwrap();
        assert_eq!(
            event,
            ChatEvent::Redacted {
                count: 4,
                kinds: vec!["apiKey".into(), "cardNumber".into(), "password".into()],
            }
        );
        assert_eq!(r.messages[0].content, "Rules.\napi_key: [redacted: apiKey]");
        assert_eq!(
            r.messages[1].content,
            "my card [redacted: cardNumber] and [redacted: apiKey]"
        );
        assert_eq!(r.messages[2].content, "fine");
        assert_eq!(r.messages[3].content, "password: [redacted: password]");
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"type":"redacted","count":4,"kinds":["apiKey","cardNumber","password"]})
        );
    }

    #[test]
    fn images_pass_through_untouched_while_message_text_is_redacted() {
        use sky_providers::ImageAttachment;
        // Base64 that would match a secret pattern must not be touched.
        let images = vec![ImageAttachment {
            mime_type: "image/png".into(),
            data: concat!(
                "AK",
                "IAABCDEFGHIJKLMNOP0123456789gh",
                "p_abcdefghijklmnopqrstuvwxyz0123456789"
            )
            .into(),
        }];
        let mut r = request(&[(Role::User, "see image, password: hunter2")]);
        r.messages[0].images = images.clone();
        let event = apply_for_provider(ProviderKind::Remote, &mut r).unwrap();
        assert_eq!(
            event,
            ChatEvent::Redacted {
                count: 1,
                kinds: vec!["password".into()],
            }
        );
        assert_eq!(
            r.messages[0].content,
            "see image, password: [redacted: password]"
        );
        assert_eq!(r.messages[0].images, images);
    }

    #[test]
    fn local_providers_get_the_text_unchanged() {
        let mut r = request(&[(
            Role::User,
            "password: hunter2 sk-abcdefghij0123456789ABCDEFGH",
        )]);
        let before = r.clone();
        assert_eq!(apply_for_provider(ProviderKind::Local, &mut r), None);
        assert_eq!(r, before);
    }

    #[test]
    fn clean_remote_requests_send_no_event_and_stay_identical() {
        let mut r = request(&[(Role::User, "hello"), (Role::Assistant, "hi")]);
        let before = r.clone();
        assert_eq!(apply_for_provider(ProviderKind::Remote, &mut r), None);
        assert_eq!(r, before);
    }

    #[test]
    fn large_inputs_stay_fast_and_correct() {
        let big = "lorem ipsum 1 2 3 4 5 6 7 8 9 0 ".repeat(100_000);
        let started = std::time::Instant::now();
        let (out, r) = redact_text(&big);
        assert_eq!(r.count, 0);
        assert_eq!(out.len(), big.len());
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    // ----- added by the security review -----

    #[test]
    fn basic_auth_headers_and_service_tokens_are_removed() {
        for (input, expected) in [
            (
                "Authorization: Basic dXNlcjpodW50ZXIy",
                "Authorization: Basic [redacted: password]",
            ),
            (
                "curl -H 'authorization:basic dXNlcjpwYXNzd29yZA=='",
                "curl -H 'authorization:basic [redacted: password]'",
            ),
            (
                concat!("key SG", ".abcdefghijklmnopqrstuv.abcdefghijklmnopqrstuvwxyz0123456789"),
                "key [redacted: apiKey]",
            ),
            (
                concat!("post to https://ho", "oks.slack.com/services/T00000000/B00000000/XXXXXXXXXXXXXXXXXXXXXXXX now"),
                "post to [redacted: apiKey] now",
            ),
            (
                concat!("https://di", "scord.com/api/webhooks/123456789012345678/abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0123456789"),
                "[redacted: apiKey]",
            ),
        ] {
            let (out, r) = redact_text(input);
            assert_eq!(out, expected, "{input}");
            assert_eq!(r.count, 1, "{input}");
        }
    }

    #[test]
    fn connection_string_account_keys_are_removed() {
        let (out, _) = redact_text(
            "DefaultEndpointsProtocol=https;AccountName=acme;AccountKey=abcdefghijklmnopqrstuvwxyz0123456789ABCD==;EndpointSuffix=core.windows.net",
        );
        assert!(out.contains("AccountKey=[redacted: apiKey]"), "{out}");
        assert!(out.contains("AccountName=acme"));
        let (out, _) = redact_text("Endpoint=sb://x.servicebus.windows.net/;SharedAccessKey=Zm9vYmFyYmF6cXV4MTIzNDU2Nzg5MA==");
        assert!(out.contains("SharedAccessKey=[redacted: apiKey]"), "{out}");
    }

    #[test]
    fn prose_about_basic_auth_and_webhooks_is_kept() {
        unchanged("Basic authentication sends the user name and password in a header.");
        unchanged("A basic understanding of webhooks helps: https://hooks.slack.com/services/ is the prefix.");
        unchanged("The SG.Example class is documented.");
    }

    #[test]
    fn the_frame_around_untrusted_content_stays_intact() {
        use sky_permissions::untrusted::{frame, Source};
        for _ in 0..200 {
            let framed = frame(Source::File, "nothing secret");
            assert_eq!(super::redact_text(&framed), framed);
        }
    }
}
