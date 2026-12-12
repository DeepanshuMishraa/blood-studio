//! Shared look: type, radii and the elevation model every control uses.
//!
//! Cue is lit from above. Surfaces carry a soft sheen, controls sit proud of the page, and
//! depth is graded by how far something floats:
//! - **Controls** (`raised`, `raised_on`): buttons, selected segments, chips. A glossy face lit
//!   at the top, a bright lip, a dark heel and a short shadow. Colour fills (the blue signal,
//!   danger) add a coloured glow. Pressing one sinks it (see `motion::Veil`).
//! - **Plates** (`floating`): menus, popovers, dialogs. A faint sheen, a lip, and a layered cast
//!   shadow so they lift well off the page.
//! - **Wells** (`sunken`): slider tracks, segmented backgrounds, inputs. Pressed into the page
//!   with an inner shadow and a catch-light on the lower rim.

use super::{c, ca};
use gpui_kit::*;

/// UI text: Geist, bundled with the app (see `install_fonts`), so Cue has its own voice.
pub const SANS: &str = "Geist";
/// Numbers and readouts: tabular figures that never jitter.
pub const MONO: &str = "Geist Mono";

// Type scale. Every UI text size comes from here; pick by role, not by eye.
/// Ruler ticks, badges inside timeline clips.
pub const T_MICRO: f32 = 10.0;
/// Secondary text: hints, values, captions, track labels.
pub const T_SMALL: f32 = 11.0;
/// Controls: inspector rows, menu items, fields.
pub const T_BODY: f32 = 12.5;
/// Buttons, window and section titles.
pub const T_LABEL: f32 = 13.0;
/// Dialog and sheet titles.
pub const T_TITLE: f32 = 16.0;

// Radii. Concentric: a keycap inside a plate is the plate's radius minus its padding.
/// Controls: buttons, fields, segments.
pub const R_CONTROL: f32 = 8.0;
/// Plates: cards, popovers, bars.
pub const R_PLATE: f32 = 14.0;
/// Sheets and dialogs.
pub const R_SHEET: f32 = 18.0;

/// Bundled Geist and Geist Mono faces, registered at startup so Cue never depends on installed
/// fonts.
const FONT_FILES: &[&str] = &[
    "Geist-Regular.ttf",
    "Geist-Medium.ttf",
    "Geist-SemiBold.ttf",
    "Geist-Bold.ttf",
    "GeistMono-Regular.ttf",
    "GeistMono-Medium.ttf",
    "GeistMono-SemiBold.ttf",
];

/// Load the bundled fonts and make Geist the default for kit components.
pub fn install_fonts(cx: &mut App) {
    let dir = crate::resources::Resources::dir().join("fonts");
    let fonts: Vec<std::borrow::Cow<'static, [u8]>> = FONT_FILES
        .iter()
        .filter_map(|f| std::fs::read(dir.join(f)).ok())
        .map(std::borrow::Cow::Owned)
        .collect();
    if fonts.len() < FONT_FILES.len() {
        eprintln!(
            "Some Geist faces are missing from {}; text falls back to the system font.",
            dir.display()
        );
    }
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("Could not load the Geist fonts: {e}. Text falls back to the system font.");
    }
    let theme = gpui_kit::component::theme::Theme::global_mut(cx);
    theme.font_family = SANS.into();
    theme.mono_font_family = MONO.into();
}

fn shade(color: u32, alpha: f32) -> Hsla {
    let mut h: Hsla = rgb(color).into();
    // Paper needs far less shadow to read the same depth, and a neutral one, like the palette.
    let (color, k) = if color == 0x000000 && super::theme::is_light() {
        (0x101010, 0.42)
    } else {
        (color, 1.0)
    };
    if color != 0x000000 {
        h = rgb(color).into();
    }
    h.a = alpha * k;
    h
}

fn inset(y: f32, blur: f32, color: u32, alpha: f32) -> BoxShadow {
    BoxShadow {
        color: shade(color, alpha),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: true,
    }
}

fn drop(y: f32, blur: f32, alpha: f32) -> BoxShadow {
    BoxShadow {
        color: shade(0x000000, alpha),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// Mix `a` toward `b` by `t` (0..1), per channel.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |v: u32, s: u32| (v >> s) & 0xff;
    let m = |s: u32| {
        let (x, y) = (ch(a, s) as f32, ch(b, s) as f32);
        ((x + (y - x) * t).round() as u32).min(255) << s
    };
    m(16) | m(8) | m(0)
}

/// A control's hairline, as (dark, light) alphas for `edge`.
pub const KEY_EDGE: (u8, u8) = (0x14, 0x1c);

/// The one tight shadow small things use to sit on a surface: switch knobs, swatches.
pub fn contact() -> BoxShadow {
    drop(1.0, 2.0, 0.28)
}

/// A photo or thumbnail resting on the page: a hairline ring and a soft contact shadow, so the
/// picture itself carries the surface.
pub fn rest() -> Vec<BoxShadow> {
    let ring = BoxShadow {
        color: edge(0x14, 0x18),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: false,
    };
    paper(vec![ring, drop(1.0, 3.0, 0.18), drop(6.0, 14.0, 0.14)])
}

/// A control at rest: a bright lip, a dark heel, a contact shadow and a short cast.
pub fn lift() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 0.0, 0xffffff, 0.10),
        inset(-1.0, 0.0, 0x000000, 0.18),
        drop(1.0, 1.0, 0.30),
        drop(3.0, 6.0, 0.16),
    ]
}

/// A control held down: the lip goes dark and the shadows collapse into the surface.
pub fn pressed() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 3.0, 0x000000, 0.42),
        inset(-1.0, 0.0, 0xffffff, 0.05),
        drop(0.0, 0.5, 0.30),
    ]
}

/// A colour fill (blue signal, danger): a glassy lip, a deep heel, and a glow of its own hue.
pub fn gloss(base: u32) -> Vec<BoxShadow> {
    let glow = BoxShadow {
        color: super::raw(super::theme::map(base)).opacity(0.38),
        offset: point(px(0.), px(3.)),
        blur_radius: px(10.),
        spread_radius: px(-2.),
        inset: false,
    };
    vec![
        inset(1.0, 0.0, 0xffffff, 0.34),
        inset(-1.0, 0.0, 0x000000, 0.22),
        drop(1.0, 1.0, 0.30),
        glow,
    ]
}

/// A plate over the page: lip, contact, cast and ambient shadow.
pub fn float() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 0.0, 0xffffff, 0.06),
        drop(1.0, 2.0, 0.22),
        drop(8.0, 20.0, 0.18),
        drop(22.0, 48.0, 0.24),
    ]
}

/// A plate in its own transparent window (capture bar, HUD, camera bubble, toast). The window
/// clips whatever falls past its padding, and a clipped shadow reads as a dark box behind the
/// plate, so this one stays within ~12pt of the edge.
pub fn overlay() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 0.0, 0xffffff, 0.06),
        drop(1.0, 2.0, 0.24),
        drop(4.0, 10.0, 0.20),
    ]
}

/// Inner shadow for wells and tracks, with a catch-light on the lower rim.
pub fn well() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 2.0, 0x000000, 0.30),
        inset(-1.0, 0.0, 0xffffff, 0.04),
    ]
}

/// The glossy face of a control or plate of colour `base`: lit at the top, a shade deeper at
/// the foot. The base is mapped to the live palette first, so a token like PANEL lands on its
/// designed light colour instead of a grey derived from the dark one.
pub fn gradient(base: u32) -> Background {
    let b = super::theme::map(base);
    let ch = |s: u32| (b >> s) & 0xff;
    let chromatic = ch(16).max(ch(8)).max(ch(0)) - ch(16).min(ch(8)).min(ch(0)) > 24;
    // White paper stays near-flat so it doesn't grey beside the desk; colour fills and dark
    // surfaces take the full sheen.
    let (lift, sink) = match (super::theme::is_light(), chromatic) {
        (true, false) => (0.0, 0.035),
        (true, true) => (0.16, 0.10),
        (false, true) => (0.22, 0.12),
        (false, false) => (0.07, 0.05),
    };
    linear_gradient(
        180.,
        linear_color_stop(super::raw(mix(b, 0xffffff, lift)), 0.),
        linear_color_stop(super::raw(mix(b, 0x000000, sink)), 1.),
    )
}

/// An outline: translucent white on ink, translucent black on white.
pub fn edge(dark: u8, light: u8) -> Hsla {
    if super::theme::is_light() {
        super::raw(0x000000).opacity(light as f32 / 255.0)
    } else {
        ca(0xffffff00 | dark as u32)
    }
}

/// Shadows on paper. Tight shadows (contact, short cast) get stronger than the dark-mode
/// `shade` scaling gives, so plates and keys clearly stand off a light desk. Wide ambient ones
/// get much weaker: on white they spread into a grey haze around the plate, which macOS never
/// draws in light mode.
pub fn paper(mut shadows: Vec<BoxShadow>) -> Vec<BoxShadow> {
    if super::theme::is_light() {
        for s in &mut shadows {
            if s.inset {
                continue;
            }
            let k = if s.blur_radius > px(24.) { 0.35 } else { 0.8 };
            s.color.a = (s.color.a * k).min(0.5);
        }
    }
    shadows
}

pub trait Elevation: Styled + Sized {
    /// A neutral keycap (buttons, selected segments, chips).
    fn raised(self) -> Self {
        self.raised_on(super::STACK)
    }

    /// A control with base colour `base`, e.g. the signal or danger fill.
    fn raised_on(self, base: u32) -> Self {
        let mapped = super::theme::map(base);
        let ch = |s: u32| (mapped >> s) & 0xff;
        let colour = ch(16).max(ch(8)).max(ch(0)) - ch(16).min(ch(8)).min(ch(0)) > 24;
        if colour {
            // A colour fill gets a rim a shade darker than itself, so it reads as glass.
            self.bg(gradient(base))
                .border_1()
                .border_color(super::raw(mix(mapped, 0x000000, 0.32)))
                .shadow(paper(gloss(base)))
        } else {
            self.bg(gradient(base))
                .border_1()
                .border_color(edge(KEY_EDGE.0, KEY_EDGE.1))
                .shadow(paper(lift()))
        }
    }

    /// One step below the page: slider tracks, segmented backgrounds, input wells.
    fn sunken(self) -> Self {
        self.bg(c(super::theme::WELL))
            .border_1()
            .border_color(edge(0x0c, 0x10))
            .shadow(well())
    }

    /// A plate that floats: menus, popovers, dialogs.
    fn floating(self, base: u32) -> Self {
        self.bg(gradient(base))
            .border_1()
            .border_color(edge(0x18, 0x1a))
            .shadow(paper(float()))
    }

    /// A surface laid into the page itself (settings sections, the inspector, the timeline):
    /// one step up from the window with a soft sheen, a lip and a contact shadow. It sits on
    /// the page, so it casts no wide shadow.
    fn grouped(self) -> Self {
        self.bg(gradient(super::PANEL))
            .border_1()
            .border_color(edge(0x12, 0x16))
            .shadow(paper(vec![
                inset(1.0, 0.0, 0xffffff, 0.05),
                drop(1.0, 2.0, 0.18),
                drop(4.0, 12.0, 0.10),
            ]))
    }

    /// A plate that is a window of its own over other apps (see `overlay`).
    fn overlaid(self, base: u32) -> Self {
        self.bg(gradient(base))
            .border_1()
            .border_color(edge(0x18, 0x1a))
            .shadow(paper(overlay()))
    }
}

impl<T: Styled> Elevation for T {}
