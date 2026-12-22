//! The MCP tool surface: schemas, argument parsing, and handlers.
//!
//! Every tool mirrors a control in the app. Arguments use friendly strings for enums so an
//! agent can write `"easing": "smooth"` instead of the Rust variant name, and complex shapes
//! (annotations, fills, devices) accept a compact object form documented in the tool
//! descriptions. `project_get` and `project_patch` remain the escape hatch for anything the
//! typed tools do not cover.

use super::bridge::{Bridge, JobStatus, ProjectView, TargetRequest};
use crate::export::{self, ImageFormat, VideoFormat, VideoSettings};
use crate::media;
use crate::project::*;
use crate::store;
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool};
use rmcp::schemars::{JsonSchema, schema_for};
use serde::Deserialize;
use serde::Deserializer;
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, UNIX_EPOCH};

// ---------------------------------------------------------------- schema plumbing

fn schema<T: JsonSchema>() -> Arc<JsonObject> {
    let value = serde_json::to_value(schema_for!(T)).unwrap_or(Value::Null);
    Arc::new(value.as_object().cloned().unwrap_or_default())
}

fn tool<T: JsonSchema>(name: &'static str, description: &'static str) -> Tool {
    Tool::new(name, description, schema::<T>())
}

pub fn tool_list() -> Vec<Tool> {
    vec![
        tool::<Empty>(
            "app_status",
            "Version, library root, open editors, MCP port and whether a recording is live.",
        ),
        tool::<CapturesListArgs>(
            "captures_list",
            "List capture folders in the Cue library, newest first.",
        ),
        tool::<DirOnly>(
            "capture_open",
            "Open a capture folder in the editor window.",
        ),
        tool::<DeleteArgs>(
            "capture_delete",
            "Delete a capture folder and everything in it. Requires confirm: true.",
        ),
        tool::<Empty>(
            "displays_list",
            "Connected displays with their global frames, scale and pixel size.",
        ),
        tool::<Empty>(
            "windows_list",
            "On-screen app windows that can be captured, front to back.",
        ),
        tool::<Empty>(
            "devices_list",
            "Cameras and microphones available for recording.",
        ),
        tool::<Empty>(
            "phones_list",
            "iPhones and iPads connected by cable. Pass an id as {\"kind\":\"phone\",\"id\":...} to screenshot or recording_start.",
        ),
        tool::<CaptureImport>(
            "capture_import",
            "Import an image or video file into the library as a new capture. PNG, JPEG, HEIC, WebP, TIFF, GIF, MP4, MOV, M4V, WebM or MKV.",
        ),
        tool::<DirOnly>(
            "project_get",
            "Read the full project for the active editor or a capture folder.",
        ),
        tool::<PatchArgs>(
            "project_patch",
            "Apply an RFC 7396 JSON merge patch to the project. The escape hatch for any field the typed tools do not expose.",
        ),
        tool::<AppearanceArgs>(
            "appearance_set",
            "Set background fill, padding (clamped to 0..40), blur, noise, border, shadow, aspect, browser chrome, scene shadow, crop or device mockup.",
        ),
        tool::<CursorArgs>(
            "cursor_set",
            "Set cursor visibility, style, size, rotation, click sound, ripple and motion tuning.",
        ),
        tool::<CameraArgs>(
            "camera_set",
            "Set camera visibility, layout, shape, size, anchor, border, background removal and shrink-on-zoom.",
        ),
        tool::<CameraClipAdd>(
            "camera_clip_add",
            "Add a timeline span that overrides the camera layout.",
        ),
        tool::<CameraClipUpdate>(
            "camera_clip_update",
            "Change a camera layout clip's span, layout or variant.",
        ),
        tool::<CameraClipRemove>("camera_clip_remove", "Remove a camera layout clip."),
        tool::<ZoomArgs>(
            "zoom_set",
            "Set zoom mode, static scale, position, rotation, auto-zoom scale and smoothing.",
        ),
        tool::<DirOnly>(
            "timeline_get",
            "Read the timeline: mode, source, output duration, segments, zoom blocks, camera clips and timed annotations.",
        ),
        tool::<TimelineEditArgs>(
            "timeline_edit",
            "Edit segments or timeline mode. op: set_mode | set_still_length | set_segments | trim | split | speed | hide_cursor | remove_segment.",
        ),
        tool::<DirOnly>(
            "annotations_list",
            "List annotations with their ids, rectangles, kinds and timeline spans.",
        ),
        tool::<AnnotationAdd>(
            "annotation_add",
            "Add a shape, text, pixelate, spotlight, pen or highlighter annotation.",
        ),
        tool::<AnnotationUpdate>(
            "annotation_update",
            "Change an annotation's kind, rectangle or timeline span.",
        ),
        tool::<AnnotationRemove>("annotation_remove", "Remove an annotation by id."),
        tool::<ZoomBlockAdd>(
            "zoom_block_add",
            "Add a zoom effect block. animation is global (one framing) or keyframes (glide from start to end).",
        ),
        tool::<ZoomBlockUpdate>(
            "zoom_block_update",
            "Change a zoom block's timing, easing, disabled flag, animation mode or a keyframe.",
        ),
        tool::<ZoomBlockRemove>("zoom_block_remove", "Remove a zoom effect block."),
        tool::<ZoomBlockAnimation>(
            "zoom_block_animation",
            "Switch a zoom block between global and keyframes.",
        ),
        tool::<KeyframeSet>(
            "keyframe_set",
            "Set the start or end keyframe of a zoom block: scale, focus, position, rotation and the device hinge (MacBook lid or iPhone Duo fold).",
        ),
        tool::<KeyframeSwap>(
            "keyframe_swap",
            "Play a zoom block backwards by swapping its start and end keyframes.",
        ),
        tool::<KeyframeEasing>(
            "keyframe_easing",
            "Set a zoom block's easing: smooth, linear, ease_in, ease_out, ease_in_out, spring or bouncy.",
        ),
        tool::<ZoomBlockEnabled>(
            "zoom_block_enabled",
            "Keep a zoom block on the timeline but disable it, or re-enable it.",
        ),
        tool::<StillToMotion>(
            "still_to_motion",
            "Turn a screenshot into a 5 second motion clip with a keyframed zoom and pan.",
        ),
        tool::<PreviewFrame>(
            "preview_frame",
            "Render one frame at an output time. Returns the image plus a PNG path.",
        ),
        tool::<PreviewSeek>(
            "preview_seek",
            "Move the live editor's playhead to an output time.",
        ),
        tool::<ExportImage>(
            "export_image",
            "Render a still at the project aspect and write a PNG or JPEG.",
        ),
        tool::<ExportVideo>(
            "export_video",
            "Start an MP4 or GIF export. Returns a job id for job_status.",
        ),
        tool::<JobStatusArgs>(
            "job_status",
            "Progress, output path or error for an export job.",
        ),
        tool::<JobCancelArgs>("job_cancel", "Cancel a running export job."),
        tool::<ScreenshotArgs>(
            "screenshot",
            "Capture a display, window, area or connected iPhone and create a new screenshot project.",
        ),
        tool::<WebCapture>(
            "web_capture",
            "Render a web page by URL with WebKit and create a new screenshot project.",
        ),
        tool::<TextRecognize>(
            "text_recognize",
            "Read the text in a display, window, area or iPhone screen with on-device OCR. Creates no capture.",
        ),
        tool::<RecordingStart>(
            "recording_start",
            "Start recording a display, window, area or connected iPhone and create its folder. Returns a recording id.",
        ),
        tool::<Empty>(
            "recording_status",
            "Whether a recording is live, how long it has run and where it writes.",
        ),
        tool::<RecordingStop>(
            "recording_stop",
            "Stop the live recording, import it and optionally open the editor.",
        ),
        tool::<Empty>("recording_pause", "Pause the live recording."),
        tool::<Empty>("recording_resume", "Resume a paused recording."),
        tool::<DirOnly>("undo", "Undo the last edit in the live editor."),
        tool::<DirOnly>("redo", "Redo the last undone edit in the live editor."),
    ]
}

// ---------------------------------------------------------------- argument structs

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct Empty {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DirOnly {
    #[serde(default)]
    pub dir: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteArgs {
    #[serde(default)]
    pub dir: Option<String>,
    /// Must be true. The folder and its media are removed permanently.
    #[serde(default)]
    pub confirm: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CapturesListArgs {
    /// "screenshot" or "recording"; omit for both.
    #[serde(default)]
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PatchArgs {
    #[serde(default)]
    pub dir: Option<String>,
    /// Merge patch object applied to the project JSON.
    pub patch: Value,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AppearanceArgs {
    #[serde(default)]
    pub dir: Option<String>,
    /// Background fill: "#RRGGBB", "none", {"gradient":{"from":"#..","to":"#.."}}, {"wallpaper":0}, {"image":"/path"}.
    #[serde(default)]
    pub fill: Option<Value>,
    #[serde(default)]
    pub padding: Option<f32>,
    #[serde(default)]
    pub blur: Option<f32>,
    #[serde(default)]
    pub noise: Option<f32>,
    #[serde(default)]
    pub radius: Option<f32>,
    /// Border colour as "#RRGGBB".
    #[serde(default)]
    pub border_color: Option<String>,
    #[serde(default)]
    pub border_thickness: Option<f32>,
    #[serde(default)]
    pub shadow_opacity: Option<f32>,
    #[serde(default)]
    pub shadow_blur: Option<f32>,
    /// Normalised offset, -1..1 on both axes.
    #[serde(default)]
    pub shadow_offset: Option<[f32; 2]>,
    /// Canvas aspect as [width, height].
    #[serde(default)]
    pub aspect: Option<[u32; 2]>,
    /// none, light, dark, minimal, tabs, compact, plain or slate.
    #[serde(default)]
    pub browser_chrome: Option<String>,
    #[serde(default)]
    pub browser_size: Option<f32>,
    #[serde(default)]
    pub browser_url: Option<String>,
    #[serde(default)]
    pub browser_tab: Option<String>,
    /// {"pattern":0,"opacity":50,"overlay":false}, or "none" to clear.
    #[serde(default)]
    pub scene_shadow: Option<Value>,
    /// {"x":0,"y":0,"w":1,"h":1}, or "none" to clear.
    #[serde(default)]
    pub crop: Option<Value>,
    /// iphone-18-pro-max, galaxy-s26-ultra, iphone-duo, iphone-duo-folded,
    /// macbook-pro-14-m4, macbook-pro-14-m4-closed, or "none".
    #[serde(default)]
    pub device: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CursorArgs {
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub visible: Option<bool>,
    /// pointer, circle or wedge.
    #[serde(default)]
    pub style: Option<String>,
    #[serde(default)]
    pub size: Option<f32>,
    #[serde(default)]
    pub rotate: Option<f32>,
    #[serde(default)]
    pub always_pointer: Option<bool>,
    /// mx, magic, plain or "none".
    #[serde(default)]
    pub click_sound: Option<Value>,
    /// 0..100.
    #[serde(default)]
    pub click_volume: Option<f32>,
    #[serde(default)]
    pub click_ripple: Option<bool>,
    #[serde(default)]
    pub motion_blur: Option<bool>,
    #[serde(default)]
    pub motion_blur_amount: Option<f32>,
    /// Fade the cursor out while it rests and back in when it moves.
    #[serde(default)]
    pub hide_idle: Option<bool>,
    /// {"tilt":100,"snappiness":280,"drag":28,"weight":1}.
    #[serde(default)]
    pub motion: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CameraArgs {
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub visible: Option<bool>,
    #[serde(default)]
    pub mirror: Option<bool>,
    #[serde(default)]
    pub hide_during_silence: Option<bool>,
    /// default, fullscreen, presenter, short_form or split_screen.
    #[serde(default)]
    pub layout: Option<String>,
    #[serde(default)]
    pub layout_variant: Option<u8>,
    /// Percent of the short side, or "none" to stop shrinking during zoom.
    #[serde(default)]
    pub shrink_during_zoom: Option<Value>,
    /// square, wide or tall.
    #[serde(default)]
    pub shape: Option<String>,
    #[serde(default)]
    pub roundness: Option<f32>,
    #[serde(default)]
    pub size: Option<f32>,
    #[serde(default)]
    pub padding: Option<f32>,
    /// Camera position as [across, down], each 0..1: [0,0] top-left, [1,1] bottom-right.
    #[serde(default)]
    pub anchor: Option<[f32; 2]>,
    /// {"preset":0,"thickness":4,"color":"#ffffff"}, or "none".
    #[serde(default)]
    pub border: Option<Value>,
    /// background or cutout.
    #[serde(default)]
    pub style: Option<String>,
    /// {"edge_softness":40,"edge_inset":20,"pop_out":0,"replacement":fill,"replacement_blur":0}.
    #[serde(default)]
    pub removal: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CameraClipAdd {
    #[serde(default)]
    pub dir: Option<String>,
    pub start: f64,
    pub end: f64,
    #[serde(default)]
    pub layout: Option<String>,
    #[serde(default)]
    pub variant: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CameraClipUpdate {
    #[serde(default)]
    pub dir: Option<String>,
    pub clip: usize,
    #[serde(default)]
    pub start: Option<f64>,
    #[serde(default)]
    pub end: Option<f64>,
    #[serde(default)]
    pub layout: Option<String>,
    #[serde(default)]
    pub variant: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CameraClipRemove {
    #[serde(default)]
    pub dir: Option<String>,
    pub clip: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ZoomArgs {
    #[serde(default)]
    pub dir: Option<String>,
    /// auto, manual or none.
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub scale: Option<f32>,
    /// Static focus offset in source pixels from centre, [x, y].
    #[serde(default)]
    pub position: Option<[f32; 2]>,
    #[serde(default)]
    pub rotation: Option<Value>,
    #[serde(default)]
    pub auto_scale: Option<f32>,
    #[serde(default)]
    pub smoothing: Option<f32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TimelineEditArgs {
    #[serde(default)]
    pub dir: Option<String>,
    /// set_mode | set_still_length | set_segments | trim | split | speed | hide_cursor | remove_segment.
    pub op: String,
    /// static or motion.
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub seconds: Option<f64>,
    #[serde(default)]
    pub segments: Option<Vec<SegmentArg>>,
    #[serde(default)]
    pub start: Option<f64>,
    #[serde(default)]
    pub end: Option<f64>,
    #[serde(default)]
    pub at: Option<f64>,
    #[serde(default)]
    pub segment: Option<usize>,
    #[serde(default)]
    pub speed: Option<f32>,
    #[serde(default)]
    pub hidden: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SegmentArg {
    pub start: f64,
    pub end: f64,
    #[serde(default)]
    pub speed: Option<f32>,
    #[serde(default)]
    pub hide_cursor: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnnotationAdd {
    #[serde(default)]
    pub dir: Option<String>,
    /// {"shape":"rect","color":"#ff0000","filled":false,"width":4}, {"text":"Hi","size":48,...},
    /// {"pixelate":12}, {"spotlight":60}, {"pen":{"points":[[x,y]],...}} or {"highlighter":{...}}.
    pub kind: Value,
    /// Canvas-normalised rectangle {"x":0,"y":0,"w":1,"h":1}.
    pub rect: Value,
    /// Optional output-timeline span [start, end].
    #[serde(default)]
    pub time: Option<[f64; 2]>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnnotationUpdate {
    #[serde(default)]
    pub dir: Option<String>,
    pub id: u64,
    #[serde(default)]
    pub kind: Option<Value>,
    #[serde(default)]
    pub rect: Option<Value>,
    /// [start, end], or null to clear the timeline span. Omitted leaves the span alone.
    #[serde(default, deserialize_with = "present_or_null")]
    pub time: Option<Option<Value>>,
}

/// `None` when the field is absent, `Some(None)` when it is JSON null, `Some(Some(v))` otherwise.
fn present_or_null<'de, D>(deserializer: D) -> Result<Option<Option<Value>>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Some(Option::<Value>::deserialize(deserializer)?))
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnnotationRemove {
    #[serde(default)]
    pub dir: Option<String>,
    pub id: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ZoomBlockAdd {
    #[serde(default)]
    pub dir: Option<String>,
    pub start: f64,
    #[serde(default)]
    pub end: Option<f64>,
    #[serde(default)]
    pub scale: Option<f32>,
    /// "auto", "manual", or [x, y] in source-normalised coordinates.
    #[serde(default)]
    pub focus: Option<Value>,
    #[serde(default)]
    pub position: Option<[f32; 2]>,
    #[serde(default)]
    pub rotation: Option<Value>,
    /// global or keyframes.
    #[serde(default)]
    pub animation: Option<String>,
    #[serde(default)]
    pub end_scale: Option<f32>,
    #[serde(default)]
    pub end_focus: Option<Value>,
    #[serde(default)]
    pub end_position: Option<[f32; 2]>,
    #[serde(default)]
    pub end_rotation: Option<Value>,
    /// smooth, linear, ease_in, ease_out, ease_in_out, spring or bouncy.
    #[serde(default)]
    pub easing: Option<String>,
    #[serde(default)]
    pub disabled: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ZoomBlockUpdate {
    #[serde(default)]
    pub dir: Option<String>,
    pub block: usize,
    #[serde(default)]
    pub start: Option<f64>,
    #[serde(default)]
    pub end: Option<f64>,
    #[serde(default)]
    pub scale: Option<f32>,
    #[serde(default)]
    pub focus: Option<Value>,
    #[serde(default)]
    pub position: Option<[f32; 2]>,
    #[serde(default)]
    pub rotation: Option<Value>,
    /// Which keyframe the framing fields edit: start or end. Default start.
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default)]
    pub easing: Option<String>,
    #[serde(default)]
    pub disabled: Option<bool>,
    /// global or keyframes.
    #[serde(default)]
    pub animation: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ZoomBlockRemove {
    #[serde(default)]
    pub dir: Option<String>,
    pub block: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ZoomBlockAnimation {
    #[serde(default)]
    pub dir: Option<String>,
    pub block: usize,
    /// global or keyframes.
    pub animation: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyframeSet {
    #[serde(default)]
    pub dir: Option<String>,
    pub block: usize,
    /// start or end. Default start.
    #[serde(default)]
    pub side: Option<String>,
    #[serde(default)]
    pub scale: Option<f32>,
    #[serde(default)]
    pub focus: Option<Value>,
    #[serde(default)]
    pub position: Option<[f32; 2]>,
    #[serde(default)]
    pub rotation: Option<Value>,
    /// Device hinge at this keyframe: "open", "closed" (MacBook lid shut, Duo folded) or "rest"
    /// to keep the mockup's resting state. Only the MacBook and iPhone Duo mockups have one.
    #[serde(default)]
    pub hinge: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyframeSwap {
    #[serde(default)]
    pub dir: Option<String>,
    pub block: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyframeEasing {
    #[serde(default)]
    pub dir: Option<String>,
    pub block: usize,
    /// smooth, linear, ease_in, ease_out, ease_in_out, spring or bouncy.
    pub easing: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ZoomBlockEnabled {
    #[serde(default)]
    pub dir: Option<String>,
    pub block: usize,
    pub enabled: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StillToMotion {
    #[serde(default)]
    pub dir: Option<String>,
    /// Seconds the still plays. Default 5.
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub start_scale: Option<f32>,
    #[serde(default)]
    pub end_scale: Option<f32>,
    /// "manual" or [x, y]. Auto is rejected for stills because they have no cursor track.
    #[serde(default)]
    pub focus: Option<Value>,
    #[serde(default)]
    pub easing: Option<String>,
    /// Open the editor when the project was changed on disk. Default true.
    #[serde(default)]
    pub open_editor: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreviewFrame {
    #[serde(default)]
    pub dir: Option<String>,
    /// Output-timeline seconds. Default 0.
    #[serde(default)]
    pub t: Option<f64>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreviewSeek {
    #[serde(default)]
    pub dir: Option<String>,
    pub t: f64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExportImage {
    #[serde(default)]
    pub dir: Option<String>,
    /// Multiplier on the aspect size. Default 1.
    #[serde(default)]
    pub scale: Option<f32>,
    /// png or jpeg. Default png.
    #[serde(default)]
    pub format: Option<String>,
    /// Output path. Defaults to Documents/<project name>.<ext>.
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExportVideo {
    #[serde(default)]
    pub dir: Option<String>,
    /// mp4 or gif. Default mp4.
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub fps: Option<u32>,
    #[serde(default)]
    pub scale: Option<f32>,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct JobStatusArgs {
    pub job_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct JobCancelArgs {
    pub job_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScreenshotArgs {
    /// {"kind":"display","id":1}, {"kind":"window","id":123}, {"kind":"area","display":1,"x":0,"y":0,"w":800,"h":600} or {"kind":"phone","id":"..."}. Omit for the display under the pointer.
    #[serde(default)]
    pub target: Option<TargetRequest>,
    /// Open the new capture in the editor. Default true.
    #[serde(default)]
    pub open_editor: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TextRecognize {
    /// Same shapes as screenshot's target. Omit for the display under the pointer.
    #[serde(default)]
    pub target: Option<TargetRequest>,
    /// Also copy the text to the clipboard, as the app's Text capture does. Default false.
    #[serde(default)]
    pub copy: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WebCapture {
    /// http or https URL of the page.
    pub url: String,
    /// Viewport width in points. Default 1920.
    #[serde(default)]
    pub width: Option<u32>,
    /// Viewport height in points. Default 1080. Ignored height-wise when full_page is true.
    #[serde(default)]
    pub height: Option<u32>,
    /// Capture the whole scrolling document. Default false.
    #[serde(default)]
    pub full_page: Option<bool>,
    /// Ask the page for its dark appearance. Default false.
    #[serde(default)]
    pub dark: Option<bool>,
    /// Hide chat widgets. Default false.
    #[serde(default)]
    pub hide_chat: Option<bool>,
    /// Hide cookie banners. Default false.
    #[serde(default)]
    pub hide_cookies: Option<bool>,
    /// Open the new capture in the editor. Default true.
    #[serde(default)]
    pub open_editor: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CaptureImport {
    /// Absolute path of the image or video to import. The file is copied; the original is untouched.
    pub path: String,
    /// Open the new capture in the editor. Default true.
    #[serde(default)]
    pub open_editor: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecordingStart {
    #[serde(default)]
    pub target: Option<TargetRequest>,
    /// Camera device id from devices_list.
    #[serde(default)]
    pub camera: Option<String>,
    /// Microphone device id from devices_list.
    #[serde(default)]
    pub mic: Option<String>,
    #[serde(default)]
    pub system_audio: Option<bool>,
    /// Log key presses so the editor can show them (Keys panel). Default false.
    #[serde(default)]
    pub keys: Option<bool>,
    #[serde(default)]
    pub fps: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecordingStop {
    /// Open the imported recording in the editor. Default true.
    #[serde(default)]
    pub open_editor: Option<bool>,
}

// ---------------------------------------------------------------- entry point

pub async fn call(bridge: &Bridge, name: &str, args: Value) -> Result<CallToolResult, String> {
    match name {
        "app_status" => app_status(bridge).await,
        "captures_list" => captures_list(parse(args)?).await,
        "capture_open" => capture_open(bridge, parse(args)?).await,
        "capture_delete" => capture_delete(parse(args)?).await,
        "displays_list" => json_ok(bridge.displays().await?),
        "windows_list" => json_ok(bridge.windows().await?),
        "devices_list" => devices_list().await,
        "phones_list" => phones_list().await,
        "capture_import" => capture_import(bridge, parse(args)?).await,
        "web_capture" => web_capture(bridge, parse(args)?).await,
        "text_recognize" => text_recognize(bridge, parse(args)?).await,
        "project_get" => project_get(bridge, parse(args)?).await,
        "project_patch" => project_patch(bridge, parse(args)?).await,
        "appearance_set" => appearance_set(bridge, parse(args)?).await,
        "cursor_set" => cursor_set(bridge, parse(args)?).await,
        "camera_set" => camera_set(bridge, parse(args)?).await,
        "camera_clip_add" => camera_clip_add(bridge, parse(args)?).await,
        "camera_clip_update" => camera_clip_update(bridge, parse(args)?).await,
        "camera_clip_remove" => camera_clip_remove(bridge, parse(args)?).await,
        "zoom_set" => zoom_set(bridge, parse(args)?).await,
        "timeline_get" => timeline_get(bridge, parse(args)?).await,
        "timeline_edit" => timeline_edit(bridge, parse(args)?).await,
        "annotations_list" => annotations_list(bridge, parse(args)?).await,
        "annotation_add" => annotation_add(bridge, parse(args)?).await,
        "annotation_update" => annotation_update(bridge, parse(args)?).await,
        "annotation_remove" => annotation_remove(bridge, parse(args)?).await,
        "zoom_block_add" => zoom_block_add(bridge, parse(args)?).await,
        "zoom_block_update" => zoom_block_update(bridge, parse(args)?).await,
        "zoom_block_remove" => zoom_block_remove(bridge, parse(args)?).await,
        "zoom_block_animation" => zoom_block_animation(bridge, parse(args)?).await,
        "keyframe_set" => keyframe_set(bridge, parse(args)?).await,
        "keyframe_swap" => keyframe_swap(bridge, parse(args)?).await,
        "keyframe_easing" => keyframe_easing(bridge, parse(args)?).await,
        "zoom_block_enabled" => zoom_block_enabled(bridge, parse(args)?).await,
        "still_to_motion" => still_to_motion(bridge, parse(args)?).await,
        "preview_frame" => preview_frame(bridge, parse(args)?).await,
        "preview_seek" => preview_seek(bridge, parse(args)?).await,
        "export_image" => export_image(bridge, parse(args)?).await,
        "export_video" => export_video(bridge, parse(args)?).await,
        "job_status" => job_status(bridge, parse(args)?),
        "job_cancel" => job_cancel(bridge, parse(args)?),
        "screenshot" => screenshot(bridge, parse(args)?).await,
        "recording_start" => recording_start(bridge, parse(args)?).await,
        "recording_status" => recording_status(bridge),
        "recording_stop" => recording_stop(bridge, parse(args)?).await,
        "recording_pause" => recording_pause(bridge),
        "recording_resume" => recording_resume(bridge),
        "undo" => undo(bridge, parse(args)?).await,
        "redo" => redo(bridge, parse(args)?).await,
        other => Err(format!("Unknown tool `{other}`.")),
    }
}

fn parse<T: for<'de> Deserialize<'de>>(args: Value) -> Result<T, String> {
    if args.is_null() {
        return serde_json::from_value(Value::Object(Map::new()))
            .map_err(|e| format!("Invalid arguments: {e}"));
    }
    serde_json::from_value(args).map_err(|e| format!("Invalid arguments: {e}"))
}

fn json_ok<T: serde::Serialize>(value: T) -> Result<CallToolResult, String> {
    let value = serde_json::to_value(value).map_err(|e| e.to_string())?;
    Ok(CallToolResult::structured(value))
}

fn view_ok(view: ProjectView) -> Result<CallToolResult, String> {
    json_ok(view)
}

fn dir_of(dir: Option<String>) -> Option<PathBuf> {
    dir.map(PathBuf::from)
}

async fn mutate(
    bridge: &Bridge,
    dir: Option<String>,
    f: impl FnOnce(&mut Project) -> Result<(), String> + Send + 'static,
) -> Result<ProjectView, String> {
    bridge.mutate(dir_of(dir), Box::new(f)).await
}

// ---------------------------------------------------------------- app and library

async fn app_status(bridge: &Bridge) -> Result<CallToolResult, String> {
    let status = bridge.status().await?;
    let (recording, jobs_running) = {
        let recording = bridge.recording.lock().unwrap().as_ref().map(|r| {
            json!({
                "id": r.id,
                "dir": r.dir,
                "target": r.target,
                "elapsed_secs": r.started.elapsed().as_secs_f64(),
                "paused": r.paused,
            })
        });
        let jobs_running = bridge
            .jobs
            .lock()
            .unwrap()
            .values()
            .filter(|j| j.status == JobStatus::Running)
            .count();
        (recording, jobs_running)
    };
    json_ok(json!({
        "pid": status.pid,
        "version": status.version,
        "port": status.port,
        "library_root": status.library_root,
        "editor_count": status.editor_count,
        "active_editor": status.active_editor,
        "recording": recording,
        "jobs_running": jobs_running,
    }))
}

async fn captures_list(args: CapturesListArgs) -> Result<CallToolResult, String> {
    let kind = match args.kind.as_deref() {
        None => None,
        Some(s) => Some(parse_source_kind(s)?),
    };
    let rows = tokio::task::spawn_blocking(move || {
        store::list()
            .into_iter()
            .filter(|c| kind.is_none_or(|k| c.kind == k))
            .map(|c| {
                json!({
                    "dir": c.dir,
                    "name": c.name,
                    "kind": match c.kind { SourceKind::Screenshot => "screenshot", SourceKind::Recording => "recording" },
                    "created_secs": c.created.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
                    "duration": c.duration,
                })
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| e.to_string())?;
    json_ok(json!({ "captures": rows, "root": store::root() }))
}

async fn capture_open(bridge: &Bridge, args: DirOnly) -> Result<CallToolResult, String> {
    let dir = required_dir(args.dir)?;
    bridge.open_editor(dir.clone()).await?;
    json_ok(json!({ "ok": true, "dir": dir }))
}

async fn capture_delete(args: DeleteArgs) -> Result<CallToolResult, String> {
    if args.confirm != Some(true) {
        return Err(
            "capture_delete removes the folder permanently. Pass confirm: true to proceed."
                .to_string(),
        );
    }
    let dir = required_dir(args.dir)?;
    tokio::task::spawn_blocking(move || store::delete(&dir))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Could not delete the capture: {e}"))?;
    json_ok(json!({ "ok": true }))
}

async fn devices_list() -> Result<CallToolResult, String> {
    let devices = tokio::task::spawn_blocking(media::list_devices)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    json_ok(json!({
        "cameras": devices.cameras.iter().map(|d| json!({"id": d.id, "name": d.name})).collect::<Vec<_>>(),
        "mics": devices.mics.iter().map(|d| json!({"id": d.id, "name": d.name})).collect::<Vec<_>>(),
    }))
}

async fn phones_list() -> Result<CallToolResult, String> {
    let phones = tokio::task::spawn_blocking(crate::phone::connected)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    json_ok(json!({
        "phones": phones.iter().map(|d| json!({"id": d.id, "name": d.name})).collect::<Vec<_>>(),
    }))
}

async fn capture_import(bridge: &Bridge, args: CaptureImport) -> Result<CallToolResult, String> {
    let path = PathBuf::from(&args.path);
    if !path.is_file() {
        return Err(format!(
            "No file at {}. Pass an absolute path to an existing image or video.",
            path.display()
        ));
    }
    let dir = tokio::task::spawn_blocking(move || crate::upload::Upload::import(&path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    if args.open_editor.unwrap_or(true) {
        bridge.open_editor(dir.clone()).await?;
    }
    json_ok(json!({ "ok": true, "dir": dir }))
}

// ---------------------------------------------------------------- project

async fn project_get(bridge: &Bridge, args: DirOnly) -> Result<CallToolResult, String> {
    view_ok(bridge.read(dir_of(args.dir)).await?)
}

async fn project_patch(bridge: &Bridge, args: PatchArgs) -> Result<CallToolResult, String> {
    let patch = args.patch;
    let view = mutate(bridge, args.dir, move |p| {
        let mut current = serde_json::to_value(&*p).map_err(|e| e.to_string())?;
        merge_patch(&mut current, patch);
        let next: Project = serde_json::from_value(current)
            .map_err(|e| format!("The patch produced an invalid project: {e}"))?;
        *p = next;
        Ok(())
    })
    .await?;
    view_ok(view)
}

fn merge_patch(target: &mut Value, patch: Value) {
    match patch {
        Value::Object(patch) => {
            if !target.is_object() {
                *target = Value::Object(Map::new());
            }
            let target = target.as_object_mut().expect("just ensured object");
            for (key, value) in patch {
                if value.is_null() {
                    target.remove(&key);
                } else {
                    merge_patch(target.entry(key).or_insert(Value::Null), value);
                }
            }
        }
        other => *target = other,
    }
}

// ---------------------------------------------------------------- appearance

async fn appearance_set(bridge: &Bridge, args: AppearanceArgs) -> Result<CallToolResult, String> {
    let fill = args.fill.as_ref().map(parse_fill).transpose()?;
    let border_color = args.border_color.as_deref().map(parse_rgb).transpose()?;
    let browser_chrome = args
        .browser_chrome
        .as_deref()
        .map(parse_browser_chrome)
        .transpose()?;
    let scene_shadow = args
        .scene_shadow
        .as_ref()
        .map(parse_scene_shadow)
        .transpose()?;
    let crop = args.crop.as_ref().map(parse_crop).transpose()?;
    let device = args.device.as_ref().map(parse_device).transpose()?;
    let view = mutate(bridge, args.dir, move |p| {
        let a = &mut p.appearance;
        if let Some(fill) = fill {
            a.background.fill = fill;
        }
        if let Some(v) = args.padding {
            a.background.padding = v;
        }
        if let Some(v) = args.blur {
            a.background.blur = v;
        }
        if let Some(v) = args.noise {
            a.background.noise = v;
        }
        if let Some(v) = args.radius {
            a.border.radius = v;
        }
        if let Some(c) = border_color {
            a.border.color = c;
        }
        if let Some(v) = args.border_thickness {
            a.border.thickness = v;
        }
        if let Some(v) = args.shadow_opacity {
            a.shadow.opacity = v;
        }
        if let Some(v) = args.shadow_blur {
            a.shadow.blur = v;
        }
        if let Some(v) = args.shadow_offset {
            a.shadow.offset = (v[0], v[1]);
        }
        if let Some(v) = args.aspect {
            a.aspect = AspectRatio { w: v[0], h: v[1] };
        }
        if let Some(v) = browser_chrome {
            a.browser.chrome = v;
        }
        if let Some(v) = args.browser_size {
            a.browser.size = v;
        }
        if let Some(v) = args.browser_url {
            a.browser.url = v;
        }
        if let Some(v) = args.browser_tab {
            a.browser.tab = v;
        }
        if let Some(v) = scene_shadow {
            a.scene_shadow = v;
        }
        if let Some(v) = crop {
            a.crop = v;
        }
        if let Some(v) = device {
            a.device = v;
        }
        Ok(())
    })
    .await?;
    view_ok(view)
}

// ---------------------------------------------------------------- cursor

async fn cursor_set(bridge: &Bridge, args: CursorArgs) -> Result<CallToolResult, String> {
    let style = args.style.as_deref().map(parse_cursor_shape).transpose()?;
    let click_sound = args
        .click_sound
        .as_ref()
        .map(parse_click_sound)
        .transpose()?;
    let motion = args.motion.as_ref().map(parse_cursor_motion).transpose()?;
    let view = mutate(bridge, args.dir, move |p| {
        let c = &mut p.cursor;
        if let Some(v) = args.visible {
            c.visible = v;
        }
        if let Some(v) = style {
            c.style = v;
        }
        if let Some(v) = args.size {
            c.size = v;
        }
        if let Some(v) = args.rotate {
            c.rotate = v;
        }
        if let Some(v) = args.always_pointer {
            c.always_pointer = v;
        }
        if let Some(sound) = click_sound {
            c.click_sound = sound.map(|kind| (kind, args.click_volume.unwrap_or(60.0)));
        } else if let Some(v) = args.click_volume {
            if let Some((kind, _)) = c.click_sound {
                c.click_sound = Some((kind, v));
            }
        }
        if let Some(v) = args.click_ripple {
            c.click_ripple = v;
        }
        if let Some(v) = args.motion_blur {
            c.motion_blur = v;
        }
        if let Some(v) = args.motion_blur_amount {
            c.motion_blur_amount = v;
        }
        if let Some(v) = args.hide_idle {
            c.hide_idle = v;
        }
        if let Some(m) = motion {
            c.motion = m;
        }
        Ok(())
    })
    .await?;
    view_ok(view)
}

// ---------------------------------------------------------------- camera

async fn camera_set(bridge: &Bridge, args: CameraArgs) -> Result<CallToolResult, String> {
    let layout = args
        .layout
        .as_deref()
        .map(parse_camera_layout)
        .transpose()?;
    let shape = args.shape.as_deref().map(parse_camera_shape).transpose()?;
    let style = args.style.as_deref().map(parse_camera_style).transpose()?;
    let shrink = args
        .shrink_during_zoom
        .as_ref()
        .map(parse_optional_f32)
        .transpose()?;
    let border = args.border.as_ref().map(parse_camera_border).transpose()?;
    let removal = args.removal.as_ref().map(parse_removal).transpose()?;
    let view = mutate(bridge, args.dir, move |p| {
        let c = &mut p.camera;
        if let Some(v) = args.visible {
            c.visible = v;
        }
        if let Some(v) = args.mirror {
            c.mirror = v;
        }
        if let Some(v) = args.hide_during_silence {
            c.hide_during_silence = v;
        }
        if let Some(v) = layout {
            c.layout = v;
        }
        if let Some(v) = args.layout_variant {
            c.layout_variant = v;
        }
        if let Some(v) = shrink {
            c.shrink_during_zoom = v;
        }
        if let Some(v) = shape {
            c.shape = v;
        }
        if let Some(v) = args.roundness {
            c.roundness = v;
        }
        if let Some(v) = args.size {
            c.size = v;
        }
        if let Some(v) = args.padding {
            c.padding = v;
        }
        if let Some(v) = args.anchor {
            c.anchor = crate::project::clamp_anchor((v[0], v[1]));
        }
        if let Some(v) = border {
            c.border = v;
        }
        if let Some(v) = style {
            c.style = v;
        }
        if let Some(v) = removal {
            c.removal = v;
        }
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn camera_clip_add(bridge: &Bridge, args: CameraClipAdd) -> Result<CallToolResult, String> {
    let layout = args
        .layout
        .as_deref()
        .map(parse_camera_layout)
        .transpose()?
        .unwrap_or(CameraLayout::Default);
    let view = mutate(bridge, args.dir, move |p| {
        p.camera.clips.push(CameraClip {
            start: args.start,
            end: args.end,
            layout,
            variant: args.variant.unwrap_or(0),
            look: None,
        });
        p.camera.clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn camera_clip_update(
    bridge: &Bridge,
    args: CameraClipUpdate,
) -> Result<CallToolResult, String> {
    let layout = args
        .layout
        .as_deref()
        .map(parse_camera_layout)
        .transpose()?;
    let view = mutate(bridge, args.dir, move |p| {
        let count = p.camera.clips.len();
        let clip = p.camera.clips.get_mut(args.clip).ok_or_else(|| {
            format!(
                "No camera clip at index {}. The project has {count}.",
                args.clip
            )
        })?;
        if let Some(v) = args.start {
            clip.start = v;
        }
        if let Some(v) = args.end {
            clip.end = v;
        }
        if let Some(v) = layout {
            clip.layout = v;
        }
        if let Some(v) = args.variant {
            clip.variant = v;
        }
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn camera_clip_remove(
    bridge: &Bridge,
    args: CameraClipRemove,
) -> Result<CallToolResult, String> {
    let view = mutate(bridge, args.dir, move |p| {
        if args.clip >= p.camera.clips.len() {
            return Err(format!(
                "No camera clip at index {}. The project has {}.",
                args.clip,
                p.camera.clips.len()
            ));
        }
        p.camera.clips.remove(args.clip);
        Ok(())
    })
    .await?;
    view_ok(view)
}

// ---------------------------------------------------------------- zoom

async fn zoom_set(bridge: &Bridge, args: ZoomArgs) -> Result<CallToolResult, String> {
    let mode = args.mode.as_deref().map(parse_zoom_mode).transpose()?;
    let rotation = args.rotation.as_ref().map(parse_rotation).transpose()?;
    let view = mutate(bridge, args.dir, move |p| {
        let z = &mut p.zoom;
        if let Some(v) = mode {
            z.mode = v;
        }
        if let Some(v) = args.scale {
            z.scale = v;
        }
        if let Some(v) = args.position {
            z.position = (v[0], v[1]);
        }
        if let Some(v) = rotation {
            z.rotation = v;
        }
        if let Some(v) = args.auto_scale {
            z.auto_scale = v;
        }
        if let Some(v) = args.smoothing {
            z.smoothing = v;
        }
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn timeline_get(bridge: &Bridge, args: DirOnly) -> Result<CallToolResult, String> {
    let view = bridge.read(dir_of(args.dir)).await?;
    let p = &view.project;
    json_ok(json!({
        "dir": view.dir,
        "live": view.live,
        "mode": match p.mode { Mode::Static => "static", Mode::Motion => "motion" },
        "source": p.source,
        "out_duration": p.out_duration(),
        "segments": p.segments,
        "zoom_blocks": p.zoom.blocks,
        "camera_clips": p.camera.clips,
        "annotations": p.annotations.iter().filter(|a| a.time.is_some()).collect::<Vec<_>>(),
    }))
}

async fn timeline_edit(bridge: &Bridge, args: TimelineEditArgs) -> Result<CallToolResult, String> {
    let op = args.op.to_ascii_lowercase();
    let mode = args.mode.as_deref().map(parse_mode).transpose()?;
    let segments = args.segments.map(|rows| {
        rows.into_iter()
            .map(|s| Segment {
                start: s.start,
                end: s.end,
                speed: s.speed.unwrap_or(1.0),
                hide_cursor: s.hide_cursor.unwrap_or(false),
            })
            .collect::<Vec<_>>()
    });
    let view = mutate(bridge, args.dir, move |p| {
        match op.as_str() {
            "set_mode" => {
                p.mode = mode.ok_or("set_mode needs `mode` (static or motion).")?;
                p.ensure_still_timeline();
            }
            "set_still_length" | "still_length" => {
                let seconds = args.seconds.ok_or("set_still_length needs `seconds`.")?;
                p.set_still_length(seconds);
            }
            "set_segments" => {
                p.segments = segments.ok_or("set_segments needs `segments`.")?;
            }
            "trim" => {
                let start = args.start.ok_or("trim needs `start`.")?;
                let end = args.end.ok_or("trim needs `end`.")?;
                p.segments = vec![Segment {
                    start,
                    end,
                    speed: 1.0,
                    hide_cursor: false,
                }];
            }
            "split" => {
                let at = args.at.ok_or("split needs `at`.")?;
                let idx = p
                    .segments
                    .iter()
                    .position(|s| at > s.start && at < s.end)
                    .ok_or_else(|| format!("No segment contains source time {at}."))?;
                let original = p.segments[idx];
                p.segments[idx].end = at;
                p.segments.insert(
                    idx + 1,
                    Segment {
                        start: at,
                        end: original.end,
                        speed: original.speed,
                        hide_cursor: original.hide_cursor,
                    },
                );
            }
            "speed" => {
                let idx = args.segment.ok_or("speed needs `segment`.")?;
                let speed = args.speed.ok_or("speed needs `speed`.")?;
                let count = p.segments.len();
                let s = p.segments.get_mut(idx).ok_or_else(|| {
                    format!("No segment at index {idx}. The timeline has {count}.")
                })?;
                s.speed = speed;
            }
            "hide_cursor" => {
                let idx = args.segment.ok_or("hide_cursor needs `segment`.")?;
                let hidden = args.hidden.ok_or("hide_cursor needs `hidden`.")?;
                let count = p.segments.len();
                let s = p.segments.get_mut(idx).ok_or_else(|| {
                    format!("No segment at index {idx}. The timeline has {count}.")
                })?;
                s.hide_cursor = hidden;
            }
            "remove_segment" => {
                let idx = args.segment.ok_or("remove_segment needs `segment`.")?;
                if idx >= p.segments.len() {
                    return Err(format!(
                        "No segment at index {idx}. The timeline has {}.",
                        p.segments.len()
                    ));
                }
                p.segments.remove(idx);
            }
            other => return Err(format!("Unknown timeline op `{other}`.")),
        }
        Ok(())
    })
    .await?;
    view_ok(view)
}

// ---------------------------------------------------------------- annotations

async fn annotations_list(bridge: &Bridge, args: DirOnly) -> Result<CallToolResult, String> {
    let view = bridge.read(dir_of(args.dir)).await?;
    json_ok(json!({ "dir": view.dir, "live": view.live, "annotations": view.project.annotations }))
}

async fn annotation_add(bridge: &Bridge, args: AnnotationAdd) -> Result<CallToolResult, String> {
    let kind = parse_annotation_kind(&args.kind)?;
    let rect = parse_nrect(&args.rect)?;
    let time = args.time.map(|t| (t[0], t[1]));
    let view = mutate(bridge, args.dir, move |p| {
        let id = p.fresh_id();
        p.annotations.push(Annotation {
            id,
            rect,
            kind,
            time,
        });
        Ok(())
    })
    .await?;
    let id = view.project.annotations.last().map(|a| a.id).unwrap_or(0);
    json_ok(json!({ "ok": true, "id": id, "dir": view.dir, "live": view.live }))
}

async fn annotation_update(
    bridge: &Bridge,
    args: AnnotationUpdate,
) -> Result<CallToolResult, String> {
    let kind = args.kind.as_ref().map(parse_annotation_kind).transpose()?;
    let rect = args.rect.as_ref().map(parse_nrect).transpose()?;
    // Outer None: field omitted. Inner None: JSON null, which clears the span.
    let time = match args.time {
        None => None,
        Some(None) => Some(None),
        Some(Some(v)) => Some(parse_time(&v)?),
    };
    let view = mutate(bridge, args.dir, move |p| {
        let a = p
            .annotations
            .iter_mut()
            .find(|a| a.id == args.id)
            .ok_or_else(|| format!("No annotation with id {}.", args.id))?;
        if let Some(v) = kind {
            a.kind = v;
        }
        if let Some(v) = rect {
            a.rect = v;
        }
        if let Some(v) = time {
            a.time = v;
        }
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn annotation_remove(
    bridge: &Bridge,
    args: AnnotationRemove,
) -> Result<CallToolResult, String> {
    let view = mutate(bridge, args.dir, move |p| {
        let before = p.annotations.len();
        p.annotations.retain(|a| a.id != args.id);
        if p.annotations.len() == before {
            return Err(format!("No annotation with id {}.", args.id));
        }
        Ok(())
    })
    .await?;
    view_ok(view)
}

// ---------------------------------------------------------------- keyframes and effects

async fn zoom_block_add(bridge: &Bridge, args: ZoomBlockAdd) -> Result<CallToolResult, String> {
    // Outer Some means the caller passed focus; inner None means "auto".
    let focus = args.focus.as_ref().map(parse_focus).transpose()?;
    let rotation = args
        .rotation
        .as_ref()
        .map(parse_rotation)
        .transpose()?
        .unwrap_or_default();
    let end_focus = args.end_focus.as_ref().map(parse_focus).transpose()?;
    let end_rotation = args
        .end_rotation
        .as_ref()
        .map(parse_rotation)
        .transpose()?
        .unwrap_or_default();
    let easing = args
        .easing
        .as_deref()
        .map(parse_easing)
        .transpose()?
        .unwrap_or_default();
    let keyframed = match args.animation.as_deref() {
        None => false,
        Some(v) => parse_animation(v)?,
    };
    let start = args.start;
    let scale = args.scale.unwrap_or(1.6);
    let start_focus = focus.flatten();
    let end_focus = end_focus.flatten().or(start_focus);
    let position = args.position.map(|p| (p[0], p[1])).unwrap_or((0.0, 0.0));
    let end_position = args.end_position.map(|p| (p[0], p[1])).unwrap_or(position);
    let block_index = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let block_index_slot = block_index.clone();
    let view = mutate(bridge, args.dir, move |p| {
        let duration = p.out_duration();
        let end = args
            .end
            .unwrap_or_else(|| (start + 2.0).min(duration.max(start + 0.1)));
        let to = keyframed.then(|| Keyframe {
            scale: args.end_scale.unwrap_or(scale),
            focus: end_focus,
            position: end_position,
            rotation: end_rotation,
            fold: None,
            lid: None,
        });
        let new_id = p.zoom.blocks.len();
        p.zoom.blocks.push(ZoomBlock {
            start,
            end,
            scale,
            focus: start_focus,
            disabled: args.disabled.unwrap_or(false),
            position,
            rotation,
            easing,
            fold: None,
            lid: None,
            to,
        });
        // Stable by original index so a shared start time does not hide the block just inserted.
        let mut order: Vec<usize> = (0..p.zoom.blocks.len()).collect();
        order.sort_by(|&a, &b| {
            p.zoom.blocks[a]
                .start
                .total_cmp(&p.zoom.blocks[b].start)
                .then(a.cmp(&b))
        });
        let index = order.iter().position(|&i| i == new_id).unwrap_or(0);
        p.zoom.blocks = order.iter().map(|&i| p.zoom.blocks[i]).collect();
        block_index_slot.store(index, Ordering::Relaxed);
        Ok(())
    })
    .await?;
    json_ok(
        json!({ "ok": true, "block": block_index.load(Ordering::Relaxed), "dir": view.dir, "live": view.live }),
    )
}

async fn zoom_block_update(
    bridge: &Bridge,
    args: ZoomBlockUpdate,
) -> Result<CallToolResult, String> {
    // Outer Some means the caller passed focus; inner None means "auto".
    let focus = args.focus.as_ref().map(parse_focus).transpose()?;
    let rotation = args.rotation.as_ref().map(parse_rotation).transpose()?;
    let easing = args.easing.as_deref().map(parse_easing).transpose()?;
    let animation = args.animation.as_deref().map(parse_animation).transpose()?;
    let side = args
        .side
        .as_deref()
        .map(parse_side)
        .transpose()?
        .unwrap_or(KeyframeSide::Start);
    let view = mutate(bridge, args.dir, move |p| {
        let b = block_mut(p, args.block)?;
        if let Some(v) = args.start {
            b.start = v;
        }
        if let Some(v) = args.end {
            b.end = v;
        }
        if let Some(v) = easing {
            b.easing = v;
        }
        if let Some(v) = args.disabled {
            b.disabled = v;
        }
        if let Some(on) = animation {
            b.to = on.then(|| b.to.unwrap_or_else(|| b.start_keyframe()));
        }
        if args.scale.is_some() || focus.is_some() || args.position.is_some() || rotation.is_some()
        {
            b.edit_keyframe(side, |k| {
                if let Some(v) = args.scale {
                    k.scale = v;
                }
                if let Some(v) = focus {
                    k.focus = v;
                }
                if let Some(v) = args.position {
                    k.position = (v[0], v[1]);
                }
                if let Some(v) = rotation {
                    k.rotation = v;
                }
            });
        }
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn zoom_block_remove(
    bridge: &Bridge,
    args: ZoomBlockRemove,
) -> Result<CallToolResult, String> {
    let view = mutate(bridge, args.dir, move |p| {
        if args.block >= p.zoom.blocks.len() {
            return Err(format!(
                "No zoom block at index {}. The project has {}.",
                args.block,
                p.zoom.blocks.len()
            ));
        }
        p.zoom.blocks.remove(args.block);
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn zoom_block_animation(
    bridge: &Bridge,
    args: ZoomBlockAnimation,
) -> Result<CallToolResult, String> {
    let keyframed = parse_animation(&args.animation)?;
    let view = mutate(bridge, args.dir, move |p| {
        let b = block_mut(p, args.block)?;
        b.to = keyframed.then(|| b.to.unwrap_or_else(|| b.start_keyframe()));
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn keyframe_set(bridge: &Bridge, args: KeyframeSet) -> Result<CallToolResult, String> {
    let side = args
        .side
        .as_deref()
        .map(parse_side)
        .transpose()?
        .unwrap_or(KeyframeSide::Start);
    // Outer Some means the caller passed focus; inner None means "auto".
    let focus = args.focus.as_ref().map(parse_focus).transpose()?;
    let rotation = args.rotation.as_ref().map(parse_rotation).transpose()?;
    let hinge = args.hinge.as_deref().map(parse_hinge).transpose()?;
    let view = mutate(bridge, args.dir, move |p| {
        let b = block_mut(p, args.block)?;
        b.edit_keyframe(side, |k| {
            // The device decides which applies, so both follow and a device swap keeps the intent.
            if let Some((fold, lid)) = hinge {
                k.fold = fold;
                k.lid = lid;
            }
            if let Some(v) = args.scale {
                k.scale = v;
            }
            if let Some(v) = focus {
                k.focus = v;
            }
            if let Some(v) = args.position {
                k.position = (v[0], v[1]);
            }
            if let Some(v) = rotation {
                k.rotation = v;
            }
        });
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn keyframe_swap(bridge: &Bridge, args: KeyframeSwap) -> Result<CallToolResult, String> {
    let view = mutate(bridge, args.dir, move |p| {
        let b = block_mut(p, args.block)?;
        b.swap_keyframes();
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn keyframe_easing(bridge: &Bridge, args: KeyframeEasing) -> Result<CallToolResult, String> {
    let easing = parse_easing(&args.easing)?;
    let view = mutate(bridge, args.dir, move |p| {
        let b = block_mut(p, args.block)?;
        b.easing = easing;
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn zoom_block_enabled(
    bridge: &Bridge,
    args: ZoomBlockEnabled,
) -> Result<CallToolResult, String> {
    let view = mutate(bridge, args.dir, move |p| {
        let b = block_mut(p, args.block)?;
        b.disabled = !args.enabled;
        Ok(())
    })
    .await?;
    view_ok(view)
}

async fn still_to_motion(bridge: &Bridge, args: StillToMotion) -> Result<CallToolResult, String> {
    let focus = match args.focus.as_ref() {
        None => Some((0.5, 0.5)),
        Some(value) => match parse_focus(value)? {
            Some(f) => Some(f),
            None => {
                return Err(
                    "Auto focus needs a cursor track, and a screenshot has none. Pass \"manual\" or [x, y]."
                        .to_string(),
                );
            }
        },
    };
    let duration = args
        .duration
        .unwrap_or(Project::STILL_MOTION_SECS)
        .clamp(1.0, 30.0);
    let start_scale = args.start_scale.unwrap_or(1.0);
    let end_scale = args.end_scale.unwrap_or(1.12);
    let easing = args
        .easing
        .as_deref()
        .map(parse_easing)
        .transpose()?
        .unwrap_or(Easing::Smooth);
    let view = mutate(bridge, args.dir, move |p| {
        if p.source.kind != SourceKind::Screenshot {
            return Err(
                "still_to_motion only works on screenshots. Recordings already play on a timeline."
                    .to_string(),
            );
        }
        p.mode = Mode::Motion;
        p.ensure_still_timeline();
        p.set_still_length(duration);
        p.zoom.mode = ZoomMode::Manual;
        p.zoom.blocks = vec![ZoomBlock {
            start: 0.0,
            end: duration,
            scale: start_scale,
            focus,
            disabled: false,
            position: (0.0, 0.0),
            rotation: Rotation3d::ZERO,
            easing,
            fold: None,
            lid: None,
            to: Some(Keyframe {
                scale: end_scale,
                focus,
                position: (0.0, 0.0),
                rotation: Rotation3d::ZERO,
                fold: None,
                lid: None,
            }),
        }];
        Ok(())
    })
    .await?;
    let dir = view.dir.clone();
    if args.open_editor.unwrap_or(true) && !view.live {
        bridge.open_editor(dir.clone()).await?;
    }
    view_ok(view)
}

// ---------------------------------------------------------------- preview and export

async fn preview_frame(bridge: &Bridge, args: PreviewFrame) -> Result<CallToolResult, String> {
    let view = bridge.read(dir_of(args.dir)).await?;
    let dir = view.dir.clone();
    let project = view.project.clone();
    let t = args
        .t
        .unwrap_or(0.0)
        .clamp(0.0, project.out_duration().max(0.0));
    let (mut w, mut h) = default_preview_size(&project);
    if let Some(v) = args.width {
        w = v;
    }
    if let Some(v) = args.height {
        h = v;
    }
    let (w, h) = (even(w.max(16).min(4096)), even(h.max(16).min(4096)));
    let renderer = bridge.renderer.clone();
    let frame = tokio::task::spawn_blocking(move || {
        crate::preview::render_frame(&renderer, &dir, &project, t, (w, h))
    })
    .await
    .map_err(|e| e.to_string())??;
    let png = bgra_to_png(&frame.bgra, frame.w, frame.h)?;
    let path = write_preview_png(&png)?;
    let value = json!({
        "path": path,
        "width": frame.w,
        "height": frame.h,
        "t": t,
        "dir": view.dir,
        "live": view.live,
    });
    let mut content = vec![
        ContentBlock::text(serde_json::to_string_pretty(&value).unwrap_or_default()),
        ContentBlock::image(
            {
                use base64::Engine;
                base64::engine::general_purpose::STANDARD.encode(&png)
            },
            "image/png",
        ),
    ];
    let mut result = CallToolResult::success(std::mem::take(&mut content));
    result.structured_content = Some(value);
    Ok(result)
}

async fn preview_seek(bridge: &Bridge, args: PreviewSeek) -> Result<CallToolResult, String> {
    bridge.seek(dir_of(args.dir), args.t).await?;
    json_ok(json!({ "ok": true, "t": args.t }))
}

async fn export_image(bridge: &Bridge, args: ExportImage) -> Result<CallToolResult, String> {
    let view = bridge.read(dir_of(args.dir)).await?;
    let format = match args.format.as_deref() {
        None => ImageFormat::Png,
        Some(s) => match s.to_ascii_lowercase().as_str() {
            "png" => ImageFormat::Png,
            "jpeg" | "jpg" => ImageFormat::Jpeg,
            other => return Err(format!("Unknown image format `{other}`. Use png or jpeg.")),
        },
    };
    let ext = if format == ImageFormat::Png {
        "png"
    } else {
        "jpg"
    };
    let out = args
        .path
        .map(PathBuf::from)
        .unwrap_or_else(|| export::default_export_path(&view.project, ext));
    let scale = args.scale.unwrap_or(1.0).clamp(1.0, 4.0);
    let renderer = bridge.renderer.clone();
    let dir = view.dir.clone();
    let project = view.project.clone();
    let out2 = out.clone();
    tokio::task::spawn_blocking(move || {
        export::export_image(&renderer, &dir, &project, scale, format, &out2)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    json_ok(json!({ "ok": true, "path": out, "dir": view.dir, "live": view.live }))
}

async fn export_video(bridge: &Bridge, args: ExportVideo) -> Result<CallToolResult, String> {
    let view = bridge.read(dir_of(args.dir)).await?;
    let format = match args.format.as_deref() {
        None => VideoFormat::Mp4,
        Some(s) => match s.to_ascii_lowercase().as_str() {
            "mp4" => VideoFormat::Mp4,
            "gif" => VideoFormat::Gif,
            other => return Err(format!("Unknown video format `{other}`. Use mp4 or gif.")),
        },
    };
    let settings = VideoSettings {
        format,
        fps: args.fps.unwrap_or(60).clamp(1, 240),
        scale: args.scale.unwrap_or(1.0).clamp(1.0, 4.0),
    };
    let ext = if format == VideoFormat::Mp4 {
        "mp4"
    } else {
        "gif"
    };
    let out = args
        .path
        .map(PathBuf::from)
        .unwrap_or_else(|| export::default_export_path(&view.project, ext));
    let (job_id, cancel) = bridge.add_job();
    let renderer = bridge.renderer.clone();
    let dir = view.dir.clone();
    let project = view.project.clone();
    let worker = bridge.clone();
    let id = job_id.clone();
    let out2 = out.clone();
    std::thread::spawn(move || {
        let mut last = Instant::now() - Duration::from_secs(1);
        let result = export::export_video(
            &renderer,
            &dir,
            &project,
            &settings,
            &out2,
            &cancel,
            &mut |p| {
                if last.elapsed() >= Duration::from_millis(200) {
                    worker.job_progress(&id, p.done, p.total, p.remaining_secs);
                    last = Instant::now();
                }
            },
        );
        worker.finish_job(&id, result.map(|_| out2).map_err(|e| e.to_string()));
    });
    json_ok(
        json!({ "ok": true, "job_id": job_id, "path": out, "dir": view.dir, "live": view.live }),
    )
}

fn job_status(bridge: &Bridge, args: JobStatusArgs) -> Result<CallToolResult, String> {
    let jobs = bridge.jobs.lock().unwrap();
    let job = jobs
        .get(&args.job_id)
        .ok_or_else(|| format!("No export job with id {}.", args.job_id))?;
    json_ok(json!({
        "job_id": args.job_id,
        "status": job.status,
        "progress": job.progress,
        "output": job.output,
        "error": job.error,
    }))
}

fn job_cancel(bridge: &Bridge, args: JobCancelArgs) -> Result<CallToolResult, String> {
    if !bridge.cancel_job(&args.job_id) {
        return Err(format!("No export job with id {}.", args.job_id));
    }
    json_ok(json!({ "ok": true, "job_id": args.job_id, "status": "cancelling" }))
}

// ---------------------------------------------------------------- capture

async fn screenshot(bridge: &Bridge, args: ScreenshotArgs) -> Result<CallToolResult, String> {
    let target = match args.target {
        Some(t) => bridge.resolve_target(t).await?,
        None => {
            bridge
                .resolve_target(TargetRequest::Display { id: None })
                .await?
        }
    };
    let framing = target.framing();
    let spec = target.spec();
    let (dir, width, height) = tokio::task::spawn_blocking(move || {
        let dir = store::new_capture_dir(SourceKind::Screenshot)
            .map_err(|e| format!("Could not create the capture folder: {e}"))?;
        let (w, h) =
            media::screenshot(&target, &store::screenshot_file(&dir)).map_err(|e| e.to_string())?;
        store::import_screenshot(&dir, w, h, framing)
            .map_err(|e| format!("Could not save the screenshot project: {e}"))?;
        Ok::<_, String>((dir, w, h))
    })
    .await
    .map_err(|e| e.to_string())??;
    if args.open_editor.unwrap_or(true) {
        bridge.open_editor(dir.clone()).await?;
    }
    json_ok(json!({
        "ok": true,
        "dir": dir,
        "width": width,
        "height": height,
        "target": spec,
    }))
}

async fn web_capture(bridge: &Bridge, args: WebCapture) -> Result<CallToolResult, String> {
    let url = args.url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(format!(
            "`{url}` is not an http or https URL. Pass the full address, e.g. https://example.com."
        ));
    }
    let opt = media::WebOptions {
        width: args.width.unwrap_or(1920).max(1),
        height: args.height.unwrap_or(1080).max(1),
        full_page: args.full_page.unwrap_or(false),
        dark: args.dark.unwrap_or(false),
        hide_chat: args.hide_chat.unwrap_or(false),
        hide_cookies: args.hide_cookies.unwrap_or(false),
    };
    let (dir, width, height) = tokio::task::spawn_blocking(move || {
        let dir = store::new_capture_dir(SourceKind::Screenshot)
            .map_err(|e| format!("Could not create the capture folder: {e}"))?;
        let (w, h) =
            media::webshot(&url, &store::screenshot_file(&dir), &opt).map_err(|e| e.to_string())?;
        store::import_screenshot(&dir, w, h, Framing::Framed)
            .map_err(|e| format!("Saved the page but could not create its project: {e}"))?;
        Ok::<_, String>((dir, w, h))
    })
    .await
    .map_err(|e| e.to_string())??;
    if args.open_editor.unwrap_or(true) {
        bridge.open_editor(dir.clone()).await?;
    }
    json_ok(json!({ "ok": true, "dir": dir, "width": width, "height": height }))
}

async fn text_recognize(bridge: &Bridge, args: TextRecognize) -> Result<CallToolResult, String> {
    let target = bridge
        .resolve_target(args.target.unwrap_or(TargetRequest::Display { id: None }))
        .await?;
    let spec = target.spec();
    let text = tokio::task::spawn_blocking(move || media::recognize_text(&target))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Text recognition failed: {e}"))?;
    let text = text.trim().to_string();
    let copied = if args.copy.unwrap_or(false) && !text.is_empty() {
        crate::clipboard::copy_string(&text)
            .map_err(|e| format!("Recognized the text but could not copy it: {e}"))?;
        true
    } else {
        false
    };
    json_ok(json!({ "text": text, "target": spec, "copied": copied }))
}

async fn recording_start(bridge: &Bridge, args: RecordingStart) -> Result<CallToolResult, String> {
    if bridge.recording.lock().unwrap().is_some() {
        return Err("A recording is already running. Stop it before starting another.".to_string());
    }
    let target = match args.target {
        Some(t) => bridge.resolve_target(t).await?,
        None => {
            bridge
                .resolve_target(TargetRequest::Display { id: None })
                .await?
        }
    };
    let opts = media::RecordOptions {
        camera: args.camera,
        camera_preview: false,
        mic: args.mic,
        system_audio: args.system_audio.unwrap_or(false),
        keys: args.keys.unwrap_or(false),
        fps: args.fps.unwrap_or(60),
    };
    let framing = target.framing();
    let spec = target.spec();
    let has_system = opts.system_audio;
    let has_mic = opts.mic.is_some();
    let (dir, recording) = tokio::task::spawn_blocking(move || {
        let dir = store::new_capture_dir(SourceKind::Recording)
            .map_err(|e| format!("Could not create the recording folder: {e}"))?;
        let recording = media::Recording::start(&target, &dir, &opts).map_err(|e| e.to_string())?;
        Ok::<_, String>((dir, recording))
    })
    .await
    .map_err(|e| e.to_string())??;
    let id = uuid::Uuid::new_v4().simple().to_string();
    *bridge.recording.lock().unwrap() = Some(super::bridge::ActiveRecording {
        id: id.clone(),
        dir: dir.clone(),
        target: spec,
        started: Instant::now(),
        paused: false,
        recording,
        system_audio: has_system,
        mic: has_mic,
        framing,
    });
    json_ok(json!({ "ok": true, "recording_id": id, "dir": dir }))
}

fn recording_status(bridge: &Bridge) -> Result<CallToolResult, String> {
    let slot = bridge.recording.lock().unwrap();
    match slot.as_ref() {
        None => json_ok(json!({ "recording": false })),
        Some(r) => json_ok(json!({
            "recording": true,
            "id": r.id,
            "dir": r.dir,
            "target": r.target,
            "elapsed_secs": r.started.elapsed().as_secs_f64(),
            "paused": r.paused,
        })),
    }
}

fn recording_pause(bridge: &Bridge) -> Result<CallToolResult, String> {
    let mut slot = bridge.recording.lock().unwrap();
    let r = slot
        .as_mut()
        .ok_or_else(|| "No recording is running.".to_string())?;
    r.recording.pause().map_err(|e| e.to_string())?;
    r.paused = true;
    json_ok(json!({ "ok": true, "paused": true }))
}

fn recording_resume(bridge: &Bridge) -> Result<CallToolResult, String> {
    let mut slot = bridge.recording.lock().unwrap();
    let r = slot
        .as_mut()
        .ok_or_else(|| "No recording is running.".to_string())?;
    r.recording.resume().map_err(|e| e.to_string())?;
    r.paused = false;
    json_ok(json!({ "ok": true, "paused": false }))
}

async fn recording_stop(bridge: &Bridge, args: RecordingStop) -> Result<CallToolResult, String> {
    let active = bridge
        .recording
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| "No recording is running.".to_string())?;
    let super::bridge::ActiveRecording {
        dir,
        recording,
        system_audio,
        mic,
        framing,
        ..
    } = active;
    let stopped_dir = tokio::task::spawn_blocking(move || recording.stop())
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let project = tokio::task::spawn_blocking(move || match framing {
        // Phones carry no pointer; their taps are read from the activity log instead.
        Framing::Phone => store::import_phone_recording(&stopped_dir),
        _ => store::import_recording(&stopped_dir, system_audio, mic, framing),
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    if args.open_editor.unwrap_or(true) {
        bridge.open_editor(dir.clone()).await?;
    }
    json_ok(json!({ "ok": true, "dir": dir, "project": project }))
}

// ---------------------------------------------------------------- history

async fn undo(bridge: &Bridge, args: DirOnly) -> Result<CallToolResult, String> {
    view_ok(bridge.undo(dir_of(args.dir)).await?)
}

async fn redo(bridge: &Bridge, args: DirOnly) -> Result<CallToolResult, String> {
    view_ok(bridge.redo(dir_of(args.dir)).await?)
}

// ---------------------------------------------------------------- parsing helpers

fn required_dir(dir: Option<String>) -> Result<PathBuf, String> {
    dir.map(PathBuf::from)
        .ok_or_else(|| "This tool needs `dir` (a capture folder from captures_list).".to_string())
}

fn block_mut(p: &mut Project, index: usize) -> Result<&mut ZoomBlock, String> {
    let count = p.zoom.blocks.len();
    p.zoom
        .blocks
        .get_mut(index)
        .ok_or_else(|| format!("No zoom block at index {index}. The project has {count}."))
}

fn parse_rgb(s: &str) -> Result<Rgb, String> {
    Rgb::parse(s).ok_or_else(|| format!("Invalid colour `{s}`. Use #RRGGBB."))
}

fn parse_optional_f32(v: &Value) -> Result<Option<f32>, String> {
    if v.is_null() {
        return Ok(None);
    }
    if let Some(s) = v.as_str() {
        if s.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
    }
    v.as_f64()
        .map(|n| Some(n as f32))
        .ok_or_else(|| "Expected a number or \"none\".".to_string())
}

fn parse_fill(v: &Value) -> Result<Fill, String> {
    if v.is_null() {
        return Ok(Fill::None);
    }
    if let Some(s) = v.as_str() {
        if s.eq_ignore_ascii_case("none") {
            return Ok(Fill::None);
        }
        return parse_rgb(s).map(Fill::Color);
    }
    let Some(obj) = v.as_object() else {
        return serde_json::from_value(v.clone()).map_err(|e| format!("Invalid fill: {e}"));
    };
    if let Some(s) = obj.get("color").and_then(|c| c.as_str()) {
        return parse_rgb(s).map(Fill::Color);
    }
    if let Some(g) = obj.get("gradient").and_then(|g| g.as_object()) {
        let from = parse_rgb(g.get("from").and_then(|c| c.as_str()).unwrap_or("#000000"))?;
        let to = parse_rgb(g.get("to").and_then(|c| c.as_str()).unwrap_or("#ffffff"))?;
        return Ok(Fill::Gradient { from, to });
    }
    if let Some(i) = obj.get("wallpaper").and_then(|w| w.as_u64()) {
        return Ok(Fill::Wallpaper(i as usize));
    }
    if let Some(p) = obj.get("image").and_then(|p| p.as_str()) {
        return Ok(Fill::Image(PathBuf::from(p)));
    }
    serde_json::from_value(v.clone()).map_err(|e| format!("Invalid fill: {e}"))
}

fn parse_hinge(s: &str) -> Result<(Option<DuoFold>, Option<Lid>), String> {
    match s.to_ascii_lowercase().as_str() {
        "open" => Ok((Some(DuoFold::Open), Some(Lid::Open))),
        "closed" | "close" | "folded" | "shut" => Ok((Some(DuoFold::Folded), Some(Lid::Closed))),
        "rest" | "none" => Ok((None, None)),
        _ => Err(format!("Unknown hinge `{s}`. Use open, closed or rest.")),
    }
}

fn parse_browser_chrome(s: &str) -> Result<BrowserChrome, String> {
    match s.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
        "none" => Ok(BrowserChrome::None),
        "light" => Ok(BrowserChrome::Light),
        "dark" => Ok(BrowserChrome::Dark),
        "minimal" => Ok(BrowserChrome::Minimal),
        "tabs" => Ok(BrowserChrome::Tabs),
        "compact" => Ok(BrowserChrome::Compact),
        "plain" => Ok(BrowserChrome::Plain),
        "slate" => Ok(BrowserChrome::Slate),
        _ => Err(format!(
            "Unknown browser chrome `{s}`. Use none, light, dark, minimal, tabs, compact, plain or slate."
        )),
    }
}

fn parse_scene_shadow(v: &Value) -> Result<Option<SceneShadow>, String> {
    if v.is_null() || v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("none")) {
        return Ok(None);
    }
    let obj = v
        .as_object()
        .ok_or("scene_shadow must be an object or \"none\".")?;
    Ok(Some(SceneShadow {
        pattern: obj.get("pattern").and_then(|n| n.as_u64()).unwrap_or(0) as u8,
        opacity: obj.get("opacity").and_then(|n| n.as_f64()).unwrap_or(50.0) as f32,
        overlay: obj
            .get("overlay")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
    }))
}

fn parse_crop(v: &Value) -> Result<Option<CropRect>, String> {
    if v.is_null() || v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("none")) {
        return Ok(None);
    }
    let obj = v.as_object().ok_or("crop must be an object or \"none\".")?;
    Ok(Some(CropRect {
        x: obj.get("x").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
        y: obj.get("y").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
        w: obj.get("w").and_then(|n| n.as_f64()).unwrap_or(1.0) as f32,
        h: obj.get("h").and_then(|n| n.as_f64()).unwrap_or(1.0) as f32,
    }))
}

fn parse_device(v: &Value) -> Result<Option<Device>, String> {
    if v.is_null() {
        return Ok(None);
    }
    if let Some(s) = v.as_str() {
        return match s.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
            "none" => Ok(None),
            "iphone18promax" => Ok(Some(Device::IPhone18ProMax)),
            "galaxys26ultra" => Ok(Some(Device::GalaxyS26Ultra)),
            "iphoneduo" => Ok(Some(Device::IPhoneDuo(DuoFold::Open))),
            "iphoneduofolded" => Ok(Some(Device::IPhoneDuo(DuoFold::Folded))),
            "macbookpro14m4" | "macbookpro14inchm4" | "macbookpro14m4open" => {
                Ok(Some(Device::MacBookPro14M4(Lid::Open)))
            }
            "macbookpro14m4closed" | "macbookpro14inchm4closed" => {
                Ok(Some(Device::MacBookPro14M4(Lid::Closed)))
            }
            _ => Err(format!(
                "Unknown device `{s}`. Use iphone-18-pro-max, galaxy-s26-ultra, iphone-duo, iphone-duo-folded, macbook-pro-14-m4, macbook-pro-14-m4-closed or none."
            )),
        };
    }
    serde_json::from_value(v.clone())
        .map(Some)
        .map_err(|e| format!("Invalid device: {e}"))
}

fn parse_cursor_shape(s: &str) -> Result<CursorShape, String> {
    match s.to_ascii_lowercase().as_str() {
        "pointer" => Ok(CursorShape::Pointer),
        "circle" => Ok(CursorShape::Circle),
        "wedge" => Ok(CursorShape::Wedge),
        _ => Err(format!(
            "Unknown cursor style `{s}`. Use pointer, circle or wedge."
        )),
    }
}

fn parse_click_sound(v: &Value) -> Result<Option<ClickSound>, String> {
    if v.is_null() {
        return Ok(None);
    }
    let s = v.as_str().ok_or("click_sound must be a string or null.")?;
    match s.to_ascii_lowercase().as_str() {
        "none" | "off" => Ok(None),
        "mx" => Ok(Some(ClickSound::Mx)),
        "magic" => Ok(Some(ClickSound::Magic)),
        "plain" => Ok(Some(ClickSound::Plain)),
        _ => Err(format!(
            "Unknown click sound `{s}`. Use mx, magic, plain or none."
        )),
    }
}

fn parse_cursor_motion(v: &Value) -> Result<CursorMotion, String> {
    let obj = v.as_object().ok_or("motion must be an object.")?;
    let mut m = CursorMotion::DEFAULT;
    if let Some(n) = obj.get("tilt").and_then(|n| n.as_f64()) {
        m.tilt = n as f32;
    }
    if let Some(n) = obj.get("snappiness").and_then(|n| n.as_f64()) {
        m.snappiness = n as f32;
    }
    if let Some(n) = obj.get("drag").and_then(|n| n.as_f64()) {
        m.drag = n as f32;
    }
    if let Some(n) = obj.get("weight").and_then(|n| n.as_f64()) {
        m.weight = n as f32;
    }
    Ok(m)
}

fn parse_camera_layout(s: &str) -> Result<CameraLayout, String> {
    match s.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
        "default" => Ok(CameraLayout::Default),
        "fullscreen" => Ok(CameraLayout::Fullscreen),
        "presenter" => Ok(CameraLayout::Presenter),
        "shortform" => Ok(CameraLayout::ShortForm),
        "splitscreen" => Ok(CameraLayout::SplitScreen),
        _ => Err(format!(
            "Unknown camera layout `{s}`. Use default, fullscreen, presenter, short_form or split_screen."
        )),
    }
}

fn parse_camera_shape(s: &str) -> Result<CameraShape, String> {
    match s.to_ascii_lowercase().as_str() {
        "square" => Ok(CameraShape::Square),
        "wide" => Ok(CameraShape::Wide),
        "tall" => Ok(CameraShape::Tall),
        _ => Err(format!(
            "Unknown camera shape `{s}`. Use square, wide or tall."
        )),
    }
}

fn parse_camera_style(s: &str) -> Result<CameraStyle, String> {
    match s.to_ascii_lowercase().as_str() {
        "background" => Ok(CameraStyle::Background),
        "cutout" => Ok(CameraStyle::Cutout),
        _ => Err(format!(
            "Unknown camera style `{s}`. Use background or cutout."
        )),
    }
}

fn parse_camera_border(v: &Value) -> Result<Option<CameraBorder>, String> {
    if v.is_null() || v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("none")) {
        return Ok(None);
    }
    let obj = v
        .as_object()
        .ok_or("border must be an object or \"none\".")?;
    Ok(Some(CameraBorder {
        preset: obj.get("preset").and_then(|n| n.as_u64()).unwrap_or(0) as u8,
        thickness: obj.get("thickness").and_then(|n| n.as_f64()).unwrap_or(4.0) as f32,
        color: parse_rgb(
            obj.get("color")
                .and_then(|c| c.as_str())
                .unwrap_or("#ffffff"),
        )?,
    }))
}

fn parse_removal(v: &Value) -> Result<BackgroundRemoval, String> {
    let obj = v.as_object().ok_or("removal must be an object.")?;
    let mut r = BackgroundRemoval::default();
    if let Some(n) = obj.get("edge_softness").and_then(|n| n.as_f64()) {
        r.edge_softness = n as f32;
    }
    if let Some(n) = obj.get("edge_inset").and_then(|n| n.as_f64()) {
        r.edge_inset = n as f32;
    }
    if let Some(n) = obj.get("pop_out").and_then(|n| n.as_f64()) {
        r.pop_out = n as f32;
    }
    if let Some(n) = obj.get("replacement_blur").and_then(|n| n.as_f64()) {
        r.replacement_blur = n as f32;
    }
    if let Some(fill) = obj.get("replacement") {
        r.replacement = parse_fill(fill)?;
    }
    Ok(r)
}

fn parse_zoom_mode(s: &str) -> Result<ZoomMode, String> {
    match s.to_ascii_lowercase().as_str() {
        "auto" => Ok(ZoomMode::Auto),
        "manual" => Ok(ZoomMode::Manual),
        "none" | "off" => Ok(ZoomMode::None),
        _ => Err(format!(
            "Unknown zoom mode `{s}`. Use auto, manual or none."
        )),
    }
}

fn parse_mode(s: &str) -> Result<Mode, String> {
    match s.to_ascii_lowercase().as_str() {
        "static" => Ok(Mode::Static),
        "motion" => Ok(Mode::Motion),
        _ => Err(format!("Unknown mode `{s}`. Use static or motion.")),
    }
}

fn parse_source_kind(s: &str) -> Result<SourceKind, String> {
    match s.to_ascii_lowercase().as_str() {
        "screenshot" | "shot" => Ok(SourceKind::Screenshot),
        "recording" | "video" => Ok(SourceKind::Recording),
        _ => Err(format!(
            "Unknown capture kind `{s}`. Use screenshot or recording."
        )),
    }
}

fn parse_easing(s: &str) -> Result<Easing, String> {
    match s.to_ascii_lowercase().replace(['-', '_', ' '], "").as_str() {
        "smooth" => Ok(Easing::Smooth),
        "linear" => Ok(Easing::Linear),
        "easein" => Ok(Easing::EaseIn),
        "easeout" => Ok(Easing::EaseOut),
        "easeinout" => Ok(Easing::EaseInOut),
        "spring" => Ok(Easing::Spring),
        "bouncy" => Ok(Easing::Bouncy),
        _ => Err(format!(
            "Unknown easing `{s}`. Use smooth, linear, ease_in, ease_out, ease_in_out, spring or bouncy."
        )),
    }
}

fn parse_animation(s: &str) -> Result<bool, String> {
    match s.to_ascii_lowercase().replace(['-', '_'], "").as_str() {
        "global" | "held" => Ok(false),
        "keyframes" | "keyframe" => Ok(true),
        _ => Err(format!("Unknown animation `{s}`. Use global or keyframes.")),
    }
}

fn parse_side(s: &str) -> Result<KeyframeSide, String> {
    match s.to_ascii_lowercase().as_str() {
        "start" => Ok(KeyframeSide::Start),
        "end" => Ok(KeyframeSide::End),
        _ => Err(format!("Unknown side `{s}`. Use start or end.")),
    }
}

fn parse_focus(v: &Value) -> Result<Option<(f32, f32)>, String> {
    if v.is_null() {
        return Ok(None);
    }
    if let Some(s) = v.as_str() {
        return match s.to_ascii_lowercase().as_str() {
            "auto" | "cursor" => Ok(None),
            "manual" | "center" => Ok(Some((0.5, 0.5))),
            _ => Err(format!("Unknown focus `{s}`. Use auto, manual or [x, y].")),
        };
    }
    if let Some(arr) = v.as_array() {
        let x = arr.first().and_then(|n| n.as_f64()).unwrap_or(0.5);
        let y = arr.get(1).and_then(|n| n.as_f64()).unwrap_or(0.5);
        return Ok(Some((x as f32, y as f32)));
    }
    if let Some(obj) = v.as_object() {
        let x = obj.get("x").and_then(|n| n.as_f64()).unwrap_or(0.5);
        let y = obj.get("y").and_then(|n| n.as_f64()).unwrap_or(0.5);
        return Ok(Some((x as f32, y as f32)));
    }
    Err("focus must be \"auto\", \"manual\", [x, y] or {x, y}.".to_string())
}

fn parse_rotation(v: &Value) -> Result<Rotation3d, String> {
    if v.is_null() {
        return Ok(Rotation3d::ZERO);
    }
    if let Some(arr) = v.as_array() {
        return Ok(Rotation3d {
            x: arr.first().and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
            y: arr.get(1).and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
            z: arr.get(2).and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
        });
    }
    let obj = v
        .as_object()
        .ok_or("rotation must be {x, y, z} or [x, y, z].")?;
    Ok(Rotation3d {
        x: obj.get("x").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
        y: obj.get("y").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
        z: obj.get("z").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
    })
}

fn parse_nrect(v: &Value) -> Result<NRect, String> {
    let obj = v.as_object().ok_or("rect must be {x, y, w, h}.")?;
    Ok(NRect {
        x: obj.get("x").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
        y: obj.get("y").and_then(|n| n.as_f64()).unwrap_or(0.0) as f32,
        w: obj.get("w").and_then(|n| n.as_f64()).unwrap_or(1.0) as f32,
        h: obj.get("h").and_then(|n| n.as_f64()).unwrap_or(1.0) as f32,
    })
}

fn parse_time(v: &Value) -> Result<Option<(f64, f64)>, String> {
    if v.is_null() {
        return Ok(None);
    }
    let arr = v.as_array().ok_or("time must be [start, end] or null.")?;
    let start = arr.first().and_then(|n| n.as_f64()).unwrap_or(0.0);
    let end = arr.get(1).and_then(|n| n.as_f64()).unwrap_or(start);
    Ok(Some((start, end)))
}

fn parse_annotation_kind(v: &Value) -> Result<AnnotationKind, String> {
    let Some(obj) = v.as_object() else {
        return serde_json::from_value(v.clone())
            .map_err(|e| format!("Invalid annotation kind: {e}"));
    };
    if let Some(s) = obj.get("shape").and_then(|s| s.as_str()) {
        let kind = match s.to_ascii_lowercase().as_str() {
            "rect" | "rectangle" => ShapeKind::Rect,
            "ellipse" | "circle" => ShapeKind::Ellipse,
            "line" => ShapeKind::Line,
            "arrow" => ShapeKind::Arrow,
            other => {
                return Err(format!(
                    "Unknown shape `{other}`. Use rect, ellipse, line or arrow."
                ));
            }
        };
        return Ok(AnnotationKind::Shape {
            kind,
            color: parse_rgb(
                obj.get("color")
                    .and_then(|c| c.as_str())
                    .unwrap_or("#ffffff"),
            )?,
            filled: obj.get("filled").and_then(|b| b.as_bool()).unwrap_or(false),
            width: obj.get("width").and_then(|n| n.as_f64()).unwrap_or(4.0) as f32,
        });
    }
    if let Some(text) = obj.get("text").and_then(|t| t.as_str()) {
        let style = match obj
            .get("style")
            .and_then(|s| s.as_str())
            .unwrap_or("simple")
            .to_ascii_lowercase()
            .as_str()
        {
            "simple" => TextFace::Simple,
            "bold" => TextFace::Bold,
            "mono" => TextFace::Mono,
            "rounded" => TextFace::Rounded,
            other => {
                return Err(format!(
                    "Unknown text style `{other}`. Use simple, bold, mono or rounded."
                ));
            }
        };
        let backdrop = match obj
            .get("backdrop")
            .and_then(|s| s.as_str())
            .unwrap_or("standard")
            .to_ascii_lowercase()
            .as_str()
        {
            "standard" | "none" => TextBackdrop::Standard,
            "box" => TextBackdrop::Box,
            "pill" => TextBackdrop::Pill,
            other => {
                return Err(format!(
                    "Unknown text backdrop `{other}`. Use standard, box or pill."
                ));
            }
        };
        let align = match obj
            .get("align")
            .and_then(|s| s.as_str())
            .unwrap_or("left")
            .to_ascii_lowercase()
            .as_str()
        {
            "left" => TextAlignment::Left,
            "center" => TextAlignment::Center,
            "right" => TextAlignment::Right,
            other => {
                return Err(format!(
                    "Unknown text align `{other}`. Use left, center or right."
                ));
            }
        };
        return Ok(AnnotationKind::Text {
            text: text.to_string(),
            size: obj.get("size").and_then(|n| n.as_f64()).unwrap_or(48.0) as f32,
            color: parse_rgb(
                obj.get("color")
                    .and_then(|c| c.as_str())
                    .unwrap_or("#ffffff"),
            )?,
            style,
            backdrop,
            align,
        });
    }
    if let Some(n) = obj.get("pixelate") {
        return Ok(AnnotationKind::Pixelate {
            amount: n.as_f64().unwrap_or(12.0) as f32,
        });
    }
    if let Some(n) = obj.get("spotlight") {
        return Ok(AnnotationKind::Spotlight {
            dim: n.as_f64().unwrap_or(60.0) as f32,
        });
    }
    if let Some(pen) = obj.get("pen") {
        return parse_pen(pen, true);
    }
    if let Some(highlighter) = obj.get("highlighter") {
        return parse_pen(highlighter, false);
    }
    serde_json::from_value(v.clone()).map_err(|e| format!("Invalid annotation kind: {e}"))
}

fn parse_pen(v: &Value, pen: bool) -> Result<AnnotationKind, String> {
    let obj = v.as_object().ok_or("pen/highlighter must be an object.")?;
    let points = obj
        .get("points")
        .and_then(|p| p.as_array())
        .map(|rows| {
            rows.iter()
                .filter_map(|p| {
                    if let Some(arr) = p.as_array() {
                        Some(NPoint {
                            x: arr.first()?.as_f64()? as f32,
                            y: arr.get(1)?.as_f64()? as f32,
                        })
                    } else {
                        Some(NPoint {
                            x: p.get("x")?.as_f64()? as f32,
                            y: p.get("y")?.as_f64()? as f32,
                        })
                    }
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let color = parse_rgb(
        obj.get("color")
            .and_then(|c| c.as_str())
            .unwrap_or("#ffffff"),
    )?;
    let width = obj.get("width").and_then(|n| n.as_f64()).unwrap_or(4.0) as f32;
    Ok(if pen {
        AnnotationKind::Pen {
            points,
            color,
            width,
        }
    } else {
        AnnotationKind::Highlighter {
            points,
            color,
            width,
        }
    })
}

// ---------------------------------------------------------------- image helpers

fn default_preview_size(p: &Project) -> (u32, u32) {
    let aspect = p.canvas_aspect();
    let short = 720.0f32;
    if aspect.w <= aspect.h {
        (
            short.round() as u32,
            (short * aspect.h as f32 / aspect.w as f32).round() as u32,
        )
    } else {
        (
            (short * aspect.w as f32 / aspect.h as f32).round() as u32,
            short.round() as u32,
        )
    }
}

fn even(v: u32) -> u32 {
    v.max(2) & !1
}

fn bgra_to_png(bgra: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    if bgra.len() != (w as usize * h as usize * 4) {
        return Err(format!(
            "Preview buffer is {} bytes, expected {} for {w}x{h}.",
            bgra.len(),
            w as usize * h as usize * 4
        ));
    }
    let mut rgba = Vec::with_capacity(bgra.len());
    for px in bgra.chunks_exact(4) {
        rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    let img = image::RgbaImage::from_raw(w, h, rgba)
        .ok_or_else(|| "Could not build the preview image.".to_string())?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("Could not encode the preview PNG: {e}"))?;
    Ok(out.into_inner())
}

fn write_preview_png(bytes: &[u8]) -> Result<PathBuf, String> {
    let dir = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("cue")
        .join("mcp");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Could not create the preview folder: {e}"))?;
    let path = dir.join(format!("preview-{}.png", uuid::Uuid::new_v4().simple()));
    std::fs::write(&path, bytes).map_err(|e| format!("Could not write the preview PNG: {e}"))?;
    Ok(path)
}

// Silence an unused import when a feature is compiled out; `Ordering` is used by job code paths.
const _: fn() = || {
    let _ = Ordering::Relaxed;
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hinge_words_set_both_the_duo_fold_and_the_macbook_lid() {
        assert_eq!(
            parse_hinge("open"),
            Ok((Some(DuoFold::Open), Some(Lid::Open)))
        );
        assert_eq!(
            parse_hinge("Closed"),
            Ok((Some(DuoFold::Folded), Some(Lid::Closed)))
        );
        assert_eq!(parse_hinge("rest"), Ok((None, None)));
        assert!(parse_hinge("ajar").is_err());
    }

    #[test]
    fn every_listed_tool_is_dispatched() {
        for t in tool_list() {
            let name = t.name.to_string();
            let src = include_str!("tools.rs");
            assert!(
                src.contains(&format!("\"{name}\" =>")),
                "tool `{name}` is listed but has no dispatch arm"
            );
        }
    }
}
