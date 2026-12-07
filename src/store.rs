//! On-disk capture library: one folder per capture under ~/Movies/Cue.

use crate::cursor::CursorTrack;
use crate::media::{self, MediaError};
use crate::project::*;
use chrono::{DateTime, Local};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct Capture {
    pub dir: PathBuf,
    pub name: String,
    pub kind: SourceKind,
    pub created: SystemTime,
    pub duration: Option<f64>,
}

pub fn root() -> PathBuf {
    std::env::var("CUE_LIBRARY")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            dirs::video_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(std::env::temp_dir)
                .join("Cue")
        })
}

pub fn default_name(kind: SourceKind, at: DateTime<Local>) -> String {
    let label = match kind {
        SourceKind::Screenshot => "Screenshot",
        SourceKind::Recording => "Screen Recording",
    };
    format!("{label} {}", at.format("%m/%d/%y, %-I:%M %p"))
}

pub fn new_capture_dir(kind: SourceKind) -> std::io::Result<PathBuf> {
    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f");
    let prefix = if kind == SourceKind::Screenshot {
        "shot"
    } else {
        "rec"
    };
    let dir = root().join(format!("{prefix}-{stamp}"));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn project_path(dir: &Path) -> PathBuf {
    dir.join("project.json")
}

pub fn save(dir: &Path, p: &Project) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(p).map_err(std::io::Error::other)?;
    // Write then rename so a crash never leaves a half-written project.
    let tmp = dir.join("project.json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, project_path(dir))
}

pub fn load(dir: &Path) -> Result<Project, String> {
    let bytes = std::fs::read(project_path(dir))
        .map_err(|e| format!("Cannot read {}: {e}", project_path(dir).display()))?;
    serde_json::from_slice(&bytes).map_err(|e| {
        format!(
            "{} is not a valid project ({e}). The media files in that folder are untouched.",
            project_path(dir).display()
        )
    })
}

pub fn list() -> Vec<Capture> {
    let Ok(rd) = std::fs::read_dir(root()) else {
        return vec![];
    };
    let mut out: Vec<Capture> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let dir = e.path();
            let p = load(&dir).ok()?;
            let created = e
                .metadata()
                .ok()?
                .created()
                .or_else(|_| e.metadata().and_then(|m| m.modified()))
                .ok()?;
            let duration = (p.source.kind == SourceKind::Recording).then(|| p.out_duration());
            Some(Capture {
                dir,
                name: p.name,
                kind: p.source.kind,
                created,
                duration,
            })
        })
        .collect();
    out.sort_by(|a, b| b.created.cmp(&a.created));
    out
}

pub fn delete(dir: &Path) -> std::io::Result<()> {
    std::fs::remove_dir_all(dir)
}

pub fn screenshot_file(dir: &Path) -> PathBuf {
    dir.join("source.png")
}

pub fn screen_video(dir: &Path) -> PathBuf {
    dir.join("screen.mp4")
}

/// A music file copied into the project folder under `name`.
pub fn music_file(dir: &Path, name: &str) -> PathBuf {
    dir.join(name)
}

pub fn camera_video(dir: &Path) -> PathBuf {
    dir.join("camera.mp4")
}

pub fn mask_file(dir: &Path) -> PathBuf {
    dir.join("camera.mask")
}

pub fn cursor_file(dir: &Path) -> PathBuf {
    dir.join("cursor.json")
}

/// Turn a freshly captured screenshot into a saved project.
pub fn import_screenshot(dir: &Path, w: u32, h: u32, framing: Framing) -> std::io::Result<Project> {
    let source = Source {
        kind: SourceKind::Screenshot,
        width: w,
        height: h,
        fps: 0.0,
        duration: 0.0,
        has_camera: false,
        camera_offset: 0.0,
        has_system_audio: false,
        has_mic: false,
        points_w: w as f32,
        points_h: h as f32,
    };
    let mut p = Project::new(default_name(SourceKind::Screenshot, Local::now()), source);
    p.appearance = Appearance::for_framing(framing);
    save(dir, &p)?;
    Ok(p)
}

/// Turn a finished recording folder into a saved project with auto-zoom blocks.
pub fn import_recording(
    dir: &Path,
    has_system: bool,
    has_mic: bool,
    framing: Framing,
) -> Result<Project, MediaError> {
    let probe = media::probe(&screen_video(dir))?;
    #[derive(serde::Deserialize)]
    struct Meta {
        points_w: f32,
        points_h: f32,
        camera_offset: f64,
        has_camera: bool,
    }
    #[derive(serde::Deserialize)]
    struct File {
        meta: Meta,
    }
    let meta: Option<File> = std::fs::read(cursor_file(dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let (pw, ph, off, has_cam) = meta
        .map(|m| {
            (
                m.meta.points_w,
                m.meta.points_h,
                m.meta.camera_offset,
                m.meta.has_camera,
            )
        })
        .unwrap_or((
            probe.width as f32 / 2.0,
            probe.height as f32 / 2.0,
            0.0,
            false,
        ));
    let source = Source {
        kind: SourceKind::Recording,
        width: probe.width,
        height: probe.height,
        fps: probe.fps,
        duration: probe.duration,
        has_camera: has_cam && camera_video(dir).exists(),
        camera_offset: off,
        has_system_audio: has_system,
        has_mic,
        points_w: pw,
        points_h: ph,
    };
    let mut p = Project::new(default_name(SourceKind::Recording, Local::now()), source);
    p.appearance = Appearance::for_framing(framing);
    if let Some(track) = CursorTrack::load(&cursor_file(dir), &p.source) {
        p.zoom.blocks = track.auto_blocks(p.source.duration, p.zoom.auto_scale);
    }
    let (capture, presses) = crate::keys::load(&cursor_file(dir), p.source.duration);
    p.keys.capture = capture;
    p.keys.presses = presses;
    save(dir, &p).map_err(MediaError::Io)?;
    Ok(p)
}

/// Which audio tracks a phone recording asked its helper for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PhoneAudio {
    device: bool,
    mic: bool,
}

/// Fill a phone recording's `cursor.json` with the taps inferred from its activity log, so the
/// editor can zoom on them like clicks. The log stays in the file. A missing or unreadable file
/// is left alone: the recording then opens without auto zoom.
fn write_phone_touches(dir: &Path) -> std::io::Result<PhoneAudio> {
    use crate::phone::{Activity, Tap};
    #[derive(serde::Deserialize)]
    struct Meta {
        points_w: f32,
        points_h: f32,
        #[serde(default)]
        has_system_audio: bool,
        #[serde(default)]
        has_mic: bool,
    }
    #[derive(serde::Deserialize)]
    struct Log {
        meta: Meta,
        #[serde(default)]
        activity: Vec<Activity>,
    }
    let path = cursor_file(dir);
    let Some(mut raw) = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
    else {
        return Ok(PhoneAudio::default());
    };
    let Ok(log) = serde_json::from_value::<Log>(raw.clone()) else {
        return Ok(PhoneAudio::default());
    };
    let taps = Activity::taps(&log.activity);
    raw["events"] = Tap::pointer_events(&taps, log.meta.points_w, log.meta.points_h).into();
    std::fs::write(
        &path,
        serde_json::to_vec(&raw).map_err(std::io::Error::other)?,
    )?;
    Ok(PhoneAudio {
        device: log.meta.has_system_audio,
        mic: log.meta.has_mic,
    })
}

/// Turn a finished iPhone recording folder into a saved project. Taps are inferred from what
/// changed on screen and drive auto zoom; no pointer is drawn, since a phone has none.
pub fn import_phone_recording(dir: &Path) -> Result<Project, MediaError> {
    let asked = write_phone_touches(dir)?;
    // The file is the truth about audio: a track the phone never fed is not written.
    let tracks = media::audio_stream_count(&screen_video(dir));
    let has_device = asked.device && tracks >= 1;
    let has_mic = asked.mic && tracks > has_device as usize;
    let mut p = import_recording(dir, has_device, has_mic, Framing::Phone)?;
    p.cursor.visible = false;
    // Turning the pointer on shows touches as a dot rather than a mouse arrow.
    p.cursor.style = CursorShape::Circle;
    save(dir, &p).map_err(MediaError::Io)?;
    Ok(p)
}

pub fn format_duration(secs: f64) -> String {
    let s = secs.round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn relative_age(t: SystemTime) -> String {
    let secs = SystemTime::now()
        .duration_since(t)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} minutes ago", secs / 60),
        3600..=86_399 => format!("{} hours ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_round_trips_through_disk() {
        let dir = std::env::temp_dir().join(format!("cue-store-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = import_screenshot(&dir, 800, 600, Framing::Bare).unwrap();
        let back = load(&dir).unwrap();
        assert_eq!(p, back);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_project_error_names_file_and_reassures() {
        let dir = std::env::temp_dir().join(format!("cue-store-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(project_path(&dir), b"{nope").unwrap();
        let e = load(&dir).unwrap_err();
        assert!(e.contains("project.json") && e.contains("untouched"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn phone_activity_becomes_pointer_events() {
        let dir = std::env::temp_dir().join(format!("cue-store-phone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = serde_json::json!({
            "meta": { "points_w": 400.0, "points_h": 800.0, "has_system_audio": true },
            "events": [],
            "activity": [{ "t": 2.0, "a": 0.02, "x": 0.5, "y": 0.25, "w": 0.1, "h": 0.1 }],
        });
        std::fs::write(cursor_file(&dir), serde_json::to_vec(&log).unwrap()).unwrap();
        let audio = write_phone_touches(&dir).unwrap();
        assert_eq!(
            audio,
            PhoneAudio {
                device: true,
                mic: false
            }
        );
        let back: serde_json::Value =
            serde_json::from_slice(&std::fs::read(cursor_file(&dir)).unwrap()).unwrap();
        let down = back["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["k"] == "down")
            .expect("one tap");
        assert_eq!(
            (down["x"].as_f64(), down["y"].as_f64()),
            (Some(200.0), Some(200.0))
        );
        // The log survives, so taps can be inferred again.
        assert_eq!(back["activity"].as_array().map(Vec::len), Some(1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn durations_format_as_m_ss() {
        assert_eq!(format_duration(44.2), "0:44");
        assert_eq!(format_duration(125.0), "2:05");
    }
}
