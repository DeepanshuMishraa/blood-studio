//! Live camera frames for the on-screen camera bubble, streamed from the helper's
//! `camera-stream` command (before recording) or directly from `record` over a Unix socket
//! (during recording, so only one AVCaptureSession ever opens the camera). Frames are square,
//! mirrored BGRA. Dropping the feed stops the camera or closes the preview socket.

use crate::media::{self, MediaError};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};

/// Pixel side of streamed frames. The bubble is ~200pt, so 320px is sharp at 1.6x while
/// cutting per-frame memory bandwidth and texture uploads by 36% compared to 400px.
pub const FRAME_SIDE: u32 = 320;

pub struct CameraFrame {
    pub side: u32,
    pub bgra: Vec<u8>,
}

enum FeedState {
    Starting,
    Frame(CameraFrame),
    /// A frame already handed out; waiting for the next.
    Idle,
    Failed(String),
}

enum FeedBacking {
    Child(Child),
    Socket(PathBuf),
}

pub struct CameraFeed {
    pub camera: String,
    backing: FeedBacking,
    state: Arc<Mutex<FeedState>>,
}

pub enum Poll {
    Frame(CameraFrame),
    Waiting,
    Failed(String),
}

impl CameraFeed {
    pub fn start(camera: &str) -> Result<CameraFeed, MediaError> {
        let mut child = media::helper_cmd()?
            .args(["camera-stream", "--camera", camera, "--size"])
            .arg(FRAME_SIDE.to_string())
            .stdin(Stdio::piped())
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
            .ok_or_else(|| MediaError::Helper("The camera helper has no output pipe.".into()))?;
        let state = Arc::new(Mutex::new(FeedState::Starting));
        let st = state.clone();
        std::thread::Builder::new()
            .name("cue-cam-stream".into())
            .spawn(move || {
                let failure = read_frames(BufReader::new(stdout), &st);
                if let Ok(mut s) = st.lock() {
                    *s = FeedState::Failed(failure);
                }
            })
            .map_err(|source| MediaError::Spawn {
                tool: "camera reader",
                source,
            })?;
        Ok(CameraFeed {
            camera: camera.to_string(),
            backing: FeedBacking::Child(child),
            state,
        })
    }

    /// Receive preview frames from the active `cue-helper record` process over `listener`.
    pub fn from_listener(
        camera: &str,
        listener: UnixListener,
        sock_path: PathBuf,
    ) -> Result<CameraFeed, MediaError> {
        let state = Arc::new(Mutex::new(FeedState::Starting));
        let st = state.clone();
        let cleanup_path = sock_path.clone();
        std::thread::Builder::new()
            .name("cue-cam-preview".into())
            .spawn(move || {
                let accepted = listener.accept();
                let _ = std::fs::remove_file(&cleanup_path);
                let failure = match accepted {
                    Ok((stream, _)) => read_frames(BufReader::new(stream), &st),
                    Err(_) => "The camera preview connection closed.".into(),
                };
                if let Ok(mut s) = st.lock() {
                    *s = FeedState::Failed(failure);
                }
            })
            .map_err(|source| MediaError::Spawn {
                tool: "camera preview reader",
                source,
            })?;
        Ok(CameraFeed {
            camera: camera.to_string(),
            backing: FeedBacking::Socket(sock_path),
            state,
        })
    }

    /// The newest frame since the last poll, if any.
    pub fn poll(&self) -> Poll {
        let Ok(mut s) = self.state.lock() else {
            return Poll::Failed("The camera reader stopped unexpectedly.".into());
        };
        match std::mem::replace(&mut *s, FeedState::Idle) {
            FeedState::Frame(f) => Poll::Frame(f),
            FeedState::Failed(m) => {
                *s = FeedState::Failed(m.clone());
                Poll::Failed(m)
            }
            FeedState::Starting => {
                *s = FeedState::Starting;
                Poll::Waiting
            }
            FeedState::Idle => Poll::Waiting,
        }
    }
}

impl Drop for CameraFeed {
    fn drop(&mut self) {
        match &mut self.backing {
            FeedBacking::Child(child) => {
                // Closing stdin asks the helper to stop; kill covers a stuck helper.
                drop(child.stdin.take());
                let _ = child.kill();
                let _ = child.wait();
            }
            FeedBacking::Socket(path) => {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// Read `RCAM` frames until the stream closes. Returns why it stopped.
fn read_frames<R: Read>(mut r: BufReader<R>, st: &Mutex<FeedState>) -> String {
    let mut magic = [0u8; 4];
    let mut spare: Option<Vec<u8>> = None;
    loop {
        if r.read_exact(&mut magic).is_err() {
            return "The camera stopped sending frames. Pick the camera again to restart it."
                .into();
        }
        if &magic != b"RCAM" {
            // Not a frame: the helper reports errors as a JSON line.
            let mut rest = String::new();
            let _ = r.read_line(&mut rest);
            let line = format!("{}{rest}", String::from_utf8_lossy(&magic));
            return serde_json::from_str::<serde_json::Value>(&line)
                .ok()
                .and_then(|v| v["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| "The camera could not start. Check Camera access in System Settings > Privacy & Security.".into());
        }
        let mut side = [0u8; 4];
        if r.read_exact(&mut side).is_err() {
            return "The camera stream ended mid-frame.".into();
        }
        let side = u32::from_le_bytes(side);
        let len = (side as usize)
            .saturating_mul(side as usize)
            .saturating_mul(4);
        let mut bgra = spare
            .take()
            .filter(|v| v.len() == len)
            .unwrap_or_else(|| vec![0u8; len]);
        if r.read_exact(&mut bgra).is_err() {
            return "The camera stream ended mid-frame.".into();
        }
        match st.lock() {
            Ok(mut s) => {
                // Recycle any unpolled frame buffer immediately instead of reallocating.
                if let FeedState::Frame(old) =
                    std::mem::replace(&mut *s, FeedState::Frame(CameraFrame { side, bgra }))
                {
                    spare = Some(old.bgra);
                }
            }
            Err(_) => return "The camera reader stopped unexpectedly.".into(),
        }
    }
}
