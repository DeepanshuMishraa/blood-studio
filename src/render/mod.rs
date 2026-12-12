//! CPU compositor shared by the live preview and the exporter, so both match exactly.

pub mod captions;
pub mod gfx;
pub mod keys;
pub mod wallpaper;

use crate::project::*;
use crate::resources::Resources;
use gfx::*;
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::*;

/// A single-channel person mask (0..255), as written by `cue-helper segment`.
pub struct Mask8 {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

pub struct Ripple {
    pub x: f32,
    pub y: f32,
    /// 0..1 progress of the ring animation.
    pub age: f32,
}

pub struct CursorDraw {
    /// Source-normalised position.
    pub x: f32,
    pub y: f32,
    /// Lean in degrees from motion.
    pub angle: f32,
    pub pressed: bool,
    pub ripples: Vec<Ripple>,
    /// Poses across the shutter, oldest first, for motion blur. Empty draws a sharp cursor.
    pub blur: Vec<CursorPose>,
    /// 0..1: below 1 while a resting cursor fades out or back in.
    pub opacity: f32,
}

/// Where the cursor is, and how it leans, at one instant inside the shutter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorPose {
    pub x: f32,
    pub y: f32,
    pub angle: f32,
}

/// How a zoom frames its focus point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Aim {
    /// Put the point in the middle of the canvas, as far as the frame's edges allow. For a
    /// moving point (the cursor), so it stays in the middle of the shot.
    #[default]
    Centre,
    /// Put the point where it sits on the frame, proportionally: a point at the frame's
    /// top-left corner lands in the canvas's top-left corner, its centre in the centre. For a
    /// point someone placed, so every spot on the picker reaches the matching spot on screen.
    Place,
}

/// Group words and presses once per project revision, not once per output frame.
#[derive(Default)]
pub struct TextTracks {
    pub captions: Vec<crate::captions::Line>,
    pub keys: Vec<crate::keys::Shown>,
    captions_ordered: bool,
    keys_ordered: bool,
}

impl TextTracks {
    pub fn new(p: &Project) -> Self {
        let captions = crate::captions::lines(p);
        let keys = crate::keys::shown(p);
        Self {
            captions_ordered: captions
                .windows(2)
                .all(|w| w[0].start <= w[1].start && w[0].end <= w[1].start),
            keys_ordered: keys
                .windows(2)
                .all(|w| w[0].start <= w[1].start && w[0].end <= w[1].start),
            captions,
            keys,
        }
    }

    fn caption_at(&self, t: f64) -> Option<&crate::captions::Line> {
        if !self.captions_ordered {
            return crate::captions::line_at(&self.captions, t);
        }
        let i = self.captions.partition_point(|l| l.start <= t);
        self.captions[..i].last().filter(|l| t < l.end)
    }

    fn keys_at(&self, t: f64) -> Option<&crate::keys::Shown> {
        if !self.keys_ordered {
            return crate::keys::shown_at(&self.keys, t);
        }
        let i = self.keys.partition_point(|k| k.start <= t);
        self.keys[..i].last().filter(|k| t < k.end)
    }
}

/// Per-frame dynamic state computed by the timeline.
pub struct Scene {
    pub time: f64,
    pub text: Arc<TextTracks>,
    pub zoom: f32,
    /// Source-normalised point the zoom looks at (None: canvas centre).
    pub focus: Option<(f32, f32)>,
    /// How the zoom frames `focus`. Ignored without a focus.
    pub aim: Aim,
    /// Extra translation in reference pixels (static/manual position).
    pub offset: (f32, f32),
    /// 0..1: how far into a zoom we are, drives camera shrink.
    pub zoom_amount: f32,
    /// 3D tilt for this frame; None uses the project's base rotation.
    pub rotation: Option<Rotation3d>,
    pub cursor: Option<CursorDraw>,
    pub camera_visible: bool,
    /// The camera's look this frame: a timeline layer's own, or the video's.
    pub camera_look: CameraLook,
    pub camera_layout: CameraLayout,
    /// Index into `camera_layout.variants()`.
    pub camera_variant: u8,
    /// Duo hinge or MacBook lid (0 open .. 1 shut) from effects; None uses the resting state.
    pub fold: Option<f32>,
}

impl Scene {
    pub fn still() -> Scene {
        Scene {
            time: 0.0,
            text: Arc::default(),
            zoom: 1.0,
            focus: None,
            aim: Aim::Centre,
            offset: (0.0, 0.0),
            zoom_amount: 0.0,
            rotation: None,
            cursor: None,
            camera_visible: true,
            camera_look: Camera::default().look(),
            camera_layout: CameraLayout::Default,
            camera_variant: 0,
            fold: None,
        }
    }
}

/// A still or a slowed recording can hold the same decoded image across many
/// output times. Reuse is valid only within one project revision and canvas size.
#[derive(Default)]
pub struct FrameReuse {
    last: Option<(std::sync::Weak<Pixmap>, Pose)>,
}

#[derive(PartialEq)]
struct Pose {
    zoom: f32,
    zoom_amount: f32,
    focus: Option<(f32, f32)>,
    aim: Aim,
    offset: (f32, f32),
    rotation: Option<Rotation3d>,
    fold: Option<f32>,
}

impl FrameReuse {
    pub fn repeated(&mut self, p: &Project, screen: &Arc<Pixmap>, scene: &Scene) -> bool {
        // These layers can animate independently of the screen and its framing.
        if p.pair.is_some()
            || p.source.has_camera
            || scene.cursor.is_some()
            || !p.camera.clips.is_empty()
            || p.camera.hide_during_silence
            || (p.keys.visible && !scene.text.keys.is_empty())
            || (p.captions.visible && !scene.text.captions.is_empty())
            || p.annotations.iter().any(|a| a.time.is_some())
        {
            self.last = None;
            return false;
        }
        let pose = Pose {
            zoom: scene.zoom,
            zoom_amount: scene.zoom_amount,
            focus: scene.focus,
            aim: scene.aim,
            offset: scene.offset,
            rotation: scene.rotation,
            fold: scene.fold,
        };
        let screen = Arc::downgrade(screen);
        if self
            .last
            .as_ref()
            .is_some_and(|(prev, old)| prev.ptr_eq(&screen) && *old == pose)
        {
            return true;
        }
        self.last = Some((screen, pose));
        false
    }
}

/// The box around a layer's solid pixels, leaving out faint shadow and glow. None: nothing
/// solid.
fn opaque_bounds(pm: &Pixmap) -> Option<R> {
    const SOLID: u8 = 128;
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let data = pm.data();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        let row = &data[y * w * 4..(y + 1) * w * 4];
        let px = row.as_chunks::<4>().0;
        let Some(first) = px.iter().position(|p| p[3] >= SOLID) else {
            continue;
        };
        let last = px.iter().rposition(|p| p[3] >= SOLID).unwrap_or(first);
        x0 = x0.min(first);
        x1 = x1.max(last + 1);
        y0 = y0.min(y);
        y1 = y + 1;
    }
    (x1 > x0 && y1 > y0).then(|| R::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32))
}

/// What a compose draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layer {
    /// Its own background behind it; otherwise transparent around the capture.
    backdrop: bool,
    /// Its keys and captions over it.
    text: bool,
}

impl Layer {
    /// A whole frame: background, capture, keys and captions.
    const WHOLE: Layer = Layer {
        backdrop: true,
        text: true,
    };
}

/// The paired capture's side of a frame.
pub struct PairSide<'a> {
    pub project: &'a Project,
    pub inputs: Inputs<'a>,
    pub scene: &'a Scene,
}

pub struct Inputs<'a> {
    pub screen: Option<&'a Pixmap>,
    pub camera: Option<&'a Pixmap>,
    pub mask: Option<&'a Mask8>,
}

pub struct Renderer {
    pub assets: Arc<Resources>,
    fonts: Fonts,
    captions: captions::Cache,
    /// Recent backgrounds, newest last. A few, since a paired frame draws up to three.
    bg_cache: Mutex<Vec<(BackgroundKey, SharedBackground)>>,
    /// The stationary background, shadow and clip behind a flat, opaque capture.
    flat_cache: Mutex<Option<(FlatKey, Arc<FlatBase>)>>,
    /// Last device render; reused while the pose, size and shadow hold.
    device_cache: Mutex<Option<(ShotKey, Arc<crate::device::Shot>)>>,
}

// The first export frames can all ask for the same 6K wallpaper concurrently.
// Publish the slot before decoding so only one worker ever builds that fill.
type SharedBackground = Arc<OnceLock<Option<Arc<Pixmap>>>>;

#[derive(PartialEq)]
struct BackgroundKey {
    fill: Fill,
    size: (u32, u32),
    blur: f32,
    noise: f32,
}

#[derive(PartialEq)]
struct FlatKey {
    size: (u32, u32),
    dev: R,
    radius: f32,
    background: Background,
    shadow: Shadow,
}

struct FlatBase {
    pixels: Pixmap,
    mask: Arc<Mask>,
}

/// Everything a device render depends on, as exact bits.
#[derive(Clone, Copy, PartialEq)]
struct ShotKey {
    kind: crate::device::Kind,
    fold: u32,
    tilt: [u32; 3],
    frame: [u32; 4],
    canvas: (u32, u32),
    shadow: [u32; 4],
}

struct CamPlace {
    rect: R,
    radius: f32,
}

struct Placement {
    screen_area: Option<R>,
    camera: Option<CamPlace>,
    /// Draw the camera before the device (full-bleed layouts).
    camera_below: bool,
    perspective: bool,
}

impl Renderer {
    pub fn new(assets: Arc<Resources>) -> Renderer {
        Renderer {
            assets,
            fonts: Fonts::load(),
            captions: captions::Cache::default(),
            bg_cache: Mutex::new(Vec::new()),
            flat_cache: Mutex::new(None),
            device_cache: Mutex::new(None),
        }
    }

    fn background(&self, app: &Appearance, w: u32, h: u32) -> Option<Arc<Pixmap>> {
        let b = &app.background;
        self.cached_fill(
            &b.fill,
            w,
            h,
            b.blur / 100.0 * w.min(h) as f32 * 0.05,
            b.noise,
        )
    }

    fn cached_fill(
        &self,
        fill: &Fill,
        w: u32,
        h: u32,
        radius: f32,
        noise: f32,
    ) -> Option<Arc<Pixmap>> {
        let key = BackgroundKey {
            fill: fill.clone(),
            size: (w, h),
            blur: radius.round(),
            noise,
        };
        let slot = {
            let mut cache = self.bg_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(i) = cache.iter().position(|(k, _)| *k == key) {
                let entry = cache.remove(i);
                let slot = entry.1.clone();
                cache.push(entry);
                slot
            } else {
                let slot = SharedBackground::default();
                if cache.len() == 4 {
                    cache.remove(0);
                }
                cache.push((key, slot.clone()));
                slot
            }
        };
        slot.get_or_init(|| {
            let mut pm = self.fill_pixmap(fill, w, h, true)?;
            if radius > 0.0 {
                blur(&mut pm, radius);
            }
            add_noise(&mut pm, noise);
            Some(Arc::new(pm))
        })
        .clone()
    }

    /// Render a fill into a fresh pixmap. `opaque_fallback` paints dark grey for Fill::None.
    pub fn fill_pixmap(
        &self,
        fill: &Fill,
        w: u32,
        h: u32,
        opaque_fallback: bool,
    ) -> Option<Pixmap> {
        let mut pm = Pixmap::new(w, h)?;
        match fill {
            Fill::None => {
                if opaque_fallback {
                    pm.fill(Color::from_rgba8(0x1c, 0x1c, 0x1f, 255));
                }
            }
            Fill::Color(c) => pm.fill(color(*c, 1.0)),
            Fill::Gradient { from, to } => return wallpaper::linear(*from, *to, w, h),
            Fill::Wallpaper(i) => {
                let img = self.assets.load(&Resources::wallpaper_rel(*i));
                match img {
                    Some(img) => cover_draw(&mut pm, &img),
                    None => {
                        return wallpaper::linear(
                            Rgb(0x1d, 0x6f, 0xdc),
                            Rgb(0x0b, 0x2a, 0x9a),
                            w,
                            h,
                        );
                    }
                }
            }
            Fill::Image(path) => match self.assets.load_abs(path) {
                Some(img) => cover_draw(&mut pm, &img),
                None => pm.fill(Color::from_rgba8(0x1c, 0x1c, 0x1f, 255)),
            },
        }
        Some(pm)
    }

    fn placement(&self, p: &Project, scene: &Scene, w: f32, h: f32) -> Placement {
        let s = w.min(h) / 1080.0;
        let shrink_by = shrink(&p.camera, scene);
        let cam = &scene.camera_look;
        let canvas = R::new(0.0, 0.0, w, h);
        let has_cam = cam.visible && scene.camera_visible;
        let none = Placement {
            screen_area: Some(canvas),
            camera: None,
            camera_below: false,
            perspective: false,
        };
        if !has_cam {
            return none;
        }
        let pad = cam.padding * s;
        match scene.camera_layout {
            CameraLayout::Default => {
                let side = cam.size / 100.0 * w.min(h) * 0.9 * shrink_by;
                let (cw, ch) = shape_size(cam.shape, side);
                let rect = anchor_rect(canvas.inset(pad), cw, ch, cam.anchor);
                Placement {
                    screen_area: Some(canvas),
                    camera: Some(CamPlace {
                        rect,
                        radius: cam.roundness / 100.0 * cw.min(ch) / 2.0,
                    }),
                    camera_below: false,
                    perspective: scene.camera_variant == 1,
                }
            }
            CameraLayout::Fullscreen => Placement {
                screen_area: None,
                camera: Some(CamPlace {
                    rect: canvas,
                    radius: 0.0,
                }),
                camera_below: false,
                perspective: false,
            },
            CameraLayout::Presenter => {
                // Camera full-bleed behind, screen as a small inset.
                let inset = R::new(0.0, 0.0, w * 0.46, h * 0.46);
                let area = anchor_rect(
                    canvas.inset(pad.max(24.0 * s)),
                    inset.w,
                    inset.h,
                    (0.0, 1.0),
                );
                Placement {
                    screen_area: Some(area),
                    camera: Some(CamPlace {
                        rect: canvas,
                        radius: 0.0,
                    }),
                    camera_below: true,
                    perspective: false,
                }
            }
            CameraLayout::SplitScreen => {
                let two_thirds = scene.camera_variant == 3;
                let overlap = scene.camera_variant == 1;
                let frac = if two_thirds { 0.64 } else { 0.5 };
                let gap = if overlap { -w * 0.04 } else { 0.0 };
                let area = R::new(0.0, 0.0, w * frac + gap.min(0.0).abs() * 0.0, h);
                let cam_rect = R::new(w * frac + gap, 0.0, w * (1.0 - frac) - gap, h);
                let cam_rect = cam_rect.inset(if overlap { 0.0 } else { pad * 0.6 });
                Placement {
                    screen_area: Some(area),
                    camera: Some(CamPlace {
                        rect: cam_rect,
                        radius: 18.0 * s,
                    }),
                    camera_below: false,
                    perspective: scene.camera_variant == 2,
                }
            }
            CameraLayout::ShortForm => {
                let share = match scene.camera_variant {
                    1 => 1.0 / 3.0,
                    2 => 2.0 / 3.0,
                    _ => 0.5,
                };
                let ch = h * share;
                let area = R::new(0.0, 0.0, w, h - ch);
                let cam_rect = R::new(0.0, h - ch, w, ch).inset(pad * 0.5);
                Placement {
                    screen_area: Some(area),
                    camera: Some(CamPlace {
                        rect: cam_rect,
                        radius: 18.0 * s,
                    }),
                    camera_below: false,
                    perspective: false,
                }
            }
        }
    }

    pub fn compose(
        &self,
        p: &Project,
        out: (u32, u32),
        inp: &Inputs,
        scene: &Scene,
    ) -> Option<Pixmap> {
        self.compose_layer(p, out, inp, scene, Layer::WHOLE)
    }

    /// The host and, when it is paired and the paired capture could be read, the paired
    /// capture beside it over the host's background, with the host's keys and captions over
    /// the whole frame. As edited, each is its whole editor frame on a rounded card; shared,
    /// each is its picture alone.
    pub fn compose_paired(
        &self,
        p: &Project,
        out: (u32, u32),
        inp: &Inputs,
        scene: &Scene,
        side: Option<PairSide>,
    ) -> Option<Pixmap> {
        let (Some(cfg), Some(side)) = (&p.pair, side) else {
            return self.compose(p, out, inp, scene);
        };
        let (w, h) = out;
        let mut canvas = match self.background(&p.appearance, w, h) {
            Some(bg) => (*bg).clone(),
            None => Pixmap::new(w, h)?,
        };
        let look = cfg.look;
        let panes = crate::pair::panes(
            cfg,
            (w as f32, h as f32),
            crate::pair::drawn_aspect(p, look),
            crate::pair::drawn_aspect(side.project, look),
        );
        // Shared: a capture with no padding or browser frame is drawn edge to edge, so give it
        // a pane of its own shape to show it whole, not cropped to fill.
        let fit = |r: R, q: &Project| {
            let a = &q.appearance;
            if look == crate::pair::Look::AsEdited
                || a.background.padding > 0.0
                || a.browser.chrome != BrowserChrome::None
            {
                r
            } else {
                r.fit(crate::pair::content_aspect(q))
            }
        };
        let panes = crate::pair::Panes {
            host: fit(panes.host, p),
            paired: fit(panes.paired, side.project),
            ..panes
        };
        let as_edited = look == crate::pair::Look::AsEdited;
        // Which one stands in front, so its sliders reach the canvas edges; others centre.
        let front = (cfg.arrangement == crate::pair::Arrangement::Front).then_some(cfg.swap);
        let along = |is_host: bool| match front {
            Some(swap) if swap == is_host => cfg.place,
            _ => (0.5, 0.5),
        };
        let host = self.layer_in(
            p,
            panes.host,
            inp,
            scene,
            Layer {
                backdrop: as_edited,
                text: false,
            },
            along(true),
        );
        let paired = self.layer_in(
            side.project,
            panes.paired,
            &side.inputs,
            side.scene,
            Layer {
                backdrop: as_edited,
                text: true,
            },
            along(false),
        );
        let short = w.min(h) as f32;
        let mut place = |layer: Option<(Pixmap, i32, i32)>| {
            if let Some((l, x, y)) = layer {
                if as_edited {
                    draw_card(&mut canvas, &l, x, y, short);
                } else {
                    canvas.draw_pixmap(
                        x,
                        y,
                        l.as_ref(),
                        &PixmapPaint::default(),
                        Transform::identity(),
                        None,
                    );
                }
            }
        };
        if panes.paired_on_top {
            place(host);
            place(paired);
        } else {
            place(paired);
            place(host);
        }
        self.draw_text_tracks(&mut canvas, p, scene);
        Some(canvas)
    }

    fn draw_text_tracks(&self, canvas: &mut Pixmap, p: &Project, scene: &Scene) {
        if p.keys.visible
            && let Some(keys) = scene.text.keys_at(scene.time)
        {
            keys::draw_shown(canvas, &self.fonts, &p.keys.style, keys, scene.time);
        }
        if p.captions.visible
            && let Some(line) = scene.text.caption_at(scene.time)
            && let Some(font) = captions::face(&self.fonts, p.captions.style.font)
        {
            self.captions
                .draw(canvas, font, &p.captions.style, line, scene.time);
        }
    }

    /// Draws `q` for pane `r` and says where its top-left goes. With a transparent backdrop
    /// its padding and shadow leave clear space around the picture, so the picture itself is
    /// scaled to fill as much of `r` as fits and stood in `r` by `along` (0 start, 1 end on
    /// each axis): a position slider at its end puts the picture at the edge.
    #[allow(clippy::too_many_arguments)]
    fn layer_in(
        &self,
        q: &Project,
        r: R,
        inp: &Inputs,
        scene: &Scene,
        layer: Layer,
        along: (f32, f32),
    ) -> Option<(Pixmap, i32, i32)> {
        let size = |w: f32, h: f32| ((w.round() as u32).max(2), (h.round() as u32).max(2));
        let first = self.compose_layer(q, size(r.w, r.h), inp, scene, layer)?;
        let at = (r.x.round() as i32, r.y.round() as i32);
        if layer.backdrop {
            return Some((first, at.0, at.1));
        }
        let Some(b) = opaque_bounds(&first) else {
            return Some((first, at.0, at.1));
        };
        let k = (r.w / b.w).min(r.h / b.h).min(4.0);
        let (pm, b) = if k > 1.01 {
            let pm = self.compose_layer(q, size(r.w * k, r.h * k), inp, scene, layer)?;
            let b = opaque_bounds(&pm).unwrap_or(R::new(b.x * k, b.y * k, b.w * k, b.h * k));
            (pm, b)
        } else {
            (first, b)
        };
        let x = r.x + (r.w - b.w) * along.0 - b.x;
        let y = r.y + (r.h - b.h) * along.1 - b.y;
        Some((pm, x.round() as i32, y.round() as i32))
    }

    fn compose_layer(
        &self,
        p: &Project,
        out: (u32, u32),
        inp: &Inputs,
        scene: &Scene,
        layer: Layer,
    ) -> Option<Pixmap> {
        let (w, h) = out;
        let (wf, hf) = (w as f32, h as f32);
        let app = &p.appearance;
        let backdrop = layer.backdrop;

        let place = self.placement(p, scene, wf, hf);

        // The zoom is a camera over the framed scene: the background inside the screen area
        // is magnified along with the frame, so scale never stands in for padding. Presenter
        // keeps the camera full-bleed behind the area, so its background is never seen there.
        let framed = place.screen_area.zip(inp.screen).map(|(area, screen)| {
            let mockup = app.device.and_then(|d| {
                let rig = crate::device::rig(&self.assets.path(""), crate::device::Kind::of(d))?;
                Some((d, rig))
            });
            // The focus point, and the frame it sits on, in canvas pixels before the zoom.
            let focus = scene.focus.map(|f| match &mockup {
                Some((d, rig)) => {
                    let m = mockup_frame(app, scene, *d, rig, screen, area, wf.min(hf));
                    (m.focus(f), m.dev0)
                }
                None => {
                    let flat = flat_frame(app, screen, area, wf.min(hf));
                    (flat.focus(f), flat.dev0)
                }
            });
            let cam = Cam::new(area, focus, scene.aim, scene.zoom, scene.zoom_amount);
            (area, screen, mockup, cam)
        });
        // A flat, opaque capture can paint just the visible surround. Other
        // layouts need the full backdrop before the camera or 3D layer.
        let rot = scene.rotation.unwrap_or(p.zoom.rotation);
        let flat_backdrop = backdrop
            && !place.camera_below
            && !place.perspective
            && rot == Rotation3d::ZERO
            && app.browser.chrome == BrowserChrome::None
            && app.scene_shadow.is_none_or(|s| s.overlay)
            && matches!(&framed, Some((area, screen, None, _))
                if *area == R::new(0.0, 0.0, wf, hf)
                    && (p.source.kind == SourceKind::Recording || self.assets.known_opaque(screen)));
        let mut canvas = if backdrop && !flat_backdrop {
            (*self.background(app, w, h)?).clone()
        } else {
            Pixmap::new(w, h)?
        };
        if let Some((area, _, _, cam)) = &framed
            && backdrop
            && !flat_backdrop
            && !place.camera_below
            && !cam.is_identity()
            && let Some(bg) = self.background(app, w, h)
        {
            let clip = (area.w < wf || area.h < hf)
                .then(|| rounded_mask(w, h, *area, 0.0))
                .flatten();
            canvas.draw_pixmap(
                0,
                0,
                bg.as_ref().as_ref(),
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                },
                cam.within(*area).transform(),
                clip.as_ref(),
            );
        }

        if place.camera_below {
            self.draw_camera(&mut canvas, p, scene, inp, &place);
        }

        if let Some((area, screen, mockup, cam)) = framed {
            if let Some(ss) = app.scene_shadow.filter(|s| !s.overlay) {
                self.draw_scene_shadow(&mut canvas, ss);
            }
            let (rx, ry, rz) = if place.perspective {
                (rot.x - 8.0, rot.y + 14.0, rot.z)
            } else {
                (rot.x, rot.y, rot.z)
            };
            if let Some((d, rig)) = mockup {
                self.draw_mockup(
                    &mut canvas,
                    p,
                    scene,
                    screen,
                    area,
                    &cam,
                    d,
                    &rig,
                    (rx, ry, rz),
                );
            } else if rx.abs() > 0.01 || ry.abs() > 0.01 || rz.abs() > 0.01 {
                // A flat frame can't show its back: keep its tilt short of edge-on.
                let (rx, ry, rz) = (rx.clamp(-80.0, 80.0), ry.clamp(-80.0, 80.0), rz);
                let mut layer = Pixmap::new(w, h)?;
                self.draw_device(&mut layer, p, scene, screen, area, &cam, false)?;
                let quad = rotate_quad(wf as f64, hf as f64, rx as f64, ry as f64, rz as f64);
                match warp_to_quad(&layer, quad) {
                    Some(warped) => canvas.draw_pixmap(
                        0,
                        0,
                        warped.as_ref(),
                        &PixmapPaint::default(),
                        Transform::identity(),
                        None,
                    ),
                    None => canvas.draw_pixmap(
                        0,
                        0,
                        layer.as_ref(),
                        &PixmapPaint::default(),
                        Transform::identity(),
                        None,
                    ),
                }
            } else {
                self.draw_device(&mut canvas, p, scene, screen, area, &cam, flat_backdrop)?;
            }
        }

        if let Some(ss) = app.scene_shadow.filter(|s| s.overlay) {
            self.draw_scene_shadow(&mut canvas, ss);
        }

        if !place.camera_below {
            self.draw_camera(&mut canvas, p, scene, inp, &place);
        }

        self.draw_annotations(&mut canvas, p, scene);
        if layer.text {
            self.draw_text_tracks(&mut canvas, p, scene);
        }
        Some(canvas)
    }

    /// Screen + browser chrome + border + cursor + shadow, positioned and 3D-rotated.
    #[allow(clippy::too_many_arguments)]
    fn draw_device(
        &self,
        layer: &mut Pixmap,
        p: &Project,
        scene: &Scene,
        screen: &Pixmap,
        area: R,
        cam: &Cam,
        flat_backdrop: bool,
    ) -> Option<()> {
        let app = &p.appearance;
        let (w, h) = (layer.width(), layer.height());
        let (wf, hf) = (w as f32, h as f32);
        let s = wf.min(hf) / 1080.0;
        let (sw, sh) = (screen.width() as f32, screen.height() as f32);
        let Flat {
            crop,
            px: (cx0, cy0, cw, ch),
            dev0,
            chrome_h0,
            edge_to_edge,
        } = flat_frame(app, screen, area, wf.min(hf));

        // The camera's zoom and pan, then the Position offset on the frame alone.
        let k = cam.z;
        let dev = cam.rect(dev0);
        let dev = R::new(
            dev.x + scene.offset.0 * s,
            dev.y + scene.offset.1 * s,
            dev.w,
            dev.h,
        );
        // Edge to edge, a pan must never slide the screen off a canvas edge and reveal the
        // background behind it. A rect that already covers the frame is outset by a couple
        // of pixels so rounding and the mask's antialiasing can't leave a hairline of the
        // fill. Rounded corners are dropped in that case: they are the sliver of background
        // that survived padding 0.
        let dev = if edge_to_edge {
            let cover = |pos: f32, len: f32, lo: f32, span: f32| {
                if len + 1.5 >= span {
                    pos.clamp((lo + span - len).min(lo), lo)
                } else {
                    pos
                }
            };
            let d = R::new(
                cover(dev.x, dev.w, area.x, area.w),
                cover(dev.y, dev.h, area.y, area.h),
                dev.w,
                dev.h,
            );
            let flush = |pos: f32, len: f32, lo: f32, span: f32| -> (f32, f32) {
                let gap_lo = pos - lo;
                let gap_hi = (lo + span) - (pos + len);
                if gap_lo > -1.0 && gap_lo < 2.0 && gap_hi > -1.0 && gap_hi < 2.0 {
                    (lo - 2.0, span + 4.0)
                } else {
                    (pos, len)
                }
            };
            let (x, w) = flush(d.x, d.w, area.x, area.w);
            let (y, h) = flush(d.y, d.h, area.y, area.h);
            R::new(x, y, w, h)
        } else {
            dev
        };
        let chrome_h = chrome_h0 * k;
        let screen_rect = R::new(dev.x, dev.y + chrome_h, dev.w, dev.h - chrome_h);
        let flush_frame = edge_to_edge && dev.w >= area.w && dev.h >= area.h;
        let radius = if flush_frame {
            0.0
        } else if app.browser.chrome == BrowserChrome::None {
            app.border.radius * s * k
        } else {
            10.0 * s * k
        };

        // An opaque screen hides the shadow beneath it: only the
        // ring outside `hidden` is ever seen. Rounded corners cut at most 0.3r into the rect.
        let hidden = (flat_backdrop || p.source.kind == SourceKind::Recording).then(|| {
            let i = 0.3 * radius + 1.0;
            let (x0, y0) = ((dev.x + i).max(0.0).ceil(), (dev.y + i).max(0.0).ceil());
            let (x1, y1) = (
                (dev.x + dev.w - i).min(wf).floor(),
                (dev.y + dev.h - i).min(hf).floor(),
            );
            R::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
        });
        let ring: Vec<R> = match hidden.filter(|r| r.w > 0.0 && r.h > 0.0) {
            Some(i) => [
                R::new(0.0, 0.0, wf, i.y),
                R::new(0.0, i.y + i.h, wf, hf - i.y - i.h),
                R::new(0.0, i.y, i.x, i.h),
                R::new(i.x + i.w, i.y, wf - i.x - i.w, i.h),
            ]
            .into_iter()
            .filter(|r| r.w > 0.0 && r.h > 0.0)
            .collect(),
            None => vec![R::new(0.0, 0.0, wf, hf)],
        };

        let draw_shadow = |layer: &mut Pixmap| {
            if app.shadow.opacity <= 0.0 || ring.is_empty() {
                return;
            }
            // Render and blur at quarter resolution, then upscale the visible strips.
            const Q: u32 = 4;
            let (qw, qh) = ((w / Q).max(1), (h / Q).max(1));
            if let Some(mut sh_pm) = Pixmap::new(qw, qh) {
                let qf = Q as f32;
                let off = (
                    app.shadow.offset.0 * 0.05 * wf,
                    app.shadow.offset.1 * 0.05 * hf + 0.012 * hf,
                );
                let r = R::new(
                    (dev.x + off.0) / qf,
                    (dev.y + off.1) / qf,
                    dev.w / qf,
                    dev.h / qf,
                );
                fill_rounded(
                    &mut sh_pm,
                    r,
                    radius / qf,
                    &paint_color(color(Rgb::BLACK, app.shadow.opacity / 100.0)),
                    None,
                );
                blur_passes(
                    &mut sh_pm,
                    (app.shadow.blur / 100.0 * wf.min(hf) * 0.05 / qf).max(0.0),
                    2,
                );
                for &part in &ring {
                    blit_scaled(
                        layer,
                        &sh_pm,
                        part,
                        (w as f32 / qw as f32, h as f32 / qh as f32),
                        (0.0, 0.0),
                        None,
                        None,
                    );
                }
            }
        };

        // The screen overwrites the entire interior. Copying that area first
        // would move several extra megabytes per frame at Retina resolutions.
        let copy_ring = |layer: &mut Pixmap, source: &Pixmap| {
            let stride = w as usize * 4;
            for part in &ring {
                let x = part.x as usize * 4;
                let len = part.w as usize * 4;
                for y in part.y as usize..(part.y + part.h) as usize {
                    let start = y * stride + x;
                    layer.data_mut()[start..start + len]
                        .copy_from_slice(&source.data()[start..start + len]);
                }
            }
        };
        let mask = if flat_backdrop && ring.is_empty() {
            // All four corners are off canvas, including their antialiased edges.
            None
        } else if flat_backdrop && cam.is_identity() {
            let key = FlatKey {
                size: (w, h),
                dev,
                radius,
                background: app.background.clone(),
                shadow: app.shadow.clone(),
            };
            let base = {
                let mut cached = self.flat_cache.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((last, base)) = &*cached
                    && *last == key
                {
                    base.clone()
                } else {
                    let mut pixels = (*self.background(app, w, h)?).clone();
                    draw_shadow(&mut pixels);
                    let base = Arc::new(FlatBase {
                        pixels,
                        mask: Arc::new(rounded_mask(w, h, dev, radius)?),
                    });
                    *cached = Some((key, base.clone()));
                    base
                }
            };
            copy_ring(layer, &base.pixels);
            Some(base.mask.clone())
        } else {
            if flat_backdrop {
                let bg = self.background(app, w, h)?;
                copy_ring(layer, &bg);
                let paint = Paint {
                    shader: Pattern::new(
                        bg.as_ref().as_ref(),
                        SpreadMode::Pad,
                        FilterQuality::Bilinear,
                        1.0,
                        cam.within(area).transform(),
                    ),
                    anti_alias: false,
                    ..Paint::default()
                };
                for part in &ring {
                    layer.fill_rect(part.skia()?, &paint, Transform::identity(), None);
                }
            }
            draw_shadow(layer);
            Some(Arc::new(rounded_mask(w, h, dev, radius)?))
        };
        let mask = mask.as_deref();

        // Screen content.
        let sx = screen_rect.w / cw;
        let sy = screen_rect.h / ch;
        blit_scaled(
            layer,
            screen,
            screen_rect,
            (sx, sy),
            (screen_rect.x - cx0 * sx, screen_rect.y - cy0 * sy),
            mask,
            hidden.filter(|_| flat_backdrop),
        );

        if chrome_h > 0.0 {
            self.draw_chrome(
                layer,
                &app.browser,
                R::new(dev.x, dev.y, dev.w, chrome_h),
                mask?,
                s * k,
            );
        }

        // Cursor (clipped to the device).
        if let Some(c) = &scene.cursor {
            self.draw_cursor(
                layer,
                &p.cursor,
                c,
                screen_rect,
                mask,
                s * k,
                (sw, sh),
                crop,
            );
        }

        // Border.
        if app.border.thickness > 0.0 {
            if let Some(path) =
                rounded_rect_path(dev.inset(app.border.thickness * s * k / 2.0), radius)
            {
                let stroke = Stroke {
                    width: app.border.thickness * s * k,
                    ..Stroke::default()
                };
                layer.stroke_path(
                    &path,
                    &paint_color(color(app.border.color, 1.0)),
                    &stroke,
                    Transform::identity(),
                    None,
                );
            }
        }

        Some(())
    }

    /// The recording inside a 3D device: framed, zoomed and tilted like the flat frame, with
    /// the device's own silhouette casting the shadow. The cursor is not drawn on a device.
    #[allow(clippy::too_many_arguments)]
    fn draw_mockup(
        &self,
        canvas: &mut Pixmap,
        p: &Project,
        scene: &Scene,
        screen: &Pixmap,
        area: R,
        cam: &Cam,
        device: Device,
        rig: &crate::device::Rig,
        tilt: (f32, f32, f32),
    ) {
        use crate::device::{Kind, ShadowSpec, View};
        let app = &p.appearance;
        let (w, h) = (canvas.width(), canvas.height());
        let (wf, hf) = (w as f32, h as f32);
        let s = wf.min(hf) / 1080.0;
        let MockupFrame {
            fold,
            lo,
            hi,
            dev0,
            px: px_crop,
            ..
        } = mockup_frame(app, scene, device, rig, screen, area, wf.min(hf));

        // The camera's zoom and pan, then the Position offset on the device alone.
        let dev = cam.rect(dev0);
        let dev = R::new(
            dev.x + scene.offset.0 * s,
            dev.y + scene.offset.1 * s,
            dev.w,
            dev.h,
        );

        let shadow = (app.shadow.opacity > 0.0).then(|| ShadowSpec {
            opacity: app.shadow.opacity / 100.0,
            blur: (app.shadow.blur / 100.0 * wf.min(hf) * 0.05).max(0.0),
            offset: (
                app.shadow.offset.0 * 0.05 * wf,
                app.shadow.offset.1 * 0.05 * hf + 0.012 * hf,
            ),
        });
        let key = ShotKey {
            kind: Kind::of(device),
            fold: fold.to_bits(),
            tilt: [tilt.0.to_bits(), tilt.1.to_bits(), tilt.2.to_bits()],
            frame: [
                dev.x.to_bits(),
                dev.y.to_bits(),
                dev.w.to_bits(),
                dev.h.to_bits(),
            ],
            canvas: (w, h),
            shadow: shadow.map_or([0; 4], |s| {
                [
                    s.opacity.to_bits(),
                    s.blur.to_bits(),
                    s.offset.0.to_bits(),
                    s.offset.1.to_bits(),
                ]
            }),
        };
        let cached = self.device_cache.lock().ok().and_then(|g| {
            g.as_ref()
                .filter(|(k, _)| *k == key)
                .map(|(_, s)| s.clone())
        });
        let shot = match cached {
            Some(s) => s,
            None => {
                let view = View {
                    canvas: (w, h),
                    frame: (dev.x, dev.y, dev.w, dev.h),
                    bounds: (lo, hi),
                    tilt,
                };
                let Some(shot) = crate::device::Shot::render(rig, fold, view, shadow) else {
                    return; // entirely off canvas
                };
                let shot = Arc::new(shot);
                if let Ok(mut g) = self.device_cache.lock() {
                    *g = Some((key, shot.clone()));
                }
                shot
            }
        };
        shot.composite(canvas, Some(screen), px_crop);
    }

    fn draw_chrome(&self, layer: &mut Pixmap, b: &Browser, bar: R, mask: &Mask, k: f32) {
        let (bg, fg, pill) = match b.chrome {
            BrowserChrome::Dark | BrowserChrome::Slate => (
                Rgb(0x2a, 0x2b, 0x2e),
                Rgb(0xe8, 0xe8, 0xea),
                Rgb(0x3b, 0x3c, 0x40),
            ),
            _ => (
                Rgb(0xee, 0xee, 0xf0),
                Rgb(0x30, 0x30, 0x34),
                Rgb(0xff, 0xff, 0xff),
            ),
        };
        let bg = if b.chrome == BrowserChrome::Slate {
            Rgb(0x1f, 0x29, 0x37)
        } else {
            bg
        };
        layer.fill_rect(
            bar.skia()
                .unwrap_or(Rect::from_xywh(0.0, 0.0, 1.0, 1.0).unwrap()),
            &paint_color(color(bg, 1.0)),
            Transform::identity(),
            Some(mask),
        );
        let cy = bar.cy();
        let dot = 6.0 * k;
        for (i, c) in [
            Rgb(0xff, 0x5f, 0x57),
            Rgb(0xfe, 0xbc, 0x2e),
            Rgb(0x28, 0xc8, 0x40),
        ]
        .iter()
        .enumerate()
        {
            if let Some(path) = ellipse_path(R::new(
                bar.x + (14.0 + i as f32 * 20.0) * k,
                cy - dot,
                dot * 2.0,
                dot * 2.0,
            )) {
                layer.fill_path(
                    &path,
                    &paint_color(color(*c, 1.0)),
                    FillRule::Winding,
                    Transform::identity(),
                    Some(mask),
                );
            }
        }
        if matches!(b.chrome, BrowserChrome::Minimal | BrowserChrome::Plain) {
            return;
        }
        let pill_r = R::new(
            bar.x + 90.0 * k,
            cy - 11.0 * k,
            (bar.w - 130.0 * k).max(10.0),
            22.0 * k,
        );
        fill_rounded(
            layer,
            pill_r,
            11.0 * k,
            &paint_color(color(pill, 1.0)),
            Some(mask),
        );
        if let Some(f) = self.fonts.regular.as_ref() {
            let url = if b.url.is_empty() {
                "Search or enter URL"
            } else {
                b.url.as_str()
            };
            draw_text(
                layer,
                f,
                url,
                pill_r.x + 12.0 * k,
                cy + 4.5 * k,
                12.5 * k,
                fg,
                0.75,
            );
            if b.chrome == BrowserChrome::Tabs && !b.tab.is_empty() {
                draw_text(
                    layer,
                    f,
                    &b.tab,
                    bar.x + 90.0 * k,
                    bar.y + 14.0 * k,
                    10.0 * k,
                    fg,
                    0.6,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_cursor(
        &self,
        layer: &mut Pixmap,
        cur: &Cursor,
        c: &CursorDraw,
        screen_rect: R,
        mask: Option<&Mask>,
        k: f32,
        _src: (f32, f32),
        crop: CropRect,
    ) {
        if !cur.visible {
            return;
        }
        // Map source-normalised to the visible crop.
        let nx = (c.x - crop.x) / crop.w;
        let ny = (c.y - crop.y) / crop.h;
        let (px, py) = (
            screen_rect.x + nx * screen_rect.w,
            screen_rect.y + ny * screen_rect.h,
        );
        if cur.click_ripple {
            for r in &c.ripples {
                let (rx, ry) = (
                    screen_rect.x + (r.x - crop.x) / crop.w * screen_rect.w,
                    screen_rect.y + (r.y - crop.y) / crop.h * screen_rect.h,
                );
                let rad = (10.0 + 38.0 * r.age) * k;
                if let Some(path) = ellipse_path(R::new(rx - rad, ry - rad, rad * 2.0, rad * 2.0)) {
                    let stroke = Stroke {
                        width: 3.0 * k,
                        ..Stroke::default()
                    };
                    layer.stroke_path(
                        &path,
                        &paint_color(color(Rgb::WHITE, 0.7 * (1.0 - r.age))),
                        &stroke,
                        Transform::identity(),
                        mask,
                    );
                }
            }
        }
        let style = if cur.always_pointer {
            CursorShape::Pointer
        } else {
            cur.style
        };
        let Some(img) = self.assets.cursor(style) else {
            return;
        };
        // 64px art with ~1/3 transparent margin: the visible cursor is ~34px tall on a 1080p canvas.
        // A fading cursor also settles from slightly smaller, so it arrives instead of blinking.
        let opacity = c.opacity.clamp(0.0, 1.0);
        let target =
            52.0 * k * cur.size * if c.pressed { 0.9 } else { 1.0 } * (0.85 + 0.15 * opacity);
        let scale = target / img.pm.height() as f32
            * if style == CursorShape::Circle {
                1.6
            } else {
                1.0
            };
        let (hx, hy) = (
            img.hot.0 * img.pm.width() as f32,
            img.hot.1 * img.pm.height() as f32,
        );
        let to_px = |x: f32, y: f32| {
            (
                screen_rect.x + (x - crop.x) / crop.w * screen_rect.w,
                screen_rect.y + (y - crop.y) / crop.h * screen_rect.h,
            )
        };
        let sprite = |x: f32, y: f32, lean: f32| {
            let angle = cur.rotate + lean * cur.motion.tilt / 100.0;
            Transform::from_translate(x, y)
                .pre_concat(Transform::from_rotate(angle))
                .pre_concat(Transform::from_scale(scale, scale))
                .pre_concat(Transform::from_translate(-hx, -hy))
        };
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            opacity,
            ..PixmapPaint::default()
        };
        let poses = blur_samples(&c.blur, to_px, target);
        if poses.len() < 2 {
            let t = sprite(px, py, c.angle);
            layer.draw_pixmap(0, 0, Pixmap::as_ref(&img.pm), &paint, t, mask);
            return;
        }
        // Motion blur: average the sprite over every pose in the shutter. Each pose renders into
        // a small scratch layer and is summed in f32, so 32 faint copies don't band the way
        // 8-bit additive blending would.
        let reach = target * 1.6 + 2.0;
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y, _) in &poses {
            x0 = x0.min(x - reach);
            y0 = y0.min(y - reach);
            x1 = x1.max(x + reach);
            y1 = y1.max(y + reach);
        }
        let (bx, by) = (x0.floor() as i32, y0.floor() as i32);
        let (bw, bh) = (
            (x1 - bx as f32).ceil() as u32,
            (y1 - by as f32).ceil() as u32,
        );
        let Some(mut out) = Pixmap::new(bw, bh) else {
            return;
        };
        // Each pose is sampled only over its own footprint and summed as integers: clearing and
        // summing the whole streak box per pose cost more than the rest of the frame at 4K.
        let mut acc = vec![0u32; (bw * bh * 4) as usize];
        let shift = Transform::from_translate(-(bx as f32), -(by as f32));
        let (iw, ih) = (img.pm.width() as f32, img.pm.height() as f32);
        for &(x, y, lean) in &poses {
            let t = shift.pre_concat(sprite(x, y, lean));
            let Some(inv) = t.invert() else { continue };
            let (mut fx0, mut fy0, mut fx1, mut fy1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for (cx, cy) in [(0.0, 0.0), (iw, 0.0), (0.0, ih), (iw, ih)] {
                let (qx, qy) = (t.sx * cx + t.kx * cy + t.tx, t.ky * cx + t.sy * cy + t.ty);
                (fx0, fy0, fx1, fy1) = (fx0.min(qx), fy0.min(qy), fx1.max(qx), fy1.max(qy));
            }
            let clip = |lo: f32, hi: f32, n: u32| {
                (
                    (lo.floor().max(0.0) as u32).min(n),
                    ((hi.ceil().max(0.0) as u32) + 1).min(n),
                )
            };
            let ((xa, xb), (ya, yb)) = (clip(fx0, fx1, bw), clip(fy0, fy1, bh));
            for yy in ya..yb {
                let dy = yy as f32 + 0.5;
                for xx in xa..xb {
                    let dx = xx as f32 + 0.5;
                    let u = inv.sx * dx + inv.kx * dy + inv.tx;
                    let v = inv.ky * dx + inv.sy * dy + inv.ty;
                    if u <= -1.0 || v <= -1.0 || u >= iw + 1.0 || v >= ih + 1.0 {
                        continue;
                    }
                    let s = sample(&img.pm, u, v);
                    let i = ((yy * bw + xx) * 4) as usize;
                    for c in 0..4 {
                        acc[i + c] += s[c].round().clamp(0.0, 255.0) as u32;
                    }
                }
            }
        }
        let n = poses.len() as u32;
        for (o, a) in out.data_mut().iter_mut().zip(&acc) {
            *o = ((a + n / 2) / n).min(255) as u8;
        }
        layer.draw_pixmap(
            bx,
            by,
            out.as_ref(),
            &PixmapPaint {
                opacity,
                ..PixmapPaint::default()
            },
            Transform::identity(),
            mask,
        );
    }

    fn draw_scene_shadow(&self, canvas: &mut Pixmap, ss: SceneShadow) {
        if let Some(tex) = self
            .assets
            .load(&Resources::shadow_rel(ss.pattern as usize))
        {
            let (w, h) = (canvas.width() as f32, canvas.height() as f32);
            let sx = w / tex.width() as f32;
            let sy = h / tex.height() as f32;
            let paint = PixmapPaint {
                opacity: ss.opacity / 100.0,
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            canvas.draw_pixmap(
                0,
                0,
                Pixmap::as_ref(&tex),
                &paint,
                Transform::from_scale(sx, sy),
                None,
            );
        }
    }

    fn draw_camera(
        &self,
        canvas: &mut Pixmap,
        p: &Project,
        scene: &Scene,
        inp: &Inputs,
        place: &Placement,
    ) {
        let (Some(cam_px), Some(cp)) = (inp.camera, place.camera.as_ref()) else {
            return;
        };
        let cam = &p.camera;
        let (w, h) = (canvas.width(), canvas.height());
        let s = w.min(h) as f32 / 1080.0;
        let rect = cp.rect;
        let Some(mask) = rounded_mask(w, h, rect, cp.radius) else {
            return;
        };

        // Fit camera frame (cover) into rect, with optional mirror.
        let cover = rect.cover(cam_px.width() as f32 / cam_px.height() as f32);
        let mut sxy = (
            cover.w / cam_px.width() as f32,
            cover.h / cam_px.height() as f32,
        );
        let mut tx = cover.x;
        if scene.camera_look.mirror {
            tx = cover.x + cover.w;
            sxy.0 = -sxy.0;
        }
        let xf = Transform::from_row(sxy.0, 0.0, 0.0, sxy.1, tx, cover.y);
        let q = FilterQuality::Bilinear;
        let person_mask = if cam.needs_person_mask() {
            inp.mask
        } else {
            None
        };

        match (person_mask, cam.style) {
            (Some(m), style) => {
                // Background layer inside the bubble.
                if style == CameraStyle::Background {
                    if cam.removal.replacement != Fill::None {
                        if let Some(bg) = self.cached_fill(
                            &cam.removal.replacement,
                            rect.w.max(2.0) as u32,
                            rect.h.max(2.0) as u32,
                            cam.removal.replacement_blur / 100.0 * rect.w * 0.06,
                            0.0,
                        ) {
                            canvas.draw_pixmap(
                                rect.x as i32,
                                rect.y as i32,
                                Pixmap::as_ref(&bg),
                                &PixmapPaint::default(),
                                Transform::identity(),
                                Some(&mask),
                            );
                        }
                    } else if let Some((x0, y0, bgp)) = blurred_backdrop(
                        cam_px,
                        xf,
                        rect,
                        cp.radius,
                        cam.removal.replacement_blur / 100.0 * rect.w * 0.06,
                        (w, h),
                    ) {
                        // Blur the original frame as the background.
                        canvas.draw_pixmap(
                            x0,
                            y0,
                            bgp.as_ref(),
                            &PixmapPaint::default(),
                            Transform::identity(),
                            Some(&mask),
                        );
                    }
                }
                // Person cut-out.
                let soft = if style == CameraStyle::Cutout {
                    cam.removal.edge_softness
                } else {
                    30.0
                };
                let inset = if style == CameraStyle::Cutout {
                    cam.removal.edge_inset
                } else {
                    20.0
                };
                if let Some(person) = person_pixmap(cam_px, m, soft, inset) {
                    let pop = 1.0 + cam.removal.pop_out / 100.0 * 0.35;
                    let pxf = Transform::from_translate(cover.cx(), rect.y + rect.h)
                        .pre_scale(pop, pop)
                        .pre_translate(-cover.cx(), -(rect.y + rect.h))
                        .pre_concat(xf);
                    let clip = if cam.removal.pop_out > 0.0 {
                        None
                    } else {
                        Some(&mask)
                    };
                    canvas.draw_pixmap(
                        0,
                        0,
                        person.as_ref(),
                        &PixmapPaint {
                            quality: q,
                            ..PixmapPaint::default()
                        },
                        pxf,
                        clip,
                    );
                }
            }
            (None, _) => {
                canvas.draw_pixmap(
                    0,
                    0,
                    cam_px.as_ref(),
                    &PixmapPaint {
                        quality: q,
                        ..PixmapPaint::default()
                    },
                    xf,
                    Some(&mask),
                );
            }
        }

        if let Some(b) = &cam.border {
            if let Some(path) = rounded_rect_path(rect.inset(b.thickness * s / 2.0), cp.radius) {
                let wpx = (b.thickness * s).max(1.0);
                match b.preset {
                    1 => {
                        let st = Stroke {
                            width: wpx * 0.5,
                            ..Stroke::default()
                        };
                        canvas.stroke_path(
                            &path,
                            &paint_color(color(b.color, 1.0)),
                            &st,
                            Transform::identity(),
                            None,
                        );
                        if let Some(inner) =
                            rounded_rect_path(rect.inset(wpx * 1.4), (cp.radius - wpx).max(0.0))
                        {
                            canvas.stroke_path(
                                &inner,
                                &paint_color(color(b.color, 0.7)),
                                &st,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                    2 => {
                        for i in 0..4 {
                            let st = Stroke {
                                width: wpx * (1.0 + i as f32),
                                ..Stroke::default()
                            };
                            canvas.stroke_path(
                                &path,
                                &paint_color(color(b.color, 0.18)),
                                &st,
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                    3 => draw_live_border(
                        canvas,
                        &path,
                        rect.inset(b.thickness * s / 2.0),
                        cp.radius,
                        wpx,
                        b.color,
                        scene.time,
                    ),
                    _ => {
                        let st = Stroke {
                            width: wpx,
                            ..Stroke::default()
                        };
                        canvas.stroke_path(
                            &path,
                            &paint_color(color(b.color, 1.0)),
                            &st,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
        }
        let _ = scene;
    }

    /// Font for a text face, falling back to the regular face when that one isn't installed.
    /// A sample of `style` on a transparent `w`×`h` pixmap, keys filling most of its height,
    /// for the Keys panel's preset tiles.
    pub fn key_sample(&self, style: &crate::keys::KeyStyle, w: u32, h: u32) -> Option<Pixmap> {
        let mut pm = Pixmap::new(w, h)?;
        let caps: Vec<String> = match style.layout {
            crate::keys::Layout::Separate => vec!["⌘".into(), "K".into()],
            crate::keys::Layout::Joined => vec!["⌘ K".into()],
        };
        let st = crate::keys::KeyStyle {
            // Caps about half the tile's height.
            size: 0.5 * 1080.0 / 1.9,
            position: (0.5, 0.5),
            ..*style
        };
        let shown = crate::keys::Shown {
            caps,
            start: 0.0,
            end: 10.0,
            enter: 0.0,
            held: 0.0,
        };
        keys::draw_shown(&mut pm, &self.fonts, &st, &shown, 5.0);
        Some(pm)
    }

    pub fn text_font(&self, face: TextFace) -> Option<&fontdue::Font> {
        let f = match face {
            TextFace::Simple => self.fonts.regular.as_ref(),
            TextFace::Bold => self.fonts.bold.as_ref(),
            TextFace::Mono => self.fonts.mono.as_ref(),
            TextFace::Rounded => self.fonts.rounded.as_ref(),
        };
        f.or_else(|| self.fonts.regular.as_ref())
    }

    /// Box of a text annotation in canvas-normalised units for a canvas of aspect `w / h`.
    /// Matches what `draw_annotations` paints, so the editor's selection hugs the text.
    pub fn text_box_norm(
        &self,
        face: TextFace,
        backdrop: TextBackdrop,
        text: &str,
        size: f32,
        aspect: f32,
    ) -> Option<(f32, f32)> {
        let f = self.text_font(face)?;
        let b = gfx::TextBox::measure(f, text, size, backdrop);
        // Text is sized against min(w, h) / 1080 of the canvas.
        let (nw, nh) = if aspect >= 1.0 {
            (1.0 / aspect, 1.0)
        } else {
            (1.0, aspect)
        };
        Some((b.w / 1080.0 * nw, b.h / 1080.0 * nh))
    }

    fn draw_annotations(&self, canvas: &mut Pixmap, p: &Project, scene: &Scene) {
        let (w, h) = (canvas.width() as f32, canvas.height() as f32);
        let s = w.min(h) / 1080.0;
        for a in &p.annotations {
            if let Some((t0, t1)) = a.time {
                if scene.time < t0 || scene.time > t1 {
                    continue;
                }
            }
            let r = R::new(a.rect.x * w, a.rect.y * h, a.rect.w * w, a.rect.h * h);
            match &a.kind {
                AnnotationKind::Shape {
                    kind,
                    color: c,
                    filled,
                    width,
                } => {
                    let paint = paint_color(gfx::color(*c, 1.0));
                    let stroke = Stroke {
                        width: width * s,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    };
                    match kind {
                        ShapeKind::Rect => {
                            if let Some(path) = rounded_rect_path(r, 6.0 * s) {
                                if *filled {
                                    canvas.fill_path(
                                        &path,
                                        &paint,
                                        FillRule::Winding,
                                        Transform::identity(),
                                        None,
                                    );
                                } else {
                                    canvas.stroke_path(
                                        &path,
                                        &paint,
                                        &stroke,
                                        Transform::identity(),
                                        None,
                                    );
                                }
                            }
                        }
                        ShapeKind::Ellipse => {
                            if let Some(path) = ellipse_path(r) {
                                if *filled {
                                    canvas.fill_path(
                                        &path,
                                        &paint,
                                        FillRule::Winding,
                                        Transform::identity(),
                                        None,
                                    );
                                } else {
                                    canvas.stroke_path(
                                        &path,
                                        &paint,
                                        &stroke,
                                        Transform::identity(),
                                        None,
                                    );
                                }
                            }
                        }
                        ShapeKind::Line | ShapeKind::Arrow => {
                            let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
                            let mut pb = PathBuilder::new();
                            pb.move_to(x0, y0);
                            pb.line_to(x1, y1);
                            if *kind == ShapeKind::Arrow {
                                let ang = (y1 - y0).atan2(x1 - x0);
                                let hl = 18.0 * s + width * s;
                                for da in [2.6f32, -2.6] {
                                    pb.move_to(x1, y1);
                                    pb.line_to(
                                        x1 + hl * (ang + da).cos() * 0.8,
                                        y1 + hl * (ang + da).sin() * 0.8,
                                    );
                                }
                            }
                            if let Some(path) = pb.finish() {
                                canvas.stroke_path(
                                    &path,
                                    &paint,
                                    &stroke,
                                    Transform::identity(),
                                    None,
                                );
                            }
                        }
                    }
                }
                AnnotationKind::Text {
                    text,
                    size,
                    color: c,
                    style,
                    backdrop,
                    ..
                } => {
                    if let Some(f) = self.text_font(*style) {
                        let px = size * s;
                        let b = gfx::TextBox::measure(f, text, px, *backdrop);
                        let (x, y) = (r.x + b.pad_x, r.y + b.pad + b.ascent);
                        if *backdrop == TextBackdrop::Standard {
                            gfx::draw_text_shadowed(canvas, f, text, x, y, px, *c);
                        } else {
                            // Contrasting plate: dark behind light text, light behind dark.
                            let light = (c.0 as u32 + c.1 as u32 + c.2 as u32) > 3 * 110;
                            let plate = if light {
                                gfx::color(Rgb::BLACK, 0.86)
                            } else {
                                gfx::color(Rgb::WHITE, 0.94)
                            };
                            fill_rounded(
                                canvas,
                                R::new(r.x, r.y, b.w, b.h),
                                b.radius(*backdrop),
                                &paint_color(plate),
                                None,
                            );
                            gfx::draw_text(canvas, f, text, x, y, px, *c, 1.0);
                        }
                    }
                }
                AnnotationKind::Pixelate { amount } => {
                    pixelate(canvas, r, (4.0 + amount * 0.4) as usize)
                }
                AnnotationKind::Spotlight { dim } => {
                    let mut overlay = Pixmap::new(canvas.width(), canvas.height())
                        .unwrap_or_else(|| Pixmap::new(1, 1).unwrap());
                    overlay.fill(gfx::color(Rgb::BLACK, dim / 100.0));
                    let mut m = Mask::new(canvas.width(), canvas.height())
                        .unwrap_or_else(|| Mask::new(1, 1).unwrap());
                    if let Some(path) = ellipse_path(r) {
                        m.fill_path(&path, FillRule::Winding, true, Transform::identity());
                        m.invert();
                        canvas.draw_pixmap(
                            0,
                            0,
                            overlay.as_ref(),
                            &PixmapPaint::default(),
                            Transform::identity(),
                            Some(&m),
                        );
                    }
                }
                AnnotationKind::Pen {
                    points,
                    color: c,
                    width,
                }
                | AnnotationKind::Highlighter {
                    points,
                    color: c,
                    width,
                } => {
                    let hl = matches!(a.kind, AnnotationKind::Highlighter { .. });
                    if points.len() < 2 {
                        continue;
                    }
                    let mut pb = PathBuilder::new();
                    pb.move_to(points[0].x * w, points[0].y * h);
                    for pt in &points[1..] {
                        pb.line_to(pt.x * w, pt.y * h);
                    }
                    if let Some(path) = pb.finish() {
                        let stroke = Stroke {
                            width: width * s * if hl { 3.0 } else { 1.0 },
                            line_cap: if hl { LineCap::Butt } else { LineCap::Round },
                            line_join: LineJoin::Round,
                            ..Stroke::default()
                        };
                        canvas.stroke_path(
                            &path,
                            &paint_color(gfx::color(*c, if hl { 0.4 } else { 1.0 })),
                            &stroke,
                            Transform::identity(),
                            None,
                        );
                    }
                }
            }
        }
    }
}

fn shrink(cam: &Camera, scene: &Scene) -> f32 {
    match cam.shrink_during_zoom {
        Some(pct) => 1.0 + (pct / 100.0 - 1.0) * scene.zoom_amount.clamp(0.0, 1.0),
        None => 1.0,
    }
}

fn shape_size(shape: CameraShape, side: f32) -> (f32, f32) {
    match shape {
        CameraShape::Square => (side, side),
        CameraShape::Wide => (side * 1.35, side * 0.85),
        CameraShape::Tall => (side * 0.72, side * 1.15),
    }
}

/// Place a w x h box inside `bounds` on a 3x3 grid cell.
/// The shutter poses to draw, in canvas pixels as (x, y, lean). Enough samples that neighbours
/// sit at most about a pixel apart (so the streak never shows steps), and none when the cursor
/// barely moved, so a resting cursor stays crisp.
fn blur_samples(
    poses: &[CursorPose],
    to_px: impl Fn(f32, f32) -> (f32, f32),
    sprite_px: f32,
) -> Vec<(f32, f32, f32)> {
    let pts: Vec<(f32, f32, f32)> = poses
        .iter()
        .map(|p| {
            let (x, y) = to_px(p.x, p.y);
            (x, y, p.angle)
        })
        .collect();
    // Travel of the cursor tip per segment: translation plus the arc swept by its lean.
    let seg: Vec<f32> = pts
        .windows(2)
        .map(|w| {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            (dx * dx + dy * dy).sqrt() + (w[1].2 - w[0].2).abs().to_radians() * sprite_px
        })
        .collect();
    let travel: f32 = seg.iter().sum();
    if pts.len() < 2 || travel < 0.75 {
        return vec![];
    }
    // Resample evenly by distance along the path, interpolating between the timeline's poses,
    // so a fast flick gets as many samples as it needs and slow parts don't waste them.
    let n = ((travel.ceil() as usize) + 1).clamp(2, MAX_BLUR_SAMPLES);
    let (mut j, mut walked) = (0usize, 0f32);
    (0..n)
        .map(|i| {
            let s = travel * i as f32 / (n - 1) as f32;
            while j + 1 < seg.len() && walked + seg[j] < s {
                walked += seg[j];
                j += 1;
            }
            let f = if seg[j] > 0.0 {
                ((s - walked) / seg[j]).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (a, b) = (pts[j], pts[j + 1]);
            (
                a.0 + (b.0 - a.0) * f,
                a.1 + (b.1 - a.1) * f,
                a.2 + (b.2 - a.2) * f,
            )
        })
        .collect()
}

/// Seconds for the live border's comet to go once round the camera.
const LIVE_BORDER_LAP: f64 = 3.2;

/// The live camera border: a soft glass rim in `tint`, with a bright comet running round it
/// clockwise, its tail fading out behind. `time` (output seconds) moves the comet, so stills
/// and paused previews hold it in place and playback and export animate it.
fn draw_live_border(
    canvas: &mut Pixmap,
    path: &Path,
    outline: R,
    radius: f32,
    width: f32,
    tint: Rgb,
    time: f64,
) {
    let stroke = |w: f32| Stroke {
        width: w,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    // Glass rim: a translucent band with a fine bright edge.
    canvas.stroke_path(
        path,
        &paint_color(color(tint, 0.28)),
        &stroke(width),
        Transform::identity(),
        None,
    );
    canvas.stroke_path(
        path,
        &paint_color(color(Rgb::WHITE, 0.22)),
        &stroke((width * 0.25).max(1.0)),
        Transform::identity(),
        None,
    );

    // Comet: stacked bands, each one stroke running from a point along the tail up to the
    // head. Bands that start nearer the head pile up there, so light fades smoothly from
    // the head back along the tail without seams. A wide faint set under the front is the glow.
    const BANDS: usize = 18;
    const TAIL: f32 = 0.32;
    let head = (time / LIVE_BORDER_LAP).rem_euclid(1.0) as f32;
    let span = |from: f32| {
        let steps = 48;
        let mut pb = PathBuilder::new();
        for i in 0..=steps {
            let u = from + (head - from) * i as f32 / steps as f32;
            let (x, y) = rounded_rect_point(outline, radius, u);
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        pb.finish()
    };
    let head_tint = tint.lerp(Rgb::WHITE, 0.8);
    for j in 0..BANDS {
        let k = j as f32 / BANDS as f32;
        let Some(band) = span(head - TAIL * (1.0 - k)) else {
            continue;
        };
        let near = j >= BANDS / 2;
        if near {
            canvas.stroke_path(
                &band,
                &paint_color(color(head_tint, 0.05)),
                &stroke(width * 3.0),
                Transform::identity(),
                None,
            );
        }
        canvas.stroke_path(
            &band,
            &paint_color(color(tint.lerp(Rgb::WHITE, 0.3 + 0.5 * k), 0.16)),
            &stroke((width * (0.5 + 0.5 * k)).max(1.0)),
            Transform::identity(),
            None,
        );
    }
    // The head itself: a small hot point.
    let (hx, hy) = rounded_rect_point(outline, radius, head);
    if let Some(dot) = PathBuilder::from_circle(hx, hy, (width * 0.7).max(1.0)) {
        canvas.fill_path(
            &dot,
            &paint_color(color(Rgb::WHITE, 0.95)),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

/// Most cursor copies averaged per frame: about one per pixel of travel up to here.
const MAX_BLUR_SAMPLES: usize = 96;

/// A `w`x`h` rect placed inside `bounds`: `anchor` (0..=1 each way) runs from flush left/top
/// to flush right/bottom.
/// A whole editor frame laid on the canvas as a card: rounded corners and a soft shadow. The
/// shadow is blurred at quarter size, so it costs little per frame.
fn draw_card(canvas: &mut Pixmap, card: &Pixmap, x: i32, y: i32, short: f32) {
    let (cw, ch) = (card.width() as f32, card.height() as f32);
    let radius = (cw.min(ch) * 0.045).max(4.0);
    let (w, h) = (canvas.width(), canvas.height());
    let q = 4.0;
    if let Some(mut sh) = Pixmap::new((w as f32 / q).ceil() as u32, (h as f32 / q).ceil() as u32) {
        let r = R::new(x as f32 / q, (y as f32 + short * 0.012) / q, cw / q, ch / q);
        fill_rounded(&mut sh, r, radius / q, &paint_color(Color::BLACK), None);
        blur(&mut sh, short * 0.02 / q);
        canvas.draw_pixmap(
            0,
            0,
            sh.as_ref(),
            &PixmapPaint {
                opacity: 0.35,
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            },
            Transform::from_scale(q, q),
            None,
        );
    }
    let mask = rounded_mask(w, h, R::new(x as f32, y as f32, cw, ch), radius);
    canvas.draw_pixmap(
        x,
        y,
        card.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        mask.as_ref(),
    );
}

pub fn anchor_rect(bounds: R, w: f32, h: f32, anchor: (f32, f32)) -> R {
    let x = bounds.x + (bounds.w - w) * anchor.0.clamp(0.0, 1.0);
    let y = bounds.y + (bounds.h - h) * anchor.1.clamp(0.0, 1.0);
    R::new(x, y, w, h)
}

fn chrome_height_frac(c: BrowserChrome) -> f32 {
    match c {
        BrowserChrome::None => 0.0,
        BrowserChrome::Compact | BrowserChrome::Minimal => 0.026,
        _ => 0.034,
    }
}

/// `base` with `over` laid on top at `opacity`: a cross-dissolve between two source frames.
/// `over` is stretched to `base`'s size if the two differ.
pub fn dissolve(base: &Pixmap, over: &Pixmap, opacity: f32) -> Pixmap {
    let mut out = base.clone();
    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    out.draw_pixmap(
        0,
        0,
        over.as_ref(),
        &paint,
        Transform::from_scale(
            base.width() as f32 / over.width() as f32,
            base.height() as f32 / over.height() as f32,
        ),
        None,
    );
    out
}

fn cover_draw(pm: &mut Pixmap, img: &Pixmap) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    // Outset so bilinear filtering can't leave a clear pixel of whatever was underneath.
    let mut r = R::new(0.0, 0.0, w, h).cover(img.width() as f32 / img.height() as f32);
    r.x -= 1.0;
    r.y -= 1.0;
    r.w += 2.0;
    r.h += 2.0;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    pm.draw_pixmap(
        0,
        0,
        Pixmap::as_ref(&img),
        &paint,
        Transform::from_row(
            r.w / img.width() as f32,
            0.0,
            0.0,
            r.h / img.height() as f32,
            r.x,
            r.y,
        ),
        None,
    );
}

/// The zoom as a camera over the whole framed scene (background and frame together): a
/// point `q` lands at `pivot + (q + t - pivot) * z`. Never zooms out, so scale can't do
/// padding's job of revealing the background.
#[derive(Clone, Copy, Debug)]
struct Cam {
    pivot: (f32, f32),
    t: (f32, f32),
    z: f32,
}

impl Cam {
    /// Frames `focus` (canvas pixels before the zoom, on the frame `dev`) the way `aim` says.
    /// Either way the pan stops where the frame meets the canvas edge, not where the padding
    /// does, so a corner can always be brought flush with the canvas corner.
    /// `amount` (0..1) is how far into the zoom's ease the scene is.
    fn new(area: R, focus: Option<((f32, f32), R)>, aim: Aim, zoom: f32, amount: f32) -> Cam {
        let z = zoom.max(1.0);
        let pivot = (area.cx(), area.cy());
        // Pan along one axis that puts point `f` of the frame span (dev_pos, dev_len) at the
        // aimed spot of the area span (area_pos, area_len).
        let pan = |f: f32, dev_pos: f32, dev_len: f32, area_pos: f32, area_len: f32, pivot: f32| {
            // A frame smaller than the area along this axis (a window's short side) can only
            // slide within it, and must be back in the middle by the time it fills it.
            let inside = dev_len * z < area_len;
            let (a, b) = pan_room(dev_pos, dev_len, area_pos, area_len, z, pivot);
            let held = (a + b) / 2.0;
            let t = match aim {
                // Centring can't be done inside the area without sliding the frame toward the
                // focus and back again as it grows, so the frame holds the middle until it fills.
                Aim::Centre if inside => return held,
                Aim::Centre => pivot - f,
                Aim::Place => {
                    let u = ((f - dev_pos) / dev_len.max(1e-6)).clamp(0.0, 1.0);
                    let to = (area_pos + u * area_len - pivot) / z + pivot - f;
                    // Slide toward the placed spot with the ease instead of jumping there on the
                    // zoom's first frame.
                    if inside {
                        held + (to - held) * amount.clamp(0.0, 1.0)
                    } else {
                        to
                    }
                }
            };
            clamp_pan(t, dev_pos, dev_len, area_pos, area_len, z, pivot)
        };
        let t = focus.map_or((0.0, 0.0), |((fx, fy), dev)| {
            (
                pan(fx, dev.x, dev.w, area.x, area.w, pivot.0),
                pan(fy, dev.y, dev.h, area.y, area.h, pivot.1),
            )
        });
        Cam { pivot, t, z }
    }

    fn is_identity(&self) -> bool {
        self.z <= 1.0
    }

    /// This camera kept from panning past `area`, so the background magnified with the scene
    /// always covers it. Without this, a frame sliding into a corner dragged the background
    /// with it and bared the unzoomed background along the far edge.
    fn within(&self, area: R) -> Cam {
        let (px, py) = self.pivot;
        Cam {
            t: (
                clamp_pan(self.t.0, area.x, area.w, area.x, area.w, self.z, px),
                clamp_pan(self.t.1, area.y, area.h, area.y, area.h, self.z, py),
            ),
            ..*self
        }
    }

    fn rect(&self, r: R) -> R {
        let x = self.pivot.0 + (r.x + self.t.0 - self.pivot.0) * self.z;
        let y = self.pivot.1 + (r.y + self.t.1 - self.pivot.1) * self.z;
        R::new(x, y, r.w * self.z, r.h * self.z)
    }

    fn transform(&self) -> Transform {
        let o = self.rect(R::new(0.0, 0.0, 0.0, 0.0));
        Transform::from_row(self.z, 0.0, 0.0, self.z, o.x, o.y)
    }
}

/// Source crop in pixels: `(x, y, w, h)`.
fn crop_px(app: &Appearance, (sw, sh): (f32, f32)) -> (f32, f32, f32, f32) {
    let c = crop_or_full(app);
    (c.x * sw, c.y * sh, (c.w * sw).max(1.0), (c.h * sh).max(1.0))
}

fn crop_or_full(app: &Appearance) -> CropRect {
    app.crop.unwrap_or(CropRect {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    })
}

/// The flat frame's resting place in the screen area, before the camera.
struct Flat {
    crop: CropRect,
    px: (f32, f32, f32, f32),
    dev0: R,
    chrome_h0: f32,
    edge_to_edge: bool,
}

impl Flat {
    /// A source-normalised point on the screen, in canvas pixels.
    fn focus(&self, (fx, fy): (f32, f32)) -> (f32, f32) {
        let d = self.dev0;
        (
            d.x + fx * d.w,
            d.y + self.chrome_h0 + fy * (d.h - self.chrome_h0),
        )
    }
}

fn flat_frame(app: &Appearance, screen: &Pixmap, area: R, min_side: f32) -> Flat {
    let content = area.inset(app.background.padding / 100.0 * min_side);
    let crop = crop_or_full(app);
    let px = crop_px(app, (screen.width() as f32, screen.height() as f32));
    let (cw, ch) = (px.2, px.3);
    let chrome_frac = chrome_height_frac(app.browser.chrome) * app.browser.size;
    let aspect = cw / (ch + chrome_frac * cw);
    let edge_to_edge = app.background.padding <= 0.0 && chrome_frac <= 0.0;
    let dev0 = if edge_to_edge {
        // No padding means edge to edge: cover the frame (centre-cropping the overflow)
        // instead of letterboxing, so no background shows when the aspects differ.
        let (mut dw, mut dh) = (content.w, content.w / aspect);
        if dh < content.h {
            dh = content.h;
            dw = dh * aspect;
        }
        R::new(content.cx() - dw / 2.0, content.cy() - dh / 2.0, dw, dh)
    } else {
        content.fit(aspect)
    };
    Flat {
        crop,
        px,
        dev0,
        chrome_h0: chrome_frac * dev0.w,
        edge_to_edge,
    }
}

/// A device mockup's resting place in the screen area, before the camera.
struct MockupFrame<'a> {
    rig: &'a crate::device::Rig,
    crop: CropRect,
    px: (f32, f32, f32, f32),
    fold: f32,
    lo: glam::Vec2,
    hi: glam::Vec2,
    dev0: R,
}

impl MockupFrame<'_> {
    /// A source-normalised point, at its spot on the device's screen, in canvas pixels.
    fn focus(&self, (fx, fy): (f32, f32)) -> (f32, f32) {
        let (rig, crop, fold, dev0) = (self.rig, self.crop, self.fold, self.dev0);
        let slot = rig.active_screen(fold);
        let sa = rig.screen_aspect.get(slot as usize).copied().unwrap_or(1.0);
        let va = self.px.2 / self.px.3;
        let (u, v) = ((fx - crop.x) / crop.w, (fy - crop.y) / crop.h);
        // Inverse of the cover fit in `Shot::composite`.
        let st = if va > sa {
            glam::Vec2::new(0.5 + (u - 0.5) * va / sa, v)
        } else {
            glam::Vec2::new(u, 0.5 + (v - 0.5) * sa / va)
        };
        let f = rig.screen_in_frame(fold, slot, st.clamp(glam::Vec2::ZERO, glam::Vec2::ONE));
        (dev0.x + f.x * dev0.w, dev0.y + f.y * dev0.h)
    }
}

fn mockup_frame<'a>(
    app: &Appearance,
    scene: &Scene,
    device: Device,
    rig: &'a crate::device::Rig,
    screen: &Pixmap,
    area: R,
    min_side: f32,
) -> MockupFrame<'a> {
    let fold = match device {
        Device::IPhoneDuo(rest) => scene.fold.unwrap_or(rest.amount()),
        Device::MacBookPro14M4(rest) => scene.fold.unwrap_or(rest.amount()),
        _ => 0.0,
    };
    let (lo, hi) = rig.frame(fold);
    let size = hi - lo;
    let pad = app.background.padding / 100.0 * min_side;
    MockupFrame {
        rig,
        crop: crop_or_full(app),
        px: crop_px(app, (screen.width() as f32, screen.height() as f32)),
        fold,
        lo,
        hi,
        dev0: area.inset(pad).fit(size.x / size.y.max(1e-6)),
    }
}

/// Translation (before scaling about `pivot`) clamped to where the scaled device meets the area's edges.
fn clamp_pan(
    t: f32,
    dev_pos: f32,
    dev_len: f32,
    area_pos: f32,
    area_len: f32,
    z: f32,
    pivot: f32,
) -> f32 {
    let (a, b) = pan_room(dev_pos, dev_len, area_pos, area_len, z, pivot);
    t.clamp(a.min(b), a.max(b))
}

/// The pans at which the device's far edge meets the area's far edge, and its near edge the
/// near edge. A device larger than the area pans between them and always covers it; a smaller
/// one pans between them and always stays inside it.
fn pan_room(
    dev_pos: f32,
    dev_len: f32,
    area_pos: f32,
    area_len: f32,
    z: f32,
    pivot: f32,
) -> (f32, f32) {
    // Edge positions after transform: pivot + (edge + t - pivot) * z.
    (
        (area_pos + area_len - pivot) / z + pivot - (dev_pos + dev_len),
        (area_pos - pivot) / z + pivot - dev_pos,
    )
}

fn rotate_quad(w: f64, h: f64, rx: f64, ry: f64, rz: f64) -> [(f64, f64); 4] {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let d = w.max(h) * 1.6;
    let (ax, ay, az) = (rx.to_radians(), ry.to_radians(), rz.to_radians());
    let corners = [(-cx, -cy), (cx, -cy), (cx, cy), (-cx, cy)];
    let mut out = [(0.0, 0.0); 4];
    for (i, (x, y)) in corners.iter().enumerate() {
        // rotate about X, then Y, then Z
        let (y1, z1) = (y * ax.cos(), y * ax.sin());
        let (x2, z2) = (x * ay.cos() + z1 * ay.sin(), -x * ay.sin() + z1 * ay.cos());
        let (x3, y3) = (x2 * az.cos() - y1 * az.sin(), x2 * az.sin() + y1 * az.cos());
        let f = d / (d - z2).max(d * 0.2);
        out[i] = (cx + x3 * f, cy + y3 * f);
    }
    out
}

/// The camera frame (placed by `xf`) clipped to the bubble `rect` and blurred by `radius`,
/// on a layer only as big as the blur spreads: three box passes reach three radii, and the
/// layer is clear beyond the bubble. Returns the layer and its top-left on a `canvas`-sized
/// frame. Blurring a whole-canvas layer was most of every frame's cost.
fn blurred_backdrop(
    cam_px: &Pixmap,
    xf: Transform,
    rect: R,
    corner: f32,
    radius: f32,
    canvas: (u32, u32),
) -> Option<(i32, i32, Pixmap)> {
    let pad = 3.0 * radius.round() + 2.0;
    let (cw, ch) = (canvas.0 as f32, canvas.1 as f32);
    let x0 = (rect.x - pad).floor().clamp(0.0, cw - 1.0);
    let y0 = (rect.y - pad).floor().clamp(0.0, ch - 1.0);
    let x1 = (rect.x + rect.w + pad).ceil().min(cw).max(x0 + 1.0);
    let y1 = (rect.y + rect.h + pad).ceil().min(ch).max(y0 + 1.0);
    let (lw, lh) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let local = R::new(rect.x - x0, rect.y - y0, rect.w, rect.h);
    let mask = rounded_mask(lw, lh, local, corner)?;
    let mut layer = Pixmap::new(lw, lh)?;
    layer.draw_pixmap(
        0,
        0,
        cam_px.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        },
        xf.post_translate(-x0, -y0),
        Some(&mask),
    );
    blur(&mut layer, radius);
    Some((x0 as i32, y0 as i32, layer))
}

/// Camera frame with its alpha replaced by the (softened, inset) person mask.
fn person_pixmap(cam: &Pixmap, m: &Mask8, softness: f32, inset: f32) -> Option<Pixmap> {
    let mut out = cam.clone();
    let (w, h) = (out.width() as usize, out.height() as usize);
    let lo = (0.35 + inset / 100.0 * 0.4).clamp(0.0, 0.95);
    let width = (0.04 + softness / 100.0 * 0.5).clamp(0.02, 0.6);
    for y in 0..h {
        let my = (y as f32 + 0.5) / h as f32 * m.h as f32 - 0.5;
        for x in 0..w {
            let mx = (x as f32 + 0.5) / w as f32 * m.w as f32 - 0.5;
            let v = mask_sample(m, mx, my) / 255.0;
            let a = smoothstep(lo - width / 2.0, lo + width / 2.0, v);
            let i = (y * w + x) * 4;
            let d = out.data_mut();
            for c in 0..4 {
                d[i + c] = (d[i + c] as f32 * a) as u8;
            }
        }
    }
    Some(out)
}

fn mask_sample(m: &Mask8, x: f32, y: f32) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let at = |xx: f32, yy: f32| -> f32 {
        let xi = (xx as i32).clamp(0, m.w as i32 - 1) as usize;
        let yi = (yy as i32).clamp(0, m.h as i32 - 1) as usize;
        m.data[yi * m.w as usize + xi] as f32
    };
    let top = at(x0, y0) + (at(x0 + 1.0, y0) - at(x0, y0)) * tx;
    let bot = at(x0, y0 + 1.0) + (at(x0 + 1.0, y0 + 1.0) - at(x0, y0 + 1.0)) * tx;
    top + (bot - top) * ty
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(from: f32, to: f32) -> Vec<CursorPose> {
        (0..32)
            .map(|i| CursorPose {
                x: from + (to - from) * i as f32 / 31.0,
                y: 0.5,
                angle: 0.0,
            })
            .collect()
    }

    #[test]
    fn blur_samples_keep_a_resting_cursor_sharp() {
        let px = |x: f32, y: f32| (x * 1000.0, y * 1000.0);
        assert!(blur_samples(&line(0.5, 0.5), px, 50.0).is_empty());
        // Under a pixel of travel isn't worth blurring.
        assert!(blur_samples(&line(0.5, 0.5005), px, 50.0).is_empty());
    }

    #[test]
    fn blur_samples_cover_the_whole_streak_without_gaps() {
        let px = |x: f32, y: f32| (x * 1000.0, y * 1000.0);
        // 10px of travel: about a sample per pixel, ends included.
        let s = blur_samples(&line(0.5, 0.51), px, 50.0);
        assert!((10..=12).contains(&s.len()), "{} samples", s.len());
        assert_eq!(s[0].0, 500.0);
        assert!((s[s.len() - 1].0 - 510.0).abs() < 1e-3);
        // 300px: capped, still evenly spread end to end.
        let s = blur_samples(&line(0.2, 0.5), px, 50.0);
        assert_eq!(s.len(), MAX_BLUR_SAMPLES);
        assert!((s[s.len() - 1].0 - 500.0).abs() < 1e-3);
        let step = (s[1].0 - s[0].0, s[50].0 - s[49].0);
        assert!((step.0 - step.1).abs() < 1e-3, "{step:?}");
    }

    /// The bubble-sized blur layer must look exactly like blurring a whole-canvas layer, for
    /// bubbles in the middle and against the canvas edges.
    #[test]
    fn camera_backdrop_blur_matches_whole_canvas_blur() {
        let mut cam = Pixmap::new(64, 36).unwrap();
        for (i, px) in cam.data_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[
                (i * 7 % 256) as u8,
                (i * 13 % 256) as u8,
                (i % 256) as u8,
                255,
            ]);
        }
        let canvas = (320u32, 200u32);
        for rect in [
            R::new(100.5, 60.25, 90.0, 70.0),
            R::new(0.0, 0.0, 120.0, 90.0),
            R::new(250.0, 150.0, 70.0, 50.0),
        ] {
            let cover = rect.cover(64.0 / 36.0);
            let xf =
                Transform::from_row(cover.w / 64.0, 0.0, 0.0, cover.h / 36.0, cover.x, cover.y);
            let radius = 6.4;
            let mask = rounded_mask(canvas.0, canvas.1, rect, 12.0).unwrap();
            let mut whole = Pixmap::new(canvas.0, canvas.1).unwrap();
            whole.draw_pixmap(
                0,
                0,
                cam.as_ref(),
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                },
                xf,
                Some(&mask),
            );
            blur(&mut whole, radius);
            let (x0, y0, layer) = blurred_backdrop(&cam, xf, rect, 12.0, radius, canvas).unwrap();
            for y in 0..canvas.1 {
                for x in 0..canvas.0 {
                    let want = whole.pixel(x, y).unwrap();
                    let (lx, ly) = (x as i32 - x0, y as i32 - y0);
                    let inside = lx >= 0
                        && ly >= 0
                        && (lx as u32) < layer.width()
                        && (ly as u32) < layer.height();
                    let got = inside.then(|| layer.pixel(lx as u32, ly as u32)).flatten();
                    let got = got.map_or([0; 4], |p| [p.red(), p.green(), p.blue(), p.alpha()]);
                    let want = [want.red(), want.green(), want.blue(), want.alpha()];
                    let diff = got.iter().zip(want).map(|(a, b)| a.abs_diff(b)).max();
                    assert!(
                        diff <= Some(1),
                        "{rect:?} at ({x},{y}): {got:?} vs {want:?}"
                    );
                }
            }
        }
    }

    fn demo_project() -> Project {
        Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Screenshot,
                width: 400,
                height: 250,
                fps: 0.0,
                duration: 0.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: false,
                points_w: 400.0,
                points_h: 250.0,
            },
        )
    }

    fn flat(w: u32, h: u32, c: [u8; 4]) -> Pixmap {
        let mut pm = Pixmap::new(w, h).unwrap();
        pm.fill(Color::from_rgba8(c[0], c[1], c[2], c[3]));
        pm
    }

    fn renderer() -> Renderer {
        Renderer::new(Arc::new(Resources::new()))
    }

    #[test]
    fn only_reuse_the_same_image_and_pose_without_independent_motion() {
        let mut p = demo_project();
        let mut scene = Scene::still();
        let first = Arc::new(flat(4, 4, [11, 22, 33, 255]));
        let next = Arc::new(first.as_ref().clone());
        let mut reuse = FrameReuse::default();
        assert!(!reuse.repeated(&p, &first, &scene));
        scene.time = 0.1;
        assert!(reuse.repeated(&p, &first, &scene));
        assert!(!reuse.repeated(&p, &next, &scene));
        scene.zoom_amount = 0.3;
        assert!(!reuse.repeated(&p, &next, &scene));
        scene.focus = Some((0.2, 0.6));
        assert!(!reuse.repeated(&p, &next, &scene));
        assert!(reuse.repeated(&p, &next, &scene));
        p.source.has_camera = true;
        assert!(!reuse.repeated(&p, &next, &scene));
        p.source.has_camera = false;
        assert!(!reuse.repeated(&p, &next, &scene));
    }

    /// The editor's text box (normalised) must cover exactly the pixels the renderer paints,
    /// whatever the canvas aspect.
    #[test]
    fn text_box_matches_painted_text() {
        let r = renderer();
        let faces = [
            TextFace::Simple,
            TextFace::Bold,
            TextFace::Mono,
            TextFace::Rounded,
        ];
        for (face, (w, h)) in faces
            .into_iter()
            .flat_map(|f| [(1600u32, 900u32), (900, 1600), (1000, 1000)].map(|d| (f, d)))
        {
            let Some((nw, nh)) = r.text_box_norm(
                face,
                TextBackdrop::Standard,
                "Hello",
                40.0,
                w as f32 / h as f32,
            ) else {
                return; // No system font in this environment.
            };
            let (bw, bh) = (nw * w as f32, nh * h as f32);
            let mut canvas = flat(w, h, [0, 0, 0, 0]);
            let mut p = demo_project();
            p.annotations.push(Annotation {
                id: 1,
                rect: NRect {
                    x: 0.0,
                    y: 0.0,
                    w: nw,
                    h: nh,
                },
                kind: AnnotationKind::Text {
                    text: "Hello".into(),
                    size: 40.0,
                    color: Rgb::BLACK,
                    style: face,
                    backdrop: TextBackdrop::Standard,
                    align: TextAlignment::Left,
                },
                time: None,
            });
            r.draw_annotations(&mut canvas, &p, &Scene::still());
            let (mut max_x, mut max_y) = (0u32, 0u32);
            for y in 0..h {
                for x in 0..w {
                    if canvas.pixel(x, y).is_some_and(|px| px.alpha() > 40) {
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }
            assert!(max_x > 0, "nothing painted for {face:?} at {w}x{h}");
            assert!(
                (max_x as f32) < bw && (max_y as f32) < bh,
                "{face:?}: ink {max_x},{max_y} outside box {bw}x{bh} at {w}x{h}"
            );
            assert!(
                (max_x as f32) > bw * 0.75,
                "box {bw} much wider than ink {max_x} at {w}x{h}"
            );
        }
    }

    #[test]
    fn screen_content_appears_inside_padding_and_background_outside() {
        let mut p = demo_project();
        p.appearance.background.fill = Fill::Color(Rgb(10, 20, 30));
        p.appearance.background.padding = 10.0;
        p.appearance.shadow.opacity = 0.0;
        let screen = flat(400, 250, [250, 0, 0, 255]);
        let out = renderer()
            .compose(
                &p,
                (480, 270),
                &Inputs {
                    screen: Some(&screen),
                    camera: None,
                    mask: None,
                },
                &Scene::still(),
            )
            .unwrap();
        let centre = out.pixel(240, 135).unwrap();
        assert_eq!((centre.red(), centre.green()), (250, 0));
        let corner = out.pixel(2, 2).unwrap();
        assert_eq!((corner.red(), corner.green(), corner.blue()), (10, 20, 30));
    }

    #[test]
    fn a_pair_draws_each_capture_in_its_pane_over_the_host_background() {
        let mut host = demo_project();
        host.appearance.background.fill = Fill::Color(Rgb(10, 20, 30));
        host.appearance.background.padding = 0.0;
        host.appearance.shadow.opacity = 0.0;
        host.appearance.border.radius = 0.0;
        host.pair = Some(crate::pair::Pair {
            gap: 5.0,
            margin: 5.0,
            look: crate::pair::Look::Shared,
            ..crate::pair::Pair::new("other".into())
        });
        // The paired capture's own background must not show: only the host's does.
        let mut other = demo_project();
        other.appearance.background.fill = Fill::Color(Rgb(200, 200, 0));
        other.appearance.background.padding = 0.0;
        other.appearance.shadow.opacity = 0.0;
        other.appearance.border.radius = 0.0;
        let red = flat(400, 250, [250, 0, 0, 255]);
        let green = flat(400, 250, [0, 250, 0, 255]);
        let inputs = |s| Inputs {
            screen: Some(s),
            camera: None,
            mask: None,
        };
        let scene = Scene::still();
        let out = renderer()
            .compose_paired(
                &host,
                (960, 300),
                &inputs(&red),
                &scene,
                Some(PairSide {
                    project: &other,
                    inputs: inputs(&green),
                    scene: &scene,
                }),
            )
            .unwrap();
        let px = |x, y| {
            let p = out.pixel(x, y).unwrap();
            (p.red(), p.green(), p.blue())
        };
        assert_eq!(px(240, 150), (250, 0, 0), "host on the left");
        assert_eq!(px(720, 150), (0, 250, 0), "pair on the right");
        assert_eq!(px(2, 2), (10, 20, 30), "host background around");
        assert_eq!(px(480, 150), (10, 20, 30), "host background between");

        // As edited, the paired capture brings its own background with it.
        if let Some(x) = host.pair.as_mut() {
            x.look = crate::pair::Look::AsEdited;
        }
        other.appearance.background.padding = 10.0;
        let carded = renderer()
            .compose_paired(
                &host,
                (960, 300),
                &inputs(&red),
                &scene,
                Some(PairSide {
                    project: &other,
                    inputs: inputs(&green),
                    scene: &scene,
                }),
            )
            .unwrap();
        let own_bg = (480..960).any(|x| {
            (0..300).any(|y| {
                let p = carded.pixel(x, y).unwrap();
                (p.red(), p.green(), p.blue()) == (200, 200, 0)
            })
        });
        assert!(own_bg, "the paired card shows its own background");

        // Without the paired side (unreadable) the host renders alone, as usual.
        let solo = renderer()
            .compose_paired(&host, (960, 300), &inputs(&red), &scene, None)
            .unwrap();
        let p = solo.pixel(480, 150).unwrap();
        assert_eq!((p.red(), p.green()), (250, 0));
    }

    #[test]
    fn a_front_capture_with_padding_reaches_the_canvas_edges_at_the_slider_ends() {
        let mut host = demo_project();
        host.appearance.background.fill = Fill::Color(Rgb(10, 20, 30));
        host.appearance.shadow.opacity = 0.0;
        let mut other = demo_project();
        // Its own padding leaves clear space around the picture; that space mustn't count.
        other.appearance.background.padding = 20.0;
        other.appearance.shadow.opacity = 0.0;
        other.appearance.border.radius = 0.0;
        let red = flat(400, 250, [250, 0, 0, 255]);
        let green = flat(200, 400, [0, 250, 0, 255]);
        let inputs = |s| Inputs {
            screen: Some(s),
            camera: None,
            mask: None,
        };
        let scene = Scene::still();
        let mut green_at = |place: (f32, f32)| {
            host.pair = Some(crate::pair::Pair {
                arrangement: crate::pair::Arrangement::Front,
                look: crate::pair::Look::Shared,
                margin: 0.0,
                size: 50.0,
                place,
                ..crate::pair::Pair::new("other".into())
            });
            let out = renderer()
                .compose_paired(
                    &host,
                    (960, 540),
                    &inputs(&red),
                    &scene,
                    Some(PairSide {
                        project: &other,
                        inputs: inputs(&green),
                        scene: &scene,
                    }),
                )
                .unwrap();
            move |x, y| {
                let p = out.pixel(x, y).unwrap();
                p.green() > 200 && p.red() < 40
            }
        };
        let end = green_at((1.0, 1.0));
        assert!(
            end(957, 537),
            "bottom-right slider ends touch the bottom-right corner"
        );
        let start = green_at((0.0, 0.0));
        assert!(
            start(2, 2),
            "top-left slider ends touch the top-left corner"
        );
    }

    #[test]
    fn screenshot_zoom_preserves_transparency_and_matches_uncached_compositing() {
        let r = renderer();
        let mut p = demo_project();
        p.appearance.background.fill = Fill::Color(Rgb(17, 28, 51));
        let mut scene = Scene::still();
        scene.zoom = 1.13;
        scene.focus = Some((0.45, 0.6));
        let draw = |screen: &Pixmap| {
            r.compose(
                &p,
                (420, 236),
                &Inputs {
                    screen: Some(screen),
                    camera: None,
                    mask: None,
                },
                &scene,
            )
            .unwrap()
        };
        for alpha in [255, 100] {
            let mut pm = flat(400, 250, [150, 20, 8, 255]);
            pm.pixels_mut()[125 * 400 + 200] =
                PremultipliedColorU8::from_rgba(0, 0, 0, alpha).unwrap();
            let path = std::env::temp_dir().join(format!("cue-{}.png", uuid::Uuid::new_v4()));
            pm.save_png(&path).unwrap();
            let decoded = r.assets.load_abs(&path).unwrap();
            std::fs::remove_file(path).unwrap();
            assert_eq!(r.assets.known_opaque(&decoded), alpha == 255);
            assert!(!r.assets.known_opaque(&pm));
            assert_eq!(draw(&decoded), draw(&pm));
        }
    }

    #[test]
    fn flat_recording_surround_matches_the_full_backdrop_through_zooms_and_edits() {
        let mut p = demo_project();
        p.appearance.background.fill = Fill::Gradient {
            from: Rgb(22, 41, 130),
            to: Rgb(255, 153, 4),
        };
        let renderer = renderer();
        let screen = flat(320, 180, [14, 76, 88, 255]);
        let inp = Inputs {
            screen: Some(&screen),
            camera: None,
            mask: None,
        };
        let mut scene = Scene::still();
        for (padding, zoom, offset) in [
            (10., 1., 0.),
            (10., 1., 17.),
            (8., 1.15, -14.),
            (10., 1.6, 0.),
            (0., 1., 3.),
        ] {
            p.appearance.background.padding = padding;
            scene.zoom = zoom;
            scene.offset = (offset, 0.);
            scene.focus = Some((0.76, 0.4));
            // An opaque screenshot draws the same scene through the full compositing path.
            p.source.kind = SourceKind::Screenshot;
            let expected = renderer.compose(&p, (420, 236), &inp, &scene).unwrap();
            p.source.kind = SourceKind::Recording;
            let actual = renderer.compose(&p, (420, 236), &inp, &scene).unwrap();
            assert_eq!(
                actual, expected,
                "padding {padding} zoom {zoom} offset {offset}"
            );
        }
    }

    #[test]
    fn zero_padding_fills_canvas_edge_to_edge() {
        let mut p = demo_project();
        p.appearance.background.padding = 0.0;
        p.appearance.border.radius = 0.0;
        p.appearance.shadow.opacity = 0.0;
        let screen = flat(480, 270, [0, 200, 0, 255]);
        let out = renderer()
            .compose(
                &p,
                (480, 270),
                &Inputs {
                    screen: Some(&screen),
                    camera: None,
                    mask: None,
                },
                &Scene::still(),
            )
            .unwrap();
        assert_eq!(out.pixel(1, 1).unwrap().green(), 200);
    }

    #[test]
    fn zero_padding_real_screenshot_sizes_leave_no_background_strip() {
        // Default look (rounded corners, shadow) with padding 0, at the canvas size the
        // editor asks for: only the rounded corners may show anything but the screen.
        for (sw, sh, out_w) in [
            (1948u32, 954u32, 1794u32),
            (976, 324, 1400),
            (310, 192, 900),
        ] {
            let mut p = demo_project();
            p.source.width = sw;
            p.source.height = sh;
            p.appearance.background.padding = 0.0;
            let a = p.canvas_aspect();
            let out_h = ((out_w as f32 * a.h as f32 / a.w as f32).round() as u32) & !1;
            let screen = flat(sw, sh, [0, 200, 0, 255]);
            let out = renderer()
                .compose(
                    &p,
                    (out_w, out_h),
                    &Inputs {
                        screen: Some(&screen),
                        camera: None,
                        mask: None,
                    },
                    &Scene::still(),
                )
                .unwrap();
            let inset = 40; // clear of the corner radius
            for y in inset..out_h - inset {
                for x in [0, out_w - 1] {
                    assert_eq!(
                        out.pixel(x, y).unwrap().green(),
                        200,
                        "{sw}x{sh} at {x},{y}"
                    );
                }
            }
            for x in inset..out_w - inset {
                for y in [0, out_h - 1] {
                    assert_eq!(
                        out.pixel(x, y).unwrap().green(),
                        200,
                        "{sw}x{sh} at {x},{y}"
                    );
                }
            }
            // Corners too: padding 0 must not keep a wedge of the background.
            for (x, y) in [
                (0, 0),
                (out_w - 1, 0),
                (0, out_h - 1),
                (out_w - 1, out_h - 1),
            ] {
                assert_eq!(
                    out.pixel(x, y).unwrap().green(),
                    200,
                    "{sw}x{sh} corner {x},{y}"
                );
            }
        }
    }

    #[test]
    fn zero_padding_recording_shows_the_whole_window() {
        // A window recording (taller than 16:9) at padding 0: every edge of the window must
        // land on the canvas, none cropped off.
        let (sw, sh) = (1086u32, 772u32);
        let mut p = demo_project();
        p.source.kind = SourceKind::Recording;
        p.source.width = sw;
        p.source.height = sh;
        p.source.points_w = sw as f32 / 2.0;
        p.source.points_h = sh as f32 / 2.0;
        p.appearance.background.padding = 0.0;
        let a = p.canvas_aspect();
        let out_w = 1200u32;
        let out_h = ((out_w as f32 * a.h as f32 / a.w as f32).round() as u32) & !1;
        // Red frame 6px thick around a green window.
        let mut screen = flat(sw, sh, [0, 200, 0, 255]);
        for y in 0..sh {
            for x in 0..sw {
                if x < 6 || y < 6 || x >= sw - 6 || y >= sh - 6 {
                    screen.pixels_mut()[(y * sw + x) as usize] =
                        PremultipliedColorU8::from_rgba(220, 0, 0, 255).unwrap();
                }
            }
        }
        let (scene, _) = crate::timeline::scene_at(&p, &crate::timeline::Tracks::default(), 0.0);
        let out = renderer()
            .compose(
                &p,
                (out_w, out_h),
                &Inputs {
                    screen: Some(&screen),
                    camera: None,
                    mask: None,
                },
                &scene,
            )
            .unwrap();
        let red = |x: u32, y: u32| out.pixel(x, y).unwrap().red() > 150;
        let (mx, my) = (out_w / 2, out_h / 2);
        assert!(red(2, my), "left edge cropped ({out_w}x{out_h})");
        assert!(red(out_w - 3, my), "right edge cropped");
        assert!(red(mx, 2), "top edge cropped");
        assert!(red(mx, out_h - 3), "bottom edge cropped");
    }

    #[test]
    fn zero_padding_pan_never_reveals_background() {
        let mut p = demo_project();
        p.appearance.background.padding = 0.0;
        p.appearance.border.radius = 0.0;
        p.appearance.shadow.opacity = 0.0;
        let screen = flat(480, 270, [0, 200, 0, 255]);
        let mut scene = Scene::still();
        scene.offset = (75.0, -64.0);
        let out = renderer()
            .compose(
                &p,
                (480, 270),
                &Inputs {
                    screen: Some(&screen),
                    camera: None,
                    mask: None,
                },
                &scene,
            )
            .unwrap();
        for (x, y) in [(1, 1), (478, 1), (1, 268), (478, 268)] {
            assert_eq!(out.pixel(x, y).unwrap().green(), 200, "at {x},{y}");
        }
    }

    #[test]
    fn zero_padding_covers_canvas_when_aspects_differ() {
        let mut p = demo_project();
        p.appearance.background.padding = 0.0;
        p.appearance.border.radius = 0.0;
        p.appearance.shadow.opacity = 0.0;
        // 3:2 screen in a 16:9 canvas.
        let screen = flat(450, 300, [0, 200, 0, 255]);
        let out = renderer()
            .compose(
                &p,
                (480, 270),
                &Inputs {
                    screen: Some(&screen),
                    camera: None,
                    mask: None,
                },
                &Scene::still(),
            )
            .unwrap();
        for (x, y) in [(1, 1), (478, 1), (1, 268), (478, 268), (240, 135)] {
            assert_eq!(out.pixel(x, y).unwrap().green(), 200, "at {x},{y}");
        }
    }

    #[test]
    fn zoom_scales_device_beyond_canvas() {
        let mut p = demo_project();
        p.appearance.background.fill = Fill::Color(Rgb(0, 0, 0));
        p.appearance.shadow.opacity = 0.0;
        let screen = flat(480, 270, [0, 0, 255, 255]);
        let mut scene = Scene::still();
        scene.zoom = 2.5;
        let out = renderer()
            .compose(
                &p,
                (480, 270),
                &Inputs {
                    screen: Some(&screen),
                    camera: None,
                    mask: None,
                },
                &scene,
            )
            .unwrap();
        assert_eq!(
            out.pixel(5, 5).unwrap().blue(),
            255,
            "zoomed device should cover the canvas corner"
        );
    }

    /// A 16:9 area holding a narrow window (a recorded app window) centred in it, and a focus
    /// left of the window's middle.
    fn window_in_area() -> (R, R, (f32, f32)) {
        let area = R::new(0.0, 0.0, 1600.0, 900.0);
        let dev = R::new(500.0, 50.0, 600.0, 800.0);
        (area, dev, (560.0, 450.0))
    }

    #[test]
    fn following_zoom_on_a_window_never_doubles_back() {
        // Zooming in on a window narrower than the canvas used to slide it toward the focus,
        // back to the middle as it grew to fill the width, then out again.
        let (area, dev, f) = window_in_area();
        let mut last = 0.0f32;
        for i in 0..=200 {
            let z = 1.0 + i as f32 * 0.01;
            let amount = (z - 1.0).min(1.0);
            let t = Cam::new(area, Some((f, dev)), Aim::Centre, z, amount).t.0;
            assert!(t >= last - 1e-3, "pan went back from {last} to {t} at {z}x");
            last = t;
        }
        assert!(last > 0.0, "the focus is never brought toward the middle");
    }

    #[test]
    fn zoom_on_a_window_starts_from_rest() {
        let (area, dev, f) = window_in_area();
        for aim in [Aim::Centre, Aim::Place] {
            let cam = Cam::new(area, Some((f, dev)), aim, 1.001, 0.001);
            assert!(
                cam.t.0.abs() < 1.0 && cam.t.1.abs() < 1.0,
                "{aim:?} jumped to {:?}",
                cam.t
            );
        }
    }

    #[test]
    fn zoomed_background_always_covers_the_area() {
        let (area, dev, _) = window_in_area();
        for z in [1.05, 1.2, 1.5, 2.0, 3.0] {
            let cam = Cam::new(area, Some(((dev.x, dev.y), dev)), Aim::Place, z, 1.0);
            let bg = cam.within(area).rect(area);
            assert!(
                bg.x <= 1e-3
                    && bg.y <= 1e-3
                    && bg.x + bg.w >= area.w - 1e-3
                    && bg.y + bg.h >= area.h - 1e-3,
                "background bared the canvas at {z}x: {bg:?}"
            );
        }
    }

    #[test]
    fn placed_zoom_at_a_corner_reaches_that_corner() {
        // A placed focus on the frame's top-left corner brings the frame's corner flush with
        // the canvas corner, whether the zoomed frame overfills the canvas or not.
        let mut p = demo_project();
        p.appearance.background.fill = Fill::Color(Rgb(0, 0, 0));
        p.appearance.background.padding = 20.0;
        p.appearance.shadow.opacity = 0.0;
        let screen = flat(480, 270, [0, 0, 255, 255]);
        let compose = |zoom: f32| {
            let mut scene = Scene::still();
            scene.zoom = zoom;
            scene.focus = Some((0.0, 0.0));
            scene.aim = Aim::Place;
            // Fully eased in, as on a block's plateau.
            scene.zoom_amount = 1.0;
            renderer()
                .compose(
                    &p,
                    (480, 270),
                    &Inputs {
                        screen: Some(&screen),
                        camera: None,
                        mask: None,
                    },
                    &scene,
                )
                .unwrap()
        };
        // 2×: the frame overfills the canvas and covers it from the corner on.
        let big = compose(2.0);
        assert_eq!(
            big.pixel(2, 2).unwrap().blue(),
            255,
            "frame flush at the corner"
        );
        assert_eq!(
            big.pixel(470, 260).unwrap().blue(),
            255,
            "frame fills the rest"
        );
        // 1.2×: the frame is still smaller than the canvas; it slides into the corner and the
        // background fills in on the far side.
        let small = compose(1.2);
        assert_eq!(
            small.pixel(2, 2).unwrap().blue(),
            255,
            "frame flush at the corner"
        );
        assert_eq!(
            small.pixel(470, 260).unwrap().blue(),
            0,
            "background on the far side"
        );
    }

    #[test]
    fn zoom_magnifies_the_background_too() {
        // A background with a hard left/right split: zoomed 2x about the centre, the split
        // stays at the centre but the left quarter of the canvas now shows what sat at 3/8.
        let dir = std::env::temp_dir().join("cue-zoom-bg-test.png");
        let mut bg = Pixmap::new(480, 270).unwrap();
        bg.fill_rect(
            Rect::from_xywh(0.0, 0.0, 120.0, 270.0).unwrap(),
            &paint_color(Color::from_rgba8(255, 0, 0, 255)),
            Transform::identity(),
            None,
        );
        bg.fill_rect(
            Rect::from_xywh(120.0, 0.0, 360.0, 270.0).unwrap(),
            &paint_color(Color::from_rgba8(0, 255, 0, 255)),
            Transform::identity(),
            None,
        );
        bg.save_png(&dir).unwrap();
        let mut p = demo_project();
        p.appearance.background.fill = Fill::Image(dir.clone());
        p.appearance.background.padding = 40.0;
        p.appearance.shadow.opacity = 0.0;
        let screen = flat(480, 270, [0, 0, 255, 255]);
        let mut scene = Scene::still();
        let render = |scene: &Scene| {
            renderer()
                .compose(
                    &p,
                    (480, 270),
                    &Inputs {
                        screen: Some(&screen),
                        camera: None,
                        mask: None,
                    },
                    scene,
                )
                .unwrap()
        };
        assert_eq!(
            render(&scene).pixel(60, 10).unwrap().red(),
            255,
            "unzoomed: red band"
        );
        scene.zoom = 2.0;
        let px = render(&scene).pixel(60, 10).unwrap();
        assert_eq!(
            (px.red(), px.green()),
            (0, 255),
            "zoomed: band pushed off to the left"
        );
        let _ = std::fs::remove_file(dir);
    }

    #[test]
    fn rotation_leaves_background_visible_at_corners() {
        let mut p = demo_project();
        p.appearance.background.fill = Fill::Color(Rgb(5, 5, 5));
        p.appearance.shadow.opacity = 0.0;
        p.appearance.background.padding = 0.0;
        p.zoom.rotation = Rotation3d {
            x: 0.0,
            y: 30.0,
            z: 0.0,
        };
        let screen = flat(480, 270, [255, 255, 255, 255]);
        let out = renderer()
            .compose(
                &p,
                (480, 270),
                &Inputs {
                    screen: Some(&screen),
                    camera: None,
                    mask: None,
                },
                &Scene::still(),
            )
            .unwrap();
        let c = out.pixel(240, 135).unwrap();
        assert!(c.red() > 200);
        // The far (right) edge shrinks under perspective, exposing the background.
        let corner = out.pixel(478, 1).unwrap();
        assert!(
            corner.red() < 40,
            "far corner should be background, was {}",
            corner.red()
        );
    }

    #[test]
    fn pixelate_annotation_averages_region() {
        let mut p = demo_project();
        p.appearance.background.padding = 0.0;
        p.appearance.shadow.opacity = 0.0;
        p.appearance.border.radius = 0.0;
        let id = p.fresh_id();
        p.annotations.push(Annotation {
            id,
            rect: NRect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            kind: AnnotationKind::Pixelate { amount: 100.0 },
            time: None,
        });
        let mut screen = Pixmap::new(480, 270).unwrap();
        for (i, px) in screen.data_mut().chunks_exact_mut(4).enumerate() {
            let v = if (i / 3) % 2 == 0 { 0 } else { 255 };
            px.copy_from_slice(&[v, v, v, 255]);
        }
        let out = renderer()
            .compose(
                &p,
                (480, 270),
                &Inputs {
                    screen: Some(&screen),
                    camera: None,
                    mask: None,
                },
                &Scene::still(),
            )
            .unwrap();
        let a = out.pixel(10, 10).unwrap().red() as i32;
        let b = out.pixel(11, 10).unwrap().red() as i32;
        assert_eq!(a, b, "pixels inside a mosaic cell must match");
    }

    #[test]
    fn camera_layout_split_screen_reserves_right_half() {
        let mut p = demo_project();
        p.camera.layout = CameraLayout::SplitScreen;
        p.appearance.background.fill = Fill::Color(Rgb(0, 0, 0));
        let screen = flat(480, 270, [255, 0, 0, 255]);
        let cam = flat(320, 240, [0, 255, 0, 255]);
        let mut scene = Scene::still();
        scene.camera_layout = CameraLayout::SplitScreen;
        let out = renderer()
            .compose(
                &p,
                (960, 540),
                &Inputs {
                    screen: Some(&screen),
                    camera: Some(&cam),
                    mask: None,
                },
                &scene,
            )
            .unwrap();
        assert!(
            out.pixel(240, 270).unwrap().red() > 200,
            "screen on the left"
        );
        assert!(
            out.pixel(720, 270).unwrap().green() > 200,
            "camera on the right"
        );
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use std::time::Instant;

    /// Device mockup: a held frame (cached render) and a zooming one (re-render each frame).
    #[test]
    #[ignore]
    fn device_frame_time() {
        let r = Renderer::new(Arc::new(Resources::new()));
        let mut p = Project::new(
            "b".into(),
            Source {
                kind: SourceKind::Recording,
                width: 1920,
                height: 1080,
                fps: 60.0,
                duration: 10.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: false,
                points_w: 1920.0,
                points_h: 1080.0,
            },
        );
        p.appearance.shadow.opacity = 40.0;
        let mut screen = Pixmap::new(1920, 1080).unwrap();
        screen.fill(Color::from_rgba8(60, 90, 200, 255));
        let inp = Inputs {
            screen: Some(&screen),
            camera: None,
            mask: None,
        };
        for d in [Device::IPhone18ProMax, Device::IPhoneDuo(DuoFold::Open)] {
            p.appearance.device = Some(d);
            let mut scene = Scene::still();
            let _ = r.compose(&p, (1920, 1080), &inp, &scene);
            let n = 10;
            let t = Instant::now();
            for _ in 0..n {
                let _ = r.compose(&p, (1920, 1080), &inp, &scene);
            }
            let held = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
            let t = Instant::now();
            for i in 0..n {
                scene.zoom = 1.0 + i as f32 * 0.1;
                scene.focus = Some((0.3, 0.3));
                scene.time = i as f64 * 0.1;
                let _ = r.compose(&p, (1920, 1080), &inp, &scene);
            }
            let moving = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
            println!("{d:?} 1080p: held {held:.1} ms, zooming/folding {moving:.1} ms");
        }
    }

    #[test]
    #[ignore]
    fn frame_time() {
        let res = Arc::new(Resources::new());
        let r = Renderer::new(res);
        let mut p = Project::new(
            "b".into(),
            Source {
                kind: SourceKind::Recording,
                width: 2940,
                height: 1912,
                fps: 60.0,
                duration: 10.0,
                has_camera: true,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: false,
                points_w: 1470.0,
                points_h: 956.0,
            },
        );
        p.appearance.shadow.opacity = 40.0;
        let mut screen = Pixmap::new(1920, 1248).unwrap();
        screen.fill(Color::from_rgba8(60, 90, 200, 255));
        let mut cam = Pixmap::new(640, 480).unwrap();
        cam.fill(Color::from_rgba8(200, 150, 100, 255));
        let mut scene = Scene::still();
        for (w, h) in [(960u32, 540u32), (1440, 810), (1920, 1080)] {
            // warm
            let _ = r.compose(
                &p,
                (w, h),
                &Inputs {
                    screen: Some(&screen),
                    camera: Some(&cam),
                    mask: None,
                },
                &scene,
            );
            let t = Instant::now();
            let n = 10;
            for i in 0..n {
                scene.zoom = 1.0 + i as f32 * 0.03;
                scene.focus = Some((0.5, 0.5));
                let _ = r.compose(
                    &p,
                    (w, h),
                    &Inputs {
                        screen: Some(&screen),
                        camera: Some(&cam),
                        mask: None,
                    },
                    &scene,
                );
            }
            println!(
                "{w}x{h}: {:.1} ms/frame",
                t.elapsed().as_secs_f64() * 1000.0 / n as f64
            );
        }
    }
}
