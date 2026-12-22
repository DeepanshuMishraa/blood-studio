//! External media tools: the Swift capture helper, ffprobe, and an ffmpeg frame reader.

use crate::render::Mask8;
use serde::Deserialize;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;
use tiny_skia::Pixmap;

/// Append OCR diagnostics without recording recognized text. Kept in the user's log folder so
/// failures are inspectable even when the GUI has no console attached.
pub(crate) fn log_ocr_event(event: &str) {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let dir = PathBuf::from(home).join("Library/Logs/Cue");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("ocr-debug.log");
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let _ = writeln!(file, "{unix_ms} {event}");
}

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
    /// The helper accepted the request but never answered, so it is unusable.
    Timeout {
        what: &'static str,
        secs: u64,
    },
}

impl MediaError {
    /// Whether the shared helper can't be trusted for later requests after this error.
    fn retires_service(&self) -> bool {
        matches!(self, MediaError::Io(_) | MediaError::Timeout { .. })
    }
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
            MediaError::Timeout { what, secs } => write!(
                f,
                "The capture helper stopped answering {secs}s into {what}. Nothing was captured; try again."
            ),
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
    if let Ok(p) = std::env::var("CUE_HELPER") {
        return PathBuf::from(p);
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("cue-helper")))
        .unwrap_or_else(|| PathBuf::from("cue-helper"))
}

// ------------------------------------------------------------------ helper

/// Only the end-to-end test reads displays; the app finds them in-process (`screens`).
#[allow(dead_code)]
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
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Default)]
pub struct Devices {
    #[allow(dead_code)]
    pub displays: Vec<DisplayInfo>,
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
    /// The whole screen of an iPhone or iPad on a cable, by its capture-device id.
    Phone(String),
}

impl Target {
    /// A whole display opens edge to edge; a window or area opens on a background, and a
    /// phone inside the iPhone mockup.
    pub fn framing(&self) -> crate::project::Framing {
        match self {
            Target::Display(_) => crate::project::Framing::Bare,
            Target::Window(_) | Target::Area { .. } => crate::project::Framing::Framed,
            Target::Phone(_) => crate::project::Framing::Phone,
        }
    }

    pub fn spec(&self) -> String {
        match self {
            Target::Display(id) => format!("display:{id}"),
            Target::Window(id) => format!("window:{id}"),
            Target::Phone(id) => format!("phone:{id}"),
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
            tool: "cue-helper",
            source,
        })?;
    let text = String::from_utf8_lossy(&out.stdout);
    let v = last_event(&text)?;
    serde_json::from_value(v)
        .map_err(|e| MediaError::Helper(format!("Unexpected helper output: {e}")))
}

/// The warm `cue-helper serve` process: screenshots skip a process launch and the window-server
/// enumeration. Started lazily, restarted after it dies.
struct ShotService {
    _child: Child,
    stdin: ChildStdin,
    /// One line per helper reply, fed by a reader thread so a silent helper can't block a capture
    /// forever: every request waits with a deadline instead.
    replies: std::sync::mpsc::Receiver<String>,
    next_id: u64,
}

static SHOT_SERVICE: std::sync::Mutex<Option<ShotService>> = std::sync::Mutex::new(None);

impl ShotService {
    fn spawn() -> Result<ShotService, MediaError> {
        let mut child = helper_cmd()?
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|source| MediaError::Spawn {
                tool: "cue-helper",
                source,
            })?;
        let (Some(stdin), Some(out)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(MediaError::Helper(
                "The screenshot service started without its pipes.".into(),
            ));
        };
        let (tx, replies) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("cue-helper-replies".into())
            .spawn(move || {
                let mut reader = BufReader::new(out);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if tx.send(line.trim_end().to_string()).is_err() {
                                break;
                            }
                        }
                    }
                }
            })
            .map_err(|source| MediaError::Spawn {
                tool: "cue-helper reply reader",
                source,
            })?;
        Ok(ShotService {
            _child: child,
            stdin,
            replies,
            next_id: 1,
        })
    }

    fn send(&mut self, req: &serde_json::Value) -> std::io::Result<()> {
        writeln!(self.stdin, "{req}")?;
        self.stdin.flush()
    }

    /// One request, one matching reply. `Err(Io | Timeout)` means the service is unusable.
    fn exchange(
        &mut self,
        mut req: serde_json::Value,
        timeout: Duration,
        what: &'static str,
    ) -> Result<serde_json::Value, MediaError> {
        let id = self.next_id;
        self.next_id += 1;
        let is_ocr = req["cmd"] == "ocr";
        req["id"] = serde_json::json!(id);
        if is_ocr {
            log_ocr_event(&format!("media: sending OCR request id={id}"));
        }
        self.send(&req)?;
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let line = match self.replies.recv_timeout(left) {
                Ok(line) => line,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if is_ocr {
                        log_ocr_event("media: helper did not answer the OCR request in time");
                    }
                    return Err(MediaError::Timeout {
                        what,
                        secs: timeout.as_secs(),
                    });
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    if is_ocr {
                        log_ocr_event("media: helper pipe closed before OCR response");
                    }
                    return Err(MediaError::Io(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "screenshot service exited",
                    )));
                }
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
                if is_ocr {
                    log_ocr_event("media: ignored non-JSON helper output during OCR");
                }
                continue;
            };
            if v["id"].as_u64() != Some(id) {
                continue;
            }
            if is_ocr {
                log_ocr_event(&format!(
                    "media: received OCR helper response event={}",
                    v["event"].as_str().unwrap_or("unknown")
                ));
            }
            if v["event"] == "error" {
                return Err(MediaError::Helper(
                    v["message"]
                        .as_str()
                        .unwrap_or("unknown helper error")
                        .to_string(),
                ));
            }
            return Ok(v);
        }
    }

    /// `Err(Io | Timeout)` means the service is gone; the caller drops it.
    fn screenshot(&mut self, target: &Target, out: &Path) -> Result<(u32, u32), MediaError> {
        let v = self.exchange(
            serde_json::json!({
                "cmd": "screenshot",
                "target": target.spec(),
                "out": out.to_string_lossy(),
            }),
            SCREENSHOT_TIMEOUT,
            "a screenshot",
        )?;
        Ok((
            v["width"].as_u64().unwrap_or(0) as u32,
            v["height"].as_u64().unwrap_or(0) as u32,
        ))
    }

    fn recognize(&mut self, target: &Target) -> Result<String, MediaError> {
        let v = self.exchange(
            serde_json::json!({
                "cmd": "ocr",
                "target": target.spec(),
            }),
            OCR_TIMEOUT,
            "text recognition",
        )?;
        Ok(v["text"].as_str().unwrap_or("").to_string())
    }
}

/// Screenshots answer in well under a second; this only catches a wedged helper.
const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(30);
/// Text recognition is quick once macOS's Vision engine is loaded, but the helper's first request
/// can wait behind a cold-engine warm-up. Long enough for that, short enough to never hang.
const OCR_TIMEOUT: Duration = Duration::from_secs(45);

/// Start the screenshot service if needed and have it refresh its window list. Never blocks on
/// a capture in progress (that one already has fresh content). Call off the main thread when
/// the service may not be running yet: starting it launches a process.
pub fn warm_screenshots() {
    let Ok(mut slot) = SHOT_SERVICE.try_lock() else {
        return;
    };
    if slot.is_none() {
        *slot = ShotService::spawn().ok();
    }
    let alive = slot
        .as_mut()
        .is_some_and(|s| s.send(&serde_json::json!({ "cmd": "warm" })).is_ok());
    if !alive {
        *slot = None;
    }
}

pub fn screenshot(target: &Target, out: &Path) -> Result<(u32, u32), MediaError> {
    // A phone is its own capture session, not window-server content the warm service caches.
    if matches!(target, Target::Phone(_)) {
        return screenshot_once(target, out);
    }
    // A poisoned lock only means an earlier capture panicked; the slot is still usable.
    let mut slot = SHOT_SERVICE.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = ShotService::spawn().ok();
    }
    if let Some(service) = slot.as_mut() {
        match service.screenshot(target, out) {
            Err(e) if e.retires_service() => *slot = None,
            done => return done,
        }
    }
    drop(slot);
    screenshot_once(target, out)
}

/// Read the text in `target` with the helper's Vision request. Empty when nothing was recognized.
///
/// A helper that dies or stops answering is retired and retried once in a fresh process. An empty
/// result is a real answer (the selection held no text) and is returned as-is: starting a fresh
/// helper for it would pay the Vision engine's cold-start cost for nothing.
pub fn recognize_text(target: &Target) -> Result<String, MediaError> {
    log_ocr_event("media: OCR requested");
    let mut slot = SHOT_SERVICE.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        log_ocr_event("media: starting shared helper");
        *slot = ShotService::spawn().ok();
    }
    if let Some(service) = slot.as_mut() {
        match service.recognize(target) {
            Ok(text) => {
                log_ocr_event(&format!(
                    "media: shared helper returned {} bytes",
                    text.len()
                ));
                return Ok(text);
            }
            Err(e) if e.retires_service() => {
                log_ocr_event(&format!("media: shared helper error: {e}; retrying fresh"));
                *slot = None;
            }
            Err(e) => {
                log_ocr_event(&format!("media: shared helper error: {e}"));
                return Err(e);
            }
        }
    } else {
        log_ocr_event("media: shared helper could not start; retrying fresh");
    }
    drop(slot);
    recognize_text_once(target)
}

fn recognize_text_once(target: &Target) -> Result<String, MediaError> {
    log_ocr_event("media: starting one-shot OCR helper");
    let o = helper_cmd()?
        .args(["ocr", "--target", &target.spec()])
        .output()
        .map_err(|source| MediaError::Spawn {
            tool: "cue-helper",
            source,
        })?;
    let v = last_event(&String::from_utf8_lossy(&o.stdout)).map_err(|e| {
        log_ocr_event(&format!("media: one-shot helper error: {e}"));
        e
    })?;
    let text = v["text"].as_str().unwrap_or("").to_string();
    log_ocr_event(&format!(
        "media: one-shot helper returned {} bytes",
        text.len()
    ));
    Ok(text)
}

/// One-shot fallback: a fresh helper process for a single capture.
fn screenshot_once(target: &Target, out: &Path) -> Result<(u32, u32), MediaError> {
    let o = helper_cmd()?
        .args(["screenshot", "--target", &target.spec(), "--out"])
        .arg(out)
        .output()
        .map_err(|source| MediaError::Spawn {
            tool: "cue-helper",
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
    /// Stream downscaled live preview frames from the recording helper's single camera session.
    pub camera_preview: bool,
    pub mic: Option<String>,
    pub system_audio: bool,
    /// Log key presses for the editor's Keys panel.
    pub keys: bool,
    pub fps: u32,
}

pub struct Recording {
    child: Child,
    stdin: Option<ChildStdin>,
    camera_feed: Option<crate::camera::CameraFeed>,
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
        let mut camera_feed = None;
        if let Some(c) = &opts.camera {
            cmd.args(["--camera", c]);
            if opts.camera_preview {
                let sock_path = std::env::temp_dir().join(format!(
                    "cue-cam-{}-{}.sock",
                    std::process::id(),
                    uuid::Uuid::new_v4()
                ));
                if let Ok(listener) = std::os::unix::net::UnixListener::bind(&sock_path) {
                    if let Ok(feed) = crate::camera::CameraFeed::from_listener(
                        c,
                        listener,
                        sock_path.clone(),
                    ) {
                        cmd.args(["--camera-preview"]).arg(&sock_path);
                        cmd.args([
                            "--camera-preview-size",
                            &crate::camera::FRAME_SIDE.to_string(),
                        ]);
                        camera_feed = Some(feed);
                    } else {
                        let _ = std::fs::remove_file(&sock_path);
                    }
                }
            }
        }
        if let Some(m) = &opts.mic {
            cmd.args(["--mic", m]);
        }
        if opts.system_audio {
            cmd.arg("--system-audio");
        }
        if opts.keys {
            cmd.arg("--keys");
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|source| MediaError::Spawn {
                tool: "cue-helper",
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
                                "cue-helper could not find Cue among running apps; its HUD may appear in this recording."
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
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if let Ok(event) = serde_json::from_str::<serde_json::Value>(&line)
                    && event["event"] == "warning"
                    && let Some(message) = event["message"].as_str()
                {
                    eprintln!("cue-helper: {message}");
                }
            }
        });
        Ok(Recording {
            child,
            stdin,
            camera_feed,
            dir: dir.to_path_buf(),
        })
    }

    /// Take the live camera preview feed streamed from this recording's single camera session.
    pub fn take_camera_feed(&mut self) -> Option<crate::camera::CameraFeed> {
        self.camera_feed.take()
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
    let o = cmd.output().map_err(|source| MediaError::Spawn {
        tool: "cue-helper",
        source,
    })?;
    let v = last_event(&String::from_utf8_lossy(&o.stdout))?;
    Ok((
        v["width"].as_u64().unwrap_or(0) as u32,
        v["height"].as_u64().unwrap_or(0) as u32,
    ))
}

/// Run person segmentation over a camera video; writes the raw mask file. `on_frames` hears
/// how many of the camera's frames are done, and of how many (estimated). Setting `cancel`
/// stops the helper and returns `Ok(false)`; the mask file is then not written. One runs at a
/// time: a second call for the same file waits and finds the first one's mask.
pub fn segment(
    camera: &Path,
    out: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    on_frames: &mut dyn FnMut(u64, u64),
) -> Result<bool, MediaError> {
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;
    static RUNNING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if cancel.load(Ordering::Relaxed) {
        return Ok(false);
    }
    if MaskTrack::load(out).is_some() {
        return Ok(true);
    }
    let total = probe(camera)
        .map(|p| (p.duration * p.fps as f64).round().max(1.0) as u64)
        .unwrap_or(1);
    // Only the parent publishes the result. Cancellation can race the helper's
    // last progress event, even after it has finished writing every frame.
    let staging = out.with_extension(format!("{}.partial", uuid::Uuid::new_v4()));
    let result = segment_to_file(camera, &staging, cancel, total, on_frames).and_then(|finished| {
        if !finished || cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        std::fs::rename(&staging, out)?;
        Ok(true)
    });
    if !matches!(result, Ok(true)) {
        let _ = std::fs::remove_file(staging);
    }
    result
}

fn segment_to_file(
    camera: &Path,
    out: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    total: u64,
    on_frames: &mut dyn FnMut(u64, u64),
) -> Result<bool, MediaError> {
    use std::sync::atomic::Ordering;
    let mut child = helper_cmd()?
        .args(["segment", "--in"])
        .arg(camera)
        .arg("--out")
        .arg(out)
        .arg("--temporary")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|source| MediaError::Spawn {
            tool: "cue-helper",
            source,
        })?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| MediaError::Helper("no cue-helper stdout".into()))?;
    let mut last = String::new();
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(false);
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
            if let Some(n) = v["frames"].as_u64() {
                on_frames(n.min(total), total);
            }
            last = line;
        }
    }
    let status = child.wait()?;
    let event = last_event(&last)?;
    if !status.success() || event["event"] != "segmented" || MaskTrack::load(out).is_none() {
        return Err(MediaError::Helper(
            "Camera analysis stopped before the mask was complete. Retry background removal."
                .into(),
        ));
    }
    Ok(true)
}

pub struct MaskTrack {
    pub w: u32,
    pub h: u32,
    pub fps: f32,
    file: std::fs::File,
    frame_len: usize,
    count: usize,
}

impl MaskTrack {
    pub fn load(path: &Path) -> Option<MaskTrack> {
        // An hour of 256x144 masks at 30 fps is nearly 4 GB. Keep the file open
        // and read just the requested frame, even when sampling out of order.
        let mut file = std::fs::File::open(path).ok()?;
        let mut b = [0u8; 16];
        file.read_exact(&mut b).ok()?;
        let rd = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let (w, h, count, fps) = (rd(0), rd(4), rd(8) as usize, rd(12));
        let frame_len = (w as usize).checked_mul(h as usize)?;
        let len = frame_len.checked_mul(count)?.checked_add(b.len())?;
        if frame_len == 0 || count == 0 || file.metadata().ok()?.len() < len as u64 {
            return None;
        }
        Some(MaskTrack {
            w,
            h,
            fps: fps.max(1) as f32,
            file,
            frame_len,
            count,
        })
    }

    pub fn at(&self, t: f64) -> Option<Mask8> {
        use std::os::unix::fs::FileExt;
        let i = ((t.max(0.0) * self.fps as f64) as usize).min(self.count - 1);
        let mut data = vec![0; self.frame_len];
        self.file
            .read_exact_at(&mut data, (16 + i * self.frame_len) as u64)
            .ok()?;
        Some(Mask8 {
            w: self.w,
            h: self.h,
            data,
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
    /// How ffmpeg would turn the stream into RGB; `None` when we can't mirror it exactly.
    pub colorimetry: Option<Colorimetry>,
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
            "stream=width,height,r_frame_rate,duration,pix_fmt,color_space,color_range:format=duration",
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
        colorimetry: Colorimetry::from_stream(
            s["pix_fmt"].as_str().unwrap_or(""),
            s["color_space"].as_str().unwrap_or(""),
            s["color_range"].as_str().unwrap_or(""),
        ),
    })
}

/// One ffprobe field of the selected streams, one value per line. Empty when ffprobe is missing
/// or cannot read the file.
fn probe_values(path: &Path, streams: &str, entry: &str) -> Vec<String> {
    let Some(ffprobe) = ffprobe_path() else {
        return vec![];
    };
    Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            streams,
            "-show_entries",
            entry,
        ])
        .args(["-of", "csv=p=0"])
        .arg(path)
        .output()
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().trim_end_matches(',').to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// How many audio streams a media file has. 0 when it has none or cannot be read.
pub fn audio_stream_count(path: &Path) -> usize {
    probe_values(path, "a", "stream=index").len()
}

/// Whether the video is stored turned (a phone camera clip): players rotate it on display, so
/// its stored width and height are not what the viewer sees.
pub fn is_rotated(path: &Path) -> bool {
    probe_values(path, "v:0", "stream_side_data=rotation")
        .iter()
        .filter_map(|v| v.parse::<f64>().ok())
        .any(|deg| deg.rem_euclid(360.0) > 0.5)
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

/// Loudness envelope of a recording's audio for the timeline waveform.
#[derive(Clone, Debug, Default)]
pub struct AudioPeaks {
    /// Peak level per `1 / PER_SEC` of source time, normalised so the loudest bucket is 1.
    pub levels: Vec<f32>,
}

impl AudioPeaks {
    pub const PER_SEC: f64 = 100.0;
    const RATE: u32 = 4000;

    /// Mix the file's `streams` audio tracks (system audio, mic) to mono and take the peak of
    /// each bucket. `None` when there is no audio, ffmpeg is missing or decoding fails.
    pub fn read(path: &Path, streams: usize) -> Option<AudioPeaks> {
        if streams == 0 {
            return None;
        }
        let ff = ffmpeg_path()?;
        let mut cmd = Command::new(ff);
        cmd.args(["-v", "error", "-nostdin", "-i"]).arg(path);
        if streams == 1 {
            cmd.args(["-map", "0:a:0"]);
        } else {
            let ins: String = (0..streams).map(|i| format!("[0:a:{i}]")).collect();
            cmd.args([
                "-filter_complex",
                &format!("{ins}amix=inputs={streams}:normalize=0[a]"),
                "-map",
                "[a]",
            ]);
        }
        let mut child = cmd
            .args([
                "-ac",
                "1",
                "-ar",
                &Self::RATE.to_string(),
                "-f",
                "s16le",
                "-",
            ])
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let peaks = child.stdout.take().and_then(|out| Self::from_pcm(out).ok());
        if peaks.is_none() {
            let _ = child.kill();
        }
        if !child.wait().ok()?.success() {
            return None;
        }
        peaks
    }

    fn from_pcm(mut input: impl Read) -> std::io::Result<AudioPeaks> {
        const BUCKET: usize = (AudioPeaks::RATE as f64 / AudioPeaks::PER_SEC) as usize * 2;
        let mut levels = Vec::new();
        let mut buf = [0u8; BUCKET * 256];
        let mut carry = 0;
        loop {
            let read = match input.read(&mut buf[carry..]) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                res => res?,
            };
            let end = carry + read;
            if read == 0 && end % 2 != 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            let complete = if read == 0 {
                end
            } else {
                end / BUCKET * BUCKET
            };
            for bucket in buf[..complete].chunks(BUCKET) {
                let peak = bucket
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| i16::from_le_bytes(*b).unsigned_abs())
                    .max()
                    .unwrap_or(0);
                levels.push(peak as f32 / 32768.0);
            }
            if read == 0 {
                break;
            }
            buf.copy_within(complete..end, 0);
            carry = end - complete;
        }
        // Quiet recordings still get a readable shape; near-silence stays flat.
        let max = levels.iter().copied().fold(0.0, f32::max).max(0.05);
        for l in &mut levels {
            *l = (*l / max).sqrt();
        }
        Ok(AudioPeaks { levels })
    }

    /// Loudest level within source seconds `a..b`.
    pub fn level(&self, a: f64, b: f64) -> f32 {
        let i = ((a * Self::PER_SEC).floor().max(0.0) as usize).min(self.levels.len());
        let j = ((b * Self::PER_SEC).ceil().max(0.0) as usize).clamp(i, self.levels.len());
        self.levels[i..j.max(i + 1).min(self.levels.len())]
            .iter()
            .copied()
            .fold(0.0, f32::max)
    }
}

// ------------------------------------------------------------------ frame reader

/// YUV→RGB matrix for a limited-range 8-bit 4:2:0 stream, chosen the way ffmpeg's scaler
/// chooses it: BT.709 when the stream says so, BT.601 when it is untagged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colorimetry {
    Bt601,
    Bt709,
}

impl Colorimetry {
    /// `None` for anything we can't convert exactly like ffmpeg (full range, 10-bit, BT.2020…).
    pub fn from_stream(pix_fmt: &str, space: &str, range: &str) -> Option<Colorimetry> {
        if !matches!(pix_fmt, "yuv420p" | "nv12") || !matches!(range, "tv" | "unknown" | "") {
            return None;
        }
        match space {
            "bt709" => Some(Colorimetry::Bt709),
            "" | "unknown" | "smpte170m" | "bt470bg" => Some(Colorimetry::Bt601),
            _ => None,
        }
    }

    /// 16.16 fixed-point (luma, r←v, g←u, g←v, b←u) for limited range.
    fn coefficients(self) -> (i32, i32, i32, i32, i32) {
        match self {
            Colorimetry::Bt601 => (76309, 104597, 25675, 53279, 132201),
            Colorimetry::Bt709 => (76309, 117489, 13975, 34925, 138438),
        }
    }
}

/// Pixel format ffmpeg sends down the pipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// ffmpeg converts to RGBA: 4 bytes a pixel, conversion on ffmpeg's threads.
    Rgba,
    /// Planar 4:2:0, converted here in parallel: 1.5 bytes a pixel, so less than half the pipe
    /// traffic and none of ffmpeg's single-threaded RGB conversion. `hardware` decodes on the
    /// media engine (VideoToolbox): ~5x less CPU, but ~100 ms more per seek, so it suits
    /// streaming exports, not scrubbing. ffmpeg falls back to software if it is unavailable.
    Yuv420 { colors: Colorimetry, hardware: bool },
}

/// A frame as ffmpeg sent it, before conversion to RGBA.
pub struct RawFrame(Vec<u8>);

/// Streams decoded RGBA frames from ffmpeg, scaled to (w,h).
pub struct VideoReader {
    child: Child,
    /// Raw frames read ahead by a pump thread, so ffmpeg keeps decoding while we convert
    /// and compose. The pipe alone holds 64 KB, which stalled the decoder on every frame.
    /// They stay unconverted until asked for, so frames a caller passes over cost nothing.
    frames: std::sync::mpsc::Receiver<RawFrame>,
    recycle: std::sync::mpsc::SyncSender<Vec<u8>>,
    w: u32,
    h: u32,
    transport: Transport,
    pub fps: f32,
    /// Source time of the next frame `read` will return.
    pub next_t: f64,
}

impl VideoReader {
    pub fn open(
        path: &Path,
        start: f64,
        w: u32,
        h: u32,
        fps: f32,
        transport: Transport,
    ) -> Result<VideoReader, MediaError> {
        let ff = ffmpeg_path().ok_or(MediaError::FfmpegMissing)?;
        let (w, h) = (w.max(2) & !1, h.max(2) & !1);
        let (pix_fmt, hardware) = match transport {
            Transport::Rgba => ("rgba", false),
            Transport::Yuv420 { hardware, .. } => ("yuv420p", hardware),
        };
        let mut cmd = Command::new(ff);
        cmd.args(["-hide_banner", "-loglevel", "error"]);
        if hardware {
            cmd.args(["-hwaccel", "videotoolbox"]);
        }
        let mut child = cmd
            .args(["-ss", &format!("{start:.4}"), "-i"])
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
                pix_fmt,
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
        let mut out = child
            .stdout
            .take()
            .ok_or_else(|| MediaError::Helper("no ffmpeg stdout".into()))?;
        let frame_len = match transport {
            Transport::Rgba => (w * h * 4) as usize,
            Transport::Yuv420 { .. } => (w * h + w * h / 2) as usize,
        };
        // Reads frames ahead of the caller. Ends when ffmpeg stops (end of file, or killed on
        // drop) or the reader is dropped.
        let (tx, frames) = std::sync::mpsc::sync_channel(3);
        // Return converted YUV buffers to the pump. Neither side waits for
        // recycling, so seeking and dropping a reader can always make progress.
        let (recycle, spare) = std::sync::mpsc::sync_channel(2);
        std::thread::spawn(move || {
            loop {
                let mut raw = spare.try_recv().unwrap_or_else(|_| vec![0u8; frame_len]);
                if out.read_exact(&mut raw).is_err() {
                    return;
                }
                if tx.send(RawFrame(raw)).is_err() {
                    return;
                }
            }
        });
        Ok(VideoReader {
            child,
            frames,
            recycle,
            w,
            h,
            transport,
            fps,
            next_t: start,
        })
    }

    /// The next frame, unconverted. Pass it to `convert` to use it.
    pub fn read_raw(&mut self) -> Option<RawFrame> {
        let raw = self.frames.recv().ok()?;
        self.next_t += 1.0 / self.fps as f64;
        Some(raw)
    }

    /// A fast-forward can skip several frames for every one it displays.
    pub fn recycle(&self, raw: RawFrame) {
        let _ = self.recycle.try_send(raw.0);
    }

    /// RGBA pixels of a frame this reader returned. `None` only if the frame size is invalid.
    pub fn convert(&self, raw: RawFrame) -> Option<Pixmap> {
        match self.transport {
            // The buffer becomes the frame, with no copy.
            Transport::Rgba => {
                Pixmap::from_vec(raw.0, tiny_skia::IntSize::from_wh(self.w, self.h)?)
            }
            Transport::Yuv420 { colors, .. } => {
                let mut pm = Pixmap::new(self.w, self.h)?;
                yuv420_to_rgba(
                    &raw.0,
                    self.w as usize,
                    self.h as usize,
                    colors,
                    pm.data_mut(),
                );
                self.recycle(raw);
                Some(pm)
            }
        }
    }

    pub fn read(&mut self) -> Option<Pixmap> {
        let raw = self.read_raw()?;
        self.convert(raw)
    }
}

/// RGBA (even `w`×`h`) to planar BT.709 limited-range 4:2:0, chroma averaged per 2×2 block.
/// Single-threaded on purpose: the exporter already runs one per core, one frame each.
pub fn rgba_to_yuv420(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (cw, ch) = (w / 2, h / 2);
    let mut out = vec![0u8; w * h + 2 * cw * ch];
    let (y_plane, rest) = out.split_at_mut(w * h);
    let (u_plane, v_plane) = rest.split_at_mut(cw * ch);
    // Independent, contiguous passes let the compiler vectorize the luma
    // calculation without gathering or scattering into two different rows.
    for (p, y) in src.as_chunks::<4>().0.iter().zip(y_plane) {
        let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
        *y = ((11966 * r + 40254 * g + 4064 * b + (16 << 16) + 32768) >> 16) as u8;
    }
    if cw == 0 {
        return out;
    }
    let planes = u_plane
        .chunks_exact_mut(cw)
        .zip(v_plane.chunks_exact_mut(cw));
    for (rows, (u, v)) in src.chunks_exact(w * 8).zip(planes) {
        let (top, bottom) = rows.split_at(w * 4);
        let pairs = top.as_chunks::<8>().0.iter().zip(bottom.as_chunks::<8>().0);
        for ((a, b), (u, v)) in pairs.zip(u.iter_mut().zip(v)) {
            let sum = |k: usize| a[k] as i32 + a[k + 4] as i32 + b[k] as i32 + b[k + 4] as i32;
            let (rs, gs, bs) = (sum(0), sum(1), sum(2));
            // Sums of four pixels: divide by 4 inside the fixed-point shift.
            // For 8-bit channels both results are in the video range 16..=240.
            *u = ((-6596 * rs - 22189 * gs + 28784 * bs + (128 << 18) + (1 << 17)) >> 18) as u8;
            *v = ((28784 * rs - 26145 * gs - 2639 * bs + (128 << 18) + (1 << 17)) >> 18) as u8;
        }
    }
    out
}

/// Planar limited-range 4:2:0 to opaque RGBA, two rows per task. Chroma is shared by each 2×2
/// block, as in ffmpeg's unscaled converter.
fn yuv420_to_rgba(src: &[u8], w: usize, h: usize, c: Colorimetry, dst: &mut [u8]) {
    use rayon::prelude::*;
    let (cw, ch) = (w / 2, h / 2);
    let (y_plane, rest) = src.split_at(w * h);
    let (u_plane, v_plane) = rest.split_at(cw * ch);
    let (ky, rv, gu, gv, bu) = c.coefficients();
    let clamp = |v: i32| ((v + 32768) >> 16).clamp(0, 255) as u8;
    dst.par_chunks_mut(w * 8)
        .with_min_len(8)
        .enumerate()
        .for_each(|(cy, rows)| {
            let (u_row, v_row) = (&u_plane[cy * cw..][..cw], &v_plane[cy * cw..][..cw]);
            for (dy, out) in rows.chunks_exact_mut(w * 4).enumerate() {
                let y_row = &y_plane[(cy * 2 + dy) * w..][..w];
                // Two pixels per chroma sample: its terms are worked out once for both.
                let pairs = out
                    .as_chunks_mut::<8>()
                    .0
                    .iter_mut()
                    .zip(y_row.as_chunks::<2>().0);
                for ((px, ys), (&u, &v)) in pairs.zip(u_row.iter().zip(v_row)) {
                    let (u, v) = (u as i32 - 128, v as i32 - 128);
                    let (r, g, b) = (rv * v, -gu * u - gv * v, bu * u);
                    for (p, &y) in px.as_chunks_mut::<4>().0.iter_mut().zip(ys) {
                        let yv = (y as i32 - 16) * ky;
                        *p = [clamp(yv + r), clamp(yv + g), clamp(yv + b), 255];
                    }
                }
            }
        });
}

impl Drop for VideoReader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Single frame at `t` (used for thumbnails and stills).
pub fn frame_at(path: &Path, t: f64, w: u32, h: u32) -> Option<Pixmap> {
    VideoReader::open(path, t, w, h, 30.0, Transport::Rgba)
        .ok()?
        .read()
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
        assert_eq!(
            Target::Phone("00008130-A1".into()).spec(),
            "phone:00008130-A1"
        );
    }

    #[test]
    fn last_event_surfaces_helper_errors() {
        let e = last_event("{\"event\":\"started\"}\n{\"event\":\"error\",\"message\":\"boom\"}\n")
            .unwrap_err();
        assert!(e.to_string().contains("boom"));
    }

    #[test]
    fn colorimetry_mirrors_ffmpeg_defaults() {
        assert_eq!(
            Colorimetry::from_stream("yuv420p", "bt709", "tv"),
            Some(Colorimetry::Bt709)
        );
        assert_eq!(
            Colorimetry::from_stream("yuv420p", "unknown", "tv"),
            Some(Colorimetry::Bt601)
        );
        assert_eq!(Colorimetry::from_stream("yuv420p", "bt709", "pc"), None);
        assert_eq!(Colorimetry::from_stream("yuv420p10le", "bt709", "tv"), None);
        assert_eq!(Colorimetry::from_stream("yuv420p", "bt2020nc", "tv"), None);
    }

    /// Frames read as YUV and converted here must match ffmpeg's own RGBA conversion.
    #[test]
    fn yuv_transport_matches_ffmpeg_rgba() {
        let Some(ff) = ffmpeg_path() else { return };
        let dir = std::env::temp_dir().join(format!("cue-yuv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, tags) in [
            (
                "tagged",
                &["-colorspace", "bt709", "-color_range", "tv"][..],
            ),
            ("plain", &[][..]),
        ] {
            let clip = dir.join(format!("{name}.mkv"));
            let ok = Command::new(&ff)
                .args([
                    "-y",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=s=320x240:r=30:d=1",
                ])
                .args(["-pix_fmt", "yuv420p", "-c:v", "ffv1"])
                .args(tags)
                .arg(&clip)
                .status()
                .unwrap()
                .success();
            assert!(ok, "could not make the {name} test clip");
            let c = probe(&clip).unwrap().colorimetry.expect("convertible");
            let read = |t| {
                VideoReader::open(&clip, 0.3, 320, 240, 30.0, t)
                    .unwrap()
                    .read()
                    .unwrap()
            };
            let ours = read(Transport::Yuv420 {
                colors: c,
                hardware: false,
            });
            let theirs = read(Transport::Rgba);
            let diffs: Vec<u8> = ours
                .data()
                .iter()
                .zip(theirs.data())
                .map(|(a, b)| a.abs_diff(*b))
                .collect();
            let mean = diffs.iter().map(|&d| d as f64).sum::<f64>() / diffs.len() as f64;
            assert!(
                mean < 1.0,
                "{name} ({c:?}): mean channel difference {mean:.2}"
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rgba_to_yuv420_round_trips_through_bt709() {
        // 2×2 blocks of one colour each, so chroma subsampling loses nothing.
        let (w, h) = (8usize, 4usize);
        let colours = [
            [255u8, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [30, 140, 220],
            [255, 255, 255],
            [0, 0, 0],
            [128, 64, 200],
            [250, 200, 20],
        ];
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let c = colours[(y / 2) * (w / 2) + x / 2];
                rgba[(y * w + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        let yuv = rgba_to_yuv420(&rgba, w, h);
        let mut back = vec![0u8; w * h * 4];
        yuv420_to_rgba(&yuv, w, h, Colorimetry::Bt709, &mut back);
        let worst = rgba
            .iter()
            .zip(&back)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(worst <= 3, "max channel difference {worst}");
    }

    #[test]
    fn mask_track_round_trips_header() {
        let dir = std::env::temp_dir().join(format!("cue-mask-{}.bin", uuid::Uuid::new_v4()));
        let mut b = vec![];
        for v in [2u32, 2, 2, 30] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&[0, 64, 128, 255, 1, 2, 3, 4]);
        std::fs::write(&dir, b).unwrap();
        let m = MaskTrack::load(&dir).unwrap();
        assert_eq!(m.at(0.0).unwrap().data, vec![0, 64, 128, 255]);
        assert_eq!(m.at(1.0).unwrap().data, vec![1, 2, 3, 4]);
        assert_eq!(m.at(-1.0).unwrap().data, vec![0, 64, 128, 255]);
        // A truncated cache must not be mistaken for completed analysis.
        std::fs::write(&dir, [1; 16]).unwrap();
        assert!(MaskTrack::load(&dir).is_none());
        assert!(m.at(0.0).is_none());
        for invalid in [[0; 16], [255; 16]] {
            std::fs::write(&dir, invalid).unwrap();
            assert!(MaskTrack::load(&dir).is_none());
        }
        let _ = std::fs::remove_file(dir);
    }

    #[test]
    fn audio_peaks_keep_split_samples_and_partial_final_bucket() {
        let mut samples = vec![0i16; 81];
        samples[39] = i16::MIN;
        samples[40] = -8192;
        samples[80] = 2048;
        let data: Vec<_> = samples.into_iter().flat_map(i16::to_le_bytes).collect();
        let split = data[..79].chain(&data[79..]);
        let peaks = AudioPeaks::from_pcm(split).unwrap();
        assert_eq!(peaks.levels, [1.0, 0.5, 0.25]);
        assert!(AudioPeaks::from_pcm(&data[..81]).is_err());
    }

    #[test]
    fn audio_level_takes_the_loudest_bucket_in_range() {
        let p = AudioPeaks {
            levels: vec![0.1, 0.9, 0.2, 0.4],
        };
        assert_eq!(p.level(0.0, 0.01), 0.1);
        assert_eq!(p.level(0.0, 0.03), 0.9);
        assert_eq!(p.level(0.02, 0.04), 0.4);
        // Past the end, or an empty range at the end, is silent rather than a panic.
        assert_eq!(p.level(0.04, 0.05), 0.0);
        assert_eq!(p.level(5.0, 6.0), 0.0);
    }
}
