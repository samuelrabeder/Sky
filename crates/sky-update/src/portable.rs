//! Portable mode: a copy of Sky that keeps its data next to the executable.
//!
//! A file named [`MARKER`] beside the executable (beside the `.app` bundle on
//! macOS) switches it on. Data, configuration and the WebView profile then
//! live in `sky-data/` inside that folder, so the copy can be moved or
//! deleted as a unit. API keys stay in the operating system's credential
//! store; that is deliberate (see docs/DISTRIBUTION.md).

use std::path::{Path, PathBuf};

/// Name of the marker file.
pub const MARKER: &str = "sky-portable";
/// Folder created next to the marker.
pub const DATA_FOLDER: &str = "sky-data";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableDirs {
    pub root: PathBuf,
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
    /// Sky's own log file (`sky.log`).
    pub log_dir: PathBuf,
    /// Caches that would otherwise go to the user's cache folder.
    pub cache_dir: PathBuf,
    /// WebView profile (local storage, cache). Redirected on Windows and
    /// Linux; WKWebView on macOS cannot be pointed at a folder.
    pub webview_dir: PathBuf,
}

/// The folder that holds the marker for an executable at `exe`. Inside an
/// AppImage the executable sits in a temporary mount, so the folder of the
/// `.AppImage` file itself (`appimage`, from the `APPIMAGE` variable) counts.
pub fn marker_folder(exe: &Path, appimage: Option<&Path>) -> Option<PathBuf> {
    if let Some(file) = appimage.filter(|p| !p.as_os_str().is_empty()) {
        return file.parent().map(Path::to_path_buf);
    }
    // macOS: .../Sky.app/Contents/MacOS/sky-desktop -> the folder with Sky.app
    let mut ancestors = exe.ancestors();
    if let Some(app) =
        ancestors.find(|p| p.extension().is_some_and(|e| e == "app") && p.file_name().is_some())
    {
        return app.parent().map(Path::to_path_buf);
    }
    exe.parent().map(Path::to_path_buf)
}

/// Returns the portable directories when the marker exists.
pub fn detect(exe: &Path, appimage: Option<&Path>) -> Option<PortableDirs> {
    let folder = marker_folder(exe, appimage)?;
    // A marker that is a directory or a symlink does not count.
    let meta = std::fs::symlink_metadata(folder.join(MARKER)).ok()?;
    if !meta.is_file() {
        return None;
    }
    let root = folder.join(DATA_FOLDER);
    Some(PortableDirs {
        data_dir: root.join("data"),
        config_dir: root.join("config"),
        log_dir: root.join("logs"),
        cache_dir: root.join("caches"),
        webview_dir: root.join("webview"),
        root,
    })
}

/// Creates the directories.
pub fn prepare(dirs: &PortableDirs) -> std::io::Result<()> {
    for d in [
        &dirs.data_dir,
        &dirs.config_dir,
        &dirs.log_dir,
        &dirs.cache_dir,
        &dirs.webview_dir,
    ] {
        std::fs::create_dir_all(d)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_next_to_the_executable_enables_portable_mode() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("sky-desktop");
        assert_eq!(detect(&exe, None), None, "no marker, no portable mode");

        std::fs::write(dir.path().join(MARKER), b"").unwrap();
        let dirs = detect(&exe, None).expect("marker present");
        assert_eq!(dirs.root, dir.path().join("sky-data"));
        assert_eq!(dirs.data_dir, dir.path().join("sky-data/data"));
        prepare(&dirs).unwrap();
        assert!(dirs.config_dir.is_dir() && dirs.webview_dir.is_dir());
        assert_eq!(dirs.log_dir, dir.path().join("sky-data/logs"));
        assert!(dirs.log_dir.is_dir() && dirs.cache_dir.is_dir());
        prepare(&dirs).unwrap(); // idempotent
    }

    #[test]
    fn a_marker_directory_does_not_count() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(MARKER)).unwrap();
        assert_eq!(detect(&dir.path().join("sky-desktop"), None), None);
    }

    #[test]
    fn macos_bundles_look_beside_the_app() {
        let exe = Path::new("/Volumes/X/Sky.app/Contents/MacOS/sky-desktop");
        assert_eq!(marker_folder(exe, None), Some(PathBuf::from("/Volumes/X")));
        let plain = Path::new("/opt/sky/sky-desktop");
        assert_eq!(marker_folder(plain, None), Some(PathBuf::from("/opt/sky")));
    }

    #[test]
    fn an_appimage_looks_beside_the_appimage_file_not_its_mount() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("Sky.AppImage");
        std::fs::write(dir.path().join(MARKER), b"").unwrap();
        let mounted = Path::new("/tmp/.mount_SkyAbc/usr/bin/sky-desktop");
        let dirs = detect(mounted, Some(&image)).expect("marker beside the AppImage");
        assert_eq!(dirs.root, dir.path().join("sky-data"));
        assert_eq!(
            detect(mounted, None),
            None,
            "without APPIMAGE the mount is searched"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_marker_symlink_does_not_count() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("elsewhere");
        std::fs::write(&target, b"").unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join(MARKER)).unwrap();
        assert_eq!(detect(&dir.path().join("sky-desktop"), None), None);
    }
}
