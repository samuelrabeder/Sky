use serde::{Deserialize, Deserializer, Serialize};

use crate::StoreError;

/// Accelerator used until the user picks another one.
pub const DEFAULT_HOTKEY: &str = "CommandOrControl+Shift+Space";
/// Longest accepted accelerator string, in characters.
pub const MAX_HOTKEY_LEN: usize = 100;
/// Longest accepted provider id; matches the provider id rules.
pub const MAX_PROVIDER_ID_LEN: usize = 64;
/// Longest accepted system prompt, in characters (after trimming).
pub const MAX_SYSTEM_PROMPT_LEN: usize = 8000;
/// Longest accepted model id, in characters; matches `sky-providers`.
pub const MAX_MODEL_ID_LEN: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    System,
    Light,
    Dark,
}

/// Language of the user interface (V6-2). `System` follows the operating
/// system's language and falls back to English.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    System,
    En,
    De,
}

/// Resource profile (ADR 0021). `Balanced` is the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResourceProfile {
    Eco,
    #[default]
    Balanced,
    Performance,
    Custom,
}

/// Smallest and largest accepted RAM/VRAM budget, in MiB.
pub const MIN_BUDGET_MIB: u64 = 256;
pub const MAX_BUDGET_MIB: u64 = 4 * 1024 * 1024;
/// Longest accepted idle-unload time: one week.
pub const MAX_IDLE_UNLOAD_SECS: u64 = 7 * 24 * 3600;

/// Resource management settings. Budgets and idle time only apply to the
/// `custom` profile; `None` means "derive from the hardware".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceSettings {
    pub profile: ResourceProfile,
    #[serde(default)]
    pub ram_budget_mib: Option<u64>,
    #[serde(default)]
    pub vram_budget_mib: Option<u64>,
    /// `0` turns idle unloading off.
    #[serde(default)]
    pub idle_unload_secs: Option<u64>,
}

impl ResourceSettings {
    fn validate(&self) -> Result<(), StoreError> {
        for (field, v) in [
            ("resources.ramBudgetMib", self.ram_budget_mib),
            ("resources.vramBudgetMib", self.vram_budget_mib),
        ] {
            if let Some(v) = v {
                if !(MIN_BUDGET_MIB..=MAX_BUDGET_MIB).contains(&v) {
                    return Err(StoreError::Invalid(format!(
                        "{field} must be between {MIN_BUDGET_MIB} and {MAX_BUDGET_MIB}"
                    )));
                }
            }
        }
        if self
            .idle_unload_secs
            .is_some_and(|s| s > MAX_IDLE_UNLOAD_SECS)
        {
            return Err(StoreError::Invalid(format!(
                "resources.idleUnloadSecs must be at most {MAX_IDLE_UNLOAD_SECS}"
            )));
        }
        Ok(())
    }
}

/// Push-to-talk key until the user picks another one. Ctrl+Space is free on most systems, but
/// input-method switchers (IBus, Fcitx) often use it; Sky reports a conflict instead of guessing.
pub const DEFAULT_PTT_HOTKEY: &str = "Control+Space";

/// Language the dictation recognizer is told to expect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoiceLanguage {
    /// The recognizer decides.
    #[default]
    Auto,
    #[serde(rename = "de")]
    German,
    #[serde(rename = "en")]
    English,
}

/// Voice input settings. Off until the user turns it on: the microphone and the models are only
/// touched while this is enabled and a recording runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VoiceSettings {
    pub enabled: bool,
    /// Tauri accelerator of the push-to-talk key (hold to record).
    pub ptt_hotkey: String,
    /// Send the dictated text without a click. Only applies to an empty draft, without
    /// attachments and with a local model (checked by the UI). Off by default.
    pub auto_send: bool,
    pub language: VoiceLanguage,
}

/// Tools the model may use in a chat (ADR 0014). Off until the user turns
/// them on; every access to files is asked for on top of that.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolSettings {
    pub enabled: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            ptt_hotkey: DEFAULT_PTT_HOTKEY.to_owned(),
            auto_send: false,
            language: VoiceLanguage::Auto,
        }
    }
}

impl VoiceSettings {
    fn validated(mut self) -> Result<Self, StoreError> {
        self.ptt_hotkey = self.ptt_hotkey.trim().to_owned();
        check_text("voice.pttHotkey", &self.ptt_hotkey, MAX_HOTKEY_LEN)?;
        Ok(self)
    }
}

/// A model on a specific provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelRef {
    pub provider_id: String,
    pub model_id: String,
}

impl ModelRef {
    fn validate(&self) -> Result<(), StoreError> {
        check_text(
            "defaultChatModel.providerId",
            &self.provider_id,
            MAX_PROVIDER_ID_LEN,
        )?;
        check_text("defaultChatModel.modelId", &self.model_id, MAX_MODEL_ID_LEN)
    }
}

/// Every setting the app persists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme: Theme,
    pub language: Language,
    /// Tauri accelerator for the global show/hide shortcut.
    pub hotkey: String,
    pub autostart: bool,
    pub always_on_top: bool,
    pub default_chat_model: Option<ModelRef>,
    pub first_run_completed: bool,
    /// Instruction sent as the first (system) message of every chat. Empty
    /// means none. At most [`MAX_SYSTEM_PROMPT_LEN`] characters.
    pub system_prompt: String,
    /// Summarise the oldest turns with the selected model when the context
    /// window fills up. On by default.
    pub auto_compress: bool,
    /// Resource profile and budgets (ADR 0021).
    pub resources: ResourceSettings,
    /// Voice input (dictation and push-to-talk). Off by default.
    pub voice: VoiceSettings,
    /// Tools in chats. Off by default.
    pub tools: ToolSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            language: Language::System,
            hotkey: DEFAULT_HOTKEY.to_owned(),
            autostart: false,
            always_on_top: true,
            default_chat_model: None,
            first_run_completed: false,
            system_prompt: String::new(),
            auto_compress: true,
            resources: ResourceSettings::default(),
            voice: VoiceSettings::default(),
            tools: ToolSettings::default(),
        }
    }
}

/// A partial update: absent fields stay unchanged. `defaultChatModel: null`
/// clears the default, an absent field leaves it alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autostart: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub always_on_top: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present_or_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_chat_model: Option<Option<ModelRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_run_completed: Option<bool>,
    /// Trimmed on validation; an empty string clears the prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_compress: Option<bool>,
    /// Replaces the whole resource settings object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<ResourceSettings>,
    /// Replaces the whole voice settings object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<VoiceSettings>,
    /// Replaces the whole tool settings object.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<ToolSettings>,
}

/// Distinguishes an absent field (`None`) from an explicit `null`
/// (`Some(None)`).
fn present_or_null<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<ModelRef>>, D::Error> {
    Option::<ModelRef>::deserialize(d).map(Some)
}

impl SettingsPatch {
    /// Whether the patch changes nothing.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Checks every present field and returns the patch with normalised
    /// values (the hotkey is trimmed). Whether the hotkey is a valid
    /// accelerator is the shell's job; here it only has to be sane text.
    pub fn validated(mut self) -> Result<Self, StoreError> {
        if let Some(hotkey) = self.hotkey.take() {
            let hotkey = hotkey.trim().to_owned();
            check_text("hotkey", &hotkey, MAX_HOTKEY_LEN)?;
            self.hotkey = Some(hotkey);
        }
        if let Some(Some(model)) = &self.default_chat_model {
            model.validate()?;
        }
        if let Some(r) = &self.resources {
            r.validate()?;
        }
        if let Some(v) = self.voice.take() {
            self.voice = Some(v.validated()?);
        }
        if let Some(prompt) = self.system_prompt.take() {
            let prompt = prompt.trim().to_owned();
            check_system_prompt(&prompt)?;
            self.system_prompt = Some(prompt);
        }
        Ok(self)
    }

    /// Applies the patch to `settings`.
    pub fn apply_to(&self, settings: &mut AppSettings) {
        if let Some(v) = self.theme {
            settings.theme = v;
        }
        if let Some(v) = self.language {
            settings.language = v;
        }
        if let Some(v) = &self.hotkey {
            settings.hotkey.clone_from(v);
        }
        if let Some(v) = self.autostart {
            settings.autostart = v;
        }
        if let Some(v) = self.always_on_top {
            settings.always_on_top = v;
        }
        if let Some(v) = &self.default_chat_model {
            settings.default_chat_model.clone_from(v);
        }
        if let Some(v) = self.first_run_completed {
            settings.first_run_completed = v;
        }
        if let Some(v) = &self.system_prompt {
            settings.system_prompt.clone_from(v);
        }
        if let Some(v) = self.auto_compress {
            settings.auto_compress = v;
        }
        if let Some(v) = self.resources {
            settings.resources = v;
        }
        if let Some(v) = &self.voice {
            settings.voice.clone_from(v);
        }
        if let Some(v) = self.tools {
            settings.tools = v;
        }
    }
}

/// The prompt may be empty and multi-line; other control characters are
/// refused.
fn check_system_prompt(prompt: &str) -> Result<(), StoreError> {
    if prompt.chars().count() > MAX_SYSTEM_PROMPT_LEN {
        return Err(StoreError::Invalid(format!(
            "systemPrompt must be at most {MAX_SYSTEM_PROMPT_LEN} characters"
        )));
    }
    if prompt
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(StoreError::Invalid(
            "systemPrompt must not contain control characters".into(),
        ));
    }
    Ok(())
}

fn check_text(field: &str, value: &str, max_chars: usize) -> Result<(), StoreError> {
    if value.trim().is_empty() {
        return Err(StoreError::Invalid(format!("{field} must not be empty")));
    }
    if value.chars().count() > max_chars {
        return Err(StoreError::Invalid(format!(
            "{field} must be at most {max_chars} characters"
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(StoreError::Invalid(format!(
            "{field} must not contain control characters"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn patch(v: serde_json::Value) -> SettingsPatch {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn defaults_match_the_contract() {
        assert_eq!(
            serde_json::to_value(AppSettings::default()).unwrap(),
            json!({
                "theme": "system",
                "language": "system",
                "hotkey": "CommandOrControl+Shift+Space",
                "autostart": false,
                "alwaysOnTop": true,
                "defaultChatModel": null,
                "firstRunCompleted": false,
                "systemPrompt": "",
                "autoCompress": true,
                "resources": {"profile": "balanced", "ramBudgetMib": null,
                    "vramBudgetMib": null, "idleUnloadSecs": null},
                "voice": {"enabled": false, "pttHotkey": "Control+Space",
                    "autoSend": false, "language": "auto"},
                "tools": {"enabled": false},
            })
        );
    }

    #[test]
    fn patch_distinguishes_absent_from_null() {
        assert_eq!(patch(json!({})).default_chat_model, None);
        assert_eq!(
            patch(json!({"defaultChatModel": null})).default_chat_model,
            Some(None)
        );
        let set = patch(json!({"defaultChatModel": {"providerId": "ollama", "modelId": "m:1"}}));
        assert_eq!(
            set.default_chat_model,
            Some(Some(ModelRef {
                provider_id: "ollama".into(),
                model_id: "m:1".into()
            }))
        );
    }

    #[test]
    fn patch_rejects_unknown_fields_and_bad_types() {
        for bad in [
            json!({"nope": 1}),
            json!({"theme": "purple"}),
            json!({"autostart": "yes"}),
            json!({"defaultChatModel": {"providerId": "a"}}),
            json!({"defaultChatModel": {"providerId": "a", "modelId": "b", "x": 1}}),
        ] {
            assert!(
                serde_json::from_value::<SettingsPatch>(bad.clone()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn serializing_a_patch_skips_absent_fields_but_keeps_null() {
        let p = SettingsPatch {
            default_chat_model: Some(None),
            ..SettingsPatch::default()
        };
        assert_eq!(
            serde_json::to_value(&p).unwrap(),
            json!({"defaultChatModel": null})
        );
        assert_eq!(
            serde_json::to_value(SettingsPatch::default()).unwrap(),
            json!({})
        );
    }

    #[test]
    fn validation_trims_the_hotkey_and_checks_text_fields() {
        let ok = patch(json!({"hotkey": "  Ctrl+Alt+K  "}))
            .validated()
            .unwrap();
        assert_eq!(ok.hotkey.as_deref(), Some("Ctrl+Alt+K"));

        let long = "x".repeat(MAX_HOTKEY_LEN + 1);
        for bad in [
            json!({"hotkey": ""}),
            json!({"hotkey": "   "}),
            json!({"hotkey": long}),
            json!({"hotkey": "a\nb"}),
            json!({"defaultChatModel": {"providerId": "", "modelId": "m"}}),
            json!({"defaultChatModel": {"providerId": "p", "modelId": " "}}),
            json!({"defaultChatModel": {"providerId": "p".repeat(65), "modelId": "m"}}),
            json!({"defaultChatModel": {"providerId": "p", "modelId": "m".repeat(257)}}),
            json!({"defaultChatModel": {"providerId": "p", "modelId": "m\u{0}"}}),
        ] {
            let err = patch(bad.clone()).validated().expect_err(&bad.to_string());
            assert!(matches!(err, StoreError::Invalid(_)), "{bad}");
        }
        assert!(patch(
            json!({"defaultChatModel": {"providerId": "p".repeat(64), "modelId": "é".repeat(256)}})
        )
        .validated()
        .is_ok());
        assert!(patch(json!({"defaultChatModel": null})).validated().is_ok());
    }

    #[test]
    fn voice_settings_are_off_by_default_and_validated() {
        let d = VoiceSettings::default();
        assert!(
            !d.enabled && !d.auto_send,
            "voice input and auto-send are opt-in"
        );
        assert_eq!(d.ptt_hotkey, DEFAULT_PTT_HOTKEY);

        let p = patch(json!({"voice": {"enabled": true, "pttHotkey": "  Alt+V ",
            "autoSend": false, "language": "de"}}))
        .validated()
        .unwrap();
        let mut s = AppSettings::default();
        p.apply_to(&mut s);
        assert!(s.voice.enabled);
        assert_eq!(s.voice.ptt_hotkey, "Alt+V", "trimmed");
        assert_eq!(s.voice.language, VoiceLanguage::German);
        patch(json!({"theme": "dark"})).apply_to(&mut s);
        assert!(s.voice.enabled, "absent field leaves it alone");

        for bad in [
            json!({"voice": {"enabled": true, "pttHotkey": " ", "autoSend": false, "language": "auto"}}),
            json!({"voice": {"enabled": true, "pttHotkey": "a\nb", "autoSend": false, "language": "auto"}}),
        ] {
            assert!(
                matches!(patch(bad.clone()).validated(), Err(StoreError::Invalid(_))),
                "{bad}"
            );
        }
        for bad in [
            json!({"voice": {"enabled": true, "pttHotkey": "A", "autoSend": false, "language": "fr"}}),
            json!({"voice": {"enabled": true, "pttHotkey": "A", "autoSend": false, "language": "auto", "x": 1}}),
            json!({"voice": {"enabled": true}}),
        ] {
            assert!(
                serde_json::from_value::<SettingsPatch>(bad.clone()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn auto_compress_patch_applies_and_rejects_non_booleans() {
        let mut s = AppSettings::default();
        assert!(s.auto_compress);
        let p = patch(json!({"autoCompress": false}));
        assert!(!p.is_empty());
        p.validated().unwrap().apply_to(&mut s);
        assert!(!s.auto_compress);
        patch(json!({"theme": "dark"})).apply_to(&mut s);
        assert!(!s.auto_compress, "absent field leaves it alone");
        assert!(serde_json::from_value::<SettingsPatch>(json!({"autoCompress": "no"})).is_err());
    }

    #[test]
    fn system_prompt_is_trimmed_and_bounded() {
        let ok = patch(json!({"systemPrompt": "  Be brief.\nUse English.\n "}))
            .validated()
            .unwrap();
        assert_eq!(ok.system_prompt.as_deref(), Some("Be brief.\nUse English."));
        // Empty and whitespace-only clear the prompt.
        for clear in ["", "  \n "] {
            let p = patch(json!({"systemPrompt": clear})).validated().unwrap();
            assert_eq!(p.system_prompt.as_deref(), Some(""));
        }
        // The limit counts characters after trimming.
        let max = "é".repeat(MAX_SYSTEM_PROMPT_LEN);
        assert!(patch(json!({"systemPrompt": format!(" {max} ")}))
            .validated()
            .is_ok());
        for bad in [
            json!({"systemPrompt": "x".repeat(MAX_SYSTEM_PROMPT_LEN + 1)}),
            json!({"systemPrompt": "a\u{0}b"}),
            json!({"systemPrompt": "a\u{1b}[31m"}),
        ] {
            let err = patch(bad.clone()).validated().expect_err(&bad.to_string());
            assert!(matches!(err, StoreError::Invalid(_)), "{bad}");
        }
        assert!(serde_json::from_value::<SettingsPatch>(json!({"systemPrompt": 5})).is_err());
        let mut s = AppSettings::default();
        patch(json!({"systemPrompt": "Hi"})).apply_to(&mut s);
        assert_eq!(s.system_prompt, "Hi");
        patch(json!({"theme": "dark"})).apply_to(&mut s);
        assert_eq!(s.system_prompt, "Hi");
    }

    #[test]
    fn apply_changes_only_present_fields() {
        let mut s = AppSettings::default();
        patch(json!({"theme": "dark", "autostart": true})).apply_to(&mut s);
        assert_eq!(s.theme, Theme::Dark);
        assert!(s.autostart);
        assert!(s.always_on_top);
        assert_eq!(s.hotkey, DEFAULT_HOTKEY);
        assert!(SettingsPatch::default().is_empty());
        assert!(!patch(json!({"theme": "light"})).is_empty());
    }
}
