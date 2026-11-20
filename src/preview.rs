//! Background preview renderer. The UI sends the newest (project, time) and gets BGRA frames back;
//! stale requests are dropped so scrubbing and dragging sliders stay responsive.

use crate::cursor::CursorTrack;
use crate::fetch::Fetcher;
use crate::media::{self, MaskTrack};
use crate::project::*;
use crate::render::{Inputs, Mask8, Renderer, Scene};
use crate::store;
use crate::timeline::{self, Tracks};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use tiny_skia::Pixmap;

/// Decode at native resolution (up to 4K) so zooms and Retina previews stay sharp. Full-size
/// 3K HEVC decodes at ~400 fps here, far above playback needs.
pub const PREVIEW_DECODE_MAX_W: u32 = 3840;

pub struct Request {
    pub id: u64,
    pub dir: PathBuf,
    pub project: Project,
    /// Output-timeline seconds.
    pub t: f64,
    pub size: (u32, u32),
    /// Bumped by the UI when the mask file appears or changes.
    pub mask_rev: u64,
    /// Widest the screen video is decoded at. Small previews pass less to save work.
    pub decode_max_w: u32,
}

pub struct Frame {
    pub id: u64,
    pub w: u32,
    pub h: u32,
    /// BGRA, as GPUI expects.
    pub bgra: Vec<u8>,
    pub error: Option<String>,
}

pub struct Previewer {
    tx: Sender<Request>,
    pub rx: Receiver<Frame>,
}

impl Previewer {
    pub fn spawn(renderer: Arc<Renderer>) -> Previewer {
        let (tx, req_rx) = channel::<Request>();
        let (frame_tx, rx) = channel::<Frame>();
        std::thread::Builder::new()
            .name("cue-preview".into())
            .spawn(move || worker(renderer, req_rx, frame_tx))
            .expect("spawn preview thread");
        Previewer { tx, rx }
    }

    pub fn request(&self, r: Request) {
        let _ = self.tx.send(r);
    }
}

/// Render one frame at an arbitrary output time without a live editor. Used by the MCP
/// server's `preview_frame`; the caller owns the returned BGRA buffer.
pub fn render_frame(
    renderer: &Renderer,
    dir: &PathBuf,
    project: &Project,
    t: f64,
    size: (u32, u32),
) -> Result<Frame, String> {
    let req = Request {
        id: 0,
        dir: dir.clone(),
        project: project.clone(),
        t,
        size,
        mask_rev: 0,
        decode_max_w: PREVIEW_DECODE_MAX_W,
    };
    let mut session = None;
    let frame = render_one(renderer, &mut session, &req);
    match frame.error {
        Some(e) => Err(e),
        None => Ok(frame),
    }
}

struct Session {
    dir: PathBuf,
    kind: SourceKind,
    still: Option<Arc<Pixmap>>,
    screen: Option<Fetcher>,
    camera: Option<Fetcher>,
    /// Readers for the held edge frame while a join cross-dissolves, so the live readers keep
    /// streaming instead of seeking back and forth.
    screen_held: Option<Fetcher>,
    camera_held: Option<Fetcher>,
    dec_w: u32,
    tracks: Tracks,
    motion: Option<CursorMotion>,
    mask: Option<MaskTrack>,
    mask_rev: u64,
    mask_cache: Option<(i64, Mask8)>,
    silence_for: Option<bool>,
}

fn worker(renderer: Arc<Renderer>, rx: Receiver<Request>, tx: Sender<Frame>) {
    let mut session: Option<Session> = None;
    while let Ok(mut req) = rx.recv() {
        // Keep only the newest request.
        while let Ok(next) = rx.try_recv() {
            req = next;
        }
        let frame = render_one(&renderer, &mut session, &req);
        if tx.send(frame).is_err() {
            return;
        }
    }
}

fn blank(req: &Request, msg: String) -> Frame {
    Frame {
        id: req.id,
        w: 1,
        h: 1,
        bgra: vec![0, 0, 0, 255],
        error: Some(msg),
    }
}

fn render_one(renderer: &Renderer, session: &mut Option<Session>, req: &Request) -> Frame {
    let p = &req.project;

    let need_new = session
        .as_ref()
        .map(|s| s.dir != req.dir || s.kind != p.source.kind)
        .unwrap_or(true);
    if need_new {
        *session = Some(Session {
            dir: req.dir.clone(),
            kind: p.source.kind,
            still: None,
            screen: None,
            camera: None,
            screen_held: None,
            camera_held: None,
            dec_w: 0,
            tracks: Tracks::default(),
            motion: None,
            mask: None,
            mask_rev: u64::MAX,
            mask_cache: None,
            silence_for: None,
        });
    }
    let Some(s) = session.as_mut() else {
        return blank(req, "no session".into());
    };

    // Source frames.
    let screen_px: Arc<Pixmap>;
    let scene: Scene;
    match p.source.kind {
        SourceKind::Screenshot => {
            if s.still.is_none() {
                s.still = renderer.assets.load_abs(&store::screenshot_file(&req.dir));
            }
            let Some(still) = s.still.clone() else {
                return blank(
                    req,
                    format!(
                        "The screenshot file {} is missing.",
                        store::screenshot_file(&req.dir).display()
                    ),
                );
            };
            screen_px = still;
            // Motion plays the zoom blocks against the playhead. Static keeps the manual zoom.
            scene = if p.mode == Mode::Motion {
                let mut sc = timeline::scene_at(p, &Tracks::default(), req.t).0;
                sc.camera_visible = false;
                sc
            } else {
                let mut sc = Scene::still();
                sc.zoom = p.zoom.scale;
                sc.offset = p.zoom.position;
                sc.camera_layout = p.camera.layout;
                sc.camera_look = p.camera.look();
                sc.camera_variant = p.camera.layout_variant;
                sc.camera_visible = false;
                sc
            };
        }
        SourceKind::Recording => {
            if s.motion != Some(p.cursor.motion) || s.tracks.cursor.is_none() && s.motion.is_none()
            {
                let mut c = CursorTrack::load(&store::cursor_file(&req.dir), &p.source);
                if let Some(c) = c.as_mut() {
                    c.rebuild(p.cursor.motion);
                }
                s.tracks.cursor = c;
                s.motion = Some(p.cursor.motion);
            }
            if s.silence_for != Some(p.camera.hide_during_silence) {
                s.silence_for = Some(p.camera.hide_during_silence);
                s.tracks.silence = if p.camera.hide_during_silence && p.source.has_mic {
                    media::silence_spans(
                        &store::screen_video(&req.dir),
                        if p.source.has_system_audio { 1 } else { 0 },
                    )
                } else {
                    vec![]
                };
            }
            if s.mask_rev != req.mask_rev {
                s.mask = MaskTrack::load(&store::mask_file(&req.dir));
                s.mask_rev = req.mask_rev;
            }
            // Fixed decode width (not tied to the preview size) so switching between playback
            // and paused resolution never restarts the decoder.
            let dec_w = p.source.width.min(req.decode_max_w).max(2);
            if s.screen.is_none() || s.dec_w != dec_w {
                let dec_h =
                    (dec_w as f32 * p.source.height as f32 / p.source.width as f32).round() as u32;
                let screen = Fetcher::new(
                    store::screen_video(&req.dir),
                    dec_w,
                    dec_h,
                    p.source.fps.clamp(24.0, 60.0),
                    p.source.duration,
                );
                s.screen_held = Some(screen.sibling());
                s.screen = Some(screen);
                s.dec_w = dec_w;
            }
            if p.source.has_camera && s.camera.is_none() {
                s.camera = media::probe(&store::camera_video(&req.dir)).ok().map(|cp| {
                    let cw = cp.width.min(640);
                    let ch = (cw as f32 * cp.height as f32 / cp.width as f32).round() as u32;
                    Fetcher::new(
                        store::camera_video(&req.dir),
                        cw,
                        ch,
                        cp.fps.clamp(15.0, 30.0),
                        cp.duration,
                    )
                });
                s.camera_held = s.camera.as_ref().map(Fetcher::sibling);
            }
            let (sc, src_t) = timeline::scene_at(p, &s.tracks, req.t);
            let held = p.join_at(req.t).map(|j| j.held());
            let (Some(fetch), Some(fetch_held)) = (s.screen.as_mut(), s.screen_held.as_mut())
            else {
                return blank(req, "no decoder".into());
            };
            match fetch.get_joined(fetch_held, src_t, held) {
                Ok(Some(f)) => screen_px = f,
                Ok(None) => return blank(req, "No frame available at this time.".into()),
                Err(e) => return blank(req, e.to_string()),
            }
            scene = sc;
            let cam_t = (src_t - p.source.camera_offset).max(0.0);
            let cam_held = held.map(|(t, o)| ((t - p.source.camera_offset).max(0.0), o));
            let cam = match (&mut s.camera, &mut s.camera_held, scene.camera_visible) {
                (Some(c), Some(ch), true) => c.get_joined(ch, cam_t, cam_held).ok().flatten(),
                _ => None,
            };
            let mask_ref = match (&s.mask, cam.is_some()) {
                (Some(m), true) => {
                    let key = (cam_t * m.fps as f64) as i64;
                    if s.mask_cache.as_ref().map(|(k, _)| *k) != Some(key) {
                        s.mask_cache = m.at(cam_t).map(|mm| (key, mm));
                    }
                    s.mask_cache.as_ref().map(|(_, mm)| mm)
                }
                _ => None,
            };
            return finish(
                renderer,
                req,
                &Inputs {
                    screen: Some(&screen_px),
                    camera: cam.as_deref(),
                    mask: mask_ref,
                },
                &scene,
            );
        }
    }
    finish(
        renderer,
        req,
        &Inputs {
            screen: Some(&screen_px),
            camera: None,
            mask: None,
        },
        &scene,
    )
}

fn finish(renderer: &Renderer, req: &Request, inp: &Inputs, scene: &Scene) -> Frame {
    let (w, h) = req.size;
    match renderer.compose(&req.project, (w, h), inp, scene) {
        Some(mut pm) => {
            // tiny-skia is RGBA premultiplied and fully opaque here; swap to BGRA for GPUI.
            for px in pm.data_mut().chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            Frame {
                id: req.id,
                w,
                h,
                bgra: pm.take(),
                error: None,
            }
        }
        None => blank(req, "Could not allocate the preview canvas.".into()),
    }
}
