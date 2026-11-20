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

/// UI text: the system face, so Cue reads like the rest of the Mac.
pub const SANS: &str = ".SystemUIFont";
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
/// Page headings and empty states.
pub const T_HEADING: f32 = 22.0;

// Radii. Concentric: a keycap inside a plate is the plate's radius minus its padding.
/// Keycaps: buttons, fields, segments.
pub const R_CONTROL: f32 = 10.0;
/// Plates: cards, popovers, bars.
pub const R_PLATE: f32 = 16.0;
/// Sheets and dialogs.
pub const R_SHEET: f32 = 22.0;

/// Bundled Geist Mono faces, registered at startup so readouts don't depend on installed fonts.
const FONT_FILES: &[&str] = &[
    "GeistMono-Regular.ttf",
    "GeistMono-Medium.ttf",
    "GeistMono-SemiBold.ttf",
];

/// Load the bundled fonts and make the system face the default for kit components.
pub fn install_fonts(cx: &mut App) {
    let dir = crate::resources::Resources::dir().join("fonts");
    let fonts: Vec<std::borrow::Cow<'static, [u8]>> = FONT_FILES
        .iter()
        .filter_map(|f| std::fs::read(dir.join(f)).ok())
        .map(std::borrow::Cow::Owned)
        .collect();
    if fonts.len() < FONT_FILES.len() {
        eprintln!(
            "Some Geist Mono faces are missing from {}; readouts fall back to the system mono font.",
            dir.display()
        );
    }
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("Could not load Geist Mono: {e}. Readouts fall back to the system mono font.");
    }
    let theme = gpui_kit::component::theme::Theme::global_mut(cx);
    theme.font_family = SANS.into();
    theme.mono_font_family = MONO.into();
}

fn shade(color: u32, alpha: f32) -> Hsla {
    let mut h: Hsla = rgb(color).into();
    // Paper needs far less shadow to read the same depth, and a warm one, not grey.
    let (color, k) = if color == 0x000000 && super::theme::is_light() {
        (0x2a1a0c, 0.42)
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

/// A keycap's lip, heel, contact shadow and cast shadow.
pub fn lift() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 0.0, 0xffffff, 0.10),
        inset(-1.0, 0.0, 0x000000, 0.28),
        drop(1.0, 1.0, 0.42),
        drop(3.0, 6.0, 0.20),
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
        inset(1.0, 0.0, 0xffffff, 0.07),
        drop(1.0, 2.0, 0.30),
        drop(8.0, 20.0, 0.24),
        drop(28.0, 60.0, 0.30),
    ]
}

/// A plate in its own transparent window (capture bar, HUD, camera bubble, toast). The window
/// clips whatever falls past its padding, and a clipped shadow reads as a dark box behind the
/// plate, so this one stays within ~12pt of the edge.
pub fn overlay() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 0.0, 0xffffff, 0.07),
        drop(1.0, 2.0, 0.30),
        drop(3.0, 8.0, 0.22),
    ]
}

/// Inner shadow for wells and tracks, with a catch-light on the lower rim.
pub fn well() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 2.0, 0x000000, 0.45),
        inset(-1.0, 0.0, 0xffffff, 0.05),
    ]
}

/// The lacquered face of a keycap or plate of colour `base`.
pub fn gradient(base: u32) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(c(mix(base, 0xffffff, 0.06)), 0.),
        linear_color_stop(c(mix(base, 0x000000, 0.05)), 1.),
    )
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
            .border_color(ca(0xffffff10))
            .shadow(lift())
    }

    /// Pressed into the surface: slider tracks, segmented backgrounds, input wells.
    fn sunken(self) -> Self {
        self.bg(c(super::theme::WELL))
            .border_1()
            .border_color(ca(0x00000040))
            .shadow(well())
    }

    /// A plate: bars, menus, dialogs, cards.
    fn floating(self, base: u32) -> Self {
        self.bg(gradient(base))
            .border_1()
            .border_color(ca(0xffffff14))
            .shadow(float())
    }

    /// A plate that is a window of its own over other apps (see `overlay`).
    fn overlaid(self, base: u32) -> Self {
        self.bg(gradient(base))
            .border_1()
            .border_color(ca(0xffffff14))
            .shadow(overlay())
    }
}

impl<T: Styled> Elevation for T {}
