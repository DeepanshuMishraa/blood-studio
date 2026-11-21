//! Shared look: type, radii and the physical elevation model every control uses.
//!
//! Cue is built from three kinds of object, each lit from above:
//! - **Keycaps** (`raised`, `raised_on`): buttons, selected segments, chips. A lacquered face
//!   (light at the top, a little deeper at the bottom), a bright lip along the top edge, a darker
//!   heel along the bottom edge, and two shadows: a tight contact shadow and a short cast.
//!   Pressing one collapses its shadows and sinks it (see `motion::Veil`).
//! - **Plates** (`floating`): bars, menus, dialogs, cards. A soft face, a hairline rim, a lip,
//!   and a three-layer shadow (contact, cast, ambient) so they hover clearly over the desk.
//! - **Wells** (`sunken`): slider tracks, segmented backgrounds, inputs. Pressed into the
//!   surface: an inner shadow along the top and a faint catch-light along the bottom.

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
/// Keycaps: buttons, fields, segments.
pub const R_CONTROL: f32 = 10.0;
/// Plates: cards, popovers, bars.
pub const R_PLATE: f32 = 16.0;
/// Sheets and dialogs.
pub const R_SHEET: f32 = 22.0;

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

fn drop(y: f32, blur: f32, alpha: f32) -> BoxShadow {
    BoxShadow {
        color: shade(0x000000, alpha),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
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

/// Mix `a` toward `b` by `t` (0..1), per channel.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |v: u32, s: u32| (v >> s) & 0xff;
    let m = |s: u32| {
        let (x, y) = (ch(a, s) as f32, ch(b, s) as f32);
        ((x + (y - x) * t).round() as u32).min(255) << s
    };
    m(16) | m(8) | m(0)
}

/// A keycap's hairline, as (dark, light) alphas for `edge`.
pub const KEY_EDGE: (u8, u8) = (0x0c, 0x22);

/// A photo or thumbnail resting on the page: a hairline ring and a short contact shadow, no
/// lacquer, so the picture itself carries the surface.
pub fn rest() -> Vec<BoxShadow> {
    let ring = BoxShadow {
        color: edge(0x0c, 0x16),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: false,
    };
    paper(vec![ring, drop(1.0, 3.0, 0.14)])
}

/// A keycap's lip, heel, contact shadow and cast shadow.
pub fn lift() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 0.0, 0xffffff, 0.06),
        inset(-1.0, 0.0, 0x000000, 0.12),
        drop(1.0, 1.0, 0.22),
        drop(2.0, 4.0, 0.10),
    ]
}

/// A keycap held down: the lip goes dark, the shadows collapse into the surface.
pub fn pressed() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 3.0, 0x000000, 0.38),
        inset(-1.0, 0.0, 0xffffff, 0.04),
        drop(0.0, 0.5, 0.30),
    ]
}

/// A plate floating over the desk: lip, contact, cast and ambient shadow.
pub fn float() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 0.0, 0xffffff, 0.05),
        drop(1.0, 2.0, 0.20),
        drop(6.0, 16.0, 0.14),
        drop(20.0, 44.0, 0.18),
    ]
}

/// A plate in its own transparent window (capture bar, HUD, camera bubble, toast). The window
/// clips whatever falls past its padding, and a clipped shadow reads as a dark box behind the
/// plate, so this one stays within ~12pt of the edge.
pub fn overlay() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 0.0, 0xffffff, 0.05),
        drop(1.0, 2.0, 0.22),
        drop(3.0, 8.0, 0.16),
    ]
}

/// Inner shadow for wells and tracks, with a catch-light on the lower rim.
pub fn well() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 2.0, 0x000000, 0.26),
        inset(-1.0, 0.0, 0xffffff, 0.03),
    ]
}

/// The lacquered face of a keycap or plate of colour `base`: lit at the top, a shade deeper at
/// the foot. The base is mapped to the live palette first, so a token like PANEL lands on its
/// designed light colour instead of a grey derived from the dark one.
pub fn gradient(base: u32) -> Background {
    let b = super::theme::map(base);
    let ch = |s: u32| (b >> s) & 0xff;
    let chromatic = ch(16).max(ch(8)).max(ch(0)) - ch(16).min(ch(8)).min(ch(0)) > 24;
    // Paper surfaces stay flat white: a gradient turns their foot into a greyer white beside
    // pure white. Colour fills (ember, danger) keep the gentle lacquer.
    let (lift, sink) = match (super::theme::is_light(), chromatic) {
        (true, false) => (0.0, 0.0),
        (true, true) => (0.10, 0.06),
        _ => (0.06, 0.05),
    };
    linear_gradient(
        180.,
        linear_color_stop(super::raw(mix(b, 0xffffff, lift)), 0.),
        linear_color_stop(super::raw(mix(b, 0x000000, sink)), 1.),
    )
}

/// An outline. On graphite it's a light rim catching the light; on paper a warm ink line, a
/// little heavier, since paper has no glow to define an edge.
pub fn edge(dark: u8, light: u8) -> Hsla {
    if super::theme::is_light() {
        super::raw(0x3a2a1c).opacity(light as f32 / 255.0)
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
            let k = if s.blur_radius > px(24.) { 0.25 } else { 1.15 };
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

    /// A keycap with base colour `base`, e.g. the ember or danger fill.
    fn raised_on(self, base: u32) -> Self {
        self.bg(gradient(base))
            .border_1()
            .border_color(edge(KEY_EDGE.0, KEY_EDGE.1))
            .shadow(paper(lift()))
    }

    /// Pressed into the surface: slider tracks, segmented backgrounds, input wells.
    fn sunken(self) -> Self {
        self.bg(c(super::theme::WELL))
            .border_1()
            .border_color(if super::theme::is_light() {
                edge(0, 0x24)
            } else {
                ca(0x00000040)
            })
            .shadow(well())
    }

    /// A plate: bars, menus, dialogs, cards.
    fn floating(self, base: u32) -> Self {
        self.bg(gradient(base))
            .border_1()
            .border_color(edge(0x14, 0x22))
            .shadow(paper(float()))
    }

    /// A grouped list in the page itself (settings sections, the agents list): one step up
    /// from the window with a hairline edge and a contact shadow, not a floating plate. It sits
    /// on the page, so it casts no wide shadow around it.
    fn grouped(self) -> Self {
        self.bg(c(super::PANEL))
            .border_1()
            .border_color(edge(0x10, 0x1c))
            .shadow(paper(vec![drop(1.0, 2.0, 0.10)]))
    }

    /// A plate that is a window of its own over other apps (see `overlay`).
    fn overlaid(self, base: u32) -> Self {
        self.bg(gradient(base))
            .border_1()
            .border_color(edge(0x14, 0x22))
            .shadow(paper(overlay()))
    }
}

impl<T: Styled> Elevation for T {}
