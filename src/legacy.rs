//! The app used to be called Rec. Move its library and settings to the Cue locations once, so
//! existing captures and preferences carry over. Nothing moves when the Cue location already
//! exists, so a later run never overwrites newer data.

use std::path::{Path, PathBuf};

/// Run before anything reads the library or settings.
pub fn migrate() {
    if std::env::var_os("CUE_LIBRARY").is_none() {
        if let Some(movies) = dirs::video_dir().or_else(dirs::home_dir) {
            move_once(&movies.join("Rec"), &movies.join("Cue"));
        }
    }
    if let Some(config) = dirs::config_dir() {
        move_once(&config.join("rec"), &config.join("cue"));
    }
}

fn move_once(from: &Path, to: &PathBuf) {
    if !from.is_dir() || to.exists() {
        return;
    }
    if let Err(e) = std::fs::rename(from, to) {
        eprintln!(
            "Could not move {} to {}: {e}. Your data is still in the old folder; move it by hand to see it in Cue.",
            from.display(),
            to.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::move_once;

    #[test]
    fn moves_the_old_folder_only_when_the_new_one_is_missing() {
        let root = std::env::temp_dir().join(format!("cue-legacy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("Rec"), root.join("Cue"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("a"), b"1").unwrap();

        move_once(&old, &new);
        assert!(!old.exists());
        assert_eq!(std::fs::read(new.join("a")).unwrap(), b"1");

        // A second Rec folder never replaces the Cue one.
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("a"), b"2").unwrap();
        move_once(&old, &new);
        assert_eq!(std::fs::read(new.join("a")).unwrap(), b"1");
        assert!(old.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
