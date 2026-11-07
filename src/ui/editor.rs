//! The editor window: preview, top bar, rail, inspector, tool bar and timeline.

use super::params::Param;
use super::*;
use crate::app::AppState;
use crate::export::{self, ExportError, ImageFormat, VideoFormat, VideoSettings};
use crate::preview::{Previewer, Request};
use crate::project::*;
use crate::project::{Fill, Mode};
use crate::store;
use gpui_kit::prelude::FluentBuilder as _;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Zoom,
    Background,
    Window,
    Cursor,
    Camera,
    Audio,
    Layout,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    Select,
    Shape(ShapeKind),
    Text,
    Pixelate,
    Spotlight,
    Pen,
    Highlighter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PosTarget {
    ZoomPosition,
    ShadowOffset,
    CameraAnchor,
    WatermarkAnchor,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sel {
    Segment(usize),
    Zoom(usize),
    Text(u64),
    CamClip(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TlDrag {
    Playhead,
    ZoomMove { idx: usize, grab: f64 },
    ZoomResize { idx: usize, left: bool },
    TextMove { id: u64, grab: f64 },
    TextResize { id: u64, left: bool },
    ClipMove { idx: usize, grab: f64 },
    ClipResize { idx: usize, left: bool },
    TrimSegment { idx: usize, left: bool },
}

#[derive(Clone, Debug)]
pub enum Drag {
    Slider(Param),
    Pos(PosTarget),
    Timeline(TlDrag),
    AnnotMove {
        id: u64,
        grab: (f32, f32),
    },
    AnnotCreate {
        start: (f32, f32),
        id: u64,
    },
    AnnotPen {
        id: u64,
    },
    Crop {
        handle: super::tools::CropHandle,
        grab: (f32, f32),
    },
    ColorSv(super::inspector::ColorTarget),
    ColorHue(super::inspector::ColorTarget),
}

#[derive(Clone, Debug, Default)]
pub enum ExportUi {
    #[default]
    Closed,
    Settings,
    Running {
        done: u64,
        total: u64,
        bytes: u64,
        remaining: f64,
    },
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TlTool {
    Select,
    Cut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    Export,
    Preview,
    Shapes,
    Segment(usize),
    Speed(usize),
}

pub struct Editor {
    pub dir: PathBuf,
    pub project: Project,
    pub undo: Vec<Project>,
    pub redo: Vec<Project>,
    pub app: AppState,
    pub previewer: Previewer,
    pub frame: Option<Arc<RenderImage>>,
    pub frame_dims: (u32, u32),
    pub frame_error: Option<String>,
    pub in_flight: bool,
    pub dirty: bool,
    pub req_id: u64,
    pub mask_rev: u64,
    pub mask_busy: bool,
    pub playhead: f64,
    pub playing: Option<(Instant, f64)>,
    pub panel: Panel,
    pub collapsed: HashSet<&'static str>,
    pub drag: Option<Drag>,
    pub bounds: Rc<RefCell<HashMap<u64, Bounds<Pixels>>>>,
    pub tool: Tool,
    pub last_shape: ShapeKind,
    /// Fit the timeline to its width once its bounds are known.
    pub tl_fit_pending: bool,
    pub selected_annotation: Option<u64>,
    pub editing_text: Option<u64>,
    /// Open dropdown of the floating text toolbar.
    pub text_menu: Option<super::tools::TextMenu>,
    pub sel: Option<Sel>,
    pub tl_px_per_sec: f32,
    pub tl_scroll: f32,
    /// Output time under the mouse in the empty part of the effects track; drives the add-effect ghost.
    pub tl_hover: Option<f64>,
    pub export_ui: ExportUi,
    pub export_settings: VideoSettings,
    pub image_format: ImageFormat,
    pub export_name: String,
    pub export_dir: PathBuf,
    pub export_cancel: Arc<AtomicBool>,
    pub export_progress: Arc<std::sync::Mutex<Option<export::Progress>>>,
    pub export_result: Arc<std::sync::Mutex<Option<Result<PathBuf, ExportError>>>>,
    pub menu: Option<Popup>,
    pub menu_pos: Point<Pixels>,
    pub preview_quality: f32,
    pub low_power: bool,
    pub focus: FocusHandle,
    pub fill_tab: Option<&'static str>,
    pub toast: Option<(String, Instant)>,
    pub gradient_hex: [String; 2],
    pub color_hex: String,
    pub open_picker: Option<(super::inspector::ColorTarget, &'static str)>,
    pub picker_hsv: (f32, f32, f32),
    pub hex_input: Entity<gpui_kit::component::input::InputState>,
    pub pending_hex: Option<String>,
    pub pending_name: Option<String>,
    pub name_input: Entity<gpui_kit::component::input::InputState>,
    pub tl_tool: TlTool,
    pub confirm_delete: bool,
    pub confirm_flatten: bool,
    pub crop_mode: bool,
    pub crop_rect: CropRect,
    pub text_input: Entity<gpui_kit::component::input::InputState>,
    pub url_input: Entity<gpui_kit::component::input::InputState>,
    pub tab_input: Entity<gpui_kit::component::input::InputState>,
    pub _subs: Vec<Subscription>,
}

pub fn bkey(tag: &str, n: u32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tag.hash(&mut h);
    n.hash(&mut h);
    h.finish()
}

impl Editor {
    pub fn new(
        dir: PathBuf,
        project: Project,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Editor {
        use gpui_kit::component::input::{InputEvent, InputState};
        let app = cx.global::<AppState>().clone();
        let previewer = Previewer::spawn(app.renderer.clone());
        let mut subs = vec![];
        let text_input = cx.new(|cx| InputState::new(window, cx).placeholder("Text"));
        let url_input = cx.new(|cx| InputState::new(window, cx).placeholder("URL"));
        let tab_input = cx.new(|cx| InputState::new(window, cx).placeholder("TAB"));
        let hex_input = cx.new(|cx| InputState::new(window, cx).placeholder("#FFFFFF"));
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        subs.push(
            cx.subscribe_in(&hex_input, window, |this, state, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let value = state.read(cx).value().to_string();
                    this.apply_hex(&value, cx);
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&text_input, window, |this, state, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let value = state.read(cx).value().to_string();
                    this.set_selected_text(value, cx);
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&url_input, window, |this, state, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let value = state.read(cx).value().to_string();
                    this.edit(cx, |p| p.appearance.browser.url = value);
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&tab_input, window, |this, state, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let value = state.read(cx).value().to_string();
                    this.edit(cx, |p| p.appearance.browser.tab = value);
                }
            }),
        );
        let _ = &hex_input;
        let mut project = project;
        project.ensure_still_timeline();
        let panel = if project.mode == Mode::Motion && project.source.kind == SourceKind::Recording
        {
            Panel::Background
        } else {
            Panel::Zoom
        };
        let mut ed = Editor {
            dir,
            project,
            undo: vec![],
            redo: vec![],
            app,
            previewer,
            frame: None,
            frame_dims: (1, 1),
            frame_error: None,
            in_flight: false,
            dirty: true,
            req_id: 0,
            mask_rev: 0,
            mask_busy: false,
            playhead: 0.0,
            playing: None,
            panel,
            collapsed: HashSet::new(),
            drag: None,
            bounds: Rc::new(RefCell::new(HashMap::new())),
            tool: Tool::Select,
            last_shape: ShapeKind::Rect,
            tl_fit_pending: true,
            selected_annotation: None,
            editing_text: None,
            text_menu: None,
            sel: None,
            tl_px_per_sec: 120.0,
            tl_scroll: 0.0,
            tl_hover: None,
            export_ui: ExportUi::Closed,
            export_settings: VideoSettings::default(),
            image_format: ImageFormat::Png,
            export_name: String::new(),
            export_dir: dirs::document_dir().unwrap_or_else(std::env::temp_dir),
            export_cancel: Arc::new(AtomicBool::new(false)),
            export_progress: Arc::new(std::sync::Mutex::new(None)),
            export_result: Arc::new(std::sync::Mutex::new(None)),
            menu: None,
            menu_pos: point(px(0.), px(0.)),
            preview_quality: 1.0,
            low_power: false,
            focus: cx.focus_handle(),
            fill_tab: None,
            toast: None,
            gradient_hex: ["#0C071D".into(), "#FDB307".into()],
            color_hex: "#FFFFFF".into(),
            open_picker: None,
            picker_hsv: (0.0, 0.0, 1.0),
            hex_input,
            pending_hex: None,
            pending_name: None,
            name_input,
            tl_tool: TlTool::Select,
            confirm_delete: false,
            confirm_flatten: false,
            crop_mode: false,
            crop_rect: CropRect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            text_input,
            url_input,
            tab_input,
            _subs: subs,
        };
        ed.export_name = ed.project.name.clone();
        ed.start_poll_loop(window, cx);
        ed
    }

    // ------------------------------------------------------------ editing

    /// Apply a change, snapshot for undo, persist, and refresh the preview.
    pub fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Project)) {
        self.undo.push(self.project.clone());
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        f(&mut self.project);
        self.changed(cx);
    }

    /// Apply a change that continues an in-progress drag (no new undo step).
    pub fn edit_continuing(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Project)) {
        f(&mut self.project);
        self.changed(cx);
    }

    pub fn snapshot_for_undo(&mut self) {
        self.undo.push(self.project.clone());
        self.redo.clear();
    }

    pub fn changed(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = store::save(&self.dir, &self.project) {
            self.toast(
                format!("Could not save the project: {e}. Your edits are still on screen."),
                cx,
            );
        }
        self.dirty = true;
        cx.notify();
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.project, prev));
            self.changed(cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.project, next));
            self.changed(cx);
        }
    }

    pub fn toast(&mut self, msg: String, cx: &mut Context<Self>) {
        self.toast = Some((msg, Instant::now()));
        cx.notify();
    }

    pub fn set_param(&mut self, p: Param, v: f32, cx: &mut Context<Self>) {
        self.edit_continuing(cx, |pr| p.set(pr, v));
    }

    pub fn is_video(&self) -> bool {
        self.project.source.kind == SourceKind::Recording
    }

    pub fn out_duration(&self) -> f64 {
        self.project.out_duration().max(0.001)
    }

    /// Recordings, and screenshots in Motion mode, play on a timeline.
    pub fn has_timeline(&self) -> bool {
        self.is_video() || self.project.mode == Mode::Motion
    }

    // ------------------------------------------------------------ playback + preview loop

    fn start_poll_loop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                let alive = this.update_in(cx, |ed, window, cx| ed.tick(window, cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Drain finished frames.
        let mut newest = None;
        while let Ok(f) = self.previewer.rx.try_recv() {
            newest = Some(f);
        }
        if let Some(f) = newest {
            self.in_flight = false;
            if f.id == self.req_id || self.frame.is_none() {
                self.frame_error = f.error.clone();
                if f.error.is_none() {
                    if let Some(buf) = image::RgbaImage::from_raw(f.w, f.h, f.bgra) {
                        let img = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
                        if let Some(old) = self.frame.replace(img) {
                            window.drop_image(old).ok();
                        }
                        self.frame_dims = (f.w, f.h);
                    }
                }
                cx.notify();
            }
        }
        // Advance playback.
        if let Some((started, from)) = self.playing {
            let t = from + started.elapsed().as_secs_f64();
            if t >= self.out_duration() {
                self.playhead = self.out_duration();
                self.playing = None;
            } else {
                self.playhead = t;
            }
            self.dirty = true;
            cx.notify();
        }
        if let Some((_, at)) = &self.toast {
            if at.elapsed() > Duration::from_secs(5) {
                self.toast = None;
                cx.notify();
            }
        }
        if let Some(h) = self.pending_hex.take() {
            self.hex_input
                .update(cx, |s, cx| s.set_value(h, window, cx));
        }
        if let Some(n) = self.pending_name.take() {
            self.name_input
                .update(cx, |s, cx| s.set_value(n, window, cx));
        }
        self.poll_export(cx);
        if self.tl_fit_pending && self.has_timeline() && self.fit_timeline() {
            self.tl_fit_pending = false;
            cx.notify();
        }
        if self.dirty && !self.in_flight {
            self.send_request(window);
        }
    }

    fn preview_size(&self, window: &Window) -> (u32, u32) {
        let area = self.bounds.borrow().get(&bkey("preview", 0)).copied();
        let a = self.project.appearance.aspect;
        let aspect = a.w as f32 / a.h as f32;
        let (aw, ah) = area
            .map(|b| (f32::from(b.size.width), f32::from(b.size.height)))
            .unwrap_or((960.0, 540.0));
        let (mut w, mut h) = (aw, aw / aspect);
        if h > ah {
            h = ah;
            w = h * aspect;
        }
        let q = self.preview_quality
            * if self.low_power { 0.6 } else { 1.0 }
            * window.scale_factor().min(2.0);
        let w = ((w * q).round() as u32).clamp(160, 2400) & !1;
        let h = ((h * q).round() as u32).clamp(90, 2400) & !1;
        (w, h)
    }

    fn send_request(&mut self, window: &Window) {
        self.req_id += 1;
        self.in_flight = true;
        self.dirty = false;
        let size = self.preview_size(window);
        self.previewer.request(Request {
            id: self.req_id,
            dir: self.dir.clone(),
            project: self.project.clone(),
            t: self.playhead.min(self.out_duration()),
            size,
            mask_rev: self.mask_rev,
        });
    }

    pub fn seek(&mut self, t: f64, cx: &mut Context<Self>) {
        self.playhead = t.clamp(0.0, self.out_duration());
        if self.playing.is_some() {
            self.playing = Some((Instant::now(), self.playhead));
        }
        self.dirty = true;
        cx.notify();
    }

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if !self.has_timeline() {
            return;
        }
        if self.playing.is_some() {
            self.playing = None;
        } else {
            if self.playhead >= self.out_duration() - 0.05 {
                self.playhead = 0.0;
            }
            self.playing = Some((Instant::now(), self.playhead));
        }
        cx.notify();
    }

    /// Build the person mask (Apple Vision) for the camera track if a style needs it.
    pub fn ensure_mask(&mut self, cx: &mut Context<Self>) {
        let mask = store::mask_file(&self.dir);
        if !self.project.source.has_camera || mask.exists() || self.mask_busy {
            return;
        }
        self.mask_busy = true;
        self.toast(
            "Analysing the camera for background removal. This runs once per recording.".into(),
            cx,
        );
        let cam = store::camera_video(&self.dir);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move { crate::media::segment(&cam, &mask) })
                .await;
            let _ = this.update(cx, |ed, cx| {
                ed.mask_busy = false;
                match res {
                    Ok(()) => {
                        ed.mask_rev += 1;
                        ed.dirty = true;
                        ed.toast("Background removal is ready.".into(), cx);
                    }
                    Err(e) => ed.toast(e.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ bounds + mouse helpers

    pub fn track(&self, key: u64) -> impl IntoElement {
        let map = self.bounds.clone();
        canvas(
            move |b, _, _| map.borrow_mut().insert(key, b),
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    pub fn bounds_of(&self, key: u64) -> Option<Bounds<Pixels>> {
        self.bounds.borrow().get(&key).copied()
    }

    /// 0..1 position of `x` inside the tracked element, if known.
    pub fn frac_x(&self, key: u64, x: Pixels) -> Option<f32> {
        let b = self.bounds_of(key)?;
        let w = f32::from(b.size.width).max(1.0);
        Some(((f32::from(x) - f32::from(b.origin.x)) / w).clamp(0.0, 1.0))
    }

    pub fn frac_xy(&self, key: u64, pos: Point<Pixels>) -> Option<(f32, f32)> {
        let b = self.bounds_of(key)?;
        let (w, h) = (
            f32::from(b.size.width).max(1.0),
            f32::from(b.size.height).max(1.0),
        );
        Some((
            ((f32::from(pos.x) - f32::from(b.origin.x)) / w).clamp(0.0, 1.0),
            ((f32::from(pos.y) - f32::from(b.origin.y)) / h).clamp(0.0, 1.0),
        ))
    }

    /// Where the rendered canvas sits inside the preview area, in window coordinates.
    pub fn canvas_rect(&self) -> Option<Bounds<Pixels>> {
        let b = self.bounds_of(bkey("preview", 0))?;
        let a = self.project.appearance.aspect;
        let aspect = a.w as f32 / a.h as f32;
        let (aw, ah) = (f32::from(b.size.width), f32::from(b.size.height));
        let (mut w, mut h) = (aw, aw / aspect);
        if h > ah {
            h = ah;
            w = h * aspect;
        }
        Some(Bounds {
            origin: point(
                b.origin.x + px((aw - w) / 2.0),
                b.origin.y + px((ah - h) / 2.0),
            ),
            size: size(px(w), px(h)),
        })
    }

    pub fn to_canvas_norm(&self, pos: Point<Pixels>) -> Option<(f32, f32)> {
        let r = self.canvas_rect()?;
        Some((
            (f32::from(pos.x) - f32::from(r.origin.x)) / f32::from(r.size.width).max(1.0),
            (f32::from(pos.y) - f32::from(r.origin.y)) / f32::from(r.size.height).max(1.0),
        ))
    }

    // ------------------------------------------------------------ global mouse handling

    pub fn on_mouse_move(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        match self.drag.clone() {
            Some(Drag::Slider(param)) => {
                let key = bkey("slider", param as u32);
                if let Some(f) = self.frac_x(key, pos.x) {
                    let (lo, hi) = param.range();
                    let mut v = lo + (hi - lo) * f;
                    let step = param.step();
                    v = (v / step).round() * step;
                    self.set_param(param, v, cx);
                    if param.affects_cursor_track() {
                        self.dirty = true;
                    }
                }
            }
            Some(Drag::Pos(target)) => self.drag_position(target, pos, cx),
            Some(Drag::Timeline(d)) => self.timeline_drag(d, pos, cx),
            Some(
                d @ (Drag::AnnotMove { .. } | Drag::AnnotCreate { .. } | Drag::AnnotPen { .. }),
            ) => self.annotation_drag(d, pos, cx),
            Some(Drag::Crop { handle, grab }) => self.crop_drag(handle, grab, pos, cx),
            Some(Drag::ColorSv(t)) => self.color_drag(t, false, pos, cx),
            Some(Drag::ColorHue(t)) => self.color_drag(t, true, pos, cx),
            None => {}
        }
    }

    pub fn on_mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.drag.is_some() {
            if matches!(
                self.drag,
                Some(Drag::AnnotCreate { .. } | Drag::AnnotPen { .. })
            ) {
                self.finish_annotation(cx);
            }
            self.drag = None;
            cx.notify();
        }
    }

    pub fn begin_slider(&mut self, param: Param, pos: Point<Pixels>, cx: &mut Context<Self>) {
        self.snapshot_for_undo();
        self.drag = Some(Drag::Slider(param));
        self.on_mouse_move(pos, cx);
    }

    fn drag_position(&mut self, target: PosTarget, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let key = bkey("posgrid", target as u32);
        let Some((fx, fy)) = self.frac_xy(key, pos) else {
            return;
        };
        match target {
            PosTarget::ZoomPosition => {
                let (cw, ch) = (
                    self.project.source.width as f32,
                    self.project.source.height as f32,
                );
                self.edit_continuing(cx, |p| {
                    p.zoom.position = (
                        (fx - 0.5) * cw.min(1920.0) * 1.2,
                        (fy - 0.5) * ch.min(1080.0) * 1.2,
                    )
                });
            }
            PosTarget::ShadowOffset => self.edit_continuing(cx, |p| {
                p.appearance.shadow.offset = ((fx - 0.5) * 2.0, (fy - 0.5) * 2.0)
            }),
            PosTarget::CameraAnchor => {
                let a = (
                    (fx * 3.0).floor().min(2.0) as u8,
                    (fy * 3.0).floor().min(2.0) as u8,
                );
                self.edit_continuing(cx, |p| p.camera.anchor = a);
            }
            PosTarget::WatermarkAnchor => {
                let a = (
                    (fx * 3.0).floor().min(2.0) as u8,
                    (fy * 3.0).floor().min(2.0) as u8,
                );
                self.edit_continuing(cx, |p| {
                    if let Some(w) = p.appearance.watermark.as_mut() {
                        w.anchor = a;
                    }
                });
            }
        }
    }

    pub fn begin_position(
        &mut self,
        target: PosTarget,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.snapshot_for_undo();
        self.drag = Some(Drag::Pos(target));
        self.drag_position(target, pos, cx);
    }

    // ------------------------------------------------------------ export

    pub fn open_export(&mut self, cx: &mut Context<Self>) {
        self.export_name = export::default_export_path(&self.project, "x")
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Capture".into());
        self.pending_name = Some(self.export_name.clone());
        self.export_ui = ExportUi::Settings;
        self.menu = None;
        cx.notify();
    }

    pub fn start_export(&mut self, cx: &mut Context<Self>) {
        let is_video = self.is_video();
        let ext = if is_video {
            match self.export_settings.format {
                VideoFormat::Mp4 => "mp4",
                VideoFormat::Gif => "gif",
            }
        } else {
            match self.image_format {
                ImageFormat::Png => "png",
                ImageFormat::Jpeg => "jpg",
            }
        };
        let out = self
            .export_dir
            .join(format!("{}.{ext}", self.export_name.trim()));
        let project = self.project.clone();
        let dir = self.dir.clone();
        let renderer = self.app.renderer.clone();
        let settings = self.export_settings;
        let fmt = self.image_format;
        let cancel = Arc::new(AtomicBool::new(false));
        self.export_cancel = cancel.clone();
        let progress = self.export_progress.clone();
        let result = self.export_result.clone();
        *progress.lock().unwrap() = None;
        *result.lock().unwrap() = None;
        self.export_ui = ExportUi::Running {
            done: 0,
            total: 1,
            bytes: 0,
            remaining: 0.0,
        };
        cx.notify();
        let out_clone = out.clone();
        std::thread::spawn(move || {
            let r = if is_video {
                export::export_video(
                    &renderer,
                    &dir,
                    &project,
                    &settings,
                    &out_clone,
                    &cancel,
                    &mut |p| {
                        *progress.lock().unwrap() = Some(p);
                    },
                )
            } else {
                export::export_image(&renderer, &dir, &project, 1.0, fmt, &out_clone)
            };
            *result.lock().unwrap() = Some(r.map(|_| out_clone));
        });
    }

    fn poll_export(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.export_ui, ExportUi::Running { .. }) {
            return;
        }
        if let Some(p) = *self.export_progress.lock().unwrap() {
            self.export_ui = ExportUi::Running {
                done: p.done,
                total: p.total,
                bytes: p.bytes,
                remaining: p.remaining_secs,
            };
            cx.notify();
        }
        let finished = self.export_result.lock().unwrap().take();
        match finished {
            Some(Ok(path)) => {
                self.export_ui = ExportUi::Closed;
                crate::sound::play(crate::settings::SoundEvent::ExportFinished, cx);
                self.toast(format!("Saved {}", path.display()), cx);
                let _ = std::process::Command::new("open")
                    .arg("-R")
                    .arg(&path)
                    .spawn();
            }
            Some(Err(ExportError::Cancelled)) => {
                self.export_ui = ExportUi::Closed;
                self.toast("Export stopped.".into(), cx);
            }
            Some(Err(e)) => self.export_ui = ExportUi::Failed(e.to_string()),
            None => {}
        }
    }

    pub fn export_to_clipboard(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        if self.is_video() {
            self.toast(
                "Video can't be copied to the clipboard. Use Export to save a file.".into(),
                cx,
            );
            return;
        }
        let tmp = std::env::temp_dir().join("rec-clipboard.png");
        match export::export_image(
            &self.app.renderer,
            &self.dir,
            &self.project,
            1.0,
            ImageFormat::Png,
            &tmp,
        )
        .and_then(|_| export::copy_png_to_clipboard(&tmp))
        {
            Ok(()) => {
                crate::sound::play(crate::settings::SoundEvent::Copied, cx);
                self.toast("Copied to the clipboard.".into(), cx)
            }
            Err(e) => self.toast(e.to_string(), cx),
        }
    }
}
