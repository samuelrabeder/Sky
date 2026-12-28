//! Provider presets and the factory that turns a stored configuration into a
//! working provider.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::anthropic::AnthropicProvider;
use crate::gemini::GeminiProvider;
use crate::http::{is_loopback, parse_base_url};
use crate::ollama::OllamaProvider;
use crate::openai_compat::{Dialect, OpenAiCompatConfig, OpenAiCompatProvider};
use crate::{Provider, ProviderError, ProviderKind};

/// Wire protocol spoken by a preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Ollama,
    OpenAiCompat(Dialect),
    Anthropic,
    Gemini,
}

struct PresetDef {
    public: ProviderPreset,
    protocol: Protocol,
}

/// Static description of a provider type, shown when the user adds a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderPreset {
    /// Identifier used in [`ProviderConfig::preset`].
    pub preset: &'static str,
    pub name: &'static str,
    pub kind: ProviderKind,
    /// `None` when the user has to supply the URL.
    pub default_base_url: Option<&'static str>,
    pub requires_api_key: bool,
}

const fn def(
    preset: &'static str,
    name: &'static str,
    kind: ProviderKind,
    default_base_url: Option<&'static str>,
    requires_api_key: bool,
    protocol: Protocol,
) -> PresetDef {
    PresetDef {
        public: ProviderPreset {
            preset,
            name,
            kind,
            default_base_url,
            requires_api_key,
        },
        protocol,
    }
}

const DEFS: [PresetDef; 10] = [
    def(
        "ollama",
        "Ollama",
        ProviderKind::Local,
        Some("http://127.0.0.1:11434"),
        false,
        Protocol::Ollama,
    ),
    def(
        "lmStudio",
        "LM Studio",
        ProviderKind::Local,
        Some("http://127.0.0.1:1234/v1"),
        false,
        Protocol::OpenAiCompat(Dialect::LmStudio),
    ),
    def(
        "llamaCpp",
        "llama.cpp server",
        ProviderKind::Local,
        Some("http://127.0.0.1:8080/v1"),
        false,
        Protocol::OpenAiCompat(Dialect::LlamaCpp),
    ),
    def(
        "openai",
        "OpenAI",
        ProviderKind::Remote,
        Some("https://api.openai.com/v1"),
        true,
        Protocol::OpenAiCompat(Dialect::OpenAi),
    ),
    def(
        "openrouter",
        "OpenRouter",
        ProviderKind::Remote,
        Some("https://openrouter.ai/api/v1"),
        true,
        Protocol::OpenAiCompat(Dialect::OpenRouter),
    ),
    def(
        "deepseek",
        "DeepSeek",
        ProviderKind::Remote,
        Some("https://api.deepseek.com/v1"),
        true,
        Protocol::OpenAiCompat(Dialect::DeepSeek),
    ),
    def(
        "mistral",
        "Mistral",
        ProviderKind::Remote,
        Some("https://api.mistral.ai/v1"),
        true,
        Protocol::OpenAiCompat(Dialect::Mistral),
    ),
    def(
        "anthropic",
        "Anthropic",
        ProviderKind::Remote,
        Some("https://api.anthropic.com/v1"),
        true,
        Protocol::Anthropic,
    ),
    def(
        "gemini",
        "Google Gemini",
        ProviderKind::Remote,
        Some("https://generativelanguage.googleapis.com/v1beta"),
        true,
        Protocol::Gemini,
    ),
    def(
        "custom",
        "Custom (OpenAI-compatible)",
        ProviderKind::Local,
        None,
        false,
        Protocol::OpenAiCompat(Dialect::Generic),
    ),
];

/// All presets, in display order. The `kind` of `custom` is only a default:
/// the factory decides from the host.
pub fn presets() -> Vec<ProviderPreset> {
    DEFS.iter().map(|d| d.public).collect()
}

/// Looks up one preset by its identifier.
pub fn preset(id: &str) -> Option<ProviderPreset> {
    find(id).map(|d| d.public)
}

fn find(id: &str) -> Option<&'static PresetDef> {
    DEFS.iter().find(|d| d.public.preset == id)
}

/// Stored description of one provider instance. Holds no secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfig {
    /// Unique slug: 1 to 64 characters of `a-z`, `0-9`, `-` and `_`.
    pub id: String,
    pub preset: String,
    /// Display name; the preset's name is used when empty.
    #[serde(default)]
    pub name: String,
    /// Defaults to the preset's URL.
    #[serde(default)]
    pub base_url: Option<String>,
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Builds the provider described by `config`.
///
/// - `kind` is `Remote` for hosted presets. Local presets and `custom` are
///   `Local` only when the host is loopback; a server elsewhere on the network
///   is `Remote` because messages leave this machine.
/// - Hosted presets require `https` (plain `http` only for loopback hosts).
/// - `api_key` is used by every protocol except Ollama's, which has no
///   authentication. A key is never required to *build* a provider; calls
///   fail with an `auth` error when a required key is missing.
pub fn build_provider(
    config: &ProviderConfig,
    api_key: Option<String>,
) -> Result<Arc<dyn Provider>, ProviderError> {
    if !valid_id(&config.id) {
        return Err(ProviderError::Config(
            "provider id must be 1-64 characters of a-z, 0-9, '-' and '_'".into(),
        ));
    }
    let def = find(&config.preset)
        .ok_or_else(|| ProviderError::Config(format!("unknown preset {:?}", config.preset)))?;
    let preset = def.public;
    let name = match config.name.trim() {
        "" => preset.name.to_owned(),
        n if n.chars().count() > 80 => {
            return Err(ProviderError::Config(
                "provider name exceeds 80 characters".into(),
            ))
        }
        n => n.to_owned(),
    };
    let raw_url = config
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .or(preset.default_base_url)
        .ok_or_else(|| ProviderError::Config("a base URL is required for this preset".into()))?;
    let remote_preset = preset.kind == ProviderKind::Remote;
    let url = parse_base_url(raw_url, &name, remote_preset)?;
    let kind = if !remote_preset && is_loopback(&url) {
        ProviderKind::Local
    } else {
        ProviderKind::Remote
    };
    let api_key = api_key.filter(|k| !k.trim().is_empty());
    let id = config.id.clone();
    Ok(match def.protocol {
        Protocol::Ollama => Arc::new(OllamaProvider::new(raw_url)?.with_identity(id, name, kind)),
        Protocol::OpenAiCompat(dialect) => {
            Arc::new(OpenAiCompatProvider::new(OpenAiCompatConfig {
                id,
                name,
                kind,
                base_url: raw_url.to_owned(),
                api_key,
                requires_api_key: preset.requires_api_key,
                https_unless_loopback: remote_preset,
                dialect,
            })?)
        }
        Protocol::Anthropic => {
            Arc::new(AnthropicProvider::new(raw_url, api_key)?.with_identity(id, name))
        }
        Protocol::Gemini => {
            Arc::new(GeminiProvider::new(raw_url, api_key)?.with_identity(id, name))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(preset: &str, url: Option<&str>) -> ProviderConfig {
        ProviderConfig {
            id: "p1".into(),
            preset: preset.into(),
            name: String::new(),
            base_url: url.map(Into::into),
        }
    }

    #[test]
    fn table_matches_the_adr() {
        let all = presets();
        let ids: Vec<_> = all.iter().map(|p| p.preset).collect();
        assert_eq!(
            ids,
            [
                "ollama",
                "lmStudio",
                "llamaCpp",
                "openai",
                "openrouter",
                "deepseek",
                "mistral",
                "anthropic",
                "gemini",
                "custom"
            ]
        );
        let local: Vec<_> = all
            .iter()
            .filter(|p| p.kind == ProviderKind::Local)
            .map(|p| p.preset)
            .collect();
        assert_eq!(local, ["ollama", "lmStudio", "llamaCpp", "custom"]);
        for p in &all {
            let keyless = ["ollama", "lmStudio", "llamaCpp", "custom"].contains(&p.preset);
            assert_eq!(p.requires_api_key, !keyless, "{}", p.preset);
            assert_eq!(p.default_base_url.is_none(), p.preset == "custom");
        }
        assert_eq!(preset("openai").unwrap().name, "OpenAI");
        assert!(preset("nope").is_none());
    }

    #[test]
    fn presets_serialize_camel_case() {
        let json = serde_json::to_value(preset("lmStudio").unwrap()).unwrap();
        assert_eq!(json["preset"], "lmStudio");
        assert_eq!(json["kind"], "local");
        assert_eq!(json["defaultBaseUrl"], "http://127.0.0.1:1234/v1");
        assert_eq!(json["requiresApiKey"], false);
        let custom = serde_json::to_value(preset("custom").unwrap()).unwrap();
        assert!(custom["defaultBaseUrl"].is_null());
    }

    #[test]
    fn builds_every_preset_with_its_default_url() {
        for p in presets() {
            if p.default_base_url.is_none() {
                continue;
            }
            let provider = build_provider(&config(p.preset, None), Some("k".into())).unwrap();
            let info = provider.info();
            assert_eq!(info.id, "p1");
            assert_eq!(info.name, p.name);
            assert_eq!(info.kind, p.kind, "{}", p.preset);
            assert!(info.endpoint.ends_with('/'));
        }
    }

    #[test]
    fn custom_kind_follows_the_host() {
        let local =
            build_provider(&config("custom", Some("http://localhost:9000/v1")), None).unwrap();
        assert_eq!(local.info().kind, ProviderKind::Local);
        let lan =
            build_provider(&config("custom", Some("http://192.168.1.5:9000/v1")), None).unwrap();
        assert_eq!(lan.info().kind, ProviderKind::Remote);
        let hosted =
            build_provider(&config("custom", Some("https://llm.example.com/v1")), None).unwrap();
        assert_eq!(hosted.info().kind, ProviderKind::Remote);
        assert!(build_provider(&config("custom", None), None).is_err());
    }

    #[test]
    fn local_presets_on_other_hosts_count_as_remote() {
        let p = build_provider(&config("ollama", Some("http://192.168.1.5:11434")), None).unwrap();
        assert_eq!(p.info().kind, ProviderKind::Remote);
        let p =
            build_provider(&config("lmStudio", Some("http://127.0.0.1:1234/v1")), None).unwrap();
        assert_eq!(p.info().kind, ProviderKind::Local);
    }

    #[test]
    fn hosted_presets_require_https_unless_loopback() {
        for preset in ["openai", "anthropic", "gemini", "openrouter"] {
            assert!(
                build_provider(&config(preset, Some("http://api.example.com/v1")), None).is_err()
            );
            assert!(build_provider(&config(preset, Some("http://127.0.0.1:9/v1")), None).is_ok());
            assert!(
                build_provider(&config(preset, Some("https://proxy.example.com/v1")), None).is_ok()
            );
        }
    }

    #[test]
    fn rejects_bad_ids_presets_and_urls() {
        let mut c = config("openai", None);
        for bad in ["", "Has Space", "UPPER", "a/b", &"x".repeat(65)] {
            c.id = bad.into();
            assert_eq!(
                build_provider(&c, None).err().unwrap().code(),
                "config",
                "{bad}"
            );
        }
        assert!(build_provider(&config("nope", None), None).is_err());
        assert!(build_provider(&config("custom", Some("ftp://x")), None).is_err());
        assert!(build_provider(&config("custom", Some("http://u:p@localhost/v1")), None).is_err());
        assert!(
            build_provider(&config("custom", Some("http://localhost/v1?key=abc")), None).is_err()
        );
    }

    #[test]
    fn keys_do_not_leak_through_errors_or_debug() {
        let secret = "sk-super-secret-value";
        let err = build_provider(
            &config("openai", Some("http://api.example.com/v1")),
            Some(secret.into()),
        )
        .err()
        .unwrap();
        assert!(!err.to_string().contains(secret));
        let bad_key = build_provider(&config("openai", None), Some("bad\nkey-secret".into()))
            .err()
            .unwrap();
        assert!(!bad_key.to_string().contains("key-secret"));
        let ok = build_provider(&config("openai", None), Some(secret.into())).unwrap();
        assert!(!format!("{:?}", ok.info()).contains(secret));
    }

    #[test]
    fn config_deserializes_with_optional_fields() {
        let c: ProviderConfig = serde_json::from_str(r#"{"id":"a","preset":"openai"}"#).unwrap();
        assert_eq!(c.name, "");
        assert_eq!(c.base_url, None);
        let c: ProviderConfig = serde_json::from_str(
            r#"{"id":"a","preset":"custom","name":"X","baseUrl":"http://h/v1"}"#,
        )
        .unwrap();
        assert_eq!(c.base_url.as_deref(), Some("http://h/v1"));
    }
}
