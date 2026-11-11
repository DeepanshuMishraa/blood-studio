//! Fire-and-forget UI sounds, honouring user settings.
//!
//! Played in-process with NSSound rather than via `afplay`: recordings leave Cue's own audio
//! out, but a separate `afplay` process would be captured as system audio.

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
    use objc2::AnyThread;
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSString;

    let path = Resources::dir().join("sounds").join(file);
    if !path.exists() {
        eprintln!("Sound {} is missing; nothing played.", path.display());
        return;
    }
    let ns_path = NSString::from_str(&path.to_string_lossy());
    let Some(sound) = NSSound::initWithContentsOfFile_byReference(NSSound::alloc(), &ns_path, true)
    else {
        eprintln!("Could not load sound {}; nothing played.", path.display());
        return;
    };
    sound.setVolume(volume.clamp(0.0, 1.0));
    if !sound.play() {
        eprintln!("Could not play {}.", path.display());
        return;
    }
    // NSSound stops when released; keep each one alive until it has finished.
    PLAYING.with(|p| {
        let mut p = p.borrow_mut();
        p.retain(|s| s.isPlaying());
        p.push(sound);
    });
}

thread_local! {
    static PLAYING: std::cell::RefCell<Vec<objc2::rc::Retained<objc2_app_kit::NSSound>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}
