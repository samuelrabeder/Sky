//! How this copy of Sky was installed, and who is allowed to update it.
//!
//! Replacing files that a package manager owns breaks its bookkeeping and can
//! fail half-way, so Sky only updates itself where it owns the files.

use std::path::Path;

use serde::Serialize;

/// Where the running executable came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallSource {
    /// Windows NSIS or MSI installer (also used by WinGet).
    WindowsInstaller,
    /// macOS `.app` bundle (disk image or Homebrew cask).
    MacApp,
    /// Linux AppImage.
    AppImage,
    /// `.deb` or `.rpm` installed below `/usr`.
    SystemPackage,
    /// Flatpak sandbox.
    Flatpak,
    /// A portable copy that keeps its data next to the executable.
    Portable,
    /// A development build or an unrecognised location.
    Unknown,
}

/// What the app may do about updates for a given install source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "manager")]
pub enum UpdatePolicy {
    /// Sky downloads, verifies and installs updates itself.
    InApp,
    /// Updates arrive through another tool; the text names it.
    ExternalManager(&'static str),
    /// No updates are offered; the text says how to get a newer copy.
    Manual(&'static str),
}

/// The operating system, separated from `cfg!` so every branch is testable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    Linux,
    Other,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(target_os = "linux") {
            Os::Linux
        } else {
            Os::Other
        }
    }
}

/// Facts about the process, gathered by the caller.
#[derive(Debug, Clone)]
pub struct ProcessFacts<'a> {
    pub os: Os,
    pub exe: &'a Path,
    /// Value of `APPIMAGE` (set by the AppImage runtime).
    pub appimage_env: Option<&'a str>,
    /// Value of `FLATPAK_ID` (set inside a Flatpak sandbox).
    pub flatpak_id: Option<&'a str>,
    /// Whether the portable marker file sits next to the executable.
    pub portable_marker: bool,
}

pub fn detect(f: &ProcessFacts<'_>) -> InstallSource {
    if f.portable_marker {
        return InstallSource::Portable;
    }
    match f.os {
        Os::Windows => {
            // A debug build lives in `target`; an installed one does not.
            if is_cargo_target(f.exe) {
                InstallSource::Unknown
            } else {
                InstallSource::WindowsInstaller
            }
        }
        Os::MacOs => {
            let in_bundle = f
                .exe
                .components()
                .any(|c| c.as_os_str().to_string_lossy().ends_with(".app"));
            if in_bundle {
                InstallSource::MacApp
            } else {
                InstallSource::Unknown
            }
        }
        Os::Linux => {
            if f.flatpak_id.is_some_and(|id| !id.is_empty()) {
                InstallSource::Flatpak
            } else if f.appimage_env.is_some_and(|p| !p.is_empty()) {
                InstallSource::AppImage
            } else if f.exe.starts_with("/usr/") && !f.exe.starts_with("/usr/local/") {
                InstallSource::SystemPackage
            } else {
                InstallSource::Unknown
            }
        }
        Os::Other => InstallSource::Unknown,
    }
}

fn is_cargo_target(exe: &Path) -> bool {
    exe.components().any(|c| c.as_os_str() == "target")
}

pub fn policy(source: InstallSource) -> UpdatePolicy {
    match source {
        InstallSource::WindowsInstaller | InstallSource::MacApp | InstallSource::AppImage => {
            UpdatePolicy::InApp
        }
        InstallSource::SystemPackage => {
            UpdatePolicy::ExternalManager("your system package manager")
        }
        InstallSource::Flatpak => UpdatePolicy::ExternalManager("Flatpak"),
        InstallSource::Portable => UpdatePolicy::Manual(
            "Portable copies do not update themselves; download a newer portable build.",
        ),
        InstallSource::Unknown => UpdatePolicy::Manual(
            "This build was not installed from a Sky package; updates are not offered.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn facts<'a>(os: Os, exe: &'a Path) -> ProcessFacts<'a> {
        ProcessFacts {
            os,
            exe,
            appimage_env: None,
            flatpak_id: None,
            portable_marker: false,
        }
    }

    #[test]
    fn linux_sources() {
        let exe = PathBuf::from("/usr/bin/sky-desktop");
        assert_eq!(
            detect(&facts(Os::Linux, &exe)),
            InstallSource::SystemPackage
        );

        let mut f = facts(Os::Linux, &exe);
        f.flatpak_id = Some("dev.sky.desktop");
        assert_eq!(detect(&f), InstallSource::Flatpak);

        let tmp = PathBuf::from("/tmp/.mount_SkyXYZ/usr/bin/sky-desktop");
        let mut f = facts(Os::Linux, &tmp);
        f.appimage_env = Some("/home/u/Sky.AppImage");
        assert_eq!(detect(&f), InstallSource::AppImage);

        // An empty APPIMAGE is not an AppImage.
        f.appimage_env = Some("");
        assert_eq!(detect(&f), InstallSource::Unknown);

        let local = PathBuf::from("/usr/local/bin/sky-desktop");
        assert_eq!(detect(&facts(Os::Linux, &local)), InstallSource::Unknown);
        let dev = PathBuf::from("/home/u/Sky/target/debug/sky-desktop");
        assert_eq!(detect(&facts(Os::Linux, &dev)), InstallSource::Unknown);
    }

    #[test]
    fn flatpak_wins_over_appimage_variables() {
        let exe = PathBuf::from("/app/bin/sky-desktop");
        let mut f = facts(Os::Linux, &exe);
        f.flatpak_id = Some("dev.sky.desktop");
        f.appimage_env = Some("/x");
        assert_eq!(detect(&f), InstallSource::Flatpak);
    }

    #[test]
    fn portable_marker_beats_everything() {
        for os in [Os::Windows, Os::MacOs, Os::Linux] {
            let exe = PathBuf::from("/usr/bin/sky-desktop");
            let mut f = facts(os, &exe);
            f.portable_marker = true;
            assert_eq!(detect(&f), InstallSource::Portable);
        }
    }

    #[test]
    fn windows_and_macos_sources() {
        let win = PathBuf::from(r"C:\Users\u\AppData\Local\Sky\sky-desktop.exe");
        assert_eq!(
            detect(&facts(Os::Windows, &win)),
            InstallSource::WindowsInstaller
        );
        let win_dev = PathBuf::from("C:/src/Sky/target/release/sky-desktop.exe");
        assert_eq!(
            detect(&facts(Os::Windows, &win_dev)),
            InstallSource::Unknown
        );
        let mac = PathBuf::from("/Applications/Sky.app/Contents/MacOS/sky-desktop");
        assert_eq!(detect(&facts(Os::MacOs, &mac)), InstallSource::MacApp);
        let mac_dev = PathBuf::from("/Users/u/Sky/target/debug/sky-desktop");
        assert_eq!(detect(&facts(Os::MacOs, &mac_dev)), InstallSource::Unknown);
    }

    #[test]
    fn only_self_owned_installs_update_themselves() {
        use InstallSource::*;
        for s in [WindowsInstaller, MacApp, AppImage] {
            assert_eq!(policy(s), UpdatePolicy::InApp, "{s:?}");
        }
        assert!(matches!(
            policy(SystemPackage),
            UpdatePolicy::ExternalManager(_)
        ));
        assert!(matches!(
            policy(Flatpak),
            UpdatePolicy::ExternalManager("Flatpak")
        ));
        assert!(matches!(policy(Portable), UpdatePolicy::Manual(_)));
        assert!(matches!(policy(Unknown), UpdatePolicy::Manual(_)));
    }
}
