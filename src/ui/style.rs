//! Shared look: Geist type and the elevation system every control uses.
//!
//! Raised controls get a soft top-to-bottom gradient, an inset top highlight (the "lip" light
//! catches), a hairline edge and a two-layer drop shadow: one tight contact shadow plus one
//! wide ambient shadow. Sunken surfaces (tracks, wells, segmented backgrounds) get an inset shadow
//! instead. Values are tuned for the dark zinc palette: present but never loud.

use super::{c, ca};
use gpui_kit::*;

pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";

// Type scale. Every UI text size comes from here; pick by role, not by eye.
/// Ruler ticks, badges inside timeline clips.
pub const T_MICRO: f32 = 10.0;
/// Secondary text: hints, values, captions, track labels.
pub const T_SMALL: f32 = 11.0;
/// Controls: inspector rows, menu items, fields.
pub const T_BODY: f32 = 12.0;
/// Buttons, window and section titles.
pub const T_LABEL: f32 = 13.0;
/// Dialog and sheet titles.
pub const T_TITLE: f32 = 15.0;
/// Page headings and empty states.
pub const T_HEADING: f32 = 20.0;

/// Bundled Geist faces, registered at startup so the app doesn't depend on installed fonts.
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
            "Some Geist fonts are missing from {}; the system font is used for those.",
            dir.display()
        );
    }
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("Could not load the Geist fonts: {e}. Falling back to the system font.");
    }
    let theme = gpui_kit::component::theme::Theme::global_mut(cx);
    theme.font_family = SANS.into();
    theme.mono_font_family = MONO.into();
}

fn shade(color: u32, alpha: f32) -> Hsla {
    let mut h: Hsla = rgb(color).into();
    // Light surfaces need far less shadow to read the same depth.
    let k = if color == 0x000000 && super::theme::is_light() {
        0.45
    } else {
        1.0
    };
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

/// Contact + ambient shadow under a raised control.
pub fn lift() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 0.0, 0xffffff, 0.06),
        drop(1.0, 1.0, 0.30),
        drop(1.0, 4.0, 0.12),
    ]
}

/// Lift for floating surfaces: bars, popovers, dialogs, cards.
pub fn float() -> Vec<BoxShadow> {
    vec![
        inset(1.0, 0.0, 0xffffff, 0.05),
        drop(1.0, 2.0, 0.22),
        drop(12.0, 32.0, 0.28),
    ]
}

/// Inner shadow for wells and tracks.
pub fn well() -> Vec<BoxShadow> {
    vec![inset(1.0, 1.5, 0x000000, 0.35)]
}

fn gradient(base: u32) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(c(mix(base, 0xffffff, 0.03)), 0.),
        linear_color_stop(c(mix(base, 0x000000, 0.03)), 1.),
    )
}

pub trait Elevation: Styled + Sized {
    /// A raised neutral control (buttons, selected segments, chips).
    fn raised(self) -> Self {
        self.raised_on(super::STACK)
    }

    /// A raised control with base colour `base`, e.g. the accent or danger fill.
    fn raised_on(self, base: u32) -> Self {
        self.bg(gradient(base))
            .border_1()
            .border_color(ca(0xffffff0f))
            .shadow(lift())
    }

    /// Recessed surface: slider tracks, segmented backgrounds, input wells.
    fn sunken(self) -> Self {
        self.bg(c(0x0f0f0f))
            .border_1()
            .border_color(ca(0xffffff08))
            .shadow(well())
    }

    /// Floating surface: bars, menus, dialogs, cards.
    fn floating(self, base: u32) -> Self {
        self.bg(gradient(base))
            .border_1()
            .border_color(ca(0xffffff12))
            .shadow(float())
    }
}

impl<T: Styled> Elevation for T {}

/// Hover fill for a raised control of base colour `base`.
pub fn hover_bg(base: u32) -> Background {
    gradient(mix(base, 0xffffff, 0.06))
}
