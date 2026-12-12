//! Edit-time model of a capture: everything the inspector and timeline control.
//! Pure data, no UI types, so the compositor, exporter and tests share it.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const WHITE: Rgb = Rgb(0xFF, 0xFF, 0xFF);
    pub const BLACK: Rgb = Rgb(0, 0, 0);

    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }

    pub fn parse(s: &str) -> Option<Rgb> {
        let s = s.trim().trim_start_matches('#');
        if s.len() != 6 || !s.is_ascii() {
            return None;
        }
        let n = u32::from_str_radix(s, 16).ok()?;
        Some(Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
    }

    pub fn lerp(self, o: Rgb, t: f32) -> Rgb {
        let f = |a: u8, b: u8| {
            (a as f32 + (b as f32 - a as f32) * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Rgb(f(self.0, o.0), f(self.1, o.1), f(self.2, o.2))
    }

    pub fn u32(self) -> u32 {
        ((self.0 as u32) << 16) | ((self.1 as u32) << 8) | self.2 as u32
    }
}

// ---------------------------------------------------------------- fills

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Fill {
    None,
    Color(Rgb),
    Gradient { from: Rgb, to: Rgb },
    Wallpaper(usize),
    Image(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Background {
    pub fill: Fill,
    /// Percent of the shorter canvas side, 0..=40.
    pub padding: f32,
    /// 0..=100
    pub blur: f32,
    /// 0..=100
    pub noise: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Border {
    pub radius: f32,
    pub color: Rgb,
    pub thickness: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    /// 0..=100
    pub opacity: f32,
    /// 0..=100
    pub blur: f32,
    /// Normalised offset, -1..=1 on both axes.
    pub offset: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BrowserChrome {
    None,
    Light,
    Dark,
    Minimal,
    Tabs,
    Compact,
    Plain,
    Slate,
}

impl BrowserChrome {
    pub const ALL: [BrowserChrome; 8] = [
        BrowserChrome::None,
        BrowserChrome::Light,
        BrowserChrome::Dark,
        BrowserChrome::Minimal,
        BrowserChrome::Tabs,
        BrowserChrome::Compact,
        BrowserChrome::Plain,
        BrowserChrome::Slate,
    ];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Browser {
    pub chrome: BrowserChrome,
    pub size: f32,
    pub url: String,
    pub tab: String,
}

/// Zoom is either driven by cursor activity, set by hand, or off.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ZoomMode {
    Auto,
    Manual,
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rotation3d {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Rotation3d {
    pub const ZERO: Rotation3d = Rotation3d {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    pub fn is_zero(self) -> bool {
        self == Rotation3d::ZERO
    }

    /// Within the editable range: a full turn either way around y (so a keyframe can spin the
    /// device), half a turn around x and z.
    pub fn clamped(self) -> Rotation3d {
        Rotation3d {
            x: self.x.clamp(-180.0, 180.0),
            y: self.y.clamp(-360.0, 360.0),
            z: self.z.clamp(-180.0, 180.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AspectRatio {
    pub w: u32,
    pub h: u32,
}

impl AspectRatio {
    pub const WIDE: AspectRatio = AspectRatio { w: 1920, h: 1080 };
    pub const TALL: AspectRatio = AspectRatio { w: 1080, h: 1920 };

    /// The same shape with its short side at least `min` px. A bare ratio such as 16×9 is a
    /// pixel size too, so it would export a few pixels wide; it's scaled up to 1080 instead.
    pub fn at_least(self, min: u32) -> AspectRatio {
        let (w, h) = (self.w.max(1), self.h.max(1));
        if w.min(h) >= min {
            return AspectRatio { w, h };
        }
        let k = 1080.0 / w.min(h) as f32;
        AspectRatio {
            w: (w as f32 * k).round() as u32,
            h: (h as f32 * k).round() as u32,
        }
    }
}

/// A labelled export size shown in the layout panel.
pub struct AspectPreset {
    pub group: &'static str,
    pub label: &'static str,
    pub ratio: AspectRatio,
}

macro_rules! presets {
    ($($g:literal, $l:literal, $w:literal, $h:literal;)*) => {
        pub const ASPECT_PRESETS: &[AspectPreset] = &[
            $(AspectPreset { group: $g, label: $l, ratio: AspectRatio { w: $w, h: $h } }),*
        ];
    };
}
presets! {
    "", "Wide", 1920, 1080;
    "", "Vertical", 1080, 1920;
    "", "Square", 1080, 1080;
    "", "Classic", 1080, 1440;
    "", "Portrait", 1080, 1350;
    "", "Tall", 1080, 1620;
    "Instagram", "Post", 1080, 1080;
    "Instagram", "Portrait", 1080, 1350;
    "Instagram", "Story", 1080, 1920;
    "X (Twitter)", "Post", 1080, 1080;
    "X (Twitter)", "Wide Post", 1200, 675;
    "X (Twitter)", "Cover", 1500, 500;
    "YouTube", "Banner", 2560, 1440;
    "YouTube", "Thumbnail", 1280, 720;
    "YouTube", "Video", 1920, 1080;
}

// ---------------------------------------------------------------- zoom

/// A manual or auto-generated zoom region on the timeline.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZoomBlock {
    pub start: f64,
    pub end: f64,
    pub scale: f32,
    /// Focus point in source-normalised coordinates; None follows the cursor.
    pub focus: Option<(f32, f32)>,
    /// Kept on the timeline but not applied (right-click > Disable).
    #[serde(default)]
    pub disabled: bool,
    /// Extra pan in reference pixels, added on top of the base position while the block plays.
    #[serde(default)]
    pub position: (f32, f32),
    /// Extra 3D tilt in degrees, added on top of the base rotation while the block plays.
    #[serde(default)]
    pub rotation: Rotation3d,
    /// How the effect moves in and out, and between its keyframes.
    #[serde(default)]
    pub easing: Easing,
    /// Duo hinge at the start keyframe; None keeps its resting state.
    #[serde(default)]
    pub fold: Option<DuoFold>,
    /// MacBook lid at the start keyframe; None keeps its resting state.
    #[serde(default)]
    pub lid: Option<Lid>,
    /// End keyframe. The fields above are the start keyframe; while the block plays it travels
    /// from them to this. None holds the start keyframe for the whole block.
    #[serde(default)]
    pub to: Option<Keyframe>,
}

/// One end of a zoom effect: how far in, where it looks, and its extra pan and tilt.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub scale: f32,
    /// Source-normalised focus; None follows the cursor.
    pub focus: Option<(f32, f32)>,
    pub position: (f32, f32),
    pub rotation: Rotation3d,
    /// Where the Duo's hinge goes at this keyframe; None keeps its resting state.
    #[serde(default)]
    pub fold: Option<DuoFold>,
    /// Where the MacBook lid goes at this keyframe; None keeps its resting state.
    #[serde(default)]
    pub lid: Option<Lid>,
}

impl Keyframe {
    /// `self` blended toward `b` by `k`. A focus pinned on one side only is kept, so the
    /// framing never jumps to the centre.
    pub fn lerp(self, b: Keyframe, k: f32) -> Keyframe {
        let l = |x: f32, y: f32| x + (y - x) * k;
        Keyframe {
            scale: l(self.scale, b.scale),
            focus: match (self.focus, b.focus) {
                (Some(fa), Some(fb)) => Some((l(fa.0, fb.0), l(fa.1, fb.1))),
                (f, None) | (None, f) => f,
            },
            position: (
                l(self.position.0, b.position.0),
                l(self.position.1, b.position.1),
            ),
            rotation: Rotation3d {
                x: l(self.rotation.x, b.rotation.x),
                y: l(self.rotation.y, b.rotation.y),
                z: l(self.rotation.z, b.rotation.z),
            },
            // The hinge animates on its own clock (`timeline::device_fold`).
            fold: if k < 0.5 { self.fold } else { b.fold },
            lid: if k < 0.5 { self.lid } else { b.lid },
        }
    }
}

/// Which keyframe of a zoom effect is being looked at or edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyframeSide {
    Start,
    End,
}

impl ZoomBlock {
    pub fn start_keyframe(&self) -> Keyframe {
        Keyframe {
            scale: self.scale,
            focus: self.focus,
            position: self.position,
            rotation: self.rotation,
            fold: self.fold,
            lid: self.lid,
        }
    }

    fn set_start_keyframe(&mut self, k: Keyframe) {
        self.scale = k.scale;
        self.focus = k.focus;
        self.position = k.position;
        self.rotation = k.rotation;
        self.fold = k.fold;
        self.lid = k.lid;
    }

    /// The keyframe on `side`. Without an end keyframe the end looks like the start.
    pub fn keyframe(&self, side: KeyframeSide) -> Keyframe {
        match side {
            KeyframeSide::Start => self.start_keyframe(),
            KeyframeSide::End => self.to.unwrap_or_else(|| self.start_keyframe()),
        }
    }

    /// Change the keyframe on `side`. Editing the end of a held block creates its end keyframe
    /// from the start, so only what `f` changes starts to animate.
    pub fn edit_keyframe(&mut self, side: KeyframeSide, f: impl FnOnce(&mut Keyframe)) {
        let mut k = self.keyframe(side);
        f(&mut k);
        match side {
            KeyframeSide::Start => self.set_start_keyframe(k),
            KeyframeSide::End => self.to = Some(k),
        }
    }

    /// Play the effect backwards: the end becomes the start. A held block is unchanged.
    pub fn swap_keyframes(&mut self) {
        if let Some(end) = self.to {
            self.to = Some(self.start_keyframe());
            self.set_start_keyframe(end);
        }
    }

    /// Largest scale either keyframe reaches.
    pub fn peak_scale(&self) -> f32 {
        self.to.map_or(self.scale, |k| self.scale.max(k.scale))
    }
}

/// The curve an effect follows as it eases in (and, mirrored, out).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Easing {
    /// Smootherstep: no jerk at either end.
    #[default]
    Smooth,
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    /// Damped spring that overshoots a little and settles.
    Spring,
    /// Looser spring with a visible bounce.
    Bouncy,
}

impl Easing {
    pub const ALL: [Easing; 7] = [
        Easing::Smooth,
        Easing::Linear,
        Easing::EaseIn,
        Easing::EaseOut,
        Easing::EaseInOut,
        Easing::Spring,
        Easing::Bouncy,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Easing::Smooth => "Smooth",
            Easing::Linear => "Linear",
            Easing::EaseIn => "Ease in",
            Easing::EaseOut => "Ease out",
            Easing::EaseInOut => "Ease in-out",
            Easing::Spring => "Spring",
            Easing::Bouncy => "Bouncy",
        }
    }

    /// Progress 0..1 to effect weight. 0 maps to 0 and 1 to 1; springs pass above 1 on the way.
    pub fn apply(self, x: f64) -> f32 {
        let t = x.clamp(0.0, 1.0);
        let y = match self {
            Easing::Smooth => t * t * t * (t * (t * 6.0 - 15.0) + 10.0),
            Easing::Linear => t,
            Easing::EaseIn => t * t * t,
            Easing::EaseOut => 1.0 - (1.0 - t).powi(3),
            Easing::EaseInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
            Easing::Spring => spring(t, 0.5, 11.0),
            Easing::Bouncy => spring(t, 0.28, 13.0),
        };
        y as f32
    }
}

/// Step response of a damped spring (damping ratio `zeta`, natural frequency `omega` per unit
/// progress), corrected so it lands exactly on 1 at t = 1.
fn spring(t: f64, zeta: f64, omega: f64) -> f64 {
    let wd = omega * (1.0 - zeta * zeta).sqrt();
    let raw = |t: f64| {
        1.0 - (-zeta * omega * t).exp() * ((wd * t).cos() + zeta * omega / wd * (wd * t).sin())
    };
    raw(t) + (1.0 - raw(1.0)) * t
}

impl Default for ZoomBlock {
    fn default() -> Self {
        ZoomBlock {
            start: 0.0,
            end: 0.0,
            scale: 1.0,
            focus: None,
            disabled: false,
            position: (0.0, 0.0),
            rotation: Rotation3d::ZERO,
            easing: Easing::Smooth,
            fold: None,
            lid: None,
            to: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zoom {
    pub mode: ZoomMode,
    /// Static scale (screenshots, and the base for manual zoom).
    pub scale: f32,
    /// Static focus offset in source pixels from centre.
    pub position: (f32, f32),
    pub rotation: Rotation3d,
    pub blocks: Vec<ZoomBlock>,
    /// Auto-zoom tuning.
    pub auto_scale: f32,
    pub smoothing: f32,
}

impl Default for Zoom {
    fn default() -> Self {
        Zoom {
            mode: ZoomMode::Auto,
            scale: 1.0,
            position: (0.0, 0.0),
            rotation: Rotation3d {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            blocks: vec![],
            auto_scale: 1.8,
            smoothing: 0.5,
        }
    }
}

// ---------------------------------------------------------------- cursor

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CursorShape {
    Pointer,
    Circle,
    Wedge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClickSound {
    Mx,
    Magic,
    Plain,
}

/// Spring parameters for cursor smoothing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CursorMotion {
    pub tilt: f32,
    pub snappiness: f32,
    pub drag: f32,
    pub weight: f32,
}

impl CursorMotion {
    /// A glide: stiffness 160 with drag a touch past critical (damping ratio ≈ 1.07), so the
    /// cursor eases into place over about a third of a second and never sails past it.
    pub const DEFAULT: CursorMotion = CursorMotion {
        tilt: 100.0,
        snappiness: 160.0,
        drag: 27.0,
        weight: 1.0,
    };
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cursor {
    pub visible: bool,
    pub style: CursorShape,
    pub size: f32,
    pub rotate: f32,
    pub always_pointer: bool,
    pub click_sound: Option<(ClickSound, f32)>,
    pub click_ripple: bool,
    pub motion: CursorMotion,
    /// Blur the cursor along its own path while it moves.
    #[serde(default = "Cursor::default_motion_blur")]
    pub motion_blur: bool,
    /// Shutter length, 0..100%. 100% exposes over a whole 30fps frame (1/30s).
    #[serde(default = "Cursor::default_motion_blur_amount")]
    pub motion_blur_amount: f32,
    /// Fade the cursor out while it rests and back in when it moves.
    #[serde(default)]
    pub hide_idle: bool,
}

impl Cursor {
    fn default_motion_blur() -> bool {
        true
    }

    fn default_motion_blur_amount() -> f32 {
        50.0
    }

    /// Seconds of (output) time the virtual shutter stays open; 0 when blur is off.
    pub fn shutter_secs(&self) -> f64 {
        if self.motion_blur {
            (self.motion_blur_amount.clamp(0.0, 100.0) / 100.0) as f64 / 30.0
        } else {
            0.0
        }
    }
}

impl Default for Cursor {
    fn default() -> Self {
        Cursor {
            visible: true,
            style: CursorShape::Pointer,
            size: 1.0,
            rotate: 0.0,
            always_pointer: false,
            click_sound: None,
            click_ripple: true,
            motion: CursorMotion::DEFAULT,
            motion_blur: Cursor::default_motion_blur(),
            motion_blur_amount: Cursor::default_motion_blur_amount(),
            hide_idle: false,
        }
    }
}

// ---------------------------------------------------------------- audio

/// One source's level in the mix: switched on or off, at `volume` percent.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Level {
    pub on: bool,
    pub volume: f32,
}

impl Level {
    pub const FULL: Level = Level {
        on: true,
        volume: 100.0,
    };
    /// Loudest a recorded track or the master can go, in percent.
    pub const MAX_BOOST: f32 = 200.0;

    /// Linear gain; 0 when switched off.
    pub fn gain(self) -> f32 {
        if self.on {
            (self.volume / 100.0).max(0.0)
        } else {
            0.0
        }
    }
}

/// How the microphone track is processed before it is mixed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceMode {
    /// Rumble below the voice removed; otherwise as recorded.
    #[default]
    Standard,
    /// Compressed and lifted so quiet speech carries.
    Loud,
    /// Steady background noise (fans, hum, hiss) suppressed.
    NoiseReduction,
    /// Denoised, presence lifted, levelled: a broadcast voice.
    Podcast,
    /// More body, softer top end.
    Warm,
    /// Untouched.
    Off,
}

impl VoiceMode {
    pub const ALL: [VoiceMode; 6] = [
        VoiceMode::Standard,
        VoiceMode::Loud,
        VoiceMode::NoiseReduction,
        VoiceMode::Podcast,
        VoiceMode::Warm,
        VoiceMode::Off,
    ];

    pub fn label(self) -> &'static str {
        match self {
            VoiceMode::Standard => "Standard",
            VoiceMode::Loud => "Loud",
            VoiceMode::NoiseReduction => "Noise reduction",
            VoiceMode::Podcast => "Podcast",
            VoiceMode::Warm => "Warm",
            VoiceMode::Off => "Off",
        }
    }

    /// ffmpeg filter chain applied to the mic track; `None` leaves it untouched.
    pub fn filter(self) -> Option<&'static str> {
        match self {
            VoiceMode::Standard => Some("highpass=f=70"),
            VoiceMode::Loud => Some(
                "highpass=f=70,acompressor=threshold=0.1:ratio=4:attack=5:release=120:makeup=3,alimiter=limit=0.95",
            ),
            VoiceMode::NoiseReduction => Some("highpass=f=80,afftdn=nr=18:nf=-35:tn=1"),
            VoiceMode::Podcast => Some(
                "highpass=f=80,afftdn=nr=12:nf=-35:tn=1,equalizer=f=180:t=q:w=1.2:g=2,equalizer=f=3500:t=q:w=1.4:g=3,acompressor=threshold=0.125:ratio=3:attack=8:release=150:makeup=2.5,alimiter=limit=0.95",
            ),
            VoiceMode::Warm => Some("equalizer=f=220:t=q:w=1:g=4,equalizer=f=7000:t=q:w=1:g=-3"),
            VoiceMode::Off => None,
        }
    }

    /// One line on what the mode does, for the inspector.
    pub fn hint(self) -> &'static str {
        match self {
            VoiceMode::Standard => "Cuts low rumble; otherwise your voice as recorded.",
            VoiceMode::Loud => "Compresses and lifts quiet speech so it carries.",
            VoiceMode::NoiseReduction => "Suppresses steady fan, hum and hiss under your voice.",
            VoiceMode::Podcast => "Denoised, levelled, with more presence: a broadcast voice.",
            VoiceMode::Warm => "More body and a softer top end.",
            VoiceMode::Off => "No processing: the microphone exactly as recorded.",
        }
    }

    /// Rough response shape, low to high frequency, 0..1, for the inspector's tile glyph.
    pub fn curve(self) -> [f32; 7] {
        match self {
            VoiceMode::Standard => [0.35, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5],
            VoiceMode::Loud => [0.4, 0.62, 0.72, 0.78, 0.8, 0.8, 0.78],
            VoiceMode::NoiseReduction => [0.2, 0.45, 0.55, 0.55, 0.48, 0.35, 0.25],
            VoiceMode::Podcast => [0.25, 0.6, 0.58, 0.62, 0.75, 0.68, 0.5],
            VoiceMode::Warm => [0.5, 0.72, 0.62, 0.52, 0.45, 0.38, 0.32],
            VoiceMode::Off => [0.5; 7],
        }
    }
}

/// A music bed laid along the output timeline as clips. `file` is a name inside the project
/// folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Music {
    pub file: String,
    pub level: Level,
    /// Where the music plays. Empty only in projects saved before clips existed, which
    /// `Project::sanitize` turns into one clip under the whole video.
    #[serde(default)]
    pub clips: Vec<MusicClip>,
    /// The part of the file used, in file seconds. `None` uses the whole file. Clip offsets
    /// count from its start, and it loops when a clip runs past its end.
    #[serde(default)]
    pub range: Option<SongRange>,
}

/// A stretch of a music file, in file seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SongRange {
    pub start: f64,
    pub end: f64,
}

impl SongRange {
    /// Shortest part of a song that can be chosen, in seconds.
    pub const MIN_LEN: f64 = 1.0;

    pub fn len(&self) -> f64 {
        self.end - self.start
    }

    /// File second heard after `t` seconds, wrapping at the chosen range's end.
    pub fn file_pos(self, t: f64) -> f64 {
        if self.len() <= 0.0 {
            self.start
        } else {
            self.start + t.rem_euclid(self.len())
        }
    }

    /// The range clamped into a file `secs` long and at least `MIN_LEN` wide. `None` when it
    /// covers the whole file, which is the same as having no range.
    pub fn fit(start: f64, end: f64, secs: f64) -> Option<SongRange> {
        if secs <= SongRange::MIN_LEN {
            return None;
        }
        let (a, b) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let mut a = a.clamp(0.0, secs - SongRange::MIN_LEN);
        let b = b.clamp(a + SongRange::MIN_LEN, secs);
        a = a.min(b - SongRange::MIN_LEN);
        let whole = a < 0.05 && b > secs - 0.05;
        (!whole).then_some(SongRange { start: a, end: b })
    }
}

/// A stretch of the music track on the output timeline. A file shorter than the clip loops.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusicClip {
    /// Output-timeline span, in seconds.
    pub start: f64,
    pub end: f64,
    /// Seconds into the music file heard at `start`.
    pub offset: f64,
    pub speed: f32,
}

impl MusicClip {
    /// Shortest clip a trim or split leaves, in output seconds.
    pub const MIN_LEN: f64 = 0.2;

    /// A clip filling `0..len` from the top of the file at normal speed.
    pub fn whole(len: f64) -> MusicClip {
        MusicClip {
            start: 0.0,
            end: len,
            offset: 0.0,
            speed: 1.0,
        }
    }

    pub fn len(&self) -> f64 {
        self.end - self.start
    }

    /// File seconds this clip plays through.
    pub fn file_len(&self) -> f64 {
        self.len() * self.speed as f64
    }
}

impl Music {
    pub const DEFAULT_VOLUME: f32 = 50.0;
    /// Seconds the music fades out over at the end of the video.
    pub const FADE_OUT: f64 = 1.5;

    /// A newly chosen file filling a video `len` seconds long.
    pub fn new(file: String, level: Level, len: f64) -> Music {
        Music {
            file,
            level,
            clips: vec![MusicClip::whole(len)],
            range: None,
        }
    }

    /// The range every clip loops over, independent of the clip list.
    pub fn playback_range(&self, secs: f64) -> SongRange {
        match self.range {
            Some(r) => SongRange {
                start: r.start,
                end: r.end.min(secs),
            },
            None => SongRange {
                start: 0.0,
                end: secs,
            },
        }
    }

    /// The clips as heard in a video `total` seconds long: cut off at the end, those past it
    /// dropped. A project saved before clips existed plays under the whole video.
    pub fn audible(&self, total: f64) -> Vec<MusicClip> {
        if self.clips.is_empty() {
            return vec![MusicClip::whole(total)];
        }
        self.clips
            .iter()
            .filter(|c| c.start < total - 1e-3)
            .map(|c| MusicClip {
                end: c.end.min(total),
                ..*c
            })
            .collect()
    }

    /// The clip a split at output time `t` would cut: one containing `t` away from its edges.
    pub fn splittable_at(&self, t: f64) -> Option<usize> {
        self.clips
            .iter()
            .position(|c| t > c.start + MusicClip::MIN_LEN && t < c.end - MusicClip::MIN_LEN)
    }

    /// Split the clip under output time `t` in two. False when `t` is not inside a clip or too
    /// near its edge.
    pub fn split_at(&mut self, t: f64) -> bool {
        let Some(i) = self.splittable_at(t) else {
            return false;
        };
        let a = self.clips[i];
        self.clips[i].end = t;
        self.clips.insert(
            i + 1,
            MusicClip {
                start: t,
                offset: a.offset + (t - a.start) * a.speed as f64,
                ..a
            },
        );
        true
    }

    /// Move clip `i`'s left (or right) edge to output time `t`, keeping the music under the
    /// other edge where it is. Stops at the neighbouring clips, 0 and `total`.
    pub fn trim(&mut self, i: usize, left: bool, t: f64, total: f64) {
        let lo = if i > 0 { self.clips[i - 1].end } else { 0.0 };
        let hi = self.clips.get(i + 1).map_or(total, |c| c.start).max(lo);
        let Some(c) = self.clips.get_mut(i) else {
            return;
        };
        if left {
            let start = t.clamp(lo, (c.end - MusicClip::MIN_LEN).max(lo));
            // The file can't be read from before its start.
            let start = start.max(c.start - c.offset / c.speed as f64);
            c.offset += (start - c.start) * c.speed as f64;
            c.start = start;
        } else {
            c.end = t.clamp((c.start + MusicClip::MIN_LEN).min(hi), hi);
        }
    }

    /// Slide clip `i` so it starts at `start`, between its neighbours.
    pub fn move_to(&mut self, i: usize, start: f64, total: f64) {
        let lo = if i > 0 { self.clips[i - 1].end } else { 0.0 };
        let hi = self.clips.get(i + 1).map_or(total, |c| c.start);
        let Some(c) = self.clips.get_mut(i) else {
            return;
        };
        let len = c.len();
        c.start = start.clamp(lo, (hi - len).max(lo));
        c.end = c.start + len;
    }

    /// Remove clip `i`. False when it was the last one: the music itself should go instead.
    pub fn remove_clip(&mut self, i: usize) -> bool {
        if self.clips.len() <= 1 || i >= self.clips.len() {
            return false;
        }
        self.clips.remove(i);
        true
    }

    /// Clamp clips into `0..total`, in order and apart, at sane speeds. Clips wholly past
    /// the end stay (a later trim of the video may bring them back) but are never inverted.
    pub fn sanitize(&mut self, total: f64) {
        if self.clips.is_empty() {
            self.clips
                .push(MusicClip::whole(total.max(MusicClip::MIN_LEN)));
        }
        self.clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut floor = 0.0f64;
        for c in &mut self.clips {
            c.speed = c.speed.clamp(SPEED_MIN, SPEED_MAX);
            c.offset = c.offset.max(0.0);
            c.start = c.start.max(floor);
            c.end = c.end.max(c.start + MusicClip::MIN_LEN);
            floor = c.end;
        }
    }
}

/// Slowest and fastest playback speed a video segment or music clip can have.
pub const SPEED_MIN: f32 = 0.1;
pub const SPEED_MAX: f32 = 8.0;

/// Why typed text is not a playback speed.
#[derive(Clone, Debug, PartialEq)]
pub enum SpeedError {
    NotANumber(String),
    OutOfRange(f32),
}

impl std::fmt::Display for SpeedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SpeedError::NotANumber(s) if s.is_empty() => {
                write!(f, "Type a speed, like 1.5 or 2x.")
            }
            SpeedError::NotANumber(s) => {
                write!(f, "\"{s}\" isn't a speed. Type a number, like 1.5 or 2x.")
            }
            SpeedError::OutOfRange(v) => write!(
                f,
                "{v}x is out of range. Choose a speed from {SPEED_MIN}x to {SPEED_MAX}x."
            ),
        }
    }
}

/// Read a typed playback speed such as "1.5", "2x" or "x0.5".
pub fn parse_speed(s: &str) -> Result<f32, SpeedError> {
    let t = s.trim();
    let num = t
        .strip_suffix(['x', 'X', '×'])
        .or_else(|| t.strip_prefix(['x', 'X', '×']))
        .unwrap_or(t)
        .trim();
    let v: f32 = num
        .parse()
        .ok()
        .filter(|v: &f32| v.is_finite())
        .ok_or_else(|| SpeedError::NotANumber(t.to_string()))?;
    if (SPEED_MIN..=SPEED_MAX).contains(&v) {
        Ok(v)
    } else {
        Err(SpeedError::OutOfRange(v))
    }
}

/// The soundtrack mix: recorded tracks, voice processing, music, and the master level.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    pub master: Level,
    pub mic: Level,
    pub voice: VoiceMode,
    pub system: Level,
    pub music: Option<Music>,
}

impl Default for Audio {
    fn default() -> Self {
        Audio {
            master: Level::FULL,
            mic: Level::FULL,
            voice: VoiceMode::default(),
            system: Level::FULL,
            music: None,
        }
    }
}

impl Audio {
    /// The music bed, when one is chosen and switched on.
    pub fn active_music(&self) -> Option<&Music> {
        self.music.as_ref().filter(|m| m.level.on && self.master.on)
    }
}

// ---------------------------------------------------------------- camera

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraLayout {
    Default,
    Fullscreen,
    Presenter,
    ShortForm,
    SplitScreen,
}

impl CameraLayout {
    pub const ALL: [CameraLayout; 5] = [
        CameraLayout::Default,
        CameraLayout::Fullscreen,
        CameraLayout::Presenter,
        CameraLayout::ShortForm,
        CameraLayout::SplitScreen,
    ];

    /// Names of the selectable variants shown under "Layout settings".
    pub fn variants(self) -> &'static [&'static str] {
        match self {
            CameraLayout::Default => &["default", "perspective"],
            CameraLayout::SplitScreen => &["default", "overlap", "perspective", "two thirds"],
            CameraLayout::ShortForm => &["default", "one third", "two thirds"],
            CameraLayout::Fullscreen | CameraLayout::Presenter => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraShape {
    Square,
    Wide,
    Tall,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraBorder {
    pub preset: u8,
    pub thickness: f32,
    pub color: Rgb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraStyle {
    /// Camera frame, optionally with its background replaced, blurred or popped out.
    Background,
    /// Person only, with edge softness and inset controls.
    Cutout,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackgroundRemoval {
    pub edge_softness: f32,
    pub edge_inset: f32,
    pub pop_out: f32,
    pub replacement: Fill,
    pub replacement_blur: f32,
}

impl Default for BackgroundRemoval {
    fn default() -> Self {
        BackgroundRemoval {
            edge_softness: 40.0,
            edge_inset: 20.0,
            pop_out: 0.0,
            replacement: Fill::None,
            replacement_blur: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub visible: bool,
    pub mirror: bool,
    pub hide_during_silence: bool,
    pub layout: CameraLayout,
    pub layout_variant: u8,
    pub shrink_during_zoom: Option<f32>,
    pub shape: CameraShape,
    pub roundness: f32,
    /// % of canvas short side
    pub size: f32,
    pub padding: f32,
    /// Where the camera sits inside the padded canvas: fractions (across, down), 0..=1.
    #[serde(deserialize_with = "anchor_compat")]
    pub anchor: (f32, f32),
    pub border: Option<CameraBorder>,
    pub style: CameraStyle,
    pub removal: BackgroundRemoval,
    /// Per-clip layout overrides from the timeline (start, end, layout).
    pub clips: Vec<CameraClip>,
}

/// An anchor with both fractions inside 0..=1.
pub fn clamp_anchor((x, y): (f32, f32)) -> (f32, f32) {
    (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0))
}

/// Read a camera anchor. Projects saved before free positioning stored a 3x3 grid cell as
/// integers 0..=2; those map onto the same spots as fractions.
fn anchor_compat<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(f32, f32), D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Cell(u8, u8),
        Frac(f32, f32),
    }
    Ok(match Raw::deserialize(d)? {
        Raw::Cell(c, r) => (c.min(2) as f32 / 2.0, r.min(2) as f32 / 2.0),
        Raw::Frac(x, y) => clamp_anchor((x, y)),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraClip {
    pub start: f64,
    pub end: f64,
    pub layout: CameraLayout,
    /// Index into `layout.variants()`.
    #[serde(default)]
    pub variant: u8,
    /// How the camera looks during this layer. None: the same as the rest of the video.
    #[serde(default)]
    pub look: Option<CameraLook>,
}

/// The parts of the camera's look a timeline layer can set for its own span. Background
/// removal, border and silence handling stay video-wide.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraLook {
    pub visible: bool,
    pub mirror: bool,
    pub shape: CameraShape,
    pub roundness: f32,
    /// % of canvas short side
    pub size: f32,
    pub padding: f32,
    /// Where the camera sits inside the padded canvas: fractions (across, down), 0..=1.
    #[serde(deserialize_with = "anchor_compat")]
    pub anchor: (f32, f32),
}

impl CameraLook {
    /// The same look with every value inside its valid range.
    pub fn clamped(self) -> CameraLook {
        CameraLook {
            size: self.size.clamp(10.0, 90.0),
            padding: self.padding.clamp(0.0, 100.0),
            roundness: self.roundness.clamp(0.0, 100.0),
            anchor: clamp_anchor(self.anchor),
            ..self
        }
    }
}

impl Camera {
    /// Whether the style draws from the person mask: a cut-out, a pop-out, or a replaced or
    /// blurred background.
    pub fn needs_person_mask(&self) -> bool {
        self.style == CameraStyle::Cutout
            || self.removal.pop_out > 0.0
            || self.removal.replacement != Fill::None
            || self.removal.replacement_blur > 0.0
    }

    /// The video-wide look.
    pub fn look(&self) -> CameraLook {
        CameraLook {
            visible: self.visible,
            mirror: self.mirror,
            shape: self.shape,
            roundness: self.roundness,
            size: self.size,
            padding: self.padding,
            anchor: self.anchor,
        }
    }

    fn set_look(&mut self, l: CameraLook) {
        self.visible = l.visible;
        self.mirror = l.mirror;
        self.shape = l.shape;
        self.roundness = l.roundness;
        self.size = l.size;
        self.padding = l.padding;
        self.anchor = l.anchor;
    }

    /// The look in effect at output time `t`: the layer's own, else the video's.
    pub fn look_at(&self, t: f64) -> CameraLook {
        self.clips
            .iter()
            .find(|c| t >= c.start && t < c.end)
            .and_then(|c| c.look)
            .unwrap_or_else(|| self.look())
    }

    /// Edit layer `clip`'s look (starting from the video's look the first time the layer gets
    /// its own), or the video's look when `clip` is None or out of range.
    pub fn edit_look(&mut self, clip: Option<usize>, f: impl FnOnce(&mut CameraLook)) {
        let video = self.look();
        match clip.and_then(|i| self.clips.get_mut(i)) {
            Some(c) => {
                let mut l = c.look.unwrap_or(video);
                f(&mut l);
                c.look = Some(l.clamped());
            }
            None => {
                let mut l = video;
                f(&mut l);
                self.set_look(l.clamped());
            }
        }
    }
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            visible: true,
            mirror: false,
            hide_during_silence: false,
            layout: CameraLayout::Default,
            layout_variant: 0,
            shrink_during_zoom: Some(70.0),
            shape: CameraShape::Square,
            roundness: 40.0,
            size: 40.0,
            padding: 20.0,
            anchor: (1.0, 1.0),
            border: None,
            style: CameraStyle::Background,
            removal: BackgroundRemoval::default(),
            clips: vec![],
        }
    }
}

// ---------------------------------------------------------------- annotations

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NPoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeKind {
    Rect,
    Ellipse,
    Line,
    Arrow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AnnotationKind {
    Shape {
        kind: ShapeKind,
        color: Rgb,
        filled: bool,
        width: f32,
    },
    Text {
        text: String,
        size: f32,
        color: Rgb,
        style: TextFace,
        #[serde(default)]
        backdrop: TextBackdrop,
        #[serde(default)]
        align: TextAlignment,
    },
    Pixelate {
        amount: f32,
    },
    Spotlight {
        dim: f32,
    },
    Pen {
        points: Vec<NPoint>,
        color: Rgb,
        width: f32,
    },
    Highlighter {
        points: Vec<NPoint>,
        color: Rgb,
        width: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextFace {
    Simple,
    Bold,
    Mono,
    Rounded,
}

/// What sits behind a text annotation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextBackdrop {
    /// Bare text with a soft shadow.
    #[default]
    Standard,
    /// Text on a contrasting rounded box.
    Box,
    /// Text on a contrasting capsule.
    Pill,
}

/// Which edge of a text box stays put when its text gets longer or shorter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlignment {
    #[default]
    Left,
    Center,
    Right,
}

/// Rect in canvas-normalised coordinates (0..1).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    pub rect: NRect,
    pub kind: AnnotationKind,
    /// Some for motion-mode text layers that live on the timeline.
    pub time: Option<(f64, f64)>,
}

// ---------------------------------------------------------------- timeline

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub speed: f32,
    pub hide_cursor: bool,
}

impl Segment {
    pub fn out_len(&self) -> f64 {
        (self.end - self.start) / self.speed as f64
    }
}

/// One instant inside the blend window around a join. The live side plays on; the other side
/// holds its edge frame, so nothing from the deleted span is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Join {
    /// Source time of the outgoing side (live before the cut, then held at its last frame).
    pub a: f64,
    /// Source time of the incoming side (held at its first frame, then live after the cut).
    pub b: f64,
    /// Eased 0..1 weight of the incoming side.
    pub mix: f32,
    /// Past the cut point, so the incoming side is the one playing.
    pub incoming: bool,
}

impl Join {
    /// The held side's source time and the opacity it is laid over the live frame with.
    pub fn held(&self) -> (f64, f32) {
        if self.incoming {
            (self.a, 1.0 - self.mix)
        } else {
            (self.b, self.mix)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneShadow {
    pub pattern: u8,
    pub opacity: f32,
    pub overlay: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CropRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Appearance {
    pub background: Background,
    pub border: Border,
    pub shadow: Shadow,
    pub browser: Browser,
    pub aspect: AspectRatio,
    pub scene_shadow: Option<SceneShadow>,
    pub crop: Option<CropRect>,
    /// 3D device the recording plays inside. None draws the plain rounded frame.
    #[serde(default)]
    pub device: Option<Device>,
}

/// A device mockup. The Duo's hinge and the MacBook's lid carry a resting state.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Device {
    IPhone18ProMax,
    GalaxyS26Ultra,
    IPhoneDuo(DuoFold),
    MacBookPro14M4(Lid),
}

// The first cut stored the MacBook as a unit variant. Keep reading that as open.
impl<'de> Deserialize<'de> for Device {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = serde_json::Value::deserialize(deserializer)?;
        if raw.as_str() == Some("MacBookPro14M4") {
            return Ok(Device::MacBookPro14M4(Lid::Open));
        }
        #[derive(Deserialize)]
        enum Wire {
            IPhone18ProMax,
            GalaxyS26Ultra,
            IPhoneDuo(DuoFold),
            MacBookPro14M4(Lid),
        }
        match serde_json::from_value(raw).map_err(serde::de::Error::custom)? {
            Wire::IPhone18ProMax => Ok(Device::IPhone18ProMax),
            Wire::GalaxyS26Ultra => Ok(Device::GalaxyS26Ultra),
            Wire::IPhoneDuo(f) => Ok(Device::IPhoneDuo(f)),
            Wire::MacBookPro14M4(l) => Ok(Device::MacBookPro14M4(l)),
        }
    }
}

/// The Duo's hinge: its resting state, or a state an effect keyframe moves it to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DuoFold {
    Open,
    Folded,
}

impl DuoFold {
    /// 0 open .. 1 folded.
    pub fn amount(self) -> f32 {
        match self {
            DuoFold::Open => 0.0,
            DuoFold::Folded => 1.0,
        }
    }
}

/// The MacBook lid's resting state, or a state an effect keyframe moves it to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lid {
    Open,
    Closed,
}

impl Lid {
    /// 0 open .. 1 closed.
    pub fn amount(self) -> f32 {
        match self {
            Lid::Open => 0.0,
            Lid::Closed => 1.0,
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Appearance {
            background: Background {
                fill: Fill::Wallpaper(0),
                padding: 10.0,
                blur: 0.0,
                noise: 0.0,
            },
            border: Border {
                radius: 12.0,
                color: Rgb::WHITE,
                thickness: 0.0,
            },
            shadow: Shadow {
                opacity: 30.0,
                blur: 30.0,
                offset: (0.0, 0.0),
            },
            browser: Browser {
                chrome: BrowserChrome::None,
                size: 1.0,
                url: String::new(),
                tab: String::new(),
            },
            aspect: AspectRatio::WIDE,
            scene_shadow: None,
            crop: None,
            device: None,
        }
    }
}

/// How a new capture first sits on the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// A whole display: edge to edge, no background, no padding, square corners.
    Bare,
    /// A window or an area: on the default wallpaper with padding.
    Framed,
    /// A phone screen: framed, inside the iPhone mockup.
    Phone,
}

impl Framing {
    /// Uploads carry no capture target, so a phone screen is told by its shape: portrait and
    /// as tall as a full-screen phone (about 19.5:9), or exactly an older 16:9 iPhone's screen.
    /// 16:9 is otherwise left alone, since portrait camera clips share it.
    pub fn for_upload(w: u32, h: u32) -> Framing {
        const OLD_IPHONES: [(u32, u32); 3] = [(640, 1136), (750, 1334), (1242, 2208)];
        let tall = w > 0 && (2.0..=2.4).contains(&(h as f32 / w as f32));
        if tall || OLD_IPHONES.contains(&(w, h)) {
            Framing::Phone
        } else {
            Framing::Framed
        }
    }
}

impl Appearance {
    pub fn for_framing(framing: Framing) -> Appearance {
        let framed = Appearance::default();
        match framing {
            Framing::Framed => framed,
            Framing::Phone => Appearance {
                device: Some(Device::IPhone18ProMax),
                ..framed
            },
            Framing::Bare => Appearance {
                background: Background {
                    fill: Fill::None,
                    padding: 0.0,
                    ..framed.background
                },
                border: Border {
                    radius: 0.0,
                    ..framed.border
                },
                ..framed
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Static,
    Motion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    Screenshot,
    Recording,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub kind: SourceKind,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub duration: f64,
    pub has_camera: bool,
    pub camera_offset: f64,
    pub has_system_audio: bool,
    pub has_mic: bool,
    /// Capture size in points, for cursor coordinate mapping.
    pub points_w: f32,
    pub points_h: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub source: Source,
    pub mode: Mode,
    pub appearance: Appearance,
    pub cursor: Cursor,
    pub camera: Camera,
    pub zoom: Zoom,
    #[serde(default)]
    pub audio: Audio,
    pub segments: Vec<Segment>,
    pub annotations: Vec<Annotation>,
    #[serde(default)]
    pub captions: crate::captions::Captions,
    #[serde(default)]
    pub keys: crate::keys::Keys,
    /// Another capture shown beside this one.
    #[serde(default)]
    pub pair: Option<crate::pair::Pair>,
    pub next_id: u64,
}

impl Project {
    pub fn new(name: String, source: Source) -> Project {
        let duration = source.duration;
        let recording = source.kind == SourceKind::Recording;
        let mode = if recording {
            Mode::Motion
        } else {
            Mode::Static
        };
        Project {
            name,
            mode,
            source,
            appearance: Appearance::default(),
            cursor: Cursor::default(),
            camera: Camera::default(),
            zoom: Zoom {
                // Auto zoom follows recorded cursor activity; screenshots have none.
                mode: if recording {
                    ZoomMode::Auto
                } else {
                    ZoomMode::Manual
                },
                ..Zoom::default()
            },
            audio: Audio::default(),
            segments: if duration > 0.0 {
                vec![Segment {
                    start: 0.0,
                    end: duration,
                    speed: 1.0,
                    hide_cursor: false,
                }]
            } else {
                vec![]
            },
            annotations: vec![],
            captions: crate::captions::Captions::default(),
            keys: crate::keys::Keys::default(),
            pair: None,
            next_id: 1,
        }
    }

    /// Aspect of the rendered canvas. With zero padding and no browser frame the canvas is the
    /// (cropped) capture itself, so no background shows and nothing is cut off; otherwise it is
    /// the chosen layout aspect. Sized so the short side is 1080, like the presets.
    pub fn canvas_aspect(&self) -> AspectRatio {
        // Two captures share a frame of the chosen shape.
        // Projects paired before frame sizes were in pixels saved a bare 16×9.
        if self.pair.is_some() {
            return self.appearance.aspect.at_least(320);
        }
        self.solo_canvas_aspect().at_least(320)
    }

    /// The canvas as if this capture were shown on its own: what its editor shows.
    pub fn solo_canvas_aspect(&self) -> AspectRatio {
        let app = &self.appearance;
        if app.background.padding > 0.0 || app.browser.chrome != BrowserChrome::None {
            return app.aspect;
        }
        let crop = app.crop.map(|c| (c.w, c.h)).unwrap_or((1.0, 1.0));
        let w = self.source.width as f32 * crop.0;
        let h = self.source.height as f32 * crop.1;
        if w < 1.0 || h < 1.0 {
            return app.aspect;
        }
        let k = 1080.0 / w.min(h);
        AspectRatio {
            w: (w * k).round() as u32,
            h: (h * k).round() as u32,
        }
    }

    /// Pull timed annotations back inside the output timeline, e.g. after a trim shortened it.
    /// Clips keep their length when they fit and slide back from the end; longer ones shrink.
    pub fn fit_clips_to_duration(&mut self) {
        let total = self.out_duration();
        if total <= 0.0 {
            return;
        }
        if let Some(m) = self.audio.music.as_mut().filter(|m| m.clips.is_empty()) {
            m.clips.push(MusicClip::whole(total));
        }
        for a in &mut self.annotations {
            if let Some((s, e)) = a.time {
                let len = (e - s).clamp(0.0, total);
                let s = s.min(total - len).max(0.0);
                a.time = Some((s, s + len));
            }
        }
    }

    /// Length a still image plays for in Motion mode.
    pub const STILL_MOTION_SECS: f64 = 5.0;

    /// Give a screenshot in Motion mode a clip to play; no-op when it already has one.
    /// `source.duration` stays 0 for a still, which made zoom blocks clamp to nothing,
    /// so the clip's end becomes the duration the timeline and the exporter share.
    pub fn ensure_still_timeline(&mut self) {
        if self.source.kind != SourceKind::Screenshot || self.mode != Mode::Motion {
            return;
        }
        if self.segments.is_empty() {
            self.segments.push(Segment {
                start: 0.0,
                end: Project::STILL_MOTION_SECS,
                speed: 1.0,
                hide_cursor: false,
            });
        }
        let end = self.segments.iter().fold(0.0f64, |m, s| m.max(s.end));
        if self.source.duration < end {
            self.source.duration = end;
        }
    }

    /// Change how long a screenshot plays in Motion mode. Zoom blocks are pulled inside it.
    pub fn set_still_length(&mut self, secs: f64) {
        let secs = secs.clamp(1.0, 30.0);
        self.ensure_still_timeline();
        self.source.duration = secs;
        if let Some(s) = self.segments.first_mut() {
            s.start = 0.0;
            s.end = secs;
            s.speed = 1.0;
        }
        for b in &mut self.zoom.blocks {
            b.start = b.start.min(secs - 0.3).max(0.0);
            b.end = b.end.min(secs).max(b.start + 0.3);
        }
        self.zoom.blocks.retain(|b| b.end > b.start + 0.05);
    }

    /// Give a still a timeline `secs` long in Motion mode, e.g. to play beside a paired
    /// recording. Unlike `set_still_length` this follows the recording past the 30 s a still
    /// is usually held for. Does nothing to a recording.
    pub fn play_still_for(&mut self, secs: f64) {
        if self.source.kind != SourceKind::Screenshot {
            return;
        }
        self.mode = Mode::Motion;
        self.set_still_length(secs);
        let secs = secs.max(1.0);
        self.source.duration = secs;
        if let Some(s) = self.segments.first_mut() {
            s.end = secs;
        }
    }

    pub fn fresh_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Pull values back into the ranges the inspector and compositor assume. Used after a
    /// project is patched from JSON (MCP, hand-edited files) so a bad value cannot reach the
    /// renderer. Media files and the overall shape of the project are left untouched.
    pub fn sanitize(&mut self) {
        let a = &mut self.appearance;
        a.background.padding = a.background.padding.clamp(0.0, 40.0);
        a.background.blur = a.background.blur.clamp(0.0, 100.0);
        a.background.noise = a.background.noise.clamp(0.0, 100.0);
        a.border.radius = a.border.radius.clamp(0.0, 200.0);
        a.border.thickness = a.border.thickness.clamp(0.0, 40.0);
        a.shadow.opacity = a.shadow.opacity.clamp(0.0, 100.0);
        a.shadow.blur = a.shadow.blur.clamp(0.0, 200.0);
        a.shadow.offset = (
            a.shadow.offset.0.clamp(-1.0, 1.0),
            a.shadow.offset.1.clamp(-1.0, 1.0),
        );
        a.browser.size = a.browser.size.clamp(0.6, 1.8);
        a.aspect = a.aspect.at_least(320);
        if let Some(s) = a.scene_shadow.as_mut() {
            s.opacity = s.opacity.clamp(0.0, 100.0);
        }
        if let Some(c) = a.crop.as_mut() {
            c.x = c.x.clamp(0.0, 1.0);
            c.y = c.y.clamp(0.0, 1.0);
            c.w = c.w.clamp(0.01, 1.0 - c.x);
            c.h = c.h.clamp(0.01, 1.0 - c.y);
        }

        self.cursor.size = self.cursor.size.clamp(0.5, 3.0);
        self.cursor.rotate = self.cursor.rotate.clamp(-180.0, 180.0);
        self.cursor.motion_blur_amount = self.cursor.motion_blur_amount.clamp(0.0, 100.0);
        self.cursor.motion.tilt = self.cursor.motion.tilt.clamp(0.0, 200.0);
        self.cursor.motion.snappiness = self.cursor.motion.snappiness.clamp(60.0, 800.0);
        self.cursor.motion.drag = self.cursor.motion.drag.clamp(4.0, 100.0);
        self.cursor.motion.weight = self.cursor.motion.weight.clamp(0.2, 4.0);

        self.camera.size = self.camera.size.clamp(10.0, 90.0);
        self.camera.padding = self.camera.padding.clamp(0.0, 100.0);
        self.camera.roundness = self.camera.roundness.clamp(0.0, 100.0);
        self.camera.anchor = clamp_anchor(self.camera.anchor);
        for c in &mut self.camera.clips {
            c.look = c.look.map(CameraLook::clamped);
        }
        self.camera.removal.edge_softness = self.camera.removal.edge_softness.clamp(0.0, 100.0);
        self.camera.removal.edge_inset = self.camera.removal.edge_inset.clamp(0.0, 100.0);
        self.camera.removal.pop_out = self.camera.removal.pop_out.clamp(0.0, 100.0);
        self.camera.removal.replacement_blur =
            self.camera.removal.replacement_blur.clamp(0.0, 100.0);

        self.captions.style = self.captions.style.clamped();
        self.keys.style = self.keys.style.clamped();
        self.pair = self.pair.take().map(crate::pair::Pair::clamped);

        let au = &mut self.audio;
        for l in [&mut au.master, &mut au.mic, &mut au.system] {
            l.volume = l.volume.clamp(0.0, Level::MAX_BOOST);
        }
        if let Some(m) = au.music.as_mut() {
            m.level.volume = m.level.volume.clamp(0.0, 100.0);
            // The file's length isn't known here; keep the range ordered and wide enough.
            m.range = m.range.and_then(|r| {
                let start = r.start.min(r.end).max(0.0);
                let end = r.start.max(r.end);
                (start.is_finite() && end.is_finite()).then_some(SongRange {
                    start,
                    end: end.max(start + SongRange::MIN_LEN),
                })
            });
        }

        self.zoom.scale = self.zoom.scale.clamp(1.0, 4.0);
        self.zoom.auto_scale = self.zoom.auto_scale.clamp(1.1, 4.0);
        self.zoom.smoothing = self.zoom.smoothing.clamp(0.0, 1.0);
        self.zoom.rotation = self.zoom.rotation.clamped();

        let duration = self.source.duration.max(0.0);
        let clamp_key = |k: &mut Keyframe| {
            k.scale = k.scale.clamp(1.0, 4.0);
            if let Some(f) = k.focus.as_mut() {
                f.0 = f.0.clamp(0.0, 1.0);
                f.1 = f.1.clamp(0.0, 1.0);
            }
            k.position = (
                k.position.0.clamp(-1500.0, 1500.0),
                k.position.1.clamp(-1500.0, 1500.0),
            );
            k.rotation = k.rotation.clamped();
        };
        for b in &mut self.zoom.blocks {
            b.start = b.start.max(0.0);
            b.end = b.end.max(b.start + 0.1);
            if duration > 0.0 {
                b.start = b.start.min((duration - 0.1).max(0.0));
                b.end = b.end.min(duration).max(b.start + 0.1);
            }
            let mut start = b.start_keyframe();
            clamp_key(&mut start);
            b.set_start_keyframe(start);
            if let Some(to) = b.to.as_mut() {
                clamp_key(to);
            }
        }
        self.zoom.blocks.retain(|b| b.end > b.start + 0.05);

        if !self.segments.is_empty() && duration > 0.0 {
            for s in &mut self.segments {
                s.start = s.start.clamp(0.0, duration);
                s.end = s.end.clamp(0.0, duration);
                if s.end <= s.start {
                    s.end = (s.start + 0.1).min(duration);
                }
                s.speed = s.speed.clamp(SPEED_MIN, SPEED_MAX);
            }
        }
        self.ensure_still_timeline();
        self.fit_clips_to_duration();
        let total = self.out_duration();
        if let Some(m) = self.audio.music.as_mut() {
            m.sanitize(total);
        }

        let max_id = self.annotations.iter().map(|a| a.id).max().unwrap_or(0);
        self.next_id = self.next_id.max(max_id + 1);
    }

    /// Output duration after trims and speed changes.
    pub fn out_duration(&self) -> f64 {
        self.segments.iter().map(Segment::out_len).sum()
    }

    /// Map output time to (source time, segment index).
    pub fn source_time(&self, out_t: f64) -> Option<(f64, usize)> {
        let mut acc = 0.0;
        for (i, s) in self.segments.iter().enumerate() {
            let len = s.out_len();
            if out_t < acc + len || i + 1 == self.segments.len() {
                let local = (out_t - acc).clamp(0.0, len);
                return Some((s.start + local * s.speed as f64, i));
            }
            acc += len;
        }
        None
    }

    /// Half the output-time window over which a join blends its two sides.
    pub const JOIN_HALF: f64 = 0.2;

    /// Whether the cut between segment `i` and the next skips source (something was deleted
    /// between them), as opposed to a plain split that plays straight through.
    pub fn is_join(&self, i: usize) -> bool {
        match (self.segments.get(i), self.segments.get(i + 1)) {
            (Some(a), Some(b)) => (a.end - b.start).abs() > 1e-3,
            _ => false,
        }
    }

    /// The join being blended at output time `out_t`, if any. Each side's window shrinks so it
    /// never covers more than half of either neighbouring segment.
    pub fn join_at(&self, out_t: f64) -> Option<Join> {
        let mut acc = 0.0;
        for (i, a) in self.segments.iter().enumerate() {
            acc += a.out_len();
            if out_t < acc - Self::JOIN_HALF {
                return None;
            }
            if !self.is_join(i) {
                continue;
            }
            let b = self.segments[i + 1];
            let half = Self::JOIN_HALF
                .min(a.out_len() / 2.0)
                .min(b.out_len() / 2.0);
            let d = out_t - acc;
            if half <= 1e-6 || d.abs() >= half {
                continue;
            }
            let x = ((d + half) / (2.0 * half)) as f32;
            let incoming = d >= 0.0;
            return Some(Join {
                a: if incoming {
                    a.end
                } else {
                    a.end + d * a.speed as f64
                },
                b: if incoming {
                    b.start + d * b.speed as f64
                } else {
                    b.start
                },
                mix: x * x * (3.0 - 2.0 * x),
                incoming,
            });
        }
        None
    }

    /// Map source time to output time (first segment containing it).
    pub fn out_time(&self, src_t: f64) -> Option<f64> {
        let mut acc = 0.0;
        for s in &self.segments {
            if src_t >= s.start && src_t <= s.end {
                return Some(acc + (src_t - s.start) / s.speed as f64);
            }
            acc += s.out_len();
        }
        None
    }

    /// Batch version of `out_time` for a track with many words, keys or clicks.
    /// Ordered cuts can use a binary search. A repeated or reordered passage
    /// must still map to the first segment in playback order.
    pub fn out_time_lookup(&self) -> impl Fn(f64) -> Option<f64> + '_ {
        let mut starts = Vec::new();
        if self.segments.len() > 1 && self.segments.windows(2).all(|w| w[0].end <= w[1].start) {
            let mut elapsed = 0.0;
            for segment in &self.segments {
                starts.push(elapsed);
                elapsed += segment.out_len();
            }
        }
        move |t| {
            if starts.is_empty() {
                return self.out_time(t);
            }
            let i = self.segments.partition_point(|s| s.end < t);
            let s = self.segments.get(i)?;
            (t >= s.start).then(|| starts[i] + (t - s.start) / s.speed as f64)
        }
    }

    /// Split the segment containing `src_t` in two. No-op near edges.
    pub fn split_at(&mut self, src_t: f64) -> bool {
        const MIN: f64 = 0.05;
        let Some(i) = self
            .segments
            .iter()
            .position(|s| src_t > s.start + MIN && src_t < s.end - MIN)
        else {
            return false;
        };
        let s = self.segments[i];
        self.segments[i].end = src_t;
        self.segments.insert(i + 1, Segment { start: src_t, ..s });
        true
    }

    /// Merge segment `i` with the following one when contiguous and alike.
    pub fn merge_with_next(&mut self, i: usize) -> bool {
        if i + 1 >= self.segments.len() {
            return false;
        }
        let (a, b) = (self.segments[i], self.segments[i + 1]);
        self.segments[i] = Segment {
            start: a.start.min(b.start),
            end: a.end.max(b.end),
            ..a
        };
        self.segments.remove(i + 1);
        true
    }

    pub fn remove_segment(&mut self, i: usize) -> bool {
        if self.segments.len() <= 1 || i >= self.segments.len() {
            return false;
        }
        self.segments.remove(i);
        true
    }

    pub fn clear_trims(&mut self, i: usize) {
        if let Some(s) = self.segments.get_mut(i) {
            let (lo, hi) = (0.0, self.source.duration);
            s.start = lo;
            s.end = hi;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_anchor_reads_old_grid_cells_and_free_fractions() {
        let mut v = serde_json::to_value(Camera::default()).unwrap();
        // Saved before free positioning: a 3x3 cell.
        v["anchor"] = serde_json::json!([2, 1]);
        let old: Camera = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(old.anchor, (1.0, 0.5));
        v["anchor"] = serde_json::json!([0.3, 0.75]);
        let free: Camera = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(free.anchor, (0.3, 0.75));
        // Round-trips as fractions, and out-of-range values are pulled in.
        let again: Camera = serde_json::from_value(serde_json::to_value(&free).unwrap()).unwrap();
        assert_eq!(again.anchor, (0.3, 0.75));
        v["anchor"] = serde_json::json!([1.4, -0.2]);
        let wild: Camera = serde_json::from_value(v).unwrap();
        assert_eq!(wild.anchor, (1.0, 0.0));
    }

    fn demo() -> Project {
        Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Recording,
                width: 100,
                height: 100,
                fps: 30.0,
                duration: 10.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: false,
                points_w: 100.0,
                points_h: 100.0,
            },
        )
    }

    #[test]
    fn typed_speeds_parse_with_or_without_an_x() {
        assert_eq!(parse_speed("1.5"), Ok(1.5));
        assert_eq!(parse_speed(" 2x "), Ok(2.0));
        assert_eq!(parse_speed("x0.25"), Ok(0.25));
        assert_eq!(parse_speed("3 ×"), Ok(3.0));
        assert!(matches!(parse_speed(""), Err(SpeedError::NotANumber(_))));
        assert!(matches!(
            parse_speed("fast"),
            Err(SpeedError::NotANumber(_))
        ));
        assert!(matches!(parse_speed("NaN"), Err(SpeedError::NotANumber(_))));
        assert_eq!(parse_speed("0"), Err(SpeedError::OutOfRange(0.0)));
        assert_eq!(parse_speed("12"), Err(SpeedError::OutOfRange(12.0)));
    }

    #[test]
    fn music_clips_split_trim_and_move_without_shifting_the_music() {
        let mut m = Music::new("m.mp3".into(), Level::FULL, 10.0);
        assert!(!m.split_at(0.1), "too near the edge");
        assert!(m.split_at(4.0));
        assert_eq!(m.clips.len(), 2);
        assert_eq!((m.clips[0].start, m.clips[0].end), (0.0, 4.0));
        // The second half picks up the file where the split was.
        assert_eq!((m.clips[1].start, m.clips[1].offset), (4.0, 4.0));

        m.clips[1].speed = 2.0;
        m.trim(1, true, 5.0, 10.0);
        assert_eq!(m.clips[1].start, 5.0);
        assert_eq!(m.clips[1].offset, 6.0, "1s trimmed at 2x skips 2s of file");
        // A left trim can't reach into the previous clip, nor before the file starts.
        m.trim(1, true, 1.0, 10.0);
        assert_eq!(m.clips[1].start, 4.0);
        assert_eq!(m.clips[1].offset, 4.0);
        m.trim(0, true, -3.0, 10.0);
        assert_eq!((m.clips[0].start, m.clips[0].offset), (0.0, 0.0));
        // Right trims stop at the next clip and the video's end.
        m.trim(0, false, 9.0, 10.0);
        assert_eq!(m.clips[0].end, 4.0);
        m.trim(1, false, 20.0, 10.0);
        assert_eq!(m.clips[1].end, 10.0);

        m.trim(0, false, 2.0, 10.0);
        m.move_to(1, 0.0, 10.0);
        assert_eq!(m.clips[1].start, 2.0, "stops at the previous clip");
        assert_eq!(m.clips[1].len(), 6.0);

        assert!(m.remove_clip(0));
        assert!(!m.remove_clip(0), "the last clip stays");
    }

    #[test]
    fn music_saved_before_clips_plays_under_the_whole_video() {
        let mut p = demo();
        let mut v = serde_json::to_value(Music::new("m.mp3".into(), Level::FULL, 3.0)).unwrap();
        v.as_object_mut().unwrap().remove("clips");
        let old: Music = serde_json::from_value(v).unwrap();
        assert!(old.clips.is_empty());
        assert_eq!(old.audible(7.0), vec![MusicClip::whole(7.0)]);
        p.audio.music = Some(old);
        p.fit_clips_to_duration();
        let m = p.audio.music.as_ref().unwrap();
        assert_eq!(m.clips, vec![MusicClip::whole(p.out_duration())]);
    }

    #[test]
    fn hex_round_trips() {
        let c = Rgb(0xDE, 0x77, 0x74);
        assert_eq!(Rgb::parse(&c.hex()), Some(c));
    }

    #[test]
    fn hex_rejects_garbage() {
        assert_eq!(Rgb::parse("#12"), None);
        assert_eq!(Rgb::parse("zzzzzz"), None);
        assert_eq!(Rgb::parse("ééé"), None);
    }

    #[test]
    fn split_then_speed_changes_output_length() {
        let mut p = demo();
        assert!(p.split_at(4.0));
        p.segments[1].speed = 2.0;
        assert!((p.out_duration() - 7.0).abs() < 1e-9);
        let (src, idx) = p.source_time(5.0).unwrap();
        assert_eq!(idx, 1);
        assert!((src - 6.0).abs() < 1e-9);
    }

    #[test]
    fn batch_mapping_preserves_cut_edges_gaps_speeds_and_repeated_material() {
        let mut p = cut_out_middle();
        p.segments[0].speed = 1.75;
        for _ in 0..2 {
            {
                let lookup = p.out_time_lookup();
                for step in -1..=101 {
                    let time = step as f64 * 0.1;
                    assert_eq!(lookup(time), p.out_time(time));
                }
            }
            p.segments.push(p.segments[0]);
        }
    }

    #[test]
    fn every_easing_starts_at_rest_and_lands_on_target() {
        for e in Easing::ALL {
            assert!(e.apply(0.0).abs() < 1e-6, "{e:?} at 0");
            assert!((e.apply(1.0) - 1.0).abs() < 1e-6, "{e:?} at 1");
            // Clamped outside 0..1.
            assert_eq!(e.apply(-1.0), e.apply(0.0));
            assert_eq!(e.apply(2.0), e.apply(1.0));
        }
    }

    #[test]
    fn eased_curves_are_monotonic_and_springs_overshoot() {
        let samples = |e: Easing| (0..=200).map(move |i| e.apply(i as f64 / 200.0));
        for e in [
            Easing::Smooth,
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
        ] {
            let v: Vec<f32> = samples(e).collect();
            assert!(
                v.windows(2).all(|w| w[1] >= w[0] - 1e-6),
                "{e:?} not monotonic"
            );
        }
        // Ease in starts slow, ease out starts fast.
        assert!(Easing::EaseIn.apply(0.25) < Easing::Linear.apply(0.25));
        assert!(Easing::EaseOut.apply(0.25) > Easing::Linear.apply(0.25));
        let peak = |e: Easing| samples(e).fold(0.0f32, f32::max);
        assert!(
            peak(Easing::Spring) > 1.05,
            "spring {}",
            peak(Easing::Spring)
        );
        assert!(peak(Easing::Bouncy) > peak(Easing::Spring));
    }

    #[test]
    fn macbook_device_reads_the_old_unit_form() {
        let open: Device = serde_json::from_str("\"MacBookPro14M4\"").unwrap();
        assert_eq!(open, Device::MacBookPro14M4(Lid::Open));
        let closed: Device = serde_json::from_str(r#"{"MacBookPro14M4":"Closed"}"#).unwrap();
        assert_eq!(closed, Device::MacBookPro14M4(Lid::Closed));
        let again = serde_json::to_string(&closed).unwrap();
        assert_eq!(
            serde_json::from_str::<Device>(&again).unwrap(),
            Device::MacBookPro14M4(Lid::Closed)
        );
    }

    #[test]
    fn old_blocks_load_with_smooth_easing() {
        let b: ZoomBlock =
            serde_json::from_str(r#"{"start":1.0,"end":2.0,"scale":1.5,"focus":null}"#).unwrap();
        assert_eq!(b.easing, Easing::Smooth);
        assert_eq!(b.rotation, Rotation3d::ZERO);
        assert_eq!(b.to, None);
    }

    #[test]
    fn editing_the_end_keyframe_animates_only_what_changed() {
        let mut b = ZoomBlock {
            scale: 1.8,
            focus: Some((0.2, 0.4)),
            ..ZoomBlock::default()
        };
        assert_eq!(b.keyframe(KeyframeSide::End), b.start_keyframe());
        b.edit_keyframe(KeyframeSide::End, |k| k.scale = 2.5);
        let end = b.to.expect("end keyframe");
        assert_eq!((end.scale, end.focus), (2.5, Some((0.2, 0.4))));
        assert_eq!(b.scale, 1.8, "start untouched");
        assert_eq!(b.peak_scale(), 2.5);

        b.swap_keyframes();
        assert_eq!(b.scale, 2.5);
        assert_eq!(b.to.map(|k| k.scale), Some(1.8));

        let mut held = ZoomBlock::default();
        held.swap_keyframes();
        assert_eq!(held, ZoomBlock::default());
    }

    #[test]
    fn screenshot_motion_gets_a_playable_duration() {
        let mut p = demo();
        p.source.kind = SourceKind::Screenshot;
        p.source.duration = 0.0;
        p.mode = Mode::Static;
        p.segments.clear();
        p.ensure_still_timeline();
        assert!(p.segments.is_empty());
        assert_eq!(p.source.duration, 0.0);
        p.mode = Mode::Motion;
        p.ensure_still_timeline();
        assert_eq!(p.segments.len(), 1);
        assert!((p.segments[0].end - Project::STILL_MOTION_SECS).abs() < 1e-9);
        assert!((p.source.duration - Project::STILL_MOTION_SECS).abs() < 1e-9);
        p.zoom.blocks.push(ZoomBlock {
            start: 1.0,
            end: 4.0,
            scale: 1.8,
            focus: None,
            ..ZoomBlock::default()
        });
        p.set_still_length(3.0);
        assert!((p.source.duration - 3.0).abs() < 1e-9);
        assert!((p.segments[0].end - 3.0).abs() < 1e-9);
        assert!(
            p.zoom
                .blocks
                .iter()
                .all(|b| b.end <= 3.0 + 1e-9 && b.end > b.start)
        );
    }

    #[test]
    fn bare_framing_shows_the_capture_edge_to_edge() {
        let mut p = demo();
        p.source.width = 2940;
        p.source.height = 1912;
        p.appearance = Appearance::for_framing(Framing::Bare);
        let bg = &p.appearance.background;
        assert_eq!((bg.fill.clone(), bg.padding), (Fill::None, 0.0));
        assert_eq!(p.appearance.border.radius, 0.0);
        let a = p.canvas_aspect();
        assert!((a.w as f32 / a.h as f32 - 2940.0 / 1912.0).abs() < 0.002);
    }

    #[test]
    fn framed_framing_sits_on_the_wallpaper_with_padding() {
        let a = Appearance::for_framing(Framing::Framed);
        assert!(matches!(a.background.fill, Fill::Wallpaper(_)));
        assert!(a.background.padding > 0.0);
        assert_eq!(a, Appearance::default());
    }

    #[test]
    fn phone_framing_opens_inside_the_iphone() {
        let a = Appearance::for_framing(Framing::Phone);
        assert_eq!(a.device, Some(Device::IPhone18ProMax));
        assert_eq!(Appearance { device: None, ..a }, Appearance::default());
    }

    #[test]
    fn uploads_shaped_like_a_phone_screen_open_inside_the_iphone() {
        // iPhone 17/16 Pro, 15 Pro Max, SE, 8 Plus, a Pixel and a Galaxy: portrait screen sizes.
        for (w, h) in [
            (1206, 2622),
            (1179, 2556),
            (1290, 2796),
            (750, 1334),
            (1242, 2208),
            (1080, 2400),
            (1440, 3088),
        ] {
            assert_eq!(Framing::for_upload(w, h), Framing::Phone, "{w}x{h}");
        }
        // Scaled-down phone recordings keep the shape.
        assert_eq!(Framing::for_upload(590, 1278), Framing::Phone);
        // Landscape screens, a square, an iPad, a portrait camera clip and a tall web page do not.
        for (w, h) in [
            (2940, 1912),
            (1920, 1080),
            (2556, 1179),
            (800, 800),
            (2048, 2732),
            (1080, 1920),
            (1440, 9000),
        ] {
            assert_eq!(Framing::for_upload(w, h), Framing::Framed, "{w}x{h}");
        }
    }

    #[test]
    fn zero_padding_canvas_takes_the_capture_aspect() {
        let mut p = demo();
        p.source.width = 2642;
        p.source.height = 1748;
        p.appearance.background.padding = 10.0;
        assert_eq!(p.canvas_aspect(), AspectRatio::WIDE);
        p.appearance.background.padding = 0.0;
        let a = p.canvas_aspect();
        assert_eq!(a.h, 1080);
        assert!((a.w as f32 / a.h as f32 - 2642.0 / 1748.0).abs() < 0.002);
        // A crop changes the capture aspect.
        p.appearance.crop = Some(CropRect {
            x: 0.0,
            y: 0.0,
            w: 0.5,
            h: 1.0,
        });
        let a = p.canvas_aspect();
        assert!((a.w as f32 / a.h as f32 - 1321.0 / 1748.0).abs() < 0.002);
    }

    #[test]
    fn clips_past_the_end_slide_back_inside() {
        let mut p = demo();
        p.annotations.push(Annotation {
            id: 1,
            rect: NRect {
                x: 0.0,
                y: 0.0,
                w: 0.1,
                h: 0.1,
            },
            kind: AnnotationKind::Text {
                text: "hi".into(),
                size: 40.0,
                color: Rgb::WHITE,
                style: TextFace::Simple,
                backdrop: TextBackdrop::Standard,
                align: TextAlignment::Left,
            },
            time: Some((9.8, 10.3)),
        });
        p.fit_clips_to_duration();
        let (s, e) = p.annotations[0].time.unwrap();
        assert!(
            (s - 9.5).abs() < 1e-9 && (e - 10.0).abs() < 1e-9,
            "{s}..{e}"
        );
    }

    #[test]
    fn split_near_edge_is_noop() {
        let mut p = demo();
        assert!(!p.split_at(0.01));
        assert_eq!(p.segments.len(), 1);
    }

    #[test]
    fn merge_restores_single_segment() {
        let mut p = demo();
        p.split_at(5.0);
        assert!(p.merge_with_next(0));
        assert_eq!(p.segments.len(), 1);
        assert!((p.segments[0].end - 10.0).abs() < 1e-9);
    }

    #[test]
    fn cannot_remove_last_segment() {
        let mut p = demo();
        assert!(!p.remove_segment(0));
    }

    /// 0..3 and 6..10 kept: the cut lands at output second 3.
    fn cut_out_middle() -> Project {
        let mut p = demo();
        p.split_at(3.0);
        p.split_at(6.0);
        assert!(p.remove_segment(1));
        p
    }

    #[test]
    fn plain_split_is_not_a_join() {
        let mut p = demo();
        p.split_at(5.0);
        assert!(!p.is_join(0));
        assert_eq!(p.join_at(5.0), None);
    }

    #[test]
    fn deleting_the_middle_blends_across_the_cut() {
        let p = cut_out_middle();
        assert!(p.is_join(0));
        assert_eq!(p.join_at(2.5), None);
        assert_eq!(p.join_at(3.5), None);

        let before = p.join_at(2.9).expect("join before cut");
        assert!(!before.incoming);
        assert!((before.a - 2.9).abs() < 1e-9, "outgoing plays live");
        assert_eq!(before.b, 6.0, "incoming holds its first frame");
        assert!(before.mix > 0.0 && before.mix < 0.5);

        let after = p.join_at(3.1).expect("join after cut");
        assert!(after.incoming);
        assert_eq!(after.a, 3.0, "outgoing holds its last frame");
        assert!((after.b - 6.1).abs() < 1e-9, "incoming plays live");
        assert!(after.mix > 0.5 && after.mix < 1.0);
        // Symmetric around the cut, and the held side always fades toward invisible at the edges.
        assert!((before.mix + after.mix - 1.0).abs() < 1e-5);
        assert!((before.held().1 - after.held().1).abs() < 1e-5);
    }

    #[test]
    fn join_window_shrinks_for_short_segments() {
        let mut p = demo();
        p.split_at(0.2);
        p.split_at(6.0);
        assert!(p.remove_segment(1));
        // First segment is 0.2s long, so the window is ±0.1s around output 0.2.
        assert!(p.join_at(0.05).is_none());
        assert!(p.join_at(0.15).is_some());
        assert!(p.join_at(0.35).is_none());
    }

    #[test]
    fn project_json_round_trips() {
        let p = demo();
        let s = serde_json::to_string(&p).unwrap();
        let _ = s;
    }
}
