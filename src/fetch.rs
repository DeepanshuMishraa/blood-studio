//! Time-addressed frame access on top of a streaming ffmpeg reader.
//! Sequential requests stream; jumps reopen the decoder at the new position.

use crate::media::{self, MediaError, Transport, VideoReader};
use std::path::PathBuf;
use std::sync::Arc;
use tiny_skia::Pixmap;

pub struct Fetcher {
    path: PathBuf,
    w: u32,
    h: u32,
    fps: f32,
    duration: f64,
    /// Probed on the first open; YUV when its colours can be converted exactly like ffmpeg.
    transport: Option<Transport>,
    hardware: bool,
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
            transport: None,
            hardware: false,
            reader: None,
            current: None,
        }
    }

    /// Decode on the media engine: far less CPU for long sequential reads (export), at the
    /// cost of slower seeks, so the scrubbing preview leaves it off.
    pub fn hardware_decode(mut self) -> Fetcher {
        self.hardware = true;
        self
    }

    fn transport(&mut self) -> Transport {
        let hardware = self.hardware;
        *self.transport.get_or_insert_with(|| {
            media::probe(&self.path)
                .ok()
                .and_then(|p| p.colorimetry)
                .map_or(Transport::Rgba, |colors| Transport::Yuv420 {
                    colors,
                    hardware,
                })
        })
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
        // A reopen keeps `current`: near the end of the file the new reader can come back
        // empty, and the last decoded frame is then the closest one we have.
        if !sequential {
            let transport = self.transport();
            self.reader = Some(VideoReader::open(
                &self.path, t, self.w, self.h, self.fps, transport,
            )?);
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
