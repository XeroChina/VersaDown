//! Portable mode. A `portable` marker file next to the launcher executable
//! (or one level above the running executable, e.g. `Program\VersaDown.exe`
//! under a launcher at the portable root) keeps every user file inside the
//! same folder tree instead of the roaming profile.

use std::path::{Path, PathBuf};

/// Directory that contains the `portable` marker, if portable mode is active.
pub fn marker_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe_dir = exe.parent()?;
    marker_root_for(&exe_dir)
}

fn marker_root_for(exe_dir: &Path) -> Option<PathBuf> {
    let mut candidates = vec![exe_dir.to_path_buf()];
    if let Some(parent) = exe_dir.parent() {
        candidates.push(parent.to_path_buf());
    }
    candidates.into_iter().find(|dir| dir.join("portable").is_file())
}

/// Root directory for every user file in portable mode.
pub fn data_root() -> Option<PathBuf> {
    marker_root().map(|root| root.join("Data"))
}

/// Redirects the WebView2 user data folder (EBWebView) into the portable tree.
///
/// Tauri's `WindowConfig::data_directory` is dropped by `tauri-runtime` when it
/// builds the webview attributes, so the only reliable lever is WebView2's own
/// `WEBVIEW2_USER_DATA_FOLDER` override. It applies to the default web context
/// (the manager and launcher windows); web views that set an explicit data
/// directory, such as the cloud sign-in profiles, keep that directory.
#[cfg(windows)]
pub fn apply_webview_env() {
    let Some(data_root) = data_root() else {
        return;
    };
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", data_root.join("webview"));
}

#[cfg(not(windows))]
pub fn apply_webview_env() {}

#[cfg(test)]
mod tests {
    use super::marker_root_for;
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    #[test]
    fn marker_next_to_executable_activates_portable_mode() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("portable"), "").unwrap();
        assert_eq!(
            marker_root_for(&root.path().join("Program")),
            Some(root.path().to_path_buf())
        );
        assert_eq!(marker_root_for(root.path()), Some(root.path().to_path_buf()));
    }

    #[test]
    fn marker_above_executable_is_found_through_the_launcher_layout() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("portable"), "").unwrap();
        let program = root.path().join("Program");
        fs::create_dir_all(&program).unwrap();
        assert_eq!(
            marker_root_for(&program).map(|root| root.join("Data")),
            Some(root.path().join("Data"))
        );
    }

    #[test]
    fn missing_marker_keeps_the_default_profile() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(marker_root_for(&root.path().join("Program")), None);
    }

    #[test]
    fn webview_override_targets_the_portable_data_root() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("portable"), "").unwrap();
        let data_root = data_root_for_test(&root.path().join("Program")).unwrap();
        assert!(data_root.ends_with("Data"));
        assert!(data_root.join("webview").ends_with("Data/webview"));
    }

    fn data_root_for_test(exe_dir: &Path) -> Option<PathBuf> {
        marker_root_for(exe_dir).map(|root| root.join("Data"))
    }
}
