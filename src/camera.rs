//! Live camera frames for the on-screen camera bubble, streamed from the helper's
//! `camera-stream` command. Frames are square, mirrored BGRA. Dropping the feed stops the camera.

use crate::media::{self, MediaError};
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};

/// Pixel side of streamed frames. The bubble is ~200pt, so this is sharp at 2x.
pub const FRAME_SIDE: u32 = 400;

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

pub struct CameraFeed {
    pub camera: String,
    child: Child,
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
                tool: "rec-helper",
                source,
            })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| MediaError::Helper("The camera helper has no output pipe.".into()))?;
        let state = Arc::new(Mutex::new(FeedState::Starting));
        let st = state.clone();
        std::thread::spawn(move || {
            let failure = read_frames(BufReader::new(stdout), &st);
            if let Ok(mut s) = st.lock() {
                *s = FeedState::Failed(failure);
            }
        });
        Ok(CameraFeed {
            camera: camera.to_string(),
            child,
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
        // Closing stdin asks the helper to stop; kill covers a stuck helper.
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Read `RCAM` frames until the pipe closes. Returns why it stopped.
fn read_frames(mut r: BufReader<std::process::ChildStdout>, st: &Mutex<FeedState>) -> String {
    let mut magic = [0u8; 4];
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
        let mut bgra = vec![0u8; (side * side * 4) as usize];
        if r.read_exact(&mut bgra).is_err() {
            return "The camera stream ended mid-frame.".into();
        }
        match st.lock() {
            Ok(mut s) => *s = FeedState::Frame(CameraFrame { side, bgra }),
            Err(_) => return "The camera reader stopped unexpectedly.".into(),
        }
    }
}
