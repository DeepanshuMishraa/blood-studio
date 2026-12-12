//! Background preview renderer. The UI sends the newest (project, time) and gets BGRA frames back;
//! stale requests are dropped so scrubbing and dragging sliders stay responsive.

use crate::cursor::CursorTrack;
use crate::fetch::Fetcher;
use crate::media::{self, MaskTrack};
use crate::project::*;
use crate::render::{FrameReuse, Inputs, Mask8, PairSide, Renderer, Scene, TextTracks};
use crate::store;
use crate::timeline::{self, Tracks};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use tiny_skia::Pixmap;

/// Decode at native resolution (up to 4K) so zooms and Retina previews stay sharp. Full-size
/// 3K HEVC decodes at ~400 fps here, far above playback needs.
pub const PREVIEW_DECODE_MAX_W: u32 = 3840;

/// One immutable edit shared by the UI and all preview requests until the next edit.
pub struct Snapshot {
    pub project: Project,
    pub text: Arc<TextTracks>,
}

impl Snapshot {
    pub fn new(project: Project) -> Self {
        Self {
            text: Arc::new(TextTracks::new(&project)),
            project,
        }
    }

    /// Position, appearance, zoom and animation edits don't change track timing.
    /// Transcript edits and new captures replace their immutable data wholesale.
    pub fn same_text_inputs(&self, p: &Project) -> bool {
        let old = &self.project;
        let (a, b) = (&old.keys.style, &p.keys.style);
        old.segments == p.segments
            && (a.filter, a.layout, a.linger) == (b.filter, b.layout, b.linger)
            && Arc::ptr_eq(&old.keys.presses, &p.keys.presses)
            && match (&old.captions.transcript, &p.captions.transcript) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

pub struct Request {
    pub id: u64,
    pub dir: PathBuf,
    pub snapshot: Arc<Snapshot>,
    /// Output-timeline seconds.
    pub t: f64,
    pub size: (u32, u32),
    /// Bumped by the UI when the mask file appears or changes.
    pub mask_rev: u64,
    /// Widest the screen video is decoded at. Small previews pass less to save work.
    pub decode_max_w: u32,
}

pub struct Frame {
    pub w: u32,
    pub h: u32,
    /// BGRA, as GPUI expects.
    pub bgra: Vec<u8>,
}

pub enum Update {
    Draw(Frame),
    /// Keep the displayed texture. The playhead can still advance.
    Unchanged,
}

type Reply = (u64, Result<Update, String>);
type ClickTimes = Arc<OnceLock<Option<Vec<f64>>>>;

/// Each editor or floating card owns one previewer for its capture.
pub struct Previewer {
    tx: Sender<Request>,
    pub rx: Receiver<Reply>,
    clicks: ClickTimes,
}

impl Previewer {
    pub fn spawn(renderer: Arc<Renderer>) -> Previewer {
        let (tx, req_rx) = channel::<Request>();
        let (frame_tx, rx) = channel::<Reply>();
        let clicks = ClickTimes::default();
        let publish = clicks.clone();
        std::thread::Builder::new()
            .name("cue-preview".into())
            .spawn(move || worker(renderer, req_rx, frame_tx, publish))
            .expect("spawn preview thread");
        Previewer { tx, rx, clicks }
    }

    /// Playback and auto zoom share the preview decoder's click index. Only
    /// actions arriving before the first frame need to read it themselves.
    pub fn click_times(&self, dir: &std::path::Path, source: &Source) -> Option<&[f64]> {
        self.clicks
            .get_or_init(|| {
                CursorTrack::load(&store::cursor_file(dir), source)
                    .map(|track| track.clicks.into_iter().map(|c| c.t).collect())
            })
            .as_deref()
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
        snapshot: Arc::new(Snapshot::new(project.clone())),
        t,
        size,
        mask_rev: 0,
        decode_max_w: PREVIEW_DECODE_MAX_W,
    };
    let mut state = State::default();
    match render_one(renderer, &mut state, &req)? {
        Update::Draw(frame) => Ok(frame),
        Update::Unchanged => Err("No initial preview frame was rendered.".into()),
    }
}

pub struct Session {
    dir: PathBuf,
    kind: SourceKind,
    still: Option<Arc<Pixmap>>,
    screen: Option<Fetcher>,
    camera: Option<Fetcher>,
    camera_probe_failed: Option<std::time::Instant>,
    /// Readers for the held edge frame while a join cross-dissolves, so the live readers keep
    /// streaming instead of seeking back and forth.
    screen_held: Option<Fetcher>,
    camera_held: Option<Fetcher>,
    dec_w: u32,
    tracks: Tracks,
    motion: Option<CursorMotion>,
    mask: Option<MaskTrack>,
    mask_rev: u64,
    mask_cache: Option<(i64, Arc<Mask8>)>,
    silence_for: Option<bool>,
}

fn worker(renderer: Arc<Renderer>, rx: Receiver<Request>, tx: Sender<Reply>, clicks: ClickTimes) {
    let mut state = State::default();
    while let Ok(mut req) = rx.recv() {
        // Keep only the newest request.
        while let Ok(next) = rx.try_recv() {
            req = next;
        }
        let frame = render_one(&renderer, &mut state, &req);
        clicks.get_or_init(|| {
            let cursor = state.host.as_ref()?.tracks.cursor.as_ref()?;
            Some(cursor.clicks.iter().map(|c| c.t).collect())
        });
        if tx.send((req.id, frame)).is_err() {
            return;
        }
    }
}

/// A capture's inputs for one frame: its scene and the frames it draws.
pub struct Gathered {
    pub scene: Scene,
    screen: Arc<Pixmap>,
    camera: Option<Arc<Pixmap>>,
    mask: Option<Arc<Mask8>>,
}

impl Gathered {
    pub fn inputs(&self) -> Inputs<'_> {
        Inputs {
            screen: Some(&self.screen),
            camera: self.camera.as_deref(),
            mask: self.mask.as_deref(),
        }
    }
}

/// Decode what capture `dir` (project `p`) shows at output time `t`, reusing `session`'s
/// readers when it is still for the same capture.
pub fn gather(
    renderer: &Renderer,
    session: &mut Option<Session>,
    dir: &std::path::Path,
    snapshot: &Snapshot,
    t: f64,
    mask_rev: u64,
    decode_max_w: u32,
) -> Result<Gathered, String> {
    let p = &snapshot.project;
    let need_new = session
        .as_ref()
        .map(|s| s.dir != dir || s.kind != p.source.kind)
        .unwrap_or(true);
    if need_new {
        *session = Some(Session {
            dir: dir.to_path_buf(),
            kind: p.source.kind,
            still: None,
            screen: None,
            camera: None,
            camera_probe_failed: None,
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
        return Err("no session".into());
    };
    s.tracks.text.clone_from(&snapshot.text);

    // Source frames.
    let screen_px: Arc<Pixmap>;
    let scene: Scene;
    match p.source.kind {
        SourceKind::Screenshot => {
            if s.still.is_none() {
                s.still = renderer.assets.load_abs(&store::screenshot_file(dir));
            }
            let Some(still) = s.still.clone() else {
                return Err(format!(
                    "The screenshot file {} is missing.",
                    store::screenshot_file(dir).display()
                ));
            };
            screen_px = still;
            // Motion plays the zoom blocks against the playhead. Static keeps the manual zoom.
            scene = if p.mode == Mode::Motion {
                let mut sc = timeline::scene_at(p, &s.tracks, t).0;
                sc.camera_visible = false;
                sc
            } else {
                let mut sc = Scene::still();
                sc.text = snapshot.text.clone();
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
            if s.motion != Some(p.cursor.motion) {
                if s.motion.is_none() {
                    s.tracks.cursor = CursorTrack::load(&store::cursor_file(dir), &p.source);
                }
                if let Some(c) = s.tracks.cursor.as_mut() {
                    c.rebuild(p.cursor.motion);
                }
                s.motion = Some(p.cursor.motion);
            }
            if s.silence_for != Some(p.camera.hide_during_silence) {
                s.silence_for = Some(p.camera.hide_during_silence);
                s.tracks.silence = if p.camera.hide_during_silence && p.source.has_mic {
                    media::silence_spans(
                        &store::screen_video(dir),
                        if p.source.has_system_audio { 1 } else { 0 },
                    )
                } else {
                    vec![]
                };
            }
            if !p.camera.needs_person_mask() {
                s.mask = None;
                s.mask_cache = None;
                s.mask_rev = u64::MAX;
            } else if s.mask_rev != mask_rev {
                s.mask = MaskTrack::load(&store::mask_file(dir));
                s.mask_cache = None;
                s.mask_rev = mask_rev;
            }
            // Fixed decode width (not tied to the preview size) so switching between playback
            // and paused resolution never restarts the decoder.
            let dec_w = p.source.width.min(decode_max_w).max(2);
            if s.screen.is_none() || s.dec_w != dec_w {
                let dec_h =
                    (dec_w as f32 * p.source.height as f32 / p.source.width as f32).round() as u32;
                let screen = Fetcher::new(
                    store::screen_video(dir),
                    dec_w,
                    dec_h,
                    p.source.fps.clamp(24.0, 60.0),
                    p.source.duration,
                );
                s.screen_held = Some(screen.sibling());
                s.screen = Some(screen);
                s.dec_w = dec_w;
            }
            let (sc, src_t) = timeline::scene_at(p, &s.tracks, t);
            // A missing or unreadable camera must not start ffprobe once per
            // playback frame. Allow a restored file to become visible again.
            if p.source.has_camera
                && sc.camera_visible
                && s.camera.is_none()
                && s.camera_probe_failed
                    .is_none_or(|when| when.elapsed().as_secs() >= 1)
            {
                s.camera = media::probe(&store::camera_video(dir)).ok().map(|cp| {
                    let cw = cp.width.min(640);
                    let ch = (cw as f32 * cp.height as f32 / cp.width as f32).round() as u32;
                    Fetcher::new(
                        store::camera_video(dir),
                        cw,
                        ch,
                        cp.fps.clamp(15.0, 30.0),
                        cp.duration,
                    )
                    .probed(&cp)
                });
                s.camera_held = s.camera.as_ref().map(Fetcher::sibling);
                s.camera_probe_failed = s.camera.is_none().then(std::time::Instant::now);
            }
            let held = p.join_at(t).map(|j| j.held());
            let (Some(fetch), Some(fetch_held)) = (s.screen.as_mut(), s.screen_held.as_mut())
            else {
                return Err("no decoder".into());
            };
            match fetch.get_joined(fetch_held, src_t, held) {
                Ok(Some(f)) => screen_px = f,
                Ok(None) => return Err("No frame available at this time.".into()),
                Err(e) => return Err(e.to_string()),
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
                        s.mask_cache = m.at(cam_t).map(|mm| (key, Arc::new(mm)));
                    }
                    s.mask_cache.as_ref().map(|(_, mm)| mm.clone())
                }
                _ => None,
            };
            return Ok(Gathered {
                scene,
                screen: screen_px,
                camera: cam,
                mask: mask_ref,
            });
        }
    }
    Ok(Gathered {
        scene,
        screen: screen_px,
        camera: None,
        mask: None,
    })
}

/// The paired capture's project and readers, reloaded when its project file changes.
struct PairState {
    dir: PathBuf,
    stamp: Option<std::time::SystemTime>,
    snapshot: Snapshot,
    session: Option<Session>,
}

/// Everything the worker keeps between frames.
#[derive(Default)]
pub struct State {
    host: Option<Session>,
    pair: Option<PairState>,
    last_snapshot: std::sync::Weak<Snapshot>,
    last_size: (u32, u32),
    reuse: FrameReuse,
}

fn render_one(renderer: &Renderer, state: &mut State, req: &Request) -> Result<Update, String> {
    let p = &req.snapshot.project;
    let mut reuse = std::mem::take(&mut state.reuse);
    let host = gather(
        renderer,
        &mut state.host,
        &req.dir,
        &req.snapshot,
        req.t,
        req.mask_rev,
        req.decode_max_w,
    )?;
    let snapshot = Arc::downgrade(&req.snapshot);
    if state.last_size != req.size || !state.last_snapshot.ptr_eq(&snapshot) {
        state.last_snapshot = snapshot;
        state.last_size = req.size;
        reuse = FrameReuse::default();
    }
    if reuse.repeated(p, &host.screen, &host.scene) {
        state.reuse = reuse;
        return Ok(Update::Unchanged);
    }
    if p.pair.is_none() {
        state.pair = None;
    }
    // The paired side. If it can't be read the host still renders alone; the Pair panel
    // says why.
    let paired = p.pair.as_ref().and_then(|pair| {
        let dir = pair.dir();
        let stamp = std::fs::metadata(store::project_path(&dir))
            .and_then(|m| m.modified())
            .ok();
        let fresh = state
            .pair
            .as_ref()
            .is_some_and(|ps| ps.dir == dir && ps.stamp == stamp);
        if !fresh {
            let (dir, project) = crate::pair::load(pair).ok()?;
            let session = state
                .pair
                .take()
                .filter(|ps| ps.dir == dir)
                .and_then(|ps| ps.session);
            state.pair = Some(PairState {
                dir,
                stamp,
                snapshot: Snapshot::new(project),
                session,
            });
        }
        let ps = state.pair.as_mut()?;
        let t = pair.time_in(req.t, ps.snapshot.project.out_duration());
        let g = gather(
            renderer,
            &mut ps.session,
            &ps.dir,
            &ps.snapshot,
            t,
            0,
            req.decode_max_w,
        )
        .ok()?;
        Some((&ps.snapshot.project, g))
    });
    let (w, h) = req.size;
    let inputs = host.inputs();
    let side = paired.as_ref().map(|(project, g)| PairSide {
        project,
        inputs: g.inputs(),
        scene: &g.scene,
    });
    let mut pm = renderer
        .compose_paired(p, (w, h), &inputs, &host.scene, side)
        .ok_or("Could not allocate the preview canvas.")?;
    state.reuse = reuse;
    // tiny-skia is RGBA premultiplied and fully opaque here; swap to BGRA for GPUI.
    for px in pm.data_mut().chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Ok(Update::Draw(Frame {
        w,
        h,
        bgra: pm.take(),
    }))
}

#[cfg(test)]
mod bench {
    use super::*;
    use crate::resources::Resources;

    #[test]
    fn held_preview_redraws_after_resize_edit_or_error() {
        let dir = std::env::temp_dir().join(format!("cue-preview-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let mut pm = Pixmap::new(32, 18).unwrap();
        pm.fill(tiny_skia::Color::WHITE);
        pm.save_png(store::screenshot_file(&dir)).unwrap();
        let p = store::import_screenshot(&dir, 32, 18, Framing::Bare).unwrap();
        let renderer = Renderer::new(Arc::new(Resources::new()));
        let mut state = State::default();
        let mut req = Request {
            id: 0,
            dir: dir.clone(),
            snapshot: Arc::new(Snapshot::new(p)),
            t: 0.0,
            size: (64, 36),
            mask_rev: 0,
            decode_max_w: 64,
        };
        assert!(matches!(
            render_one(&renderer, &mut state, &req),
            Ok(Update::Draw(_))
        ));
        req.t = 0.1;
        assert!(matches!(
            render_one(&renderer, &mut state, &req),
            Ok(Update::Unchanged)
        ));
        req.size = (96, 54);
        assert!(matches!(
            render_one(&renderer, &mut state, &req),
            Ok(Update::Draw(_))
        ));
        let mut edited = req.snapshot.project.clone();
        edited.appearance.border.thickness = 3.;
        assert!(req.snapshot.same_text_inputs(&edited));
        edited.keys.style.linger += 0.2;
        assert!(!req.snapshot.same_text_inputs(&edited));
        req.snapshot = Arc::new(Snapshot::new(edited));
        assert!(matches!(
            render_one(&renderer, &mut state, &req),
            Ok(Update::Draw(_))
        ));
        req.dir = dir.join("missing");
        assert!(render_one(&renderer, &mut state, &req).is_err());
        req.dir = dir.clone();
        assert!(matches!(
            render_one(&renderer, &mut state, &req),
            Ok(Update::Draw(_))
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Playback timing on a real capture, frame by frame as the editor asks for them:
    /// `CUE_BENCH_DIR=~/Movies/Cue/rec-… cargo test --release preview_speed -- --ignored --nocapture`.
    /// Optional `CUE_BENCH_AT` (output seconds to start from) and `CUE_BENCH_SIZE=WxH`.
    #[test]
    #[ignore]
    fn preview_speed() {
        let Ok(dir) = std::env::var("CUE_BENCH_DIR") else {
            return;
        };
        let dir = PathBuf::from(dir);
        let project = store::load(&dir).expect("load project");
        let at: f64 = std::env::var("CUE_BENCH_AT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10.0);
        let size = std::env::var("CUE_BENCH_SIZE")
            .ok()
            .and_then(|v| {
                let (w, h) = v.split_once('x')?;
                Some((w.parse().ok()?, h.parse().ok()?))
            })
            .unwrap_or((1650, 928));
        let renderer = Renderer::new(Arc::new(Resources::new()));
        let mut state = State::default();
        let mut req = Request {
            id: 0,
            dir,
            snapshot: Arc::new(Snapshot::new(project)),
            t: at,
            size,
            mask_rev: 0,
            decode_max_w: PREVIEW_DECODE_MAX_W,
        };
        // The first frame opens the decoders.
        assert!(matches!(
            render_one(&renderer, &mut state, &req).expect("initial frame"),
            Update::Draw(_)
        ));
        let mut reused = 0;
        let n = 240;
        let mut worst = 0.0f64;
        let started = std::time::Instant::now();
        for i in 1..=n {
            req.t = at + i as f64 / 60.0;
            let t0 = std::time::Instant::now();
            if matches!(
                render_one(&renderer, &mut state, &req).expect("preview"),
                Update::Unchanged
            ) {
                reused += 1;
            }
            let dt = t0.elapsed().as_secs_f64();
            if dt > 0.03 {
                println!("slow frame {i}: {:.1} ms", dt * 1000.0);
            }
            worst = worst.max(dt);
        }
        let el = started.elapsed().as_secs_f64();
        println!("{reused}/{n} frames reused");
        println!(
            "{}x{}: {:.1} ms/frame avg, {:.1} ms worst = {:.1} fps",
            size.0,
            size.1,
            el / n as f64 * 1000.0,
            worst * 1000.0,
            n as f64 / el
        );
    }
}
