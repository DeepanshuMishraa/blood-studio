//! Fire-and-forget UI sounds via `afplay` (ships with macOS), honouring user settings.

use crate::resources::Resources;
use crate::settings::{AppSettings, SoundEvent};

/// Play the sound configured for `event`, if sounds are on.
pub fn play(event: SoundEvent, cx: &gpui_kit::App) {
    let Some(s) = cx.try_global::<AppSettings>() else {
        return;
    };
    let sounds = &s.settings.sounds;
    if !sounds.enabled {
        return;
    }
    if let Some(file) = sounds.file_for(event) {
        play_file(&file, sounds.volume);
    }
}

/// Play a file from `assets/sounds` at `volume` (0..=1). Used for previews in Settings too.
pub fn play_file(file: &str, volume: f32) {
    let path = Resources::dir().join("sounds").join(file);
    if !path.exists() {
        eprintln!("Sound {} is missing; nothing played.", path.display());
        return;
    }
    let spawned = std::process::Command::new("/usr/bin/afplay")
        .arg("-v")
        .arg(format!("{:.2}", volume.clamp(0.0, 1.0)))
        .arg(&path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    match spawned {
        // Reap in the background so finished players don't linger as zombies.
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => eprintln!("Could not play {}: {e}", path.display()),
    }
}
