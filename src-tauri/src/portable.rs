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

#[cfg(test)]
mod tests {
    use super::{marker_root_for, data_root};
    use std::fs;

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
}
