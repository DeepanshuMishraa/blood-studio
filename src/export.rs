//! Renders a project to MP4 / GIF / PNG / JPEG using the shared compositor.

use crate::cursor::CursorTrack;
use crate::fetch::Fetcher;
use crate::media::{self, MaskTrack, MediaError};
use crate::preview::Snapshot;
use crate::project::*;
use crate::render::{FrameReuse, Inputs, Mask8, Renderer, Scene, TextTracks};
use crate::resources::Resources;
use crate::store;
use crate::timeline::{self, Tracks};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;
use tiny_skia::Pixmap;

#[derive(Debug)]
pub enum ExportError {
    Media(MediaError),
    Compose(&'static str),
    Encoder(String),
    Io(std::io::Error),
    Clipboard(String),
    /// Background music is on but its file (named here) is gone from the project folder.
    MusicMissing(String),
    /// The paired capture can't be read.
    Pair(crate::pair::PairError),
    Cancelled,
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportError::Media(e) => write!(f, "{e}"),
            ExportError::Compose(what) => write!(
                f,
                "Could not render a frame ({what}). Your project is unchanged; try a smaller export size."
            ),
            ExportError::Encoder(m) => write!(
                f,
                "The encoder stopped: {m}. Your project is unchanged and no partial file was kept."
            ),
            ExportError::Io(e) => write!(
                f,
                "Could not write the export: {e}. Your project is unchanged."
            ),
            ExportError::Clipboard(m) => write!(f, "{m}"),
            ExportError::MusicMissing(name) => write!(
                f,
                "The background music ({name}) is missing from the project folder, so nothing was exported. Choose the music again in Sound, or switch Background sound off."
            ),
            ExportError::Pair(e) => write!(f, "Nothing was exported. {e}"),
            ExportError::Cancelled => write!(
                f,
                "Export stopped. Your project is unchanged and no partial file was kept."
            ),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<MediaError> for ExportError {
    fn from(e: MediaError) -> Self {
        ExportError::Media(e)
    }
}
impl From<std::io::Error> for ExportError {
    fn from(e: std::io::Error) -> Self {
        ExportError::Io(e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoFormat {
    Mp4,
    Gif,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

/// H.264 bits per pixel per frame. One level, set high: VideoToolbox needs the headroom to
/// keep screen text and the device mockup's edges crisp.
const MP4_BITS_PER_PIXEL: f64 = 0.22;

/// Output size: the short side of the frame, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Resolution {
    P480,
    P720,
    #[default]
    P1080,
    P2160,
}

impl Resolution {
    /// Scale applied to the project's aspect size.
    pub fn scale(self, p: &Project) -> f32 {
        let a = p.canvas_aspect();
        let short = a.w.min(a.h).max(1) as f32;
        match self {
            Resolution::P480 => 480.0 / short,
            Resolution::P720 => 720.0 / short,
            Resolution::P1080 => 1080.0 / short,
            Resolution::P2160 => 2160.0 / short,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct VideoSettings {
    pub format: VideoFormat,
    pub fps: u32,
    /// Multiplier on the aspect size (1.0 = 1920x1080 for Wide).
    pub scale: f32,
}

impl Default for VideoSettings {
    fn default() -> Self {
        VideoSettings {
            format: VideoFormat::Mp4,
            fps: 60,
            scale: 1.0,
        }
    }
}

impl VideoSettings {
    /// Frames per second actually encoded (GIF is capped).
    pub fn effective_fps(&self) -> u32 {
        if self.format == VideoFormat::Gif {
            self.fps.min(20)
        } else {
            self.fps
        }
    }

    pub fn mp4_bitrate(&self, (w, h): (u32, u32)) -> u64 {
        (w as f64 * h as f64 * self.effective_fps() as f64 * MP4_BITS_PER_PIXEL) as u64
    }

    /// Rough output size in bytes for the footer estimate.
    pub fn estimated_bytes(&self, size: (u32, u32), secs: f64) -> u64 {
        match self.format {
            VideoFormat::Mp4 => (self.mp4_bitrate(size) as f64 / 8.0 * secs) as u64,
            // Palette GIFs land around a tenth of a byte per pixel per frame for screen content.
            VideoFormat::Gif => {
                (size.0 as f64 * size.1 as f64 * self.effective_fps() as f64 * secs * 0.1) as u64
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub stage: Stage,
    /// Units of the stage done: camera frames while analysing, output frames while rendering.
    pub done: u64,
    pub total: u64,
    pub bytes: u64,
    pub remaining_secs: f64,
}

/// What an export is busy with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Finding the person in the camera video for background effects, once per recording,
    /// before any frame renders.
    AnalysingCamera,
    Rendering,
}

pub fn output_size(p: &Project, scale: f32) -> (u32, u32) {
    let a = p.canvas_aspect();
    let even = |v: f32| ((v.round() as u32).max(2)) & !1;
    (even(a.w as f32 * scale), even(a.h as f32 * scale))
}

// ------------------------------------------------------------------ stills

/// The source shrunk, never grown, to fit inside `max`, keeping its shape. Clamping each side
/// on its own squashed portrait phone frames into landscape stills.
fn still_decode_size(src: (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let (sw, sh) = (src.0.max(1) as f32, src.1.max(1) as f32);
    let s = (max.0 as f32 / sw).min(max.1 as f32 / sh).min(1.0);
    (
        ((sw * s).round() as u32).max(2) & !1,
        ((sh * s).round() as u32).max(2) & !1,
    )
}

/// The paired capture, when this project has one. An error when it can't be read, so an
/// export never quietly drops half the frame.
fn paired(p: &Project) -> Result<Option<(PathBuf, Snapshot)>, ExportError> {
    p.pair
        .as_ref()
        .map(crate::pair::load)
        .transpose()
        .map(|pair| pair.map(|(dir, p)| (dir, Snapshot::new(p))))
        .map_err(ExportError::Pair)
}

/// The paired capture's side of the frame at host time `t`.
fn gather_pair(
    renderer: &Renderer,
    p: &Project,
    paired: &(PathBuf, Snapshot),
    session: &mut Option<crate::preview::Session>,
    t: f64,
    decode_max_w: u32,
) -> Result<Option<crate::preview::Gathered>, ExportError> {
    let Some(pair) = &p.pair else {
        return Ok(None);
    };
    let (dir, snapshot) = paired;
    let pt = pair.time_in(t, snapshot.project.out_duration());
    crate::preview::gather(renderer, session, dir, snapshot, pt, 0, decode_max_w)
        .map(Some)
        .map_err(|e| ExportError::Pair(crate::pair::PairError::Unreadable(e)))
}

pub fn render_still(
    renderer: &Renderer,
    dir: &Path,
    p: &Project,
    size: (u32, u32),
) -> Result<Pixmap, ExportError> {
    let paired = paired(p)?;
    let screen = match p.source.kind {
        SourceKind::Screenshot => renderer
            .assets
            .load_abs(&store::screenshot_file(dir))
            .ok_or(ExportError::Compose("screenshot file missing"))?,
        SourceKind::Recording => {
            let t = p.segments.first().map(|s| s.start).unwrap_or(0.0);
            let (w, h) =
                still_decode_size((p.source.width, p.source.height), (size.0 * 2, size.1 * 2));
            Arc::new(
                media::frame_at(&store::screen_video(dir), t, w, h)
                    .ok_or(ExportError::Compose("could not decode a frame"))?,
            )
        }
    };
    let mut scene = crate::render::Scene::still();
    scene.text = Arc::new(TextTracks::new(p));
    scene.zoom = p.zoom.scale;
    scene.offset = p.zoom.position;
    scene.camera_layout = p.camera.layout;
    scene.camera_look = p.camera.look();
    scene.camera_variant = p.camera.layout_variant;
    scene.camera_visible = false;
    let side = match &paired {
        Some(pp) => gather_pair(renderer, p, pp, &mut None, 0.0, size.0.max(size.1) * 2)?,
        None => None,
    };
    renderer
        .compose_paired(
            p,
            size,
            &Inputs {
                screen: Some(&screen),
                camera: None,
                mask: None,
            },
            &scene,
            side.as_ref()
                .zip(paired.as_ref())
                .map(|(g, (_, snapshot))| crate::render::PairSide {
                    project: &snapshot.project,
                    inputs: g.inputs(),
                    scene: &g.scene,
                }),
        )
        .ok_or(ExportError::Compose("canvas allocation failed"))
}

pub fn export_image(
    renderer: &Renderer,
    dir: &Path,
    p: &Project,
    scale: f32,
    format: ImageFormat,
    out: &Path,
) -> Result<(), ExportError> {
    let img = still_image(renderer, dir, p, scale)?;
    match format {
        ImageFormat::Png => img.save_with_format(out, image::ImageFormat::Png),
        ImageFormat::Jpeg => image::DynamicImage::ImageRgba8(img)
            .into_rgb8()
            .save_with_format(out, image::ImageFormat::Jpeg),
    }
    .map_err(|e| ExportError::Encoder(e.to_string()))
}

fn still_image(
    renderer: &Renderer,
    dir: &Path,
    p: &Project,
    scale: f32,
) -> Result<image::RgbaImage, ExportError> {
    let pm = render_still(renderer, dir, p, output_size(p, scale))?;
    let (w, h) = (pm.width(), pm.height());
    // Reuse the canvas allocation. Opaque images already contain straight RGB.
    let bytes = if pm.pixels().iter().all(|px| px.alpha() == 255) {
        pm.take()
    } else {
        pm.take_demultiplied()
    };
    image::RgbaImage::from_raw(w, h, bytes)
        .ok_or(ExportError::Compose("pixel buffer size mismatch"))
}

/// Render and encode on a worker. Only the final pasteboard write needs AppKit.
pub fn clipboard_png(renderer: &Renderer, dir: &Path, p: &Project) -> Result<Vec<u8>, ExportError> {
    let img = still_image(renderer, dir, p, 1.0)?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| ExportError::Encoder(e.to_string()))?;
    Ok(out.into_inner())
}

/// Put a PNG on the macOS clipboard.
pub fn copy_png_to_clipboard(png: &Path) -> Result<(), ExportError> {
    crate::clipboard::copy_png(png).map_err(|e| ExportError::Clipboard(e.to_string()))
}

/// Put a file reference on the clipboard so it pastes as a file in Finder, Mail, Slack…
pub fn copy_file_to_clipboard(path: &Path) -> Result<(), ExportError> {
    crate::clipboard::copy_file(path).map_err(|e| ExportError::Clipboard(e.to_string()))
}

// ------------------------------------------------------------------ audio

const SAMPLE_RATE: usize = 48_000;

fn decode_sound(renderer_assets: &Resources, name: &str) -> Result<Vec<f32>, ExportError> {
    let path = renderer_assets.path(&format!("sounds/{name}"));
    let ff = media::ffmpeg_path().ok_or(MediaError::FfmpegMissing)?;
    let out = Command::new(ff)
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-f",
            "f32le",
            "-ar",
            &SAMPLE_RATE.to_string(),
            "-ac",
            "2",
            "-",
        ])
        .output()
        .map_err(|source| MediaError::Spawn {
            tool: "ffmpeg",
            source,
        })?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(ExportError::Encoder(format!(
            "Could not decode the click sound {name}. Check the app's sound files or turn off click sounds."
        )));
    }
    Ok(out
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
        .collect())
}

pub fn click_sound_files(c: ClickSound) -> (&'static str, &'static str) {
    match c {
        ClickSound::Mx => ("mx-master-4-press.wav", "mx-master-4-release.wav"),
        ClickSound::Magic => ("magic-press.wav", "magic-release.wav"),
        ClickSound::Plain => ("trackpad-press.wav", "trackpad-release.wav"),
    }
}

/// Each export owns its temporary files, including on cancellation and early errors.
struct ExportTemp(PathBuf);

impl ExportTemp {
    fn beside(out: &Path, extension: &str) -> Self {
        Self(out.with_file_name(format!(".cue-{}.{extension}", uuid::Uuid::new_v4())))
    }
}

impl Drop for ExportTemp {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.0)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!(
                "Could not remove export scratch file {}: {e}",
                self.0.display()
            );
        }
    }
}

/// Mix only blocks containing a click. Holes in the raw stereo file read as
/// silence, so neither memory nor the amount written scales with silent time.
fn mix_clicks<'a>(
    out: &std::fs::File,
    len: usize,
    gain: f32,
    sounds: impl IntoIterator<Item = (usize, &'a [f32])>,
    cancel: &AtomicBool,
) -> Result<(), ExportError> {
    use std::os::unix::fs::FileExt;
    const BLOCK: usize = 8192;
    let mut blocks = BTreeMap::<usize, Vec<(usize, &[f32])>>::new();
    for (mut at, mut sound) in sounds {
        while !sound.is_empty() && at < len {
            let offset = at % BLOCK;
            let n = sound.len().min(BLOCK - offset).min(len - at);
            blocks
                .entry(at - offset)
                .or_default()
                .push((offset, &sound[..n]));
            at += n;
            sound = &sound[n..];
        }
    }
    out.set_len(len as u64 * 4)?;
    let mut mixed = vec![0.0f32; BLOCK];
    let mut bytes = Vec::with_capacity(BLOCK * 4);
    for (start, parts) in blocks {
        if cancel.load(Ordering::Relaxed) {
            return Err(ExportError::Cancelled);
        }
        mixed.fill(0.);
        for (offset, samples) in parts {
            for (dst, sample) in mixed[offset..].iter_mut().zip(samples) {
                *dst += sample * gain;
            }
        }
        bytes.clear();
        bytes.extend(
            mixed[..BLOCK.min(len - start)]
                .iter()
                .flat_map(|x| x.clamp(-1., 1.).to_le_bytes()),
        );
        out.write_all_at(&bytes, start as u64 * 4)?;
    }
    Ok(())
}

fn build_click_track(
    assets: &Resources,
    p: &Project,
    track: &CursorTrack,
    (kind, vol): (ClickSound, f32),
    out: &Path,
    cancel: &AtomicBool,
) -> Result<ExportTemp, ExportError> {
    let (press_n, release_n) = click_sound_files(kind);
    let press = decode_sound(assets, press_n)?;
    let release = decode_sound(assets, release_n)?;
    let lookup = p.out_time_lookup();
    let events = track
        .clicks
        .iter()
        .map(|c| (c, press.as_slice()))
        .chain(track.releases.iter().map(|r| (r, release.as_slice())))
        .filter_map(|(event, sound)| {
            let at = lookup(event.t)?;
            Some(((at * SAMPLE_RATE as f64) as usize * 2, sound))
        });
    let temp = ExportTemp::beside(out, "clicks.raw");
    let file = std::fs::File::create_new(&temp.0)?;
    let len = (p.out_duration() * SAMPLE_RATE as f64) as usize * 2 + 2;
    mix_clicks(&file, len, (vol / 100.0).clamp(0.0, 1.0), events, cancel)?;
    Ok(temp)
}

/// Chain of atempo filters (each limited to 0.5..=2.0).
fn atempo_chain(speed: f32) -> String {
    let mut s = speed;
    let mut parts = vec![];
    // Each atempo stage only takes 0.5..2, so further speeds chain stages.
    while s > 2.0 {
        parts.push("atempo=2.0".to_string());
        s /= 2.0;
    }
    while s < 0.5 {
        parts.push("atempo=0.5".to_string());
        s /= 0.5;
    }
    parts.push(format!("atempo={s:.4}"));
    parts.join(",")
}

/// Seconds of fade on each side of a join: long enough to remove the click of a waveform
/// jump, short enough not to dip a word.
const JOIN_FADE: f64 = 0.04;

/// Fade filters for segment `i`'s audio where it meets a join, so cut-out spans splice
/// without a pop. `skip` output seconds of the segment's start are left out (playback from
/// inside it), which drops the fade in. Empty when neither edge is a join.
fn join_fades(p: &Project, i: usize, skip: f64) -> String {
    let Some(seg) = p.segments.get(i) else {
        return String::new();
    };
    let len = seg.out_len();
    let d = JOIN_FADE.min(len / 2.0);
    let mut f = String::new();
    if i > 0 && p.is_join(i - 1) && skip <= 0.0 {
        f.push_str(&format!(",afade=t=in:d={d:.4}:curve=qsin"));
    }
    if p.is_join(i) {
        f.push_str(&format!(
            ",afade=t=out:st={:.4}:d={d:.4}:curve=qsin",
            (len - d - skip).max(0.0)
        ));
    }
    f
}

/// Where each audio source sits among ffmpeg's inputs. `None`: not part of this mix.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AudioInputs {
    /// The screen recording, whose audio streams are system audio then mic.
    screen: Option<usize>,
    /// Raw click-sound track.
    clicks: Option<usize>,
    /// Background music, opened with `-stream_loop -1` so it covers the whole video.
    music: Option<usize>,
}

/// A recorded track to mix: its stream index in the screen recording, gain, and processing.
struct RecordedTrack {
    stream: usize,
    gain: f32,
    filter: Option<&'static str>,
}

/// The recording's audio tracks that are switched on and audible, in stream order.
fn recorded_tracks(p: &Project) -> Vec<RecordedTrack> {
    let a = &p.audio;
    if !a.master.on || p.source.kind != SourceKind::Recording {
        return vec![];
    }
    let mut v = vec![];
    let mut idx = 0;
    if p.source.has_system_audio {
        if a.system.gain() > 0.0 {
            v.push(RecordedTrack {
                stream: idx,
                gain: a.system.gain(),
                filter: None,
            });
        }
        idx += 1;
    }
    if p.source.has_mic && a.mic.gain() > 0.0 {
        v.push(RecordedTrack {
            stream: idx,
            gain: a.mic.gain(),
            filter: a.voice.filter(),
        });
    }
    v
}

/// `,volume=g` unless `g` is unity.
fn gain_filter(g: f32) -> String {
    if (g - 1.0).abs() < 1e-4 {
        String::new()
    } else {
        format!(",volume={g:.3}")
    }
}

#[cfg(test)]
fn audio_graph(p: &Project, has_clicks: bool) -> Option<String> {
    audio_graph_from(
        p,
        AudioInputs {
            screen: Some(1),
            clicks: has_clicks.then_some(2),
            music: None,
        },
        0.0,
        0.0,
    )
}

/// Each segment's part from output second `from` on: (index, segment, output seconds of it
/// left out). Starting the recorded tracks there, rather than mixing from 0 and trimming the
/// result, keeps playback from deep in a long recording from starting late and out of sync.
fn segment_parts(p: &Project, from: f64) -> Vec<(usize, &Segment, f64)> {
    let mut out_start = 0.0;
    p.segments
        .iter()
        .enumerate()
        .filter_map(|(i, seg)| {
            let skip = (from - out_start).max(0.0);
            out_start += seg.out_len();
            (skip < seg.out_len()).then_some((i, seg, skip))
        })
        .collect()
}

/// Source second to open the screen recording at for audio from output second `from`: a
/// little before the earliest audio still to play, so ffmpeg skips decoding everything
/// before it.
fn audio_seek(p: &Project, from: f64) -> f64 {
    let earliest = segment_parts(p, from)
        .iter()
        .map(|(_, seg, skip)| seg.start + skip * seg.speed as f64)
        .fold(f64::INFINITY, f64::min);
    if earliest.is_finite() {
        (earliest - 1.0).max(0.0)
    } else {
        0.0
    }
}

/// Filter graph mixing the soundtrack along the output timeline into `[aout]`: the recorded
/// tracks (trimmed, sped, levelled, the mic processed), clicks, and music, under the master
/// level. Output starts at output-timeline second `from`. `seek` is where the screen input
/// was opened (`-ss`), in source seconds. `None` when nothing is audible.
fn audio_graph_from(p: &Project, inputs: AudioInputs, from: f64, seek: f64) -> Option<String> {
    if !p.audio.master.on {
        return None;
    }
    let tracks = inputs
        .screen
        .map(|_| recorded_tracks(p))
        .unwrap_or_default();
    let music = inputs
        .music
        .zip(p.audio.active_music())
        .filter(|(_, m)| !m.audible(p.out_duration()).is_empty());
    if tracks.is_empty() && inputs.clicks.is_none() && music.is_none() {
        return None;
    }
    let parts = segment_parts(p, from);
    let mut g = String::new();
    let mut mix_inputs = vec![];
    if let (Some(input), false) = (inputs.screen, parts.is_empty()) {
        for (n, t) in tracks.iter().enumerate() {
            let mut seg_labels = String::new();
            for &(i, seg, skip) in &parts {
                // The mic often starts a second or two after the video. Pad the gap with silence
                // first; trimming on its own would shift the voice early and out of sync.
                // atempo comes out a few ms short; padding/trimming to the exact output length
                // stops that error from accumulating across segments and drifting from the video.
                g.push_str(&format!(
                    "[{input}:a:{s}]aresample=async=1:first_pts=0,atrim=start={:.4}:end={:.4},asetpts=PTS-STARTPTS,{},apad=whole_dur={len:.4},atrim=end={len:.4}{}[s{n}_{i}];",
                    seg.start + skip * seg.speed as f64 - seek,
                    seg.end - seek,
                    atempo_chain(seg.speed),
                    join_fades(p, i, skip),
                    s = t.stream,
                    len = seg.out_len() - skip,
                ));
                seg_labels.push_str(&format!("[s{n}_{i}]"));
            }
            let processing = t.filter.map(|f| format!(",{f}")).unwrap_or_default();
            g.push_str(&format!(
                "{seg_labels}concat=n={}:v=0:a=1{processing}{}[a{n}];",
                parts.len(),
                gain_filter(t.gain),
            ));
            mix_inputs.push(format!("[a{n}]"));
        }
    }
    // Clicks and music are laid out along the whole output timeline; cut them at `from`.
    let tail = if from > 0.0 {
        format!("atrim=start={from:.4},asetpts=PTS-STARTPTS")
    } else {
        String::new()
    };
    if let Some(c) = inputs.clicks {
        if tail.is_empty() {
            mix_inputs.push(format!("[{c}:a]"));
        } else {
            g.push_str(&format!("[{c}:a]{tail}[clk];"));
            mix_inputs.push("[clk]".into());
        }
    }
    if let Some((m, music)) = music {
        g.push_str(&music_graph(m, music, p.out_duration()));
        if tail.is_empty() {
            mix_inputs.push("[mus]".into());
        } else {
            g.push_str(&format!("[mus]{tail}[musf];"));
            mix_inputs.push("[musf]".into());
        }
    }
    if mix_inputs.is_empty() {
        return None;
    }
    let master = p.audio.master.gain();
    // Boosting past unity can clip; a limiter keeps the peaks clean.
    let limit = if master > 1.0 {
        ",alimiter=limit=0.98"
    } else {
        ""
    };
    g.push_str(&format!(
        "{}amix=inputs={}:normalize=0:duration=longest{}{limit}[aout]",
        mix_inputs.join(""),
        mix_inputs.len(),
        gain_filter(master),
    ));
    Some(g)
}

/// Filter graph turning the looped music input `m` into `[mus]`: each clip reads its stretch
/// of the file at its speed and sits at its place on the output timeline. Clip edges get a
/// short fade so cuts don't pop; a clip running to the end of the video fades out.
fn music_graph(m: usize, music: &Music, total: f64) -> String {
    let clips = music.audible(total);
    let n = clips.len();
    let mut g = format!("[{m}:a]aresample={SAMPLE_RATE}");
    // A chosen part of the song: cut it out and loop it, so clip offsets count from its start.
    if let Some(r) = music.range {
        g.push_str(&format!(
            ",atrim=start={:.4}:end={:.4},asetpts=PTS-STARTPTS,aloop=loop=-1:size={}",
            r.start,
            r.end,
            (r.len() * SAMPLE_RATE as f64).round() as u64,
        ));
    }
    if n > 1 {
        g.push_str(&format!(",asplit={n}"));
    }
    for k in 0..n {
        g.push_str(&format!("[mi{k}]"));
    }
    g.push(';');
    let mut labels = String::new();
    for (k, c) in clips.iter().enumerate() {
        let len = c.len();
        let edge = JOIN_FADE.min(len / 2.0);
        let out = if c.end >= total - 1e-3 {
            Music::FADE_OUT.min(len / 2.0)
        } else {
            edge
        };
        let delay = (c.start * 1000.0).round() as u64;
        g.push_str(&format!(
            "[mi{k}]atrim=start={:.4}:end={:.4},asetpts=PTS-STARTPTS,{},apad=whole_dur={len:.4},atrim=end={len:.4},afade=t=in:d={edge:.4},afade=t=out:st={:.4}:d={out:.4}{}[mc{k}];",
            c.offset,
            c.offset + c.file_len(),
            atempo_chain(c.speed),
            len - out,
            if delay > 0 {
                format!(",adelay={delay}:all=1")
            } else {
                String::new()
            },
        ));
        labels.push_str(&format!("[mc{k}]"));
    }
    g.push_str(&format!(
        "{labels}amix=inputs={n}:normalize=0:duration=longest{}[mus];",
        gain_filter(music.level.gain()),
    ));
    g
}

/// The background music file to mix, when music is on. An error when it is on but its file
/// has gone from the project folder, so an export never quietly drops it.
fn music_source(dir: &Path, p: &Project) -> Result<Option<PathBuf>, ExportError> {
    let Some(m) = p.audio.active_music() else {
        return Ok(None);
    };
    let path = store::music_file(dir, &m.file);
    if path.exists() {
        Ok(Some(path))
    } else {
        Err(ExportError::MusicMissing(m.file.clone()))
    }
}

/// Audio files the Sound panel accepts as background music.
pub const MUSIC_EXTENSIONS: [&str; 7] = ["mp3", "m4a", "aac", "wav", "aiff", "flac", "ogg"];

/// Copy a music file into the project folder so the project keeps working if the original
/// moves. Returns the name it is stored under.
pub fn import_music(dir: &Path, from: &Path) -> Result<String, String> {
    let ext = from
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|e| MUSIC_EXTENSIONS.contains(&e.as_str()))
        .ok_or_else(|| {
            format!(
                "{} is not an audio file Cue can use. Choose an MP3, M4A, AAC, WAV, AIFF, FLAC or OGG file.",
                from.display()
            )
        })?;
    // A fresh name per import: undo can still reach an earlier pick, and its file stays.
    let id = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("music-{}.{ext}", &id[..8]);
    std::fs::copy(from, store::music_file(dir, &name)).map_err(|e| {
        format!(
            "Could not copy {} into the project ({e}). The project is unchanged; check the file can be read and try again.",
            from.display()
        )
    })?;
    Ok(name)
}

/// Play a music file (or just `range` of it) once at `gain` on the default output device.
/// Kill the child to stop.
pub fn spawn_music_preview(
    path: &Path,
    range: Option<SongRange>,
    gain: f32,
) -> Result<std::process::Child, String> {
    let ff = media::ffmpeg_path()
        .ok_or("Can't play the music: ffmpeg was not found. Install it with Homebrew (brew install ffmpeg).")?;
    let mut cmd = Command::new(ff);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if let Some(r) = range {
        cmd.args([
            "-ss",
            &format!("{:.3}", r.start),
            "-t",
            &format!("{:.3}", r.len()),
        ]);
    }
    cmd.arg("-i")
        .arg(path)
        .args([
            "-af",
            &format!("volume={gain:.3}"),
            "-f",
            "audiotoolbox",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Can't play the music (ffmpeg {e}). The project is unchanged."))
}

/// Play the soundtrack (recorded tracks with trims and speed, plus music) from output second
/// `from` on the default output device. Kill the child to stop. `None` when nothing is
/// audible or ffmpeg is unavailable; playback then stays silent and nothing else is affected.
pub fn spawn_preview_audio(dir: &Path, p: &Project, from: f64) -> Option<std::process::Child> {
    let ff = media::ffmpeg_path()?;
    let mut cmd = Command::new(ff);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    let mut inputs = AudioInputs::default();
    let mut next = 0;
    let seek = audio_seek(p, from);
    if !recorded_tracks(p).is_empty() {
        cmd.args(["-ss", &format!("{seek:.4}"), "-i"])
            .arg(store::screen_video(dir));
        inputs.screen = Some(next);
        next += 1;
    }
    // A missing music file only silences the preview; export reports it (`music_source`).
    if let Ok(Some(path)) = music_source(dir, p) {
        cmd.args(["-stream_loop", "-1", "-i"]).arg(path);
        inputs.music = Some(next);
    }
    let graph = audio_graph_from(p, inputs, from, seek)?;
    let spawned = cmd
        .args([
            "-filter_complex",
            &graph,
            "-map",
            "[aout]",
            "-f",
            "audiotoolbox",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match spawned {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!(
                "Preview audio could not start (ffmpeg {e}); playback continues without sound."
            );
            None
        }
    }
}

// ------------------------------------------------------------------ video

struct Prepared {
    pub tracks: Tracks,
    pub mask: Option<MaskTrack>,
}

/// Load cursor/silence/mask data. Runs person segmentation if the project needs it and it is
/// missing, reporting it as the `AnalysingCamera` stage.
fn prepare(
    dir: &Path,
    p: &Project,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Prepared, ExportError> {
    let mut cursor = CursorTrack::load(&store::cursor_file(dir), &p.source);
    if let Some(c) = cursor.as_mut() {
        c.rebuild(p.cursor.motion);
    }
    let mic_idx = if p.source.has_system_audio { 1 } else { 0 };
    let silence = if p.source.has_mic && p.camera.hide_during_silence {
        media::silence_spans(&store::screen_video(dir), mic_idx)
    } else {
        vec![]
    };
    let mask_path = store::mask_file(dir);
    let needs_mask = p.source.has_camera && p.camera.needs_person_mask();
    let mut mask = needs_mask.then(|| MaskTrack::load(&mask_path)).flatten();
    if needs_mask && mask.is_none() {
        // Said up front: the analysis may first wait for the editor's run to finish.
        on_progress(Progress {
            stage: Stage::AnalysingCamera,
            done: 0,
            total: 1,
            bytes: 0,
            remaining_secs: 0.0,
        });
        let started = Instant::now();
        let finished = media::segment(
            &store::camera_video(dir),
            &mask_path,
            cancel,
            &mut |done, total| {
                let rate = done as f64 / started.elapsed().as_secs_f64().max(1e-3);
                on_progress(Progress {
                    stage: Stage::AnalysingCamera,
                    done,
                    total,
                    bytes: 0,
                    remaining_secs: (total - done) as f64 / rate.max(1e-3),
                });
            },
        )?;
        if !finished {
            return Err(ExportError::Cancelled);
        }
        mask = Some(MaskTrack::load(&mask_path).ok_or(ExportError::Compose(
            "The camera mask could not be opened. Retry background removal.",
        ))?);
    }
    Ok(Prepared {
        tracks: Tracks {
            cursor,
            silence,
            text: Arc::new(TextTracks::new(p)),
        },
        mask,
    })
}

/// Screen decode width: just enough that the strongest zoom in the project still samples the
/// source at least 1:1 (capped at 2.2x the output, as before). Decoding is the export's
/// serial stage, so an unzoomed project shouldn't pay for pixels it never shows.
fn decode_width(p: &Project, (w, h): (u32, u32)) -> u32 {
    let (cw, ch) = p
        .appearance
        .crop
        .map_or((1.0, 1.0), |c| (c.w.clamp(0.01, 1.0), c.h.clamp(0.01, 1.0)));
    let aspect = p.source.width as f32 * cw / (p.source.height as f32 * ch).max(1.0);
    // Widest the device gets on the canvas: covering the frame can overflow its width.
    let device_w = (w as f32).max(h as f32 * aspect);
    let blocks = match p.zoom.mode {
        ZoomMode::None => 1.0,
        _ => p
            .zoom
            .blocks
            .iter()
            .filter(|b| !b.disabled)
            .map(ZoomBlock::peak_scale)
            .fold(1.0f32, f32::max),
    };
    let zoom = p.zoom.scale.max(1.0) * blocks;
    let need = (device_w * zoom / cw * 1.05).ceil() as u32;
    need.min((w as f32 * 2.2) as u32).min(p.source.width).max(2)
}

/// One frame's inputs, handed from the decoder to a compose worker.
struct Job {
    i: u64,
    scene: Scene,
    screen: Arc<Pixmap>,
    camera: Option<Arc<Pixmap>>,
    mask: Option<Arc<Mask8>>,
    /// The paired capture's side, when paired.
    pair: Option<crate::preview::Gathered>,
}

enum OutputFrame {
    Pixels(Vec<u8>),
    Repeat,
}

/// Limit all decoded, composing and out-of-order frames together. Queue sizes
/// alone don't bound memory when an early frame is slow and later ones finish.
fn frame_window(decoded: (u32, u32), output: (u32, u32), cores: usize, paired: bool) -> usize {
    let pixels = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
    // Approximate working set per job: decoded RGBA, canvas and output/scratch.
    let bytes = pixels(decoded)
        .saturating_mul(4)
        .saturating_add(pixels(output).saturating_mul(8))
        .saturating_mul(if paired { 2 } else { 1 });
    let budget = 384 * 1024 * 1024;
    ((budget / bytes.max(1)) as usize).clamp(1, cores * 2)
}

pub fn export_video(
    renderer: &Renderer,
    dir: &Path,
    p: &Project,
    s: &VideoSettings,
    out: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<(), ExportError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ExportError::Cancelled);
    }
    let ff = media::ffmpeg_path().ok_or(MediaError::FfmpegMissing)?;
    let prepared = prepare(dir, p, cancel, on_progress)?;
    let paired = paired(p)?;
    let (w, h) = output_size(p, s.scale);
    let fps = s.effective_fps();
    let total = (p.out_duration() * fps as f64).ceil().max(1.0) as u64;

    // A screenshot has no video to decode: every frame is the still, moved by the timeline.
    let still = if p.source.kind == SourceKind::Screenshot {
        Some(
            renderer
                .assets
                .load_abs(&store::screenshot_file(dir))
                .ok_or_else(|| {
                    ExportError::Compose(
                        "The screenshot file is missing, so the motion export has nothing to play.",
                    )
                })?,
        )
    } else {
        None
    };
    let dec_w = decode_width(p, (w, h));
    let dec_h = (dec_w as f32 * p.source.height as f32 / p.source.width as f32).round() as u32;
    let mut screen = if still.is_none() {
        Some(
            Fetcher::new(
                store::screen_video(dir),
                dec_w,
                dec_h,
                p.source.fps.max(24.0).min(fps as f32),
                p.source.duration,
            )
            .hardware_decode(),
        )
    } else {
        None
    };
    let mut camera = if p.source.has_camera {
        let cp = media::probe(&store::camera_video(dir)).ok();
        cp.map(|cp| {
            let cw = cp.width.min(960);
            let ch = (cw as f32 * cp.height as f32 / cp.width as f32).round() as u32;
            Fetcher::new(
                store::camera_video(dir),
                cw,
                ch,
                cp.fps.max(24.0).min(fps as f32),
                cp.duration,
            )
            .probed(&cp)
            .hardware_decode()
        })
    } else {
        None
    };
    // Held edge frames for join cross-dissolves; separate readers keep the main ones streaming.
    let mut screen_held = screen.as_ref().map(Fetcher::sibling);
    let mut camera_held = camera.as_ref().map(Fetcher::sibling);

    // MP4 frames go down the pipe as BT.709 4:2:0, converted on the compose workers: under
    // half the bytes of RGBA, and ffmpeg hands them to the hardware encoder untouched. GIF
    // palette generation wants RGB.
    let yuv_pipe = s.format == VideoFormat::Mp4;
    let tmp_out = ExportTemp::beside(out, "part");
    let mut cmd = Command::new(&ff);
    cmd.args([
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        if yuv_pipe { "yuv420p" } else { "rgba" },
        "-s",
        &format!("{w}x{h}"),
        "-r",
        &fps.to_string(),
        "-i",
        "-",
    ]);

    let clicks = match (&prepared.tracks.cursor, p.cursor.click_sound) {
        (Some(c), Some(sound)) if s.format == VideoFormat::Mp4 => Some(build_click_track(
            &renderer.assets,
            p,
            c,
            sound,
            out,
            cancel,
        )?),
        _ => None,
    };
    // Input 0 is the frame pipe; audio sources follow in this order.
    let music = if s.format == VideoFormat::Mp4 {
        music_source(dir, p)?
    } else {
        None
    };
    let mut inputs = AudioInputs::default();
    let mut next = 1;
    if !recorded_tracks(p).is_empty() {
        inputs.screen = Some(next);
        next += 1;
    }
    if clicks.is_some() {
        inputs.clicks = Some(next);
        next += 1;
    }
    if music.is_some() {
        inputs.music = Some(next);
    }
    let graph = if s.format == VideoFormat::Mp4 {
        audio_graph_from(p, inputs, 0.0, 0.0)
    } else {
        None
    };

    match s.format {
        VideoFormat::Mp4 => {
            if graph.is_some() {
                if inputs.screen.is_some() {
                    cmd.arg("-i").arg(store::screen_video(dir));
                }
                if let Some(path) = &clicks {
                    cmd.args([
                        "-f",
                        "f32le",
                        "-ar",
                        &SAMPLE_RATE.to_string(),
                        "-ac",
                        "2",
                        "-i",
                    ])
                    .arg(&path.0);
                }
                if let Some(path) = &music {
                    cmd.args(["-stream_loop", "-1", "-i"]).arg(path);
                }
                cmd.args([
                    "-filter_complex",
                    graph.as_deref().unwrap_or(""),
                    "-map",
                    "0:v",
                    "-map",
                    "[aout]",
                    "-c:a",
                    "aac",
                    "-b:a",
                    "192k",
                ]);
            }
            let bitrate = s.mp4_bitrate((w, h));
            cmd.args([
                "-c:v",
                "h264_videotoolbox",
                "-b:v",
                &bitrate.to_string(),
                "-pix_fmt",
                "yuv420p",
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-color_range",
                "tv",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
            ]);
        }
        VideoFormat::Gif => {
            cmd.args([
                "-filter_complex",
                &format!("[0:v]fps={fps},split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4"),
                "-f",
                "gif",
            ]);
        }
    }
    cmd.arg(&tmp_out.0);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| MediaError::Spawn {
            tool: "ffmpeg",
            source,
        })?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| ExportError::Encoder("no encoder stdin".into()))?;
    // The encoder can stop reading frames when its error pipe fills. Drain it
    // while writing, keeping just the last diagnostic even for damaged inputs.
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| ExportError::Encoder("no encoder stderr".into()))?;
    let diagnostic = std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
        let mut last = Vec::new();
        for line in BufReader::new(stderr).split(b'\n') {
            let line = line?;
            if !line.is_empty() {
                last = line;
            }
        }
        Ok(last)
    });

    // Three stages run at once: one thread decodes in order, a pool composes frames in
    // parallel (compose is the costly part), and this thread writes them to ffmpeg in order.
    let started = Instant::now();
    let cores = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    let window = frame_window((dec_w, dec_h), (w, h), cores, paired.is_some());
    let workers = cores.min(window).min(total as usize);
    let (written, permits) = mpsc::channel::<()>();
    let (job_tx, job_rx) = mpsc::sync_channel::<Job>(workers);
    let job_rx = Arc::new(Mutex::new(job_rx));
    let (px_tx, px_rx) = mpsc::sync_channel::<Result<(u64, OutputFrame), ExportError>>(workers);
    let tracks = &prepared.tracks;
    let mask_track = prepared.mask.as_ref();

    let mut result: Result<(), ExportError> = Ok(());
    std::thread::scope(|sc| {
        let decode_tx = px_tx.clone();
        let paired = &paired;
        sc.spawn(move || {
            let mut mask_cache: Option<(i64, Arc<Mask8>)> = None;
            let mut pair_session = None;
            let mut reuse = FrameReuse::default();
            for i in 0..total {
                if i >= window as u64 && permits.recv().is_err() {
                    return;
                }
                if cancel.load(Ordering::Relaxed) {
                    let _ = decode_tx.send(Err(ExportError::Cancelled));
                    return;
                }
                let t = i as f64 / fps as f64;
                let (scene, src_t) = timeline::scene_at(p, tracks, t);
                let held = p.join_at(t).map(|j| j.held());
                let frame = match (&still, screen.as_mut(), screen_held.as_mut()) {
                    (Some(still), _, _) => still.clone(),
                    (None, Some(screen), Some(sh)) => match screen.get_joined(sh, src_t, held) {
                        Ok(Some(f)) => f,
                        Ok(None) => {
                            let _ = decode_tx
                                .send(Err(ExportError::Compose("no video frame available")));
                            return;
                        }
                        Err(e) => {
                            let _ = decode_tx.send(Err(e.into()));
                            return;
                        }
                    },
                    (None, _, _) => {
                        let _ = decode_tx.send(Err(ExportError::Compose("no screen source")));
                        return;
                    }
                };
                if reuse.repeated(p, &frame, &scene) {
                    if decode_tx.send(Ok((i, OutputFrame::Repeat))).is_err() {
                        return;
                    }
                    continue;
                }
                let cam_t = (src_t - p.source.camera_offset).max(0.0);
                let cam_held = held.map(|(t, o)| ((t - p.source.camera_offset).max(0.0), o));
                let camera = match (&mut camera, &mut camera_held, scene.camera_visible) {
                    (Some(c), Some(ch), true) => c.get_joined(ch, cam_t, cam_held).ok().flatten(),
                    _ => None,
                };
                let mask = match (mask_track, camera.is_some()) {
                    (Some(m), true) => {
                        let key = (cam_t * m.fps as f64) as i64;
                        if mask_cache.as_ref().map(|(k, _)| *k) != Some(key) {
                            mask_cache = m.at(cam_t).map(|mm| (key, Arc::new(mm)));
                        }
                        mask_cache.as_ref().map(|(_, mm)| mm.clone())
                    }
                    _ => None,
                };
                let pair = match paired {
                    Some(pp) => {
                        match gather_pair(renderer, p, pp, &mut pair_session, t, w.max(h)) {
                            Ok(g) => g,
                            Err(e) => {
                                let _ = decode_tx.send(Err(e));
                                return;
                            }
                        }
                    }
                    None => None,
                };
                let job = Job {
                    i,
                    scene,
                    screen: frame,
                    camera,
                    mask,
                    pair,
                };
                // Fails only when every compose worker has stopped.
                if job_tx.send(job).is_err() {
                    return;
                }
            }
        });

        for _ in 0..workers {
            let job_rx = job_rx.clone();
            let px_tx = px_tx.clone();
            sc.spawn(move || {
                // Compose's inner rayon loops run inline on a private one-thread pool: frames
                // already fill every core, so fanning each one out again only oversubscribes
                // them. The shared pool stays free for the decoder's colour conversion.
                let solo = rayon::ThreadPoolBuilder::new().num_threads(1).build().ok();
                loop {
                    let job = match job_rx.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };
                    let Ok(job) = job else { return };
                    if cancel.load(Ordering::Relaxed) {
                        let _ = px_tx.send(Err(ExportError::Cancelled));
                        return;
                    }
                    let compose = || {
                        renderer.compose_paired(
                            p,
                            (w, h),
                            &Inputs {
                                screen: Some(&job.screen),
                                camera: job.camera.as_deref(),
                                mask: job.mask.as_deref(),
                            },
                            &job.scene,
                            job.pair
                                .as_ref()
                                .zip(paired.as_ref())
                                .map(|(g, (_, snapshot))| crate::render::PairSide {
                                    project: &snapshot.project,
                                    inputs: g.inputs(),
                                    scene: &g.scene,
                                }),
                        )
                    };
                    let px = match &solo {
                        Some(pool) => pool.install(compose),
                        None => compose(),
                    }
                    .map(|px| {
                        let bytes = if yuv_pipe {
                            media::rgba_to_yuv420(px.data(), w as usize, h as usize)
                        } else {
                            px.take()
                        };
                        (job.i, OutputFrame::Pixels(bytes))
                    })
                    .ok_or(ExportError::Compose("canvas allocation failed"));
                    if px_tx.send(px).is_err() {
                        return;
                    }
                }
            });
        }
        // Workers hold the only receivers now, so the decoder stops once they all exit.
        drop(job_rx);
        drop(px_tx);

        let mut pending = BTreeMap::new();
        let mut next = 0u64;
        let mut previous = None;
        for msg in px_rx {
            let (i, px) = match msg {
                Ok(v) => v,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            };
            pending.insert(i, px);
            while let Some(px) = pending.remove(&next) {
                if cancel.load(Ordering::Relaxed) {
                    result = Err(ExportError::Cancelled);
                    break;
                }
                if let OutputFrame::Pixels(bytes) = px {
                    previous = Some(bytes);
                }
                let Some(bytes) = &previous else {
                    result = Err(ExportError::Compose("missing initial frame"));
                    break;
                };
                if stdin.write_all(bytes).is_err() {
                    result = Err(ExportError::Encoder(
                        "encoder closed its input early".into(),
                    ));
                    break;
                }
                let _ = written.send(());
                next += 1;
                if next.is_multiple_of(4) || next == total {
                    let el = started.elapsed().as_secs_f64();
                    let rate = next as f64 / el.max(1e-3);
                    on_progress(Progress {
                        stage: Stage::Rendering,
                        done: next,
                        total,
                        bytes: std::fs::metadata(&tmp_out.0).map(|m| m.len()).unwrap_or(0),
                        remaining_secs: (total - next) as f64 / rate,
                    });
                }
            }
            if result.is_err() || next == total {
                break;
            }
        }
        // Wake a decoder waiting for space on cancellation or encoder failure.
        // The dropped pixel receiver also releases blocked compose workers.
        drop(written);
        if result.is_ok() && next < total {
            result = Err(ExportError::Compose("a frame went missing in the pipeline"));
        }
    });
    drop(stdin);
    // GIF palette generation and MP4 finalization can outlive the last frame.
    // Cancellation remains effective until the completed file is published.
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if result.is_err() || cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let diagnostic = diagnostic
        .join()
        .map_err(|_| ExportError::Encoder("could not read the encoder log".into()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(ExportError::Cancelled);
    }
    if !status.success() && matches!(result, Ok(()) | Err(ExportError::Encoder(_))) {
        let line = diagnostic?;
        if !line.is_empty() {
            return Err(ExportError::Encoder(
                String::from_utf8_lossy(&line).into_owned(),
            ));
        }
        result?;
        return Err(ExportError::Encoder(format!("ffmpeg exited with {status}")));
    }
    result?;
    std::fs::rename(&tmp_out.0, out)?;
    Ok(())
}

pub fn default_export_path(p: &Project, ext: &str) -> PathBuf {
    let base = dirs::document_dir().unwrap_or_else(std::env::temp_dir);
    let safe: String = p
        .name
        .chars()
        .map(|c| if c == '/' || c == ':' { '-' } else { c })
        .collect();
    base.join(format!("{safe}.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_at_the_last_frame_preserves_the_destination() {
        if media::ffmpeg_path().is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("cue-cancel-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let out = dir.join("existing.gif");
        std::fs::write(&out, b"keep").unwrap();
        let mut still = Pixmap::new(10, 10).unwrap();
        still.fill(tiny_skia::Color::WHITE);
        still.save_png(store::screenshot_file(&dir)).unwrap();
        let mut p = Project::new("test".into(), source(SourceKind::Screenshot, false, false));
        p.appearance.background.fill = Fill::None;
        p.play_still_for(1.0);
        let cancel = AtomicBool::new(false);
        let result = export_video(
            &Renderer::new(Arc::new(Resources::new())),
            &dir,
            &p,
            &VideoSettings {
                format: VideoFormat::Gif,
                fps: 10,
                scale: 0.05,
            },
            &out,
            &cancel,
            &mut |progress| {
                if progress.done == progress.total {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        );
        let saved = std::fs::read(&out).unwrap();
        let files = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(matches!(result, Err(ExportError::Cancelled)), "{result:?}");
        assert_eq!(saved, b"keep");
        assert_eq!(files, 2);
    }

    #[test]
    fn click_track_mixes_overlaps_across_blocks_and_leaves_gaps_silent() {
        let file = ExportTemp::beside(&std::env::temp_dir().join("cue"), "test.raw");
        let out = std::fs::File::create_new(&file.0).unwrap();
        let samples = 40_002;
        let events: [(usize, &[f32]); 4] = [
            (8190, &[0.5, -0.25, 0.75, -0.5]),
            (8192, &[0.75, -0.75, 0.1, 0.2]),
            (40_000, &[0.5, -0.5, 1.0, 1.0]),
            (50_000, &[1.0, 1.0]),
        ];
        mix_clicks(&out, samples, 1.0, events, &AtomicBool::new(false)).unwrap();
        let bytes = std::fs::read(&file.0).unwrap();
        let actual = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(actual.len(), samples);
        assert!(actual[..8190].iter().all(|&v| v == 0.0));
        assert_eq!(&actual[8190..8196], &[0.5, -0.25, 1., -1., 0.1, 0.2]);
        assert!(actual[8196..40_000].iter().all(|&v| v == 0.0));
        assert_eq!(&actual[40_000..], &[0.5, -0.5]);
    }

    #[test]
    fn frame_window_limits_large_exports_and_always_allows_progress() {
        let full_hd = (1920, 1080);
        let uhd = (3840, 2160);
        let small = frame_window(full_hd, full_hd, 10, false);
        let large = frame_window(uhd, uhd, 10, false);
        assert!((10..=20).contains(&small));
        assert!(large < small);
        assert!(frame_window(uhd, uhd, 10, true) < large);
        assert_eq!(frame_window((u32::MAX, u32::MAX), uhd, 8, true), 1);
    }

    #[test]
    fn output_size_follows_aspect_and_scale() {
        let mut p = Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Screenshot,
                width: 10,
                height: 10,
                fps: 0.0,
                duration: 0.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: false,
                points_w: 10.0,
                points_h: 10.0,
            },
        );
        assert_eq!(output_size(&p, 1.0), (1920, 1080));
        p.appearance.aspect = AspectRatio { w: 1080, h: 1350 };
        assert_eq!(output_size(&p, 0.5), (540, 674)); // 675 rounds down to an even height
    }

    /// A paired frame exports at full resolution, even one saved with a bare 16×9 shape.
    #[test]
    fn a_paired_frame_exports_at_full_resolution() {
        let mut p = Project::new("t".into(), source(SourceKind::Screenshot, false, false));
        p.pair = Some(crate::pair::Pair::new("other".into()));
        p.appearance.aspect = crate::pair::Arrangement::Side.suggested_aspect();
        assert_eq!(output_size(&p, 1.0), (1920, 1080));
        assert_eq!(output_size(&p, 2.0), (3840, 2160));
        p.appearance.aspect = AspectRatio { w: 16, h: 9 };
        assert_eq!(output_size(&p, 1.0), (1920, 1080));
        p.appearance.aspect = crate::pair::Arrangement::Stack.suggested_aspect();
        assert_eq!(output_size(&p, 1.0), (1080, 1920));
    }

    /// A portrait phone frame shrunk to fit a landscape still keeps its shape.
    #[test]
    fn still_decode_keeps_the_source_shape() {
        assert_eq!(still_decode_size((1206, 2622), (1280, 800)), (368, 800));
        assert_eq!(still_decode_size((2940, 1912), (1280, 800)), (1230, 800));
        assert_eq!(still_decode_size((640, 400), (1280, 800)), (640, 400));
    }

    #[test]
    fn resolution_sets_the_short_side() {
        let mut p = Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Recording,
                width: 10,
                height: 10,
                fps: 30.0,
                duration: 1.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: false,
                points_w: 10.0,
                points_h: 10.0,
            },
        );
        assert_eq!(output_size(&p, Resolution::P480.scale(&p)), (852, 480));
        assert_eq!(output_size(&p, Resolution::P720.scale(&p)), (1280, 720));
        assert_eq!(output_size(&p, Resolution::P1080.scale(&p)), (1920, 1080));
        p.appearance.aspect = AspectRatio { w: 1080, h: 1920 };
        assert_eq!(output_size(&p, Resolution::P2160.scale(&p)), (2160, 3840));
    }

    #[test]
    fn decode_width_follows_the_strongest_zoom() {
        let mut p = Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Recording,
                width: 2880,
                height: 1620,
                fps: 60.0,
                duration: 10.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: false,
                points_w: 1440.0,
                points_h: 810.0,
            },
        );
        p.zoom.mode = ZoomMode::None;
        // No zoom: about the output width, not the full source.
        assert_eq!(decode_width(&p, (1280, 720)), 1344);
        p.zoom.mode = ZoomMode::Manual;
        p.zoom.blocks = vec![ZoomBlock {
            start: 1.0,
            end: 2.0,
            scale: 2.0,
            focus: None,
            disabled: false,
            position: (0.0, 0.0),
            rotation: Rotation3d::ZERO,
            easing: Easing::Smooth,
            fold: None,
            lid: None,
            to: None,
        }];
        assert_eq!(decode_width(&p, (1280, 720)), 2688);
        // A deeper end keyframe needs the sharper decode.
        p.zoom.blocks[0].to = Some(Keyframe {
            scale: 4.0,
            ..p.zoom.blocks[0].start_keyframe()
        });
        assert_eq!(decode_width(&p, (1280, 720)), 2816);
        p.zoom.blocks[0].to = None;
        // Capped by the source and by 2.2x the output.
        assert_eq!(decode_width(&p, (1920, 1080)), 2880);
        p.zoom.blocks[0].scale = 4.0;
        assert_eq!(decode_width(&p, (1280, 720)), 2816);
        // A disabled block doesn't count.
        p.zoom.blocks[0].disabled = true;
        assert_eq!(decode_width(&p, (1280, 720)), 1344);
    }

    #[test]
    fn smaller_frames_mean_smaller_estimates() {
        let base = VideoSettings::default();
        assert!(base.estimated_bytes((1280, 720), 10.0) < base.estimated_bytes((1920, 1080), 10.0));
        assert_eq!(base.estimated_bytes((1920, 1080), 0.0), 0);
        let gif = VideoSettings {
            format: VideoFormat::Gif,
            ..base
        };
        assert_eq!(gif.effective_fps(), 20);
    }

    #[test]
    fn atempo_splits_fast_speeds() {
        assert_eq!(atempo_chain(1.0), "atempo=1.0000");
        assert_eq!(atempo_chain(4.0), "atempo=2.0,atempo=2.0000");
    }

    #[test]
    fn audio_graph_absent_without_audio_or_clicks() {
        let p = Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Recording,
                width: 10,
                height: 10,
                fps: 30.0,
                duration: 5.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: false,
                points_w: 10.0,
                points_h: 10.0,
            },
        );
        assert!(audio_graph(&p, false).is_none());
        let g = audio_graph(&p, true).unwrap();
        assert!(g.contains("[2:a]") && g.contains("amix=inputs=1"));
    }

    #[test]
    fn audio_graph_pads_late_tracks_and_starts_at_offset() {
        let mut p = Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Recording,
                width: 10,
                height: 10,
                fps: 30.0,
                duration: 5.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: true,
                has_mic: true,
                points_w: 10.0,
                points_h: 10.0,
            },
        );
        assert!(p.split_at(2.0));
        let g = audio_graph_from(&p, screen_at(0), 1.5, 0.0).unwrap();
        // Both tracks, both segments, each padded from t=0 before trimming.
        assert_eq!(g.matches("aresample=async=1:first_pts=0,atrim").count(), 4);
        assert!(g.contains("[0:a:0]") && g.contains("[0:a:1]") && !g.contains("[1:a"));
        // The first segment starts at the playhead, not at 0 to be trimmed off afterwards.
        assert_eq!(g.matches("atrim=start=1.5000:end=2.0000").count(), 2);
        assert_eq!(
            g.matches("apad=whole_dur=0.5000,atrim=end=0.5000").count(),
            2
        );
        assert!(g.ends_with("amix=inputs=2:normalize=0:duration=longest[aout]"));
        // A plain split plays straight through, so nothing fades.
        assert!(!g.contains("afade"));
        // From inside the second segment the first is left out entirely.
        let g = audio_graph_from(&p, screen_at(0), 2.5, 0.0).unwrap();
        assert_eq!(g.matches("aresample=async=1:first_pts=0,atrim").count(), 2);
        assert_eq!(g.matches("atrim=start=2.5000:end=5.0000").count(), 2);
        // Nothing is left to play from the end.
        assert!(audio_graph_from(&p, screen_at(0), 5.0, 0.0).is_none());
        // Opened a second before the playhead's source time, trims count from there.
        assert_eq!(audio_seek(&p, 0.0), 0.0);
        assert!((audio_seek(&p, 2.5) - 1.5).abs() < 1e-9);
        let g = audio_graph_from(&p, screen_at(0), 2.5, 1.5).unwrap();
        assert_eq!(g.matches("atrim=start=1.0000:end=3.5000").count(), 2);

        // Deleting the middle makes a join: the outgoing side fades out, the incoming one in.
        assert!(p.split_at(3.0));
        assert!(p.remove_segment(1));
        let g = audio_graph_from(&p, screen_at(0), 0.0, 0.0).unwrap();
        assert_eq!(g.matches("afade=t=out:st=1.9600:d=0.0400").count(), 2);
        assert_eq!(g.matches("afade=t=in:d=0.0400").count(), 2);
    }

    #[test]
    fn audio_segments_hold_exact_output_length() {
        let mut p = Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Recording,
                width: 10,
                height: 10,
                fps: 30.0,
                duration: 6.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: true,
                has_mic: false,
                points_w: 10.0,
                points_h: 10.0,
            },
        );
        assert!(p.split_at(2.0));
        p.segments[1].speed = 4.0;
        let g = audio_graph(&p, false).unwrap();
        // atempo ends each segment a little short; padding and trimming to the segment's
        // output length keeps later segments from drifting ahead of the video.
        assert!(g.contains("atempo=1.0000,apad=whole_dur=2.0000,atrim=end=2.0000"));
        assert!(g.contains("atempo=2.0000,apad=whole_dur=1.0000,atrim=end=1.0000"));
    }

    fn screen_at(i: usize) -> AudioInputs {
        AudioInputs {
            screen: Some(i),
            ..AudioInputs::default()
        }
    }

    fn source(kind: SourceKind, system: bool, mic: bool) -> Source {
        Source {
            kind,
            width: 10,
            height: 10,
            fps: 30.0,
            duration: 4.0,
            has_camera: false,
            camera_offset: 0.0,
            has_system_audio: system,
            has_mic: mic,
            points_w: 10.0,
            points_h: 10.0,
        }
    }

    #[test]
    fn levels_and_voice_mode_shape_the_mix() {
        let mut p = Project::new("t".into(), source(SourceKind::Recording, true, true));
        p.audio.system.on = false;
        p.audio.mic.volume = 150.0;
        p.audio.voice = VoiceMode::Warm;
        p.audio.master.volume = 120.0;
        let g = audio_graph_from(&p, screen_at(0), 0.0, 0.0).unwrap();
        // System audio is off, so only the mic (stream 1) is mixed, warmed and boosted.
        assert!(!g.contains("[0:a:0]") && g.contains("[0:a:1]"));
        assert!(g.contains(&format!(
            "concat=n=1:v=0:a=1,{},volume=1.500[a0]",
            VoiceMode::Warm.filter().unwrap()
        )));
        // The master boost is limited so it cannot clip.
        assert!(g.ends_with(
            "amix=inputs=1:normalize=0:duration=longest,volume=1.200,alimiter=limit=0.98[aout]"
        ));

        p.audio.voice = VoiceMode::Off;
        p.audio.mic.volume = 100.0;
        p.audio.master.volume = 100.0;
        let g = audio_graph_from(&p, screen_at(0), 0.0, 0.0).unwrap();
        assert!(g.contains("concat=n=1:v=0:a=1[a0]"));
        assert!(!g.contains("volume="));

        p.audio.master.on = false;
        assert!(audio_graph_from(&p, screen_at(0), 0.0, 0.0).is_none());
    }

    #[test]
    fn music_plays_under_a_still_and_fades_out() {
        let mut p = Project::new("t".into(), source(SourceKind::Screenshot, false, false));
        p.mode = Mode::Motion;
        p.ensure_still_timeline();
        let inputs = AudioInputs {
            music: Some(1),
            ..AudioInputs::default()
        };
        assert!(
            audio_graph_from(&p, inputs, 0.0, 0.0).is_none(),
            "no music chosen"
        );
        let total = p.out_duration();
        assert!(total > 0.0);
        p.audio.music = Some(Music::new(
            "music.mp3".into(),
            Level {
                on: true,
                volume: 40.0,
            },
            total,
        ));
        let g = audio_graph_from(&p, inputs, 0.0, 0.0).unwrap();
        assert!(g.starts_with(&format!(
            "[1:a]aresample=48000[mi0];[mi0]atrim=start=0.0000:end={total:.4},asetpts=PTS-STARTPTS,atempo=1.0000,apad=whole_dur={total:.4},atrim=end={total:.4},afade=t=in:d=0.0400,afade=t=out:st={:.4}:d=1.5000[mc0];[mc0]amix=inputs=1:normalize=0:duration=longest,volume=0.400[mus];",
            total - Music::FADE_OUT
        )), "{g}");
        assert!(g.contains("[mus]amix=inputs=1"));
        // A still has no recorded tracks, even if a screen input were offered.
        assert!(recorded_tracks(&p).is_empty());

        p.audio.music.as_mut().unwrap().level.on = false;
        assert!(audio_graph_from(&p, inputs, 0.0, 0.0).is_none());
    }

    #[test]
    fn music_clips_play_their_own_stretch_at_their_place_and_speed() {
        let mut p = Project::new("t".into(), source(SourceKind::Screenshot, false, false));
        p.mode = Mode::Motion;
        p.ensure_still_timeline();
        let total = p.out_duration();
        let mut m = Music::new("music.mp3".into(), Level::FULL, total);
        assert!(m.split_at(2.0));
        m.clips[1].speed = 2.0;
        // Trim the second clip's head by half a second: it starts later in the file too.
        m.trim(1, true, 2.5, total);
        p.audio.music = Some(m);
        let g = audio_graph_from(
            &p,
            AudioInputs {
                music: Some(1),
                ..AudioInputs::default()
            },
            0.0,
            0.0,
        )
        .unwrap();
        assert!(
            g.starts_with("[1:a]aresample=48000,asplit=2[mi0][mi1];"),
            "{g}"
        );
        assert!(g.contains("[mi0]atrim=start=0.0000:end=2.0000,"), "{g}");
        // 2s into the file at the split, plus 0.5s trimmed at 2x.
        let len = total - 2.5;
        assert!(
            g.contains(&format!(
                "[mi1]atrim=start=3.0000:end={:.4},asetpts=PTS-STARTPTS,atempo=2.0000,",
                3.0 + len * 2.0
            )),
            "{g}"
        );
        assert!(g.contains(",adelay=2500:all=1[mc1];"), "{g}");
        assert!(g.contains("[mc0][mc1]amix=inputs=2"), "{g}");
    }

    #[test]
    fn a_chosen_song_range_is_cut_out_and_looped() {
        let mut p = Project::new("t".into(), source(SourceKind::Screenshot, false, false));
        p.mode = Mode::Motion;
        p.ensure_still_timeline();
        let total = p.out_duration();
        let mut m = Music::new("music.mp3".into(), Level::FULL, total);
        m.range = Some(SongRange {
            start: 30.0,
            end: 42.5,
        });
        p.audio.music = Some(m);
        let g = audio_graph_from(
            &p,
            AudioInputs {
                music: Some(1),
                ..AudioInputs::default()
            },
            0.0,
            0.0,
        )
        .unwrap();
        // 12.5s at 48 kHz is 600000 samples.
        assert!(
            g.starts_with(
                "[1:a]aresample=48000,atrim=start=30.0000:end=42.5000,asetpts=PTS-STARTPTS,aloop=loop=-1:size=600000[mi0];"
            ),
            "{g}"
        );
        // Clips still read from the top of the (now cut) song.
        assert!(g.contains("[mi0]atrim=start=0.0000:"), "{g}");
    }

    #[test]
    fn song_range_fits_inside_the_file() {
        assert_eq!(SongRange::fit(0.0, 60.0, 60.0), None, "whole file");
        assert_eq!(
            SongRange::fit(50.0, 10.0, 60.0),
            Some(SongRange {
                start: 10.0,
                end: 50.0
            }),
            "drag past the other handle"
        );
        let r = SongRange::fit(59.8, 70.0, 60.0).unwrap();
        assert_eq!(
            (r.start, r.end),
            (59.0, 60.0),
            "never narrower than a second"
        );
        assert_eq!(SongRange::fit(0.0, 0.5, 0.8), None, "too short to cut");
        let m = Music {
            range: Some(SongRange {
                start: 10.0,
                end: 20.0,
            }),
            ..Music::new("m.mp3".into(), Level::FULL, 5.0)
        };
        let range = m.playback_range(60.0);
        assert_eq!(range.file_pos(3.0), 13.0);
        assert_eq!(range.file_pos(12.0), 12.0, "wraps inside the range");
    }

    #[test]
    fn atempo_chains_stages_beyond_its_range() {
        assert_eq!(atempo_chain(1.5), "atempo=1.5000");
        assert_eq!(atempo_chain(6.0), "atempo=2.0,atempo=2.0,atempo=1.5000");
        assert_eq!(atempo_chain(0.2), "atempo=0.5,atempo=0.5,atempo=0.8000");
    }

    #[test]
    fn missing_music_file_fails_the_export() {
        let dir = std::env::temp_dir().join(format!("cue-music-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Project::new("t".into(), source(SourceKind::Recording, false, false));
        assert!(matches!(music_source(&dir, &p), Ok(None)));
        p.audio.music = Some(Music::new("music.mp3".into(), Level::FULL, 10.0));
        assert!(
            matches!(music_source(&dir, &p), Err(ExportError::MusicMissing(n)) if n == "music.mp3")
        );
        std::fs::write(dir.join("music.mp3"), b"x").unwrap();
        assert!(matches!(music_source(&dir, &p), Ok(Some(_))));
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod e2e {
    use super::*;
    use crate::media::{RecordOptions, Recording, Target};

    /// Needs Screen Recording permission and ffmpeg: `cargo test e2e -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn record_import_export_round_trip() {
        let helper = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/debug/cue-helper");
        unsafe { std::env::set_var("CUE_HELPER", &helper) };
        let lib = std::env::var("CUE_LIBRARY")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                std::env::temp_dir().join(format!("cue-e2e-{}", std::process::id()))
            });
        unsafe { std::env::set_var("CUE_LIBRARY", &lib) };

        let devices = media::list_devices().expect("list devices");
        let display = devices.displays.first().expect("a display").id;

        // Screenshot -> still export
        let sdir = store::new_capture_dir(SourceKind::Screenshot).unwrap();
        let (w, h) = media::screenshot(&Target::Display(display), &store::screenshot_file(&sdir))
            .expect("screenshot");
        let sp = store::import_screenshot(&sdir, w, h, crate::project::Framing::Bare).unwrap();
        let renderer = Renderer::new(Arc::new(Resources::new()));
        let png = lib.join("still.png");
        export_image(&renderer, &sdir, &sp, 0.5, ImageFormat::Png, &png).expect("still export");
        assert!(std::fs::metadata(&png).unwrap().len() > 10_000);

        // Recording -> video export
        let rdir = store::new_capture_dir(SourceKind::Recording).unwrap();
        let rec = Recording::start(
            &Target::Display(display),
            &rdir,
            &RecordOptions {
                fps: 30,
                ..Default::default()
            },
        )
        .expect("start");
        std::thread::sleep(std::time::Duration::from_millis(2500));
        rec.stop().expect("stop");
        let mut rp = store::import_recording(&rdir, false, false, crate::project::Framing::Bare)
            .expect("import");
        assert!(rp.source.duration > 1.0, "duration {}", rp.source.duration);
        rp.segments[0].speed = 2.0;
        let out = lib.join("out.mp4");
        let mut last = None;
        export_video(
            &renderer,
            &rdir,
            &rp,
            &VideoSettings {
                format: VideoFormat::Mp4,
                fps: 30,
                scale: 0.5,
                ..Default::default()
            },
            &out,
            &AtomicBool::new(false),
            &mut |pr| last = Some(pr),
        )
        .expect("video export");
        let pr = last.expect("progress reported");
        assert_eq!(pr.done, pr.total);
        let probed = media::probe(&out).expect("probe output");
        assert_eq!((probed.width, probed.height), (960, 540));
        assert!(
            (probed.duration - rp.out_duration()).abs() < 0.35,
            "dur {} vs {}",
            probed.duration,
            rp.out_duration()
        );
        println!(
            "exported {} bytes, {}s",
            std::fs::metadata(&out).unwrap().len(),
            probed.duration
        );
        if std::env::var("CUE_KEEP").is_err() {
            let _ = std::fs::remove_dir_all(lib);
        }
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// Export timing on a real capture:
    /// `CUE_BENCH_DIR=~/Movies/Cue/rec-… cargo test --release bench -- --ignored --nocapture`.
    /// Optional `CUE_BENCH_RES=720|1080|2160`, `CUE_BENCH_FPS`, and `CUE_BENCH_KEEP=out.mp4`.
    #[test]
    #[ignore]
    fn export_speed() {
        let Ok(dir) = std::env::var("CUE_BENCH_DIR") else {
            return;
        };
        let dir = PathBuf::from(dir);
        let p = store::load(&dir).expect("load project");
        let res = match std::env::var("CUE_BENCH_RES").as_deref() {
            Ok("720") => Resolution::P720,
            Ok("2160") => Resolution::P2160,
            _ => Resolution::P1080,
        };
        let fps = std::env::var("CUE_BENCH_FPS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(60);
        let renderer = Renderer::new(Arc::new(Resources::new()));
        let out = std::env::temp_dir().join(format!("cue-bench-{}.mp4", std::process::id()));
        let started = Instant::now();
        let mut last = None;
        export_video(
            &renderer,
            &dir,
            &p,
            &VideoSettings {
                fps,
                scale: res.scale(&p),
                ..Default::default()
            },
            &out,
            &AtomicBool::new(false),
            &mut |pr| last = Some(pr),
        )
        .expect("export");
        let el = started.elapsed().as_secs_f64();
        let pr = last.expect("progress");
        let probed = media::probe(&out).expect("probe");
        println!(
            "{}x{} @{fps}: {} frames in {el:.2}s = {:.1} fps ({:.2}x realtime), out {:.2}s",
            probed.width,
            probed.height,
            pr.total,
            pr.total as f64 / el,
            p.out_duration() / el,
            probed.duration
        );
        match std::env::var("CUE_BENCH_KEEP") {
            Ok(keep) => std::fs::rename(&out, &keep).expect("keep the export"),
            Err(_) => {
                let _ = std::fs::remove_file(out);
            }
        }
    }
}

#[cfg(test)]
mod samples {
    use super::*;

    /// Visual check: `CUE_SAMPLE_SRC=shot.png CUE_SAMPLE_OUT=dir cargo test samples -- --ignored`.
    #[test]
    #[ignore]
    fn render_sample_stills() {
        let (Ok(src), Ok(out)) = (
            std::env::var("CUE_SAMPLE_SRC"),
            std::env::var("CUE_SAMPLE_OUT"),
        ) else {
            return;
        };
        let dir = PathBuf::from(&out).join("cap");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(&src, store::screenshot_file(&dir)).unwrap();
        let img = image::open(&src).unwrap();
        let mut p = store::import_screenshot(
            &dir,
            img.width(),
            img.height(),
            crate::project::Framing::Framed,
        )
        .unwrap();
        let r = Renderer::new(Arc::new(Resources::new()));
        export_image(
            &r,
            &dir,
            &p,
            0.6,
            ImageFormat::Png,
            &PathBuf::from(&out).join("a-default.png"),
        )
        .unwrap();
        p.appearance.browser.chrome = BrowserChrome::Light;
        p.appearance.browser.url = "shotbase.app".into();
        p.appearance.background.fill = Fill::Wallpaper(8);
        p.appearance.background.padding = 12.0;
        p.appearance.shadow.opacity = 60.0;
        p.appearance.scene_shadow = Some(SceneShadow {
            pattern: 2,
            opacity: 40.0,
            overlay: true,
        });
        p.zoom.rotation = Rotation3d {
            x: 8.0,
            y: -18.0,
            z: 2.0,
        };
        p.appearance.border.thickness = 6.0;
        let id = p.fresh_id();
        p.annotations.push(Annotation {
            id,
            rect: NRect {
                x: 0.1,
                y: 0.08,
                w: 0.3,
                h: 0.1,
            },
            kind: AnnotationKind::Text {
                text: "Hello cue".into(),
                size: 54.0,
                color: Rgb::WHITE,
                style: TextFace::Bold,
                backdrop: TextBackdrop::Pill,
                align: TextAlignment::Left,
            },
            time: None,
        });
        export_image(
            &r,
            &dir,
            &p,
            0.6,
            ImageFormat::Png,
            &PathBuf::from(&out).join("b-styled.png"),
        )
        .unwrap();
        p.camera.layout = CameraLayout::Default;
    }
}
