//! WebView rendering on Linux machines without a GPU.
//!
//! WebKitGTK's DMA-BUF renderer keeps GPU-style buffers in both processes.
//! Without a GPU they are ordinary memory: about 130 MB for nothing (see
//! `docs/research/PERFORMANCE.md`). Virtual machines, remote desktops and
//! containers are the usual case.

#[cfg(target_os = "linux")]
const DISABLE_DMABUF: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";

/// Turns the DMA-BUF renderer off when the machine has no GPU render node.
/// A value the user has set always wins. Must run before any window or
/// thread exists, because it changes the process environment.
pub fn early_setup() {
    #[cfg(target_os = "linux")]
    if std::env::var_os(DISABLE_DMABUF).is_none()
        && !has_render_node(std::path::Path::new("/dev/dri"))
    {
        std::env::set_var(DISABLE_DMABUF, "1");
    }
}

/// Whether the kernel offers a GPU for rendering (`renderD128` and up).
/// Any doubt, such as an unreadable folder, counts as a GPU: then nothing
/// changes compared with WebKitGTK's default.
#[cfg(target_os = "linux")]
fn has_render_node(dri: &std::path::Path) -> bool {
    match std::fs::read_dir(dri) {
        Ok(entries) => entries.into_iter().any(|e| {
            e.map_or(true, |e| {
                e.file_name().to_string_lossy().starts_with("renderD")
            })
        }),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::has_render_node;

    #[test]
    fn only_a_missing_render_node_counts_as_no_gpu() {
        let dir = tempfile::tempdir().unwrap();
        let dri = dir.path().join("dri");
        assert!(!has_render_node(&dri), "no /dev/dri at all");

        std::fs::create_dir(&dri).unwrap();
        std::fs::write(dri.join("card0"), "").unwrap();
        assert!(!has_render_node(&dri), "display-only device");

        std::fs::write(dri.join("renderD128"), "").unwrap();
        assert!(has_render_node(&dri));

        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(has_render_node(&file), "unreadable counts as a GPU");
    }
}
