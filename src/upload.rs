//! Bringing a screenshot or screen recording made elsewhere into the library, so it can be
//! edited like a capture. Uploads carry no pointer data, so they open without auto zoom.

use crate::media::{self, MediaError};
use crate::project::{Framing, SourceKind, ZoomMode};
use crate::store;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What an uploaded file is, judged by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Upload {
    Image,
    Video,
}

#[derive(Debug)]
pub enum UploadError {
    Unsupported(PathBuf),
    Folder(std::io::Error),
    Copy {
        from: PathBuf,
        source: std::io::Error,
    },
    Convert {
        path: PathBuf,
        tool: &'static str,
        detail: String,
    },
    Unreadable {
        path: PathBuf,
        detail: String,
    },
    Media(MediaError),
    Project(std::io::Error),
}

impl std::fmt::Display for UploadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        const INTACT: &str = "Your file is unchanged and nothing was added to the library.";
        match self {
            UploadError::Unsupported(p) => write!(
                f,
                "{} is not an image or video Cue can open. Use PNG, JPEG, HEIC, WebP, TIFF, GIF, MP4, MOV, M4V, WebM or MKV.",
                name(p)
            ),
            UploadError::Folder(e) => write!(
                f,
                "Could not create a library folder for the upload: {e}. Check free space in {}. {INTACT}",
                store::root().display()
            ),
            UploadError::Copy { from, source } => {
                write!(
                    f,
                    "Could not copy {} into the library: {source}. {INTACT}",
                    name(from)
                )
            }
            UploadError::Convert { path, tool, detail } => {
                write!(
                    f,
                    "{tool} could not convert {}: {detail}. {INTACT}",
                    name(path)
                )
            }
            UploadError::Unreadable { path, detail } => write!(
                f,
                "Could not read {} as an image: {detail}. The file may be damaged. {INTACT}",
                name(path)
            ),
            UploadError::Media(e) => write!(f, "{e} {INTACT}"),
            UploadError::Project(e) => {
                write!(
                    f,
                    "Could not save the project for the upload: {e}. {INTACT}"
                )
            }
        }
    }
}

impl std::error::Error for UploadError {}

fn name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

impl Upload {
    const IMAGES: [&'static str; 8] = ["png", "jpg", "jpeg", "heic", "webp", "tiff", "tif", "gif"];
    const VIDEOS: [&'static str; 5] = ["mp4", "mov", "m4v", "webm", "mkv"];

    /// Every extension the file picker offers.
    pub fn extensions() -> Vec<&'static str> {
        Self::IMAGES.into_iter().chain(Self::VIDEOS).collect()
    }

    pub fn of(path: &Path) -> Option<Upload> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if Self::IMAGES.contains(&ext.as_str()) {
            Some(Upload::Image)
        } else if Self::VIDEOS.contains(&ext.as_str()) {
            Some(Upload::Video)
        } else {
            None
        }
    }

    /// Copy `path` into a new library folder and save a project for it. Returns the folder.
    /// Blocks while a video is rewrapped (or, for unusual codecs, re-encoded).
    pub fn import(path: &Path) -> Result<PathBuf, UploadError> {
        let kind = Upload::of(path).ok_or_else(|| UploadError::Unsupported(path.to_path_buf()))?;
        let dir = store::new_capture_dir(match kind {
            Upload::Image => SourceKind::Screenshot,
            Upload::Video => SourceKind::Recording,
        })
        .map_err(UploadError::Folder)?;
        let done = match kind {
            Upload::Image => import_image(path, &dir),
            Upload::Video => import_video(path, &dir),
        };
        match done {
            Ok(()) => Ok(dir),
            Err(e) => {
                // Leave no half-made capture behind.
                let _ = store::delete(&dir);
                Err(e)
            }
        }
    }
}

fn title(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy().trim().to_string();
    (!stem.is_empty()).then_some(stem)
}

fn import_image(path: &Path, dir: &Path) -> Result<(), UploadError> {
    let out = store::screenshot_file(dir);
    let is_png = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if is_png {
        std::fs::copy(path, &out).map_err(|source| UploadError::Copy {
            from: path.to_path_buf(),
            source,
        })?;
    } else {
        // sips ships with macOS and reads everything Preview does, HEIC included.
        run(
            Command::new("/usr/bin/sips")
                .args(["-s", "format", "png"])
                .arg(path)
                .arg("--out")
                .arg(&out),
            "sips",
            path,
        )?;
    }
    let (w, h) = image::image_dimensions(&out).map_err(|e| UploadError::Unreadable {
        path: path.to_path_buf(),
        detail: e.to_string(),
    })?;
    let mut p = store::import_screenshot(dir, w, h, Framing::for_upload(w, h))
        .map_err(UploadError::Project)?;
    if let Some(t) = title(path) {
        p.name = t;
        store::save(dir, &p).map_err(UploadError::Project)?;
    }
    Ok(())
}

fn import_video(path: &Path, dir: &Path) -> Result<(), UploadError> {
    let ffmpeg = media::ffmpeg_path().ok_or(UploadError::Media(MediaError::FfmpegMissing))?;
    let out = store::screen_video(dir);
    let base = || {
        let mut c = Command::new(&ffmpeg);
        c.args(["-v", "error", "-nostdin", "-y", "-i"])
            .arg(path)
            .args(["-map", "0:v:0", "-map", "0:a:0?"]);
        c
    };
    // Rewrapping keeps the original quality and takes a moment. A clip stored turned (a phone
    // camera) is re-encoded upright instead, as is anything MP4 cannot hold.
    let rewrapped = !media::is_rotated(path)
        && run(
            base()
                .args(["-c", "copy", "-movflags", "+faststart"])
                .arg(&out),
            "ffmpeg",
            path,
        )
        .is_ok();
    if !rewrapped {
        run(
            base()
                .args([
                    "-c:v",
                    "h264_videotoolbox",
                    "-q:v",
                    "70",
                    "-pix_fmt",
                    "yuv420p",
                ])
                .args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"])
                .arg(&out),
            "ffmpeg",
            path,
        )?;
    }
    let has_audio = media::audio_stream_count(&out) > 0;
    let size = media::probe(&out).map_err(UploadError::Media)?;
    let framing = Framing::for_upload(size.width, size.height);
    let mut p =
        store::import_recording(dir, has_audio, false, framing).map_err(UploadError::Media)?;
    // Auto zoom follows recorded clicks; an upload has none.
    p.zoom.mode = ZoomMode::Manual;
    if let Some(t) = title(path) {
        p.name = t;
    }
    store::save(dir, &p).map_err(UploadError::Project)
}

/// Run a converter to completion; its stderr becomes the error detail.
fn run(cmd: &mut Command, tool: &'static str, path: &Path) -> Result<(), UploadError> {
    let convert = |detail: String| UploadError::Convert {
        path: path.to_path_buf(),
        tool,
        detail,
    };
    let out = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| convert(format!("it could not be started ({e})")))?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let last = stderr.lines().rev().find(|l| !l.trim().is_empty());
    Err(convert(last.map(|l| l.trim().to_string()).unwrap_or_else(
        || format!("it exited with {}", out.status),
    )))
}

#[cfg(test)]
mod tests {
    use super::{Upload, UploadError};
    use crate::project::{SourceKind, ZoomMode};
    use crate::store;
    use std::path::Path;
    use std::process::Command;

    #[test]
    fn kind_follows_the_extension_whatever_its_case() {
        assert_eq!(Upload::of(Path::new("a/Shot.PNG")), Some(Upload::Image));
        assert_eq!(Upload::of(Path::new("clip.MOV")), Some(Upload::Video));
        assert_eq!(Upload::of(Path::new("notes.txt")), None);
        assert_eq!(Upload::of(Path::new("no-extension")), None);
    }

    #[test]
    fn unsupported_files_are_refused_and_named() {
        let e = Upload::import(Path::new("/tmp/notes.txt")).unwrap_err();
        assert!(matches!(e, UploadError::Unsupported(_)));
        assert!(e.to_string().contains("notes.txt"));
    }

    /// An uploaded image and video each become a project named after the file; the video opens
    /// with manual zoom because it has no pointer track.
    #[test]
    fn uploads_become_projects() {
        let Some(ff) = crate::media::ffmpeg_path() else {
            return;
        };
        let tmp = std::env::temp_dir().join(format!("cue-upload-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();

        let jpg = tmp.join("Home screen.jpg");
        image::RgbImage::from_pixel(64, 48, image::Rgb([200, 40, 40]))
            .save(&jpg)
            .unwrap();
        let dir = Upload::import(&jpg).unwrap();
        let p = store::load(&dir).unwrap();
        assert_eq!(p.name, "Home screen");
        assert_eq!(
            (p.source.kind, p.source.width, p.source.height),
            (SourceKind::Screenshot, 64, 48)
        );
        assert!(store::screenshot_file(&dir).exists());
        assert_eq!(p.appearance.device, None);
        store::delete(&dir).unwrap();

        let shot = tmp.join("Phone.png");
        image::RgbImage::from_pixel(393, 852, image::Rgb([40, 40, 200]))
            .save(&shot)
            .unwrap();
        let dir = Upload::import(&shot).unwrap();
        let p = store::load(&dir).unwrap();
        assert_eq!(
            p.appearance.device,
            Some(crate::project::Device::IPhone18ProMax)
        );
        store::delete(&dir).unwrap();

        let mov = tmp.join("demo.mov");
        let made = Command::new(&ff)
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=320x240:r=30:d=1",
            ])
            .args([
                "-f",
                "lavfi",
                "-i",
                "sine=d=1",
                "-c:v",
                "h264_videotoolbox",
                "-c:a",
                "aac",
            ])
            .arg(&mov)
            .status()
            .unwrap()
            .success();
        assert!(made, "could not make the test clip");
        let dir = Upload::import(&mov).unwrap();
        let p = store::load(&dir).unwrap();
        assert_eq!(p.name, "demo");
        assert_eq!(p.source.kind, SourceKind::Recording);
        assert_eq!((p.source.width, p.source.height), (320, 240));
        assert!(p.source.has_system_audio && !p.source.has_mic);
        assert_eq!(p.zoom.mode, ZoomMode::Manual);
        assert!(p.zoom.blocks.is_empty());
        assert!(!store::cursor_file(&dir).exists());
        store::delete(&dir).unwrap();
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
