//! The editor window: preview, top bar, rail, inspector, tool bar and timeline.

use super::params::Param;
use super::*;
use crate::app::AppState;
use crate::export::{self, ExportError, ImageFormat, Resolution, VideoFormat, VideoSettings};
use crate::preview::{Previewer, Request, Snapshot, Update};
use crate::project::Mode;
use crate::project::*;
use crate::store;
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// Where a video export goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportTarget {
    #[default]
    File,
    Clipboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Success,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Zoom,
    Background,
    Window,
    Cursor,
    Camera,
    Sound,
    Captions,
    Keys,
    Pair,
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
    /// Focus point of the zoom block selected on the timeline.
    ZoomFocus,
    ShadowOffset,
    CameraAnchor,
    Captions,
    Keys,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sel {
    Segment(usize),
    /// A clip on the music track.
    Music(usize),
    Zoom(usize),
    Text(u64),
    CamClip(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TlDrag {
    Playhead,
    ZoomMove {
        idx: usize,
        grab: f64,
    },
    ZoomResize {
        idx: usize,
        left: bool,
    },
    /// Dragging out a new zoom block. A click that barely moves keeps the default length.
    ZoomCreate {
        idx: usize,
        origin: f64,
    },
    TextMove {
        id: u64,
        grab: f64,
    },
    TextResize {
        id: u64,
        left: bool,
    },
    ClipMove {
        idx: usize,
        grab: f64,
    },
    ClipResize {
        idx: usize,
        left: bool,
    },
    MusicMove {
        idx: usize,
        grab: f64,
    },
    MusicTrim {
        idx: usize,
        left: bool,
    },
    /// Trimming a video segment's edge. The segment's source span, the mouse x and the scale at
    /// grab time are frozen: trimming changes the output timeline itself, so mapping the live
    /// mouse position through it would feed back into the trim.
    TrimSegment {
        idx: usize,
        left: bool,
        origin_x: f32,
        pps: f32,
        start: f64,
        end: f64,
    },
}

#[derive(Clone, Debug)]
pub enum Drag {
    Slider(Param),
    /// The timeline zoom slider in the timeline toolbar.
    TlZoom,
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
    /// Turning the device mockup: where the drag began (canvas-normalised) and the rotation then.
    Orbit {
        from: (f32, f32),
        start: Rotation3d,
    },
    /// Choosing the part of the song that plays, on the Sound panel's waveform.
    SongRange(SongGrab),
}

/// What a press on the song waveform took hold of. Times are file seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SongGrab {
    Start,
    End,
    /// The whole selection, pressed at `at` while it spanned `from`.
    Slide {
        at: f64,
        from: SongRange,
    },
    /// A fresh selection being swept out from `at`.
    Sweep {
        at: f64,
    },
}

/// The person-mask analysis behind the camera's background effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskJob {
    /// Not checked yet, or the project has no effect that needs it.
    Idle,
    Running,
    /// The mask file is there.
    Ready,
    /// The last run failed. Edits stop starting it again; choosing a style still retries.
    Failed,
}

#[derive(Clone, Debug, Default)]
pub enum ExportUi {
    #[default]
    Closed,
    Settings,
    Running {
        stage: export::Stage,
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
    Shapes,
    Segment(usize),
    Speed(SpeedTarget),
    /// Right-click menu of a music clip.
    Music(usize),
    /// Right-click menu of a zoom block.
    Zoom(usize),
    /// Easing presets for a zoom block, opened beside its right-click menu.
    Easing(usize),
    /// Right-click menu of a camera layer.
    CameraLayer(usize),
}

/// What a speed menu or the custom speed dialog changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeedTarget {
    Segment(usize),
    Music(usize),
}

/// The custom speed dialog: what it edits, and why the last entry was refused.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeedDialog {
    pub target: SpeedTarget,
    pub error: Option<String>,
}

/// An ffmpeg process playing the preview's audio; stopped when dropped.
struct PreviewAudio {
    started: Instant,
    /// Segments the audio was rendered with; a trim or speed change mid-play restarts it.
    segments: Vec<Segment>,
    /// The mix it was rendered with; a level, mode or music change mid-play restarts it.
    audio: Audio,
    // A silent run also counts as started. Don't probe files or retry a failed
    // ffmpeg launch 125 times per second until the mix or playhead changes.
    child: Option<std::process::Child>,
}

/// Which half of the Captions panel is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptionTab {
    #[default]
    Transcript,
    Style,
}

/// The microphone transcription for this recording.
#[derive(Clone, Debug, Default)]
pub enum Transcribing {
    #[default]
    Idle,
    /// Running in the background; the shared value is progress, 0..1.
    Running(Arc<std::sync::Mutex<f32>>),
    Failed(String),
}

/// The Sound panel's audition of the background music, from its start.
pub struct MusicPreview {
    pub started: Instant,
    child: std::process::Child,
}

impl Drop for MusicPreview {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for PreviewAudio {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Labels that morph their letters when their value changes (see `motion::morph_text`).
#[derive(Default)]
pub struct MorphLabels {
    pub text_face: gpui_motion_kit::TextMotionState,
    pub text_size: gpui_motion_kit::TextMotionState,
    pub crop_aspect: gpui_motion_kit::TextMotionState,
    pub export_fps: gpui_motion_kit::TextMotionState,
    pub export_cta: gpui_motion_kit::TextMotionState,
    pub still_length: gpui_motion_kit::TextMotionState,
    pub timecode: gpui_motion_kit::TextMotionState,
    pub tool_name: gpui_motion_kit::TextMotionState,
}

pub struct Editor {
    pub dir: PathBuf,
    pub labels: MorphLabels,
    pub project: Project,
    snapshot: OnceCell<Arc<Snapshot>>,
    copy_task: Option<Task<()>>,
    pending_save: Option<Instant>,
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
    pub mask_job: MaskJob,
    pub playhead: f64,
    pub playing: Option<(Instant, f64)>,
    /// Audio for the current `playing` run, tagged with that run's start instant.
    preview_audio: Option<PreviewAudio>,
    output_clicks: OnceCell<Vec<f64>>,
    /// Whether the capture has a pointer track. Uploaded videos have none, so no auto zoom.
    pub has_pointer: bool,
    pub panel: Panel,
    /// Whether the inspector drawer beside the spine is out. Closing it gives the stage the room.
    pub drawer_open: bool,
    /// Whether the deck's tracks are folded away, leaving only the transport row.
    pub deck_collapsed: bool,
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
    /// Zoom block whose end keyframe the inspector edits; any other block edits its start.
    pub keyframe_end: Option<usize>,
    pub tl_px_per_sec: f32,
    pub tl_scroll: f32,
    /// Output time under the mouse in the empty part of the effects track; drives the add-effect ghost.
    pub tl_hover: Option<f64>,
    /// Output time under the mouse below the ruler while the Cut tool is active; drives the cut line.
    pub cut_hover: Option<f64>,
    pub export_ui: ExportUi,
    pub export_settings: VideoSettings,
    pub export_res: Resolution,
    pub export_target: ExportTarget,
    /// What the running export does with its file when it finishes.
    pub export_after: ExportTarget,
    pub fps_menu: bool,
    pub image_format: ImageFormat,
    pub export_name: String,
    pub export_dir: PathBuf,
    pub export_cancel: Arc<AtomicBool>,
    pub export_progress: Arc<std::sync::Mutex<Option<export::Progress>>>,
    pub export_result: Arc<std::sync::Mutex<Option<Result<PathBuf, ExportError>>>>,
    pub menu: Option<Popup>,
    pub menu_pos: Point<Pixels>,
    /// Zoom settings copied with ⌘C / "Copy effects", pasted onto another block.
    pub zoom_clipboard: Option<ZoomBlock>,
    pub focus: FocusHandle,
    pub fill_tab: Option<&'static str>,
    pub toast: Option<(ToastTone, String, Instant)>,
    pub gradient_hex: [String; 2],
    pub color_hex: String,
    pub open_picker: Option<(super::inspector::ColorTarget, &'static str)>,
    pub picker_hsv: (f32, f32, f32),
    pub hex_input: Entity<gpui_kit::component::input::InputState>,
    pub pending_hex: Option<String>,
    pub tl_tool: TlTool,
    pub confirm_delete: bool,
    pub confirm_flatten: bool,
    /// Generation of the light sweep played over the canvas on entering Motion; None before any.
    pub glaze: Option<u32>,
    pub crop_mode: bool,
    pub crop_rect: CropRect,
    pub crop_aspect: super::tools::CropAspect,
    pub crop_aspect_open: bool,
    /// Image shown in the crop dialog (the screenshot, or an extracted video frame).
    pub crop_still: Option<PathBuf>,
    /// The W/H fields need refreshing from `crop_rect`.
    pub crop_dims_dirty: bool,
    pub crop_w_input: Entity<gpui_kit::component::input::InputState>,
    pub crop_h_input: Entity<gpui_kit::component::input::InputState>,
    pub text_input: Entity<gpui_kit::component::input::InputState>,
    pub url_input: Entity<gpui_kit::component::input::InputState>,
    pub tab_input: Entity<gpui_kit::component::input::InputState>,
    pub speed_dialog: Option<SpeedDialog>,
    pub speed_input: Entity<gpui_kit::component::input::InputState>,
    /// Live cursor-movement preview in the Cursor panel.
    pub movement: Entity<super::movement::MovementPreview>,
    /// Audio envelope for the video track's waveform; `None` while loading or without audio.
    pub audio_peaks: Option<Arc<crate::media::AudioPeaks>>,
    /// Envelope of the background music, keyed by its file name, for the Sound panel.
    pub music_peaks: Option<(String, Arc<crate::media::AudioPeaks>)>,
    /// The background music playing on its own from the Sound panel.
    pub music_preview: Option<MusicPreview>,
    pub caption_tab: CaptionTab,
    pub transcribing: Transcribing,
    /// The caption style editor is open (in place of the style list).
    pub caption_editing: bool,
    pub caption_menu: bool,
    pub caption_search: Entity<gpui_kit::component::input::InputState>,
    pub(super) transcript_rows: OnceCell<super::captions_panel::TranscriptRows>,
    pub caption_name: Entity<gpui_kit::component::input::InputState>,
    /// The transcript edit dialog is open; `Some(reason)` when the last save was refused.
    pub transcript_edit: Option<Option<String>>,
    pub transcript_input: Entity<gpui_kit::component::input::TextareaState>,
    /// The paired capture as last read, and when its project file was last seen to change.
    pub pair_info: Option<super::pair_panel::PairInfo>,
    pub pair_checked: Instant,
    /// The Pair panel shows the capture list to pick a (new) pair from.
    pub pair_picking: bool,
    /// Captures to pair with, read when the list opens.
    pub pair_choices: Vec<store::Capture>,
    /// Thumbnails already requested while the current choice list is open.
    pub(super) pair_thumbs: HashSet<usize>,
    pub _subs: Vec<Subscription>,
}

/// Detents every 1/20 of a slider's range, and a firmer bump at either end.
pub(super) fn slider_haptic(old: f32, new: f32, lo: f32, hi: f32) {
    use super::haptic::{Haptic, play};
    if (new - old).abs() < f32::EPSILON || hi <= lo {
        return;
    }
    let at_edge = |v: f32| (v - lo).abs() < 1e-6 || (v - hi).abs() < 1e-6;
    if at_edge(new) {
        return play(Haptic::Edge);
    }
    let bucket = |v: f32| (((v - lo) / (hi - lo)) * 20.0).floor() as i32;
    if bucket(old) != bucket(new) {
        play(Haptic::Tick);
    }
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
        mut project: Project,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Editor {
        use gpui_kit::component::input::{InputEvent, InputState};
        project.fit_clips_to_duration();
        let app = cx.global::<AppState>().clone();
        let previewer = Previewer::spawn(app.renderer.clone());
        let mut subs = vec![];
        let text_input = cx.new(|cx| InputState::new(window, cx).placeholder("Text"));
        let url_input = cx.new(|cx| InputState::new(window, cx).placeholder("URL"));
        let tab_input = cx.new(|cx| InputState::new(window, cx).placeholder("TAB"));
        let speed_input = cx.new(|cx| InputState::new(window, cx).placeholder("1.5x"));
        subs.push(
            cx.subscribe_in(&speed_input, window, |this, _, ev, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.apply_custom_speed(window, cx),
                InputEvent::Change => {
                    if let Some(d) = this.speed_dialog.as_mut().filter(|d| d.error.is_some()) {
                        d.error = None;
                        cx.notify();
                    }
                }
                _ => {}
            }),
        );
        let caption_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search transcript"));
        let caption_name = cx.new(|cx| InputState::new(window, cx).placeholder("Style name"));
        let transcript_input = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx)
                .placeholder("Paste or type the transcript")
        });
        subs.push(
            cx.subscribe_in(&transcript_input, window, |this, _, ev, _, cx| {
                // Typing clears a refusal from the last save.
                if matches!(ev, InputEvent::Change) && matches!(this.transcript_edit, Some(Some(_)))
                {
                    this.transcript_edit = Some(None);
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&caption_search, window, |this, _, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    if let Some(rows) = this.transcript_rows.get_mut() {
                        rows.hits.take();
                    }
                    cx.notify();
                }
            }),
        );
        let hex_input = cx.new(|cx| InputState::new(window, cx).placeholder("#FFFFFF"));
        let crop_w_input = cx.new(|cx| InputState::new(window, cx));
        let crop_h_input = cx.new(|cx| InputState::new(window, cx));
        for (input, width) in [(&crop_w_input, true), (&crop_h_input, false)] {
            subs.push(
                cx.subscribe_in(input, window, move |this, state, ev, _, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur)
                        && this.crop_mode
                    {
                        let value = state.read(cx).value().to_string();
                        this.apply_crop_dim(width, &value, cx);
                    }
                }),
            );
        }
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
        let has_pointer = store::cursor_file(&dir).exists();
        let mut ed = Editor {
            dir,
            project,
            snapshot: OnceCell::new(),
            copy_task: None,
            pending_save: None,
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
            mask_job: MaskJob::Idle,
            playhead: 0.0,
            playing: None,
            preview_audio: None,
            output_clicks: OnceCell::new(),
            has_pointer,
            panel,
            drawer_open: true,
            deck_collapsed: false,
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
            keyframe_end: None,
            tl_px_per_sec: 120.0,
            tl_scroll: 0.0,
            tl_hover: None,
            cut_hover: None,
            export_ui: ExportUi::Closed,
            export_settings: VideoSettings::default(),
            export_res: Resolution::default(),
            export_target: ExportTarget::default(),
            export_after: ExportTarget::default(),
            fps_menu: false,
            image_format: ImageFormat::Png,
            export_name: String::new(),
            export_dir: dirs::download_dir()
                .or_else(dirs::document_dir)
                .unwrap_or_else(std::env::temp_dir),
            export_cancel: Arc::new(AtomicBool::new(false)),
            export_progress: Arc::new(std::sync::Mutex::new(None)),
            export_result: Arc::new(std::sync::Mutex::new(None)),
            menu: None,
            menu_pos: point(px(0.), px(0.)),
            zoom_clipboard: None,
            focus: cx.focus_handle(),
            labels: MorphLabels::default(),
            fill_tab: None,
            toast: None,
            gradient_hex: ["#0C071D".into(), "#FDB307".into()],
            color_hex: "#FFFFFF".into(),
            open_picker: None,
            picker_hsv: (0.0, 0.0, 1.0),
            hex_input,
            pending_hex: None,
            tl_tool: TlTool::Select,
            confirm_delete: false,
            confirm_flatten: false,
            glaze: None,
            crop_mode: false,
            crop_aspect: super::tools::CropAspect::default(),
            crop_aspect_open: false,
            crop_still: None,
            crop_dims_dirty: false,
            crop_w_input,
            crop_h_input,
            crop_rect: CropRect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            text_input,
            url_input,
            tab_input,
            speed_dialog: None,
            speed_input,
            movement: cx.new(|_| super::movement::MovementPreview::new()),
            audio_peaks: None,
            music_peaks: None,
            music_preview: None,
            pair_info: None,
            pair_checked: Instant::now(),
            pair_picking: false,
            pair_choices: vec![],
            pair_thumbs: HashSet::new(),
            caption_tab: CaptionTab::default(),
            transcribing: Transcribing::default(),
            caption_editing: false,
            caption_menu: false,
            caption_search,
            transcript_rows: OnceCell::new(),
            caption_name,
            transcript_edit: None,
            transcript_input,
            _subs: subs,
        };
        ed.export_name = ed.project.name.clone();
        // Keys like Space go to the focused element: focus the editor on open, and again
        // whenever the window comes back to the front with nothing focused.
        ed.focus.focus(window, cx);
        let refocus = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && window.focused(cx).is_none() {
                this.focus.focus(window, cx);
            }
        });
        ed._subs.push(refocus);
        ed._subs
            .push(cx.on_release(|ed, _| ed.flush_before_close()));
        ed._subs.push(cx.on_app_quit(|ed, _| {
            ed.flush_before_close();
            std::future::ready(())
        }));
        ed._subs
            .push(cx.observe_window_bounds(window, |_, window, cx| {
                cx.on_next_frame(window, |ed, window, cx| {
                    if ed.preview_size(window) != ed.frame_dims {
                        ed.dirty = true;
                    }
                    cx.notify();
                });
            }));
        ed.start_poll_loop(window, cx);
        ed.load_audio_peaks(cx);
        ed.load_music_peaks(cx);
        ed
    }

    /// Decode the background music's envelope in the background for the Sound panel.
    pub fn load_music_peaks(&mut self, cx: &mut Context<Self>) {
        let Some(m) = &self.project.audio.music else {
            return;
        };
        if self.music_peaks.as_ref().is_some_and(|(f, _)| *f == m.file) {
            return;
        }
        let name = m.file.clone();
        let path = store::music_file(&self.dir, &name);
        cx.spawn(async move |this, cx| {
            let peaks = cx
                .background_spawn(async move { crate::media::AudioPeaks::read(&path, 1) })
                .await;
            let _ = this.update(cx, |ed, cx| {
                ed.music_peaks = peaks.map(|p| (name, Arc::new(p)));
                cx.notify();
            });
        })
        .detach();
    }

    /// Decode the recording's audio envelope in the background for the timeline waveform.
    fn load_audio_peaks(&mut self, cx: &mut Context<Self>) {
        let src = &self.project.source;
        let streams = src.has_system_audio as usize + src.has_mic as usize;
        if !self.is_video() || streams == 0 {
            return;
        }
        let path = store::screen_video(&self.dir);
        cx.spawn(async move |this, cx| {
            let peaks = cx
                .background_spawn(async move { crate::media::AudioPeaks::read(&path, streams) })
                .await;
            let _ = this.update(cx, |ed, cx| {
                ed.audio_peaks = peaks.map(Arc::new);
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ editing

    /// Apply a change, snapshot for undo, persist, and refresh the preview.
    pub fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Project)) {
        self.snapshot_for_undo();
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
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn changed(&mut self, cx: &mut Context<Self>) {
        self.project.fit_clips_to_duration();
        let last = self.snapshot.take();
        if last
            .as_ref()
            .is_none_or(|old| old.project.segments != self.project.segments)
        {
            self.output_clicks.take();
        }
        if let Some(old) = last
            && (self.project.captions.transcript.is_some() || !self.project.keys.presses.is_empty())
            && old.same_text_inputs(&self.project)
        {
            self.snapshot = OnceCell::from(Arc::new(Snapshot {
                project: self.project.clone(),
                text: old.text.clone(),
            }));
        } else {
            self.transcript_rows.take();
        }
        if self.drag.is_some() {
            // A gesture can send hundreds of moves. Checkpoint long drags, then
            // persist the final value immediately on mouse-up, close or quit.
            self.pending_save.get_or_insert_with(Instant::now);
        } else {
            self.save(cx);
        }
        self.dirty = true;
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.pending_save = None;
        if let Err(e) = store::save(&self.dir, &self.project) {
            self.toast(
                format!("Could not save the project: {e}. Your edits are still on screen."),
                cx,
            );
        }
    }

    fn flush_before_close(&mut self) {
        if self.pending_save.take().is_some()
            && let Err(e) = store::save(&self.dir, &self.project)
        {
            eprintln!(
                "Could not save the final drag in {} before closing: {e}",
                self.dir.display()
            );
        }
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.project, prev));
            self.changed(cx);
            self.load_music_peaks(cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.project, next));
            self.changed(cx);
            self.load_music_peaks(cx);
        }
    }

    pub fn toast(&mut self, msg: String, cx: &mut Context<Self>) {
        self.toast = Some((ToastTone::Info, msg, Instant::now()));
        cx.notify();
    }

    pub fn toast_ok(&mut self, msg: String, cx: &mut Context<Self>) {
        self.toast = Some((ToastTone::Success, msg, Instant::now()));
        cx.notify();
    }

    /// The motion effect (zoom block) the inspector edits: the selected one, in Motion mode.
    pub fn effect_sel(&self) -> Option<usize> {
        match self.sel {
            Some(Sel::Zoom(i))
                if self.project.mode == Mode::Motion
                    && self.project.zoom.mode != ZoomMode::None
                    && i < self.project.zoom.blocks.len() =>
            {
                Some(i)
            }
            _ => None,
        }
    }

    /// Which keyframe of block `i` the inspector edits.
    /// Global effects only have a start.
    pub fn keyframe_side(&self, i: usize) -> KeyframeSide {
        let keyframed = self
            .project
            .zoom
            .blocks
            .get(i)
            .is_some_and(|b| b.to.is_some());
        if keyframed && self.keyframe_end == Some(i) {
            KeyframeSide::End
        } else {
            KeyframeSide::Start
        }
    }

    /// Edit block `i`'s `side` keyframe from now on, and park the playhead where it shows.
    pub fn pick_keyframe(&mut self, i: usize, side: KeyframeSide, cx: &mut Context<Self>) {
        self.keyframe_end = (side == KeyframeSide::End).then_some(i);
        self.show_keyframe(i, cx);
        cx.notify();
    }

    /// Edit the keyframe of block `i` the inspector is on.
    pub fn edit_keyframe(
        &mut self,
        i: usize,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Keyframe),
    ) {
        let side = self.keyframe_side(i);
        self.edit_continuing(cx, |p| {
            if let Some(b) = p.zoom.blocks.get_mut(i) {
                b.edit_keyframe(side, f);
            }
        });
    }

    pub fn swap_keyframes(&mut self, i: usize, cx: &mut Context<Self>) {
        self.edit(cx, |p| {
            if let Some(b) = p.zoom.blocks.get_mut(i) {
                b.swap_keyframes();
            }
        });
        self.show_keyframe(i, cx);
    }

    /// Switch block `i` between Global (one framing for the whole effect) and Keyframes
    /// (glides from a start to an end). A new end starts as a copy of the start; going Global
    /// keeps the start framing and drops the end.
    pub fn set_keyframed(&mut self, i: usize, on: bool, cx: &mut Context<Self>) {
        self.edit(cx, |p| {
            if let Some(b) = p.zoom.blocks.get_mut(i) {
                b.to = on.then(|| b.to.unwrap_or_else(|| b.start_keyframe()));
            }
        });
        self.pick_keyframe(i, KeyframeSide::Start, cx);
    }

    /// Auto: the keyframe being edited follows the cursor. Manual: it looks at a pinned point,
    /// starting from the centre. Each keyframe keeps its own choice.
    pub fn set_keyframe_auto(&mut self, i: usize, auto: bool, cx: &mut Context<Self>) {
        let side = self.keyframe_side(i);
        self.edit(cx, |p| {
            if let Some(b) = p.zoom.blocks.get_mut(i) {
                b.edit_keyframe(side, |k| {
                    k.focus = match (auto, k.focus) {
                        (true, _) => None,
                        (false, Some(f)) => Some(f),
                        (false, None) => Some((0.5, 0.5)),
                    }
                });
            }
        });
    }

    pub fn set_easing(&mut self, i: usize, e: Easing, cx: &mut Context<Self>) {
        self.edit(cx, |p| {
            if let Some(b) = p.zoom.blocks.get_mut(i) {
                b.easing = e;
            }
        });
    }

    /// A control's current value: the selected effect's own value when it has one, else the base.
    /// Values come from the keyframe being edited.
    /// The camera layer selected on the timeline, if any.
    pub fn camera_layer_sel(&self) -> Option<usize> {
        match self.sel {
            Some(Sel::CamClip(i)) if i < self.project.camera.clips.len() => Some(i),
            _ => None,
        }
    }

    pub fn param_value(&self, p: Param) -> f32 {
        let layer = self.camera_layer_sel().and_then(|i| {
            let c = self.project.camera.clips.get(i)?;
            p.get_look(&c.look.unwrap_or_else(|| self.project.camera.look()))
        });
        layer
            .or_else(|| {
                self.effect_sel()
                    .and_then(|i| {
                        let side = self.keyframe_side(i);
                        self.project.zoom.blocks.get(i).map(|b| b.keyframe(side))
                    })
                    .and_then(|k| p.get_keyframe(&k))
            })
            .unwrap_or_else(|| p.get(&self.project))
    }

    pub fn set_param(&mut self, p: Param, v: f32, cx: &mut Context<Self>) {
        // A selected camera layer takes its look controls for its own span.
        if let Some(i) = self.camera_layer_sel()
            && p.get_look(&self.project.camera.look()).is_some()
        {
            self.edit_continuing(cx, |pr| {
                pr.camera.edit_look(Some(i), |l| {
                    p.set_look(l, v);
                })
            });
            return;
        }
        let effect = self.effect_sel().map(|i| (i, self.keyframe_side(i)));
        // Only keyframe controls go to the effect; the rest stay project-wide.
        let on_effect = effect.filter(|_| p.is_keyframe());
        self.edit_continuing(cx, |pr| match on_effect {
            Some((i, side)) => {
                if let Some(b) = pr.zoom.blocks.get_mut(i) {
                    b.edit_keyframe(side, |k| {
                        p.set_keyframe(k, v);
                    });
                }
            }
            None => p.set(pr, v),
        });
    }

    pub(super) fn click_zooms(&self) -> Option<Vec<ZoomBlock>> {
        let times = self
            .previewer
            .click_times(&self.dir, &self.project.source)?;
        Some(crate::cursor::auto_blocks(
            times.iter().copied(),
            self.project.source.duration,
            self.project.zoom.auto_scale,
        ))
    }

    /// Play the click sound for any click passed between output times `from` and `to`.
    fn play_clicks(&mut self, from: f64, to: f64) {
        let Some((kind, vol)) = self.project.cursor.click_sound else {
            return;
        };
        if to <= from || !self.is_video() {
            return;
        }
        let output = self.output_clicks.get_or_init(|| {
            let mut times: Vec<_> = self
                .previewer
                .click_times(&self.dir, &self.project.source)
                .unwrap_or_default()
                .iter()
                .copied()
                .filter_map(self.project.out_time_lookup())
                .collect();
            times.sort_by(f64::total_cmp);
            times
        });
        if output
            .get(output.partition_point(|&o| o <= from))
            .is_some_and(|&o| o <= to)
        {
            let (press, _) = export::click_sound_files(kind);
            crate::sound::play_file(press, (vol / 100.0).clamp(0.05, 1.0));
        }
    }

    /// Keep the audio player in step with `playing`: (re)start it when a play run starts or
    /// the playhead jumps, stop it when playback stops.
    fn sync_preview_audio(&mut self) {
        // The running audio still follows the old timeline after a speed or trim edit, so
        // start a new run from the playhead to bring it back in step with the video.
        if let (Some(_), Some(a)) = (self.playing, &self.preview_audio) {
            if a.segments != self.project.segments || a.audio != self.project.audio {
                self.playing = Some((Instant::now(), self.playhead));
            }
        }
        let want = self.playing.filter(|_| self.has_timeline());
        match (want, &self.preview_audio) {
            (Some((started, _)), Some(a)) if a.started == started => {}
            (Some((started, from)), _) => {
                self.preview_audio = Some(PreviewAudio {
                    started,
                    segments: self.project.segments.clone(),
                    audio: self.project.audio.clone(),
                    child: export::spawn_preview_audio(&self.dir, &self.project, from),
                });
            }
            (None, Some(_)) => self.preview_audio = None,
            (None, None) => {}
        }
    }

    /// Transcribe the microphone track in the background; the transcript lands in the project.
    pub fn start_transcription(&mut self, cx: &mut Context<Self>) {
        if matches!(self.transcribing, Transcribing::Running(_)) {
            return;
        }
        let progress = Arc::new(std::sync::Mutex::new(0.0f32));
        self.transcribing = Transcribing::Running(progress.clone());
        let dir = self.dir.clone();
        let project = self.project.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    crate::captions::transcribe(&dir, &project, &|f| {
                        if let Ok(mut p) = progress.lock() {
                            *p = f;
                        }
                    })
                })
                .await;
            let _ = this.update(cx, |ed, cx| match result {
                Ok(t) => {
                    ed.transcribing = Transcribing::Idle;
                    ed.edit(cx, |p| p.captions.transcript = Some(t.into()));
                }
                Err(e) => {
                    ed.transcribing = Transcribing::Failed(e.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Start or stop auditioning the background music from the Sound panel.
    pub fn toggle_music_preview(&mut self, cx: &mut Context<Self>) {
        if self.music_preview.take().is_some() {
            cx.notify();
            return;
        }
        let Some(m) = &self.project.audio.music else {
            return;
        };
        let path = store::music_file(&self.dir, &m.file);
        match export::spawn_music_preview(&path, m.range, m.level.gain()) {
            Ok(child) => {
                self.playing = None;
                self.music_preview = Some(MusicPreview {
                    started: Instant::now(),
                    child,
                });
            }
            Err(e) => self.toast(e, cx),
        }
        cx.notify();
    }

    /// Take hold of the song waveform at window point `pos`: a handle, the selection, or empty
    /// track to sweep out a new selection. Inert until the song's length is known.
    pub fn begin_song_range(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let key = bkey("song-range", 0);
        let (Some(secs), Some(f), Some(b)) = (
            self.music_secs(),
            self.frac_x(key, pos.x),
            self.bounds_of(key),
        ) else {
            return;
        };
        let Some(m) = self.project.audio.music.as_ref() else {
            return;
        };
        let t = f as f64 * secs;
        // Handles are thin: give them 8 px of reach either side.
        let reach = 8.0 / f32::from(b.size.width).max(1.0) as f64 * secs;
        let (a, z) = m.range.map_or((0.0, secs), |r| (r.start, r.end));
        let grab = if (t - a).abs() <= reach && (t - a).abs() <= (t - z).abs() {
            SongGrab::Start
        } else if (t - z).abs() <= reach {
            SongGrab::End
        } else {
            match m.range {
                Some(r) if t > a && t < z => SongGrab::Slide { at: t, from: r },
                _ => SongGrab::Sweep { at: t },
            }
        };
        // The audition plays the old range; stop it rather than let it mislead.
        self.music_preview = None;
        self.snapshot_for_undo();
        self.drag = Some(Drag::SongRange(grab));
        cx.notify();
    }

    fn song_range_drag(&mut self, grab: SongGrab, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(secs), Some(f)) = (self.music_secs(), self.frac_x(bkey("song-range", 0), pos.x))
        else {
            return;
        };
        let Some(m) = self.project.audio.music.as_ref() else {
            return;
        };
        let t = f as f64 * secs;
        let (a, z) = m.range.map_or((0.0, secs), |r| (r.start, r.end));
        let range = match grab {
            SongGrab::Start => SongRange::fit(t, z, secs),
            SongGrab::End => SongRange::fit(a, t, secs),
            SongGrab::Slide { at, from } => {
                let len = from.len();
                let start = (from.start + t - at).clamp(0.0, (secs - len).max(0.0));
                SongRange::fit(start, start + len, secs)
            }
            // A press without a sweep leaves the selection alone.
            SongGrab::Sweep { at } if (t - at).abs() < SongRange::MIN_LEN / 2.0 => return,
            SongGrab::Sweep { at } => SongRange::fit(at, t, secs),
        };
        if range == m.range {
            return;
        }
        self.edit_continuing(cx, |p| {
            if let Some(m) = p.audio.music.as_mut() {
                m.range = range;
            }
        });
    }

    /// Seconds of background music, once its envelope has loaded.
    pub fn music_secs(&self) -> Option<f64> {
        let (file, peaks) = self.music_peaks.as_ref()?;
        let m = self.project.audio.music.as_ref()?;
        (*file == m.file).then(|| peaks.levels.len() as f64 / crate::media::AudioPeaks::PER_SEC)
    }

    /// Stop the music audition when it ends or timeline playback takes over; redraw its
    /// progress while it runs.
    fn sync_music_preview(&mut self, cx: &mut Context<Self>) {
        let Some(mp) = self.music_preview.as_mut() else {
            return;
        };
        let exited = mp.child.try_wait().ok().flatten().is_some();
        if exited || self.playing.is_some() || self.project.audio.music.is_none() {
            self.music_preview = None;
        }
        cx.notify();
    }

    /// Park the playhead on the keyframe of block `i` being edited, so edits show live.
    pub fn show_keyframe(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(b) = self.project.zoom.blocks.get(i) else {
            return;
        };
        let at = crate::timeline::keyframe_time(b, self.keyframe_side(i));
        if let Some(t) = self.project.out_time(at) {
            self.playing = None;
            self.seek(t, cx);
        }
    }

    /// Park the playhead where zoom block `i` is fully zoomed in, so edits show live. A block
    /// that animates parks on the keyframe being edited.
    pub fn show_zoom_block(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(b) = self.project.zoom.blocks.get(i).copied() else {
            return;
        };
        if b.to.is_some() {
            return self.show_keyframe(i, cx);
        }
        let inside = self
            .project
            .source_time(self.playhead)
            .is_some_and(|(t, _)| t >= b.start && t <= b.end);
        if inside {
            return;
        }
        let mid = b.start + (b.end - b.start) / 2.0;
        if let Some(t) = self.project.out_time(mid) {
            self.playing = None;
            self.seek(t, cx);
        }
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
        use futures_core::Stream;
        use std::future::poll_fn;
        use std::pin::Pin;

        // One wakeup suffices for a burst of edits. A paused editor with nothing
        // outstanding can sleep until a notification instead of polling at 125 Hz.
        let (mut wake, mut changes) = futures_channel::mpsc::channel(0);
        self._subs.push(cx.observe_self(move |_, _| {
            let _ = wake.try_send(());
        }));
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(delay) = this.update_in(cx, |ed, window, cx| {
                    ed.tick(window, cx);
                    ed.tick_delay()
                }) else {
                    break;
                };
                // Progress ticks can notify the view themselves. Pace those
                // updates even when a notification is already queued.
                if let Some(ms @ (8 | 33)) = delay {
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await;
                    continue;
                }
                let mut timer = delay
                    .map(|ms| Box::pin(cx.background_executor().timer(Duration::from_millis(ms))));
                let alive = poll_fn(|cx| {
                    if let std::task::Poll::Ready(event) = Pin::new(&mut changes).poll_next(cx) {
                        return std::task::Poll::Ready(event.is_some());
                    }
                    if let Some(timer) = timer.as_mut()
                        && timer.as_mut().poll(cx).is_ready()
                    {
                        return std::task::Poll::Ready(true);
                    }
                    std::task::Poll::Pending
                })
                .await;
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn tick_delay(&self) -> Option<u64> {
        if self.playing.is_some() || self.in_flight || self.dirty || self.drag.is_some() {
            Some(8)
        } else if self.music_preview.is_some()
            || matches!(self.export_ui, ExportUi::Running { .. })
            || matches!(self.transcribing, Transcribing::Running(_))
                && self.panel == Panel::Captions
        {
            Some(33)
        } else if self.toast.is_some() || self.pending_save.is_some() {
            Some(100)
        } else if self.project.pair.is_some() {
            Some(400)
        } else {
            None
        }
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .pending_save
            .is_some_and(|start| start.elapsed() >= Duration::from_millis(250))
        {
            self.save(cx);
        }
        // Drain finished frames.
        let mut newest = None;
        while let Ok(f) = self.previewer.rx.try_recv() {
            newest = Some(f);
        }
        if let Some((id, result)) = newest {
            self.in_flight = false;
            if id == self.req_id || self.frame.is_none() {
                match result {
                    Ok(Update::Unchanged) => {}
                    Err(error) => {
                        self.frame_error = Some(error);
                        cx.notify();
                    }
                    Ok(Update::Draw(f)) => {
                        self.frame_error = None;
                        if let Some(buf) = image::RgbaImage::from_raw(f.w, f.h, f.bgra) {
                            let img = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
                            if let Some(old) = self.frame.replace(img) {
                                window.drop_image(old).ok();
                            }
                            self.frame_dims = (f.w, f.h);
                        }
                        cx.notify();
                    }
                }
            }
        }
        // Advance playback.
        if let Some((started, from)) = self.playing {
            let prev = self.playhead;
            let t = from + started.elapsed().as_secs_f64();
            if t >= self.out_duration() {
                self.playhead = self.out_duration();
                self.playing = None;
            } else {
                self.playhead = t;
            }
            self.play_clicks(prev, self.playhead);
            self.follow_playhead();
            self.dirty = true;
            cx.notify();
        }
        // A project opened or edited into a background effect (the blur slider too) starts
        // the analysis now, so the preview shows it and the export doesn't wait for it.
        if self.mask_job == MaskJob::Idle && self.project.camera.needs_person_mask() {
            self.ensure_mask(cx);
        }
        self.sync_preview_audio();
        self.sync_music_preview(cx);
        self.sync_pair(cx);
        // Opening Captions on a recording with no transcript starts one.
        match self.transcribing {
            Transcribing::Running(_) if self.panel == Panel::Captions => cx.notify(),
            Transcribing::Idle
                if self.panel == Panel::Captions
                    && self.project.captions.transcript.is_none()
                    && self.project.source.has_mic =>
            {
                self.start_transcription(cx)
            }
            _ => {}
        }
        if let Some((tone, _, at)) = &self.toast {
            let linger = match tone {
                ToastTone::Success => Duration::from_millis(2200),
                ToastTone::Info => Duration::from_secs(5),
            };
            if at.elapsed() > linger {
                self.toast = None;
                cx.notify();
            }
        }
        if let Some(h) = self.pending_hex.take() {
            self.hex_input
                .update(cx, |s, cx| s.set_value(h, window, cx));
        }
        if self.crop_mode && self.crop_dims_dirty {
            self.crop_dims_dirty = false;
            let (w, h) = self.crop_px();
            self.crop_w_input
                .update(cx, |s, cx| s.set_value(w.to_string(), window, cx));
            self.crop_h_input
                .update(cx, |s, cx| s.set_value(h.to_string(), window, cx));
        }
        self.poll_export(cx);
        if self.tl_fit_pending && self.has_timeline() && self.fit_timeline() {
            self.tl_fit_pending = false;
            cx.notify();
        }
        // Edits and window resizes change what "fits"; never show space past the clip end.
        // Held off mid-trim so the track doesn't rescale under the cursor; applied on release.
        let trimming = matches!(self.drag, Some(Drag::Timeline(TlDrag::TrimSegment { .. })));
        if self.has_timeline() && !trimming {
            if let Some(min) = self.fit_pps() {
                if self.tl_px_per_sec < min - 0.01 {
                    self.tl_px_per_sec = min;
                    cx.notify();
                }
            }
            let max = self.max_scroll();
            if self.tl_scroll > max {
                self.tl_scroll = max;
                cx.notify();
            }
        }
        if self.dirty && !self.in_flight {
            self.send_request(window);
        }
    }

    fn preview_size(&self, window: &Window) -> (u32, u32) {
        let area = self.bounds.borrow().get(&bkey("preview", 0)).copied();
        let a = self.project.canvas_aspect();
        let aspect = a.w as f32 / a.h as f32;
        let area = area
            .map(|b| (f32::from(b.size.width), f32::from(b.size.height)))
            .unwrap_or((960.0, 540.0));
        // Paused frames render at full Retina density. Playback trades a little density for
        // frame rate, but never drops to 1x, which reads as blurry on a Retina display.
        let full = window.scale_factor().min(2.0);
        let q = if self.playing.is_some() {
            full.min(1.5)
        } else {
            full
        };
        preview_pixels(area, aspect, q)
    }

    pub(super) fn snapshot(&self) -> &Arc<Snapshot> {
        self.snapshot
            .get_or_init(|| Arc::new(Snapshot::new(self.project.clone())))
    }

    fn send_request(&mut self, window: &Window) {
        self.req_id += 1;
        self.in_flight = true;
        self.dirty = false;
        let size = self.preview_size(window);
        self.previewer.request(Request {
            id: self.req_id,
            dir: self.dir.clone(),
            snapshot: self.snapshot().clone(),
            t: self.playhead.min(self.out_duration()),
            size,
            mask_rev: self.mask_rev,
            decode_max_w: crate::preview::PREVIEW_DECODE_MAX_W,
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
            // Re-render the paused frame at full density.
            self.dirty = true;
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
        if !self.project.source.has_camera || self.mask_job == MaskJob::Running {
            return;
        }
        if crate::media::MaskTrack::load(&mask).is_some() {
            self.mask_job = MaskJob::Ready;
            return;
        }
        self.mask_job = MaskJob::Running;
        self.toast(
            "Analysing the camera for background removal. This runs once per recording.".into(),
            cx,
        );
        let cam = store::camera_video(&self.dir);
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let never = AtomicBool::new(false);
                    crate::media::segment(&cam, &mask, &never, &mut |_, _| {})
                })
                .await;
            let _ = this.update(cx, |ed, cx| {
                match res {
                    Ok(_) => {
                        ed.mask_job = MaskJob::Ready;
                        ed.mask_rev += 1;
                        ed.dirty = true;
                        ed.toast("Background removal is ready.".into(), cx);
                    }
                    Err(e) => {
                        ed.mask_job = MaskJob::Failed;
                        ed.toast(
                            format!("Background removal could not analyse the camera: {e}"),
                            cx,
                        );
                    }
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
            move |b, window, _| {
                // Layout read from these bounds lags a frame; when they move (a window resize,
                // a panel folding), draw once more so the last frame isn't left on stale ones.
                if map.borrow_mut().insert(key, b) != Some(b) {
                    window.request_animation_frame();
                }
            },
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
        let a = self.project.canvas_aspect();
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
                    let old = self.param_value(param);
                    slider_haptic(old, v, lo, hi);
                    self.set_param(param, v, cx);
                    if param.affects_cursor_track() {
                        self.dirty = true;
                    }
                }
            }
            Some(Drag::Pos(target)) => self.drag_position(target, pos, cx),
            Some(Drag::TlZoom) => self.drag_tl_zoom(pos, cx),
            Some(Drag::Timeline(d)) => self.timeline_drag(d, pos, cx),
            Some(
                d @ (Drag::AnnotMove { .. } | Drag::AnnotCreate { .. } | Drag::AnnotPen { .. }),
            ) => self.annotation_drag(d, pos, cx),
            Some(Drag::Crop { handle, grab }) => self.crop_drag(handle, grab, pos, cx),
            Some(Drag::ColorSv(t)) => self.color_drag(t, false, pos, cx),
            Some(Drag::ColorHue(t)) => self.color_drag(t, true, pos, cx),
            Some(Drag::Orbit { from, start }) => self.orbit_drag(from, start, pos, cx),
            Some(Drag::SongRange(grab)) => self.song_range_drag(grab, pos, cx),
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
            if self.pending_save.is_some() {
                self.save(cx);
            }
            cx.notify();
        }
    }

    /// Start turning the device from canvas point `n`. Targets the selected effect's keyframe,
    /// else the project's base rotation (see `set_param`).
    pub fn begin_orbit(&mut self, n: (f32, f32)) {
        self.snapshot_for_undo();
        let start = Rotation3d {
            x: self.param_value(Param::RotX),
            y: self.param_value(Param::RotY),
            z: self.param_value(Param::RotZ),
        };
        self.drag = Some(Drag::Orbit { from: n, start });
    }

    /// A drag across the whole canvas turns the device once around; up and down tip it.
    fn orbit_drag(
        &mut self,
        from: (f32, f32),
        start: Rotation3d,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = self.to_canvas_norm(pos) else {
            return;
        };
        let y = start.y + (n.0 - from.0) * 360.0;
        // Wrap so a long drag keeps turning instead of stopping at the range's end.
        let y = (y + 360.0).rem_euclid(720.0) - 360.0;
        let x = (start.x - (n.1 - from.1) * 180.0).clamp(-90.0, 90.0);
        self.set_param(Param::RotY, y.round(), cx);
        self.set_param(Param::RotX, x.round(), cx);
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
            PosTarget::ZoomFocus => {
                let Some(Sel::Zoom(i)) = self.sel else { return };
                self.edit_keyframe(i, cx, |k| k.focus = Some((fx, fy)));
            }
            PosTarget::ZoomPosition => {
                let (cw, ch) = (
                    self.project.source.width as f32,
                    self.project.source.height as f32,
                );
                // The grid picks the part of the frame to look at, so the pan runs opposite:
                // dragging toward the left edge shifts the frame right to bring that side in.
                let v = (
                    (0.5 - fx) * cw.min(1920.0) * 1.2,
                    (0.5 - fy) * ch.min(1080.0) * 1.2,
                );
                // With an effect selected, the grid pans that effect only.
                self.set_param(Param::PosX, v.0, cx);
                self.set_param(Param::PosY, v.1, cx);
            }
            PosTarget::ShadowOffset => self.edit_continuing(cx, |p| {
                p.appearance.shadow.offset = ((fx - 0.5) * 2.0, (fy - 0.5) * 2.0)
            }),
            PosTarget::CameraAnchor => {
                let a = clamp_anchor((fx, fy));
                let layer = self.camera_layer_sel();
                self.edit_continuing(cx, |p| p.camera.edit_look(layer, |l| l.anchor = a));
            }
            PosTarget::Captions => self.edit_continuing(cx, |p| {
                p.captions.style.position = clamp_anchor((fx, fy));
            }),
            PosTarget::Keys => self.edit_continuing(cx, |p| {
                p.keys.style.position = clamp_anchor((fx, fy));
            }),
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
        self.menu = None;
        self.fps_menu = false;
        if self.is_video() {
            self.export_ui = ExportUi::Settings;
            cx.notify();
        } else {
            self.export_via_panel(cx);
        }
    }

    /// Ask where to save with the system save panel, then export there.
    pub fn export_via_panel(&mut self, cx: &mut Context<Self>) {
        let video = self.is_video();
        let extensions: &[&str] = match (video, self.export_settings.format, self.image_format) {
            (true, VideoFormat::Mp4, _) => &["mp4"],
            (true, VideoFormat::Gif, _) => &["gif"],
            (false, _, ImageFormat::Png) => &["png", "jpg"],
            (false, _, ImageFormat::Jpeg) => &["jpg", "png"],
        };
        let rx = super::native::save_panel(super::native::SaveRequest {
            title: if video {
                "Export Video"
            } else {
                "Export Capture"
            },
            name: &self.export_name,
            dir: Some(&self.export_dir),
            extensions,
        });
        cx.activate(true);
        cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = rx.await else { return };
            let _ = this.update(cx, |ed, cx| {
                if !video {
                    let ext = path
                        .extension()
                        .map(|e| e.to_string_lossy().to_ascii_lowercase());
                    ed.image_format = match ext.as_deref() {
                        Some("jpg" | "jpeg") => ImageFormat::Jpeg,
                        _ => ImageFormat::Png,
                    };
                }
                if let Some(parent) = path.parent() {
                    ed.export_dir = parent.to_path_buf();
                }
                if let Some(stem) = path.file_stem() {
                    ed.export_name = stem.to_string_lossy().to_string();
                }
                ed.start_export(path, ExportTarget::File, cx);
            });
        })
        .detach();
    }

    /// Export a video to a temporary file and put that file on the clipboard.
    pub fn export_video_to_clipboard(&mut self, cx: &mut Context<Self>) {
        let ext = match self.export_settings.format {
            VideoFormat::Mp4 => "mp4",
            VideoFormat::Gif => "gif",
        };
        let safe: String = self
            .export_name
            .chars()
            .map(|c| if c == '/' || c == ':' { '-' } else { c })
            .collect();
        let dir = std::env::temp_dir().join("cue-clipboard");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.export_ui = ExportUi::Failed(format!(
                "Could not create {} for the clipboard copy: {e}. Your project is unchanged.",
                dir.display()
            ));
            cx.notify();
            return;
        }
        self.start_export(
            dir.join(format!("{safe}.{ext}")),
            ExportTarget::Clipboard,
            cx,
        );
    }

    pub fn start_export(&mut self, out: PathBuf, after: ExportTarget, cx: &mut Context<Self>) {
        let is_video = self.is_video();
        self.export_after = after;
        self.export_settings.scale = self.export_res.scale(&self.project);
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
            stage: export::Stage::Rendering,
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
        if let Some(p) = self.export_progress.lock().unwrap().take() {
            self.export_ui = ExportUi::Running {
                stage: p.stage,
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
                match self.export_after {
                    ExportTarget::File => {
                        crate::sound::play(crate::settings::SoundEvent::ExportFinished, cx);
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                        self.toast_ok(format!("Saved {name}"), cx);
                        let _ = std::process::Command::new("open")
                            .arg("-R")
                            .arg(&path)
                            .spawn();
                    }
                    ExportTarget::Clipboard => match export::copy_file_to_clipboard(&path) {
                        Ok(()) => {
                            crate::sound::play(crate::settings::SoundEvent::Copied, cx);
                            self.toast_ok("Copied to clipboard".into(), cx);
                        }
                        Err(e) => self.export_ui = ExportUi::Failed(e.to_string()),
                    },
                }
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
            self.export_target = ExportTarget::Clipboard;
            self.export_ui = ExportUi::Settings;
            cx.notify();
            return;
        }
        let renderer = self.app.renderer.clone();
        let dir = self.dir.clone();
        let snapshot = self.snapshot().clone();
        // Replacing the task cancels an older request's pasteboard write.
        self.copy_task = Some(cx.spawn(async move |this, cx| {
            let png = cx
                .background_spawn(async move {
                    export::clipboard_png(&renderer, &dir, &snapshot.project)
                })
                .await;
            let _ = this.update(cx, |ed, cx| {
                match png.and_then(|bytes| {
                    crate::clipboard::copy_png_bytes(&bytes)
                        .map_err(|e| ExportError::Clipboard(e.to_string()))
                }) {
                    Ok(()) => {
                        crate::sound::play(crate::settings::SoundEvent::Copied, cx);
                        ed.toast_ok("Copied to clipboard".into(), cx);
                    }
                    Err(e) => ed.toast(e.to_string(), cx),
                }
            });
        }));
        cx.notify();
    }
}

/// Pixel size of the preview frame: the canvas fitted into `area` (points) at `aspect`, at
/// density `q`, in even dimensions. The long side is capped at `PREVIEW_MAX_PX` by scaling both
/// sides together: the renderer fills whatever frame it is given, so clamping one side alone
/// changed the aspect and cropped the canvas on large windows.
fn preview_pixels(area: (f32, f32), aspect: f32, q: f32) -> (u32, u32) {
    const PREVIEW_MAX_PX: f32 = 4096.0;
    let (aw, ah) = area;
    let (mut w, mut h) = (aw, aw / aspect);
    if h > ah {
        h = ah;
        w = h * aspect;
    }
    let (w, h) = (w * q, h * q);
    let s = (PREVIEW_MAX_PX / w.max(h)).min(1.0);
    let w = ((w * s).round() as u32).max(160) & !1;
    let h = ((h * s).round() as u32).max(90) & !1;
    (w, h)
}

#[cfg(test)]
mod preview_size_tests {
    use super::preview_pixels;

    /// The renderer fills the requested frame, so a frame off the canvas aspect crops it.
    fn assert_aspect(size: (u32, u32), aspect: f32) {
        let got = size.0 as f32 / size.1 as f32;
        assert!(
            (got - aspect).abs() < 0.01,
            "{size:?} is {got}, want {aspect}"
        );
    }

    #[test]
    fn frame_keeps_canvas_aspect_on_a_wide_stage() {
        // Both panels folded on a large display: the fitted canvas is wider than 4096px.
        let aspect = 3024.0 / 1964.0;
        let size = preview_pixels((2400.0, 1500.0), aspect, 2.0);
        assert!(size.0 <= 4096 && size.1 <= 4096, "{size:?}");
        assert_aspect(size, aspect);
    }

    #[test]
    fn frame_keeps_canvas_aspect_on_a_tall_stage() {
        let aspect = 9.0 / 16.0;
        let size = preview_pixels((1600.0, 2600.0), aspect, 2.0);
        assert!(size.0 <= 4096 && size.1 <= 4096, "{size:?}");
        assert_aspect(size, aspect);
    }

    #[test]
    fn frame_fits_the_stage_at_retina_density() {
        assert_eq!(
            preview_pixels((960.0, 540.0), 16.0 / 9.0, 2.0),
            (1920, 1080)
        );
        assert_eq!(
            preview_pixels((960.0, 800.0), 16.0 / 9.0, 2.0),
            (1920, 1080)
        );
    }
}
