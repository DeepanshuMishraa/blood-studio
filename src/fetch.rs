//! Time-addressed frame access on top of a streaming ffmpeg reader.
//! Sequential requests stream; jumps reopen the decoder at the new position.

use crate::media::{self, MediaError, Transport, VideoReader};
use crate::render::dissolve;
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

    /// Frame at `t`, cross-dissolved with the held edge frame (read through `held`) while a
    /// join blends. A held frame that cannot be read leaves the live frame as is.
    pub fn get_joined(
        &mut self,
        held: &mut Fetcher,
        t: f64,
        join: Option<(f64, f32)>,
    ) -> Result<Option<Arc<Pixmap>>, MediaError> {
        let live = self.get(t)?;
        let (Some(live), Some((held_t, opacity))) = (live.clone(), join) else {
            return Ok(live);
        };
        Ok(Some(match held.get(held_t).ok().flatten() {
            Some(h) => Arc::new(dissolve(&live, &h, opacity)),
            None => live,
        }))
    }

    /// Another reader of the same file, for frames away from this one's position.
    pub fn sibling(&self) -> Fetcher {
        Fetcher::new(self.path.clone(), self.w, self.h, self.fps, self.duration)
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
        // Frames before `t` are passed over unconverted (a sped-up segment skips most of them);
        // the last one is kept in case the file ends before `t`.
        let mut passed = None;
        loop {
            let ft = r.next_t;
            match r.read_raw() {
                Some(raw) if ft + step > t => {
                    let frame = r.convert(raw).map(Arc::new);
                    if let Some(f) = &frame {
                        self.current = Some((ft, f.clone()));
                    }
                    return Ok(frame);
                }
                Some(raw) => passed = Some((ft, raw)),
                None => {
                    if let Some((ft, f)) = passed.and_then(|(ft, raw)| Some((ft, r.convert(raw)?)))
                    {
                        self.current = Some((ft, Arc::new(f)));
                    }
                    self.reader = None;
                    return Ok(self.current.as_ref().map(|(_, f)| f.clone()));
                }
            }
        }
    }
}
