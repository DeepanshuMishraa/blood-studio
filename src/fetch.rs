//! Time-addressed frame access on top of a streaming ffmpeg reader.
//! Sequential requests stream; jumps reopen the decoder at the new position.

use crate::media::{MediaError, VideoReader};
use std::path::PathBuf;
use std::sync::Arc;
use tiny_skia::Pixmap;

pub struct Fetcher {
    path: PathBuf,
    w: u32,
    h: u32,
    fps: f32,
    duration: f64,
    reader: Option<VideoReader>,
    current: Option<(f64, Arc<Pixmap>)>,
}

impl Fetcher {
    pub fn new(path: PathBuf, w: u32, h: u32, fps: f32, duration: f64) -> Fetcher {
        Fetcher {
            path,
            w,
            h,
            fps: fps.clamp(1.0, 120.0),
            duration,
            reader: None,
            current: None,
        }
    }

    /// Frame whose timestamp is the latest one at or before `t`.
    pub fn get(&mut self, t: f64) -> Result<Option<Arc<Pixmap>>, MediaError> {
        let t = t.clamp(0.0, (self.duration - 0.5 / self.fps as f64).max(0.0));
        let step = 1.0 / self.fps as f64;
        if let Some((ft, f)) = &self.current {
            if t >= *ft && t < *ft + step {
                return Ok(Some(f.clone()));
            }
        }
        let sequential = matches!(&self.reader, Some(r) if t >= r.next_t - step && t < r.next_t + 0.75)
            && matches!(&self.current, Some((ft, _)) if t >= *ft);
        if !sequential {
            self.reader = Some(VideoReader::open(&self.path, t, self.w, self.h, self.fps)?);
            self.current = None;
        }
        let Some(r) = self.reader.as_mut() else {
            return Ok(None);
        };
        loop {
            let ft = r.next_t;
            match r.read() {
                Some(f) => {
                    let arc = Arc::new(f);
                    self.current = Some((ft, arc.clone()));
                    if ft + step > t {
                        return Ok(Some(arc));
                    }
                }
                None => {
                    self.reader = None;
                    return Ok(self.current.as_ref().map(|(_, f)| f.clone()));
                }
            }
        }
    }
}
