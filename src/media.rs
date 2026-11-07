//! External media tools: the Swift capture helper, ffprobe, and an ffmpeg frame reader.

use crate::render::Mask8;
use serde::Deserialize;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use tiny_skia::Pixmap;

#[derive(Debug)]
pub enum MediaError {
    HelperMissing(PathBuf),
    FfmpegMissing,
    Spawn {
        tool: &'static str,
        source: std::io::Error,
    },
    Helper(String),
    Probe(String),
    Io(std::io::Error),
}

impl std::fmt::Display for MediaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MediaError::HelperMissing(p) => write!(
                f,
                "The capture helper was not found at {}. It is built by `cargo build`; rebuild the app. Existing captures are untouched.",
                p.display()
            ),
            MediaError::FfmpegMissing => write!(
                f,
                "ffmpeg was not found. Install it with `brew install ffmpeg`; recording still works, but preview and export need it."
            ),
            MediaError::Spawn { tool, source } => write!(f, "Could not start {tool}: {source}."),
            MediaError::Helper(m) => write!(f, "{m}"),
            MediaError::Probe(m) => write!(f, "Could not read the video file: {m}"),
            MediaError::Io(e) => write!(f, "File error: {e}"),
        }
    }
}

impl std::error::Error for MediaError {}

impl From<std::io::Error> for MediaError {
    fn from(e: std::io::Error) -> Self {
        MediaError::Io(e)
    }
}

pub fn ffmpeg_path() -> Option<PathBuf> {
    for p in [
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
        "/usr/bin/ffmpeg",
    ] {
        if Path::new(p).exists() {
            return Some(PathBuf::from(p));
        }
    }
    None
}

fn ffprobe_path() -> Option<PathBuf> {
    ffmpeg_path()
        .map(|p| p.with_file_name("ffprobe"))
        .filter(|p| p.exists())
}

pub fn helper_path() -> PathBuf {
    if let Ok(p) = std::env::var("REC_HELPER") {
        return PathBuf::from(p);
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("rec-helper")))
        .unwrap_or_else(|| PathBuf::from("rec-helper"))
}

// ------------------------------------------------------------------ helper

#[derive(Clone, Debug, Deserialize)]
pub struct DisplayInfo {
    pub id: u32,
    pub width: f32,
    pub height: f32,
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct WindowInfo {
    pub id: u32,
    pub title: String,
    pub app: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Default)]
pub struct Devices {
    pub displays: Vec<DisplayInfo>,
    pub windows: Vec<WindowInfo>,
    pub cameras: Vec<DeviceInfo>,
    pub mics: Vec<DeviceInfo>,
}

#[derive(Clone, Debug)]
pub enum Target {
    Display(u32),
    Window(u32),
    Area {
        display: u32,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
}

impl Target {
    pub fn spec(&self) -> String {
        match self {
            Target::Display(id) => format!("display:{id}"),
            Target::Window(id) => format!("window:{id}"),
            Target::Area {
                display,
                x,
                y,
                w,
                h,
            } => format!("area:{display}:{x}:{y}:{w}:{h}"),
        }
    }
}

pub(crate) fn helper_cmd() -> Result<Command, MediaError> {
    let p = helper_path();
    if !p.exists() {
        return Err(MediaError::HelperMissing(p));
    }
    Ok(Command::new(p))
}

fn last_event(out: &str) -> Result<serde_json::Value, MediaError> {
    let mut last = None;
    for line in out.lines() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            if v["event"] == "error" {
                return Err(MediaError::Helper(
                    v["message"]
                        .as_str()
                        .unwrap_or("unknown helper error")
                        .to_string(),
                ));
            }
            last = Some(v);
        }
    }
    last.ok_or_else(|| MediaError::Helper("The capture helper produced no output.".into()))
}

pub fn list_devices() -> Result<Devices, MediaError> {
    let out = helper_cmd()?
        .arg("list")
        .output()
        .map_err(|source| MediaError::Spawn {
            tool: "rec-helper",
            source,
        })?;
    let text = String::from_utf8_lossy(&out.stdout);
    let v = last_event(&text)?;
    serde_json::from_value(v)
        .map_err(|e| MediaError::Helper(format!("Unexpected helper output: {e}")))
}

pub fn screenshot(target: &Target, out: &Path) -> Result<(u32, u32), MediaError> {
    let o = helper_cmd()?
        .args(["screenshot", "--target", &target.spec(), "--out"])
        .arg(out)
        .output()
        .map_err(|source| MediaError::Spawn {
            tool: "rec-helper",
            source,
        })?;
    let v = last_event(&String::from_utf8_lossy(&o.stdout))?;
    Ok((
        v["width"].as_u64().unwrap_or(0) as u32,
        v["height"].as_u64().unwrap_or(0) as u32,
    ))
}

#[derive(Clone, Debug, Default)]
pub struct RecordOptions {
    pub camera: Option<String>,
    pub mic: Option<String>,
    pub system_audio: bool,
    pub fps: u32,
}

pub struct Recording {
    child: Child,
    stdin: Option<ChildStdin>,
    pub dir: PathBuf,
}

impl Recording {
    pub fn start(
        target: &Target,
        dir: &Path,
        opts: &RecordOptions,
    ) -> Result<Recording, MediaError> {
        let mut cmd = helper_cmd()?;
        cmd.args(["record", "--target", &target.spec(), "--out"])
            .arg(dir);
        cmd.args(["--fps", &opts.fps.max(1).to_string()]);
        if let Some(c) = &opts.camera {
            cmd.args(["--camera", c]);
        }
        if let Some(m) = &opts.mic {
            cmd.args(["--mic", m]);
        }
        if opts.system_audio {
            cmd.arg("--system-audio");
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|source| MediaError::Spawn {
                tool: "rec-helper",
                source,
            })?;
        let stdin = child.stdin.take();
        // Wait for "started" (or an error) so callers know capture is live.
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| MediaError::Helper("no helper stdout".into()))?;
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                let _ = child.wait();
                return Err(MediaError::Helper(
                    "The capture helper exited before recording started.".into(),
                ));
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                match v["event"].as_str() {
                    Some("started") => {
                        if v["excluded_apps"].as_u64() == Some(0) {
                            eprintln!(
                                "rec-helper could not find Rec among running apps; its HUD may appear in this recording."
                            );
                        }
                        break;
                    }
                    Some("error") => {
                        let _ = child.wait();
                        return Err(MediaError::Helper(
                            v["message"]
                                .as_str()
                                .unwrap_or("recording failed")
                                .to_string(),
                        ));
                    }
                    _ => {}
                }
            }
        }
        // Keep draining stdout so the helper never blocks on a full pipe.
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = reader.read_to_end(&mut sink);
        });
        Ok(Recording {
            child,
            stdin,
            dir: dir.to_path_buf(),
        })
    }

    /// Stop writing samples until `resume`; the paused time is cut from the files.
    pub fn pause(&mut self) -> Result<(), MediaError> {
        self.send(b"pause\n")
    }

    pub fn resume(&mut self) -> Result<(), MediaError> {
        self.send(b"resume\n")
    }

    fn send(&mut self, line: &[u8]) -> Result<(), MediaError> {
        let s = self.stdin.as_mut().ok_or_else(|| {
            MediaError::Helper("The capture helper is no longer listening; stop the recording to save what was captured.".into())
        })?;
        s.write_all(line)?;
        s.flush()?;
        Ok(())
    }

    /// Finalise files. Blocks until the helper has flushed the writers.
    pub fn stop(mut self) -> Result<PathBuf, MediaError> {
        if let Some(mut s) = self.stdin.take() {
            let _ = s.write_all(b"stop\n");
        }
        let status = self.child.wait()?;
        if !status.success() {
            return Err(MediaError::Helper(
                "The capture helper reported an error while finishing. The partial recording, if any, is in its folder.".into(),
            ));
        }
        Ok(self.dir)
    }
}

/// Id of the frontmost normal window that is not ours.
pub fn frontmost_window() -> Result<u32, MediaError> {
    let o = helper_cmd()?
        .arg("frontmost")
        .output()
        .map_err(|source| MediaError::Spawn {
            tool: "rec-helper",
            source,
        })?;
    let v = last_event(&String::from_utf8_lossy(&o.stdout))?;
    v["id"]
        .as_u64()
        .map(|i| i as u32)
        .ok_or_else(|| MediaError::Helper("The helper did not return a window id.".into()))
}

/// Options for a web-page capture. `full_page` scrolls the document; otherwise the viewport is `width`×`height`.
pub struct WebOptions {
    pub width: u32,
    pub height: u32,
    pub full_page: bool,
    pub dark: bool,
    pub hide_chat: bool,
    pub hide_cookies: bool,
}

/// Render a web page to a PNG with WebKit.
pub fn webshot(url: &str, out: &Path, opt: &WebOptions) -> Result<(u32, u32), MediaError> {
    let mut cmd = helper_cmd()?;
    cmd.args(["webshot", "--url", url, "--out"])
        .arg(out)
        .arg("--width")
        .arg(opt.width.to_string())
        .arg("--height")
        .arg(opt.height.to_string());
    if opt.full_page {
        cmd.arg("--full");
    }
    if opt.dark {
        cmd.arg("--dark");
    }
    if opt.hide_chat {
        cmd.arg("--hide-chat");
    }
    if opt.hide_cookies {
        cmd.arg("--hide-cookies");
    }
    let o = cmd
        .output()
        .map_err(|source| MediaError::Spawn {
            tool: "rec-helper",
            source,
        })?;
    let v = last_event(&String::from_utf8_lossy(&o.stdout))?;
    Ok((
        v["width"].as_u64().unwrap_or(0) as u32,
        v["height"].as_u64().unwrap_or(0) as u32,
    ))
}

/// Run person segmentation over a camera video; writes the raw mask file.
pub fn segment(camera: &Path, out: &Path) -> Result<(), MediaError> {
    let o = helper_cmd()?
        .args(["segment", "--in"])
        .arg(camera)
        .arg("--out")
        .arg(out)
        .output()
        .map_err(|source| MediaError::Spawn {
            tool: "rec-helper",
            source,
        })?;
    last_event(&String::from_utf8_lossy(&o.stdout)).map(|_| ())
}

pub struct MaskTrack {
    pub w: u32,
    pub h: u32,
    pub fps: f32,
    frames: Vec<u8>,
    count: usize,
}

impl MaskTrack {
    pub fn load(path: &Path) -> Option<MaskTrack> {
        let b = std::fs::read(path).ok()?;
        if b.len() < 16 {
            return None;
        }
        let rd = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let (w, h, count, fps) = (rd(0), rd(4), rd(8) as usize, rd(12));
        let body = b[16..].to_vec();
        if body.len() < w as usize * h as usize * count {
            return None;
        }
        Some(MaskTrack {
            w,
            h,
            fps: fps.max(1) as f32,
            frames: body,
            count,
        })
    }

    pub fn at(&self, t: f64) -> Option<Mask8> {
        if self.count == 0 {
            return None;
        }
        let i = ((t.max(0.0) * self.fps as f64) as usize).min(self.count - 1);
        let n = (self.w * self.h) as usize;
        Some(Mask8 {
            w: self.w,
            h: self.h,
            data: self.frames[i * n..(i + 1) * n].to_vec(),
        })
    }
}

// ------------------------------------------------------------------ probe

#[derive(Clone, Debug)]
pub struct Probe {
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub duration: f64,
}

pub fn probe(path: &Path) -> Result<Probe, MediaError> {
    let ffprobe = ffprobe_path().ok_or(MediaError::FfmpegMissing)?;
    let out = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,r_frame_rate,duration:format=duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .map_err(|source| MediaError::Spawn {
            tool: "ffprobe",
            source,
        })?;
    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| MediaError::Probe(e.to_string()))?;
    let s = &v["streams"][0];
    let width = s["width"]
        .as_u64()
        .ok_or_else(|| MediaError::Probe(format!("{} has no video stream", path.display())))?
        as u32;
    let height = s["height"].as_u64().unwrap_or(0) as u32;
    let fps = s["r_frame_rate"]
        .as_str()
        .and_then(|r| {
            let (a, b) = r.split_once('/')?;
            Some(a.parse::<f32>().ok()? / b.parse::<f32>().ok()?.max(1.0))
        })
        .unwrap_or(30.0);
    let duration = v["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok())
        .or_else(|| s["duration"].as_str().and_then(|d| d.parse().ok()))
        .unwrap_or(0.0);
    Ok(Probe {
        width,
        height,
        fps,
        duration,
    })
}

/// Silent spans of the mic track, for "hide camera during silence".
pub fn silence_spans(path: &Path, audio_stream: usize) -> Vec<(f64, f64)> {
    let Some(ff) = ffmpeg_path() else {
        return vec![];
    };
    let out = Command::new(ff)
        .args(["-hide_banner", "-nostats", "-i"])
        .arg(path)
        .args([
            "-map",
            &format!("0:a:{audio_stream}"),
            "-af",
            "silencedetect=n=-38dB:d=0.6",
            "-f",
            "null",
            "-",
        ])
        .output();
    let Ok(out) = out else { return vec![] };
    let text = String::from_utf8_lossy(&out.stderr);
    let mut spans = vec![];
    let mut start: Option<f64> = None;
    for line in text.lines() {
        if let Some(i) = line.find("silence_start: ") {
            start = line[i + 15..].trim().parse().ok();
        } else if let Some(i) = line.find("silence_end: ") {
            let end: Option<f64> = line[i + 13..]
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok());
            if let (Some(s), Some(e)) = (start.take(), end) {
                spans.push((s, e));
            }
        }
    }
    if let Some(s) = start {
        spans.push((s, f64::MAX));
    }
    spans
}

// ------------------------------------------------------------------ frame reader

/// Streams decoded RGBA frames from ffmpeg, scaled to (w,h).
pub struct VideoReader {
    child: Child,
    out: BufReader<std::process::ChildStdout>,
    pub w: u32,
    pub h: u32,
    pub fps: f32,
    /// Source time of the next frame `read` will return.
    pub next_t: f64,
    buf: Vec<u8>,
}

impl VideoReader {
    pub fn open(
        path: &Path,
        start: f64,
        w: u32,
        h: u32,
        fps: f32,
    ) -> Result<VideoReader, MediaError> {
        let ff = ffmpeg_path().ok_or(MediaError::FfmpegMissing)?;
        let (w, h) = (w.max(2) & !1, h.max(2) & !1);
        let mut child = Command::new(ff)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                &format!("{start:.4}"),
                "-i",
            ])
            .arg(path)
            .args([
                "-an",
                "-vf",
                // Drop to the target rate before scaling: scaling every source frame first was
                // the main cost (3K HEVC at 60 fps decoded at ~30 fps).
                &format!("fps={fps},scale={w}:{h}:flags=bicubic"),
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .spawn()
            .map_err(|source| MediaError::Spawn {
                tool: "ffmpeg",
                source,
            })?;
        let out = BufReader::with_capacity(
            1 << 20,
            child
                .stdout
                .take()
                .ok_or_else(|| MediaError::Helper("no ffmpeg stdout".into()))?,
        );
        Ok(VideoReader {
            child,
            out,
            w,
            h,
            fps,
            next_t: start,
            buf: vec![0; (w * h * 4) as usize],
        })
    }

    pub fn read(&mut self) -> Option<Pixmap> {
        self.out.read_exact(&mut self.buf).ok()?;
        self.next_t += 1.0 / self.fps as f64;
        let mut pm = Pixmap::new(self.w, self.h)?;
        pm.data_mut().copy_from_slice(&self.buf);
        Some(pm)
    }
}

impl Drop for VideoReader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Single frame at `t` (used for thumbnails and stills).
pub fn frame_at(path: &Path, t: f64, w: u32, h: u32) -> Option<Pixmap> {
    VideoReader::open(path, t, w, h, 30.0).ok()?.read()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_specs_match_helper_grammar() {
        assert_eq!(Target::Display(1).spec(), "display:1");
        assert_eq!(Target::Window(7).spec(), "window:7");
        assert_eq!(
            Target::Area {
                display: 1,
                x: 10.0,
                y: 20.0,
                w: 300.0,
                h: 200.0
            }
            .spec(),
            "area:1:10:20:300:200"
        );
    }

    #[test]
    fn last_event_surfaces_helper_errors() {
        let e = last_event("{\"event\":\"started\"}\n{\"event\":\"error\",\"message\":\"boom\"}\n")
            .unwrap_err();
        assert!(e.to_string().contains("boom"));
    }

    #[test]
    fn mask_track_round_trips_header() {
        let dir = std::env::temp_dir().join("rec-mask-test.bin");
        let mut b = vec![];
        for v in [2u32, 2, 2, 30] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&[0, 64, 128, 255, 1, 2, 3, 4]);
        std::fs::write(&dir, b).unwrap();
        let m = MaskTrack::load(&dir).unwrap();
        assert_eq!(m.at(0.0).unwrap().data, vec![0, 64, 128, 255]);
        assert_eq!(m.at(1.0).unwrap().data, vec![1, 2, 3, 4]);
        let _ = std::fs::remove_file(dir);
    }
}
