//! Deciding which windows must not be captured or read.
//!
//! Before a screenshot or accessibility read is sent anywhere, the capture
//! pipeline asks [`ScreenPrivacy::check`] for every visible window. Excluded
//! windows are masked (or the capture is refused if masking is impossible).
//! Matching is by application identifier and window title; it is a best
//! effort that the user can extend, not a guarantee.

use serde::Serialize;

/// Why a window is excluded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "detail")]
pub enum Exclusion {
    /// Sky's own windows (prompts, settings, chat).
    OwnWindow,
    /// A password manager or credential dialog.
    PasswordManager,
    /// A private or incognito browser window.
    PrivateBrowsing,
    /// A title that suggests credentials, payment or banking.
    SensitiveTitle(&'static str),
    /// A rule the user added.
    UserRule(String),
}

/// A window as the capture code sees it.
#[derive(Debug, Clone, Copy)]
pub struct WindowInfo<'a> {
    /// Executable name or bundle identifier, e.g. `keepassxc` or
    /// `com.apple.keychainaccess`.
    pub app_id: &'a str,
    pub title: &'a str,
    /// The window belongs to Sky's own process.
    pub own_process: bool,
}

const PASSWORD_MANAGER_APPS: &[&str] = &[
    "1password",
    "bitwarden",
    "keepass",
    "keepassxc",
    "keepassx",
    "lastpass",
    "dashlane",
    "enpass",
    "proton pass",
    "protonpass",
    "keeper",
    "nordpass",
    "roboform",
    "seahorse",
    "kwalletmanager",
    "com.apple.keychainaccess",
    "com.apple.passwords",
    "credentialuibroker",
    "consent.exe",
    "polkit",
    "pinentry",
];

const PRIVATE_BROWSING_MARKERS: &[&str] = &[
    "private browsing",
    "incognito",
    "inprivate",
    "private window",
];

const SENSITIVE_TITLE_MARKERS: &[(&str, &str)] = &[
    ("password", "password"),
    ("passwort", "password"),
    ("passphrase", "password"),
    ("sign in", "sign-in"),
    ("log in", "sign-in"),
    ("login", "sign-in"),
    ("anmelden", "sign-in"),
    ("two-factor", "two-factor code"),
    ("2fa", "two-factor code"),
    ("verification code", "two-factor code"),
    ("one-time", "two-factor code"),
    ("authenticator", "two-factor code"),
    ("credit card", "payment"),
    ("kreditkarte", "payment"),
    ("payment", "payment"),
    ("checkout", "payment"),
    ("online banking", "banking"),
    ("onlinebanking", "banking"),
    ("iban", "banking"),
    ("recovery phrase", "wallet secret"),
    ("seed phrase", "wallet secret"),
    ("private key", "private key"),
];

/// The exclusion rules. Built-in rules always apply; the user can add more.
#[derive(Debug, Clone, Default)]
pub struct ScreenPrivacy {
    extra: Vec<String>,
}

impl ScreenPrivacy {
    /// `extra` are lower-cased substrings matched against app id and title.
    pub fn new(extra: impl IntoIterator<Item = String>) -> Self {
        Self {
            extra: extra
                .into_iter()
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
        }
    }

    /// `None` means the window may be captured.
    pub fn check(&self, window: WindowInfo<'_>) -> Option<Exclusion> {
        if window.own_process {
            return Some(Exclusion::OwnWindow);
        }
        let app = window.app_id.to_lowercase();
        let title = window.title.to_lowercase();
        let app_name = app
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&app)
            .trim_end_matches(".exe")
            .to_owned();
        if PASSWORD_MANAGER_APPS
            .iter()
            .any(|m| app_name == *m || app_name.starts_with(&format!("{m}-")) || app == *m)
        {
            return Some(Exclusion::PasswordManager);
        }
        if PRIVATE_BROWSING_MARKERS.iter().any(|m| title.contains(m)) {
            return Some(Exclusion::PrivateBrowsing);
        }
        for (marker, what) in SENSITIVE_TITLE_MARKERS {
            if contains_word(&title, marker) {
                return Some(Exclusion::SensitiveTitle(what));
            }
        }
        self.extra
            .iter()
            .find(|rule| app.contains(rule.as_str()) || title.contains(rule.as_str()))
            .map(|rule| Exclusion::UserRule(rule.clone()))
    }
}

/// Substring match that does not fire inside a longer word, so "login"
/// matches "Login - Bank" but "iban" does not match "Libanon".
fn contains_word(haystack: &str, needle: &str) -> bool {
    haystack.match_indices(needle).any(|(i, _)| {
        let before = haystack[..i].chars().next_back();
        let after = haystack[i + needle.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w<'a>(app_id: &'a str, title: &'a str) -> WindowInfo<'a> {
        WindowInfo {
            app_id,
            title,
            own_process: false,
        }
    }

    #[test]
    fn own_windows_are_always_excluded() {
        let p = ScreenPrivacy::default();
        let own = WindowInfo {
            app_id: "sky",
            title: "Sky",
            own_process: true,
        };
        assert_eq!(p.check(own), Some(Exclusion::OwnWindow));
    }

    #[test]
    fn password_managers_are_excluded() {
        let p = ScreenPrivacy::default();
        for app in [
            "KeePassXC",
            "/usr/bin/keepassxc",
            "C:\\Program Files\\Bitwarden\\Bitwarden.exe",
            "com.apple.keychainaccess",
            "pinentry-gnome3",
            "1Password",
        ] {
            assert_eq!(
                p.check(w(app, "Vault")),
                Some(Exclusion::PasswordManager),
                "{app}"
            );
        }
        assert_eq!(p.check(w("keeperfx", "Game")), None);
    }

    #[test]
    fn private_browsing_and_sensitive_titles_are_excluded() {
        let p = ScreenPrivacy::default();
        assert_eq!(
            p.check(w("firefox", "New Tab — Mozilla Firefox Private Browsing")),
            Some(Exclusion::PrivateBrowsing)
        );
        assert_eq!(
            p.check(w("chrome", "Sign in - Google Accounts")),
            Some(Exclusion::SensitiveTitle("sign-in"))
        );
        assert_eq!(
            p.check(w("chrome", "Online Banking | My Bank")),
            Some(Exclusion::SensitiveTitle("banking"))
        );
        assert_eq!(
            p.check(w("app", "Enter your Passwort")),
            Some(Exclusion::SensitiveTitle("password"))
        );
    }

    #[test]
    fn ordinary_windows_are_allowed_and_words_are_not_matched_inside_others() {
        let p = ScreenPrivacy::default();
        assert_eq!(p.check(w("code", "main.rs — Sky")), None);
        assert_eq!(p.check(w("firefox", "Reise in den Libanon")), None);
        assert_eq!(p.check(w("firefox", "Blogging tips")), None);
    }

    #[test]
    fn user_rules_extend_the_built_in_list() {
        let p = ScreenPrivacy::new(["  Signal ".to_owned(), String::new()]);
        assert_eq!(
            p.check(w("signal-desktop", "Chats")),
            Some(Exclusion::UserRule("signal".into()))
        );
        assert_eq!(p.check(w("code", "x")), None);
    }
}
