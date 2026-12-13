//! Shared look: type, shapes and the surface model every control uses.
//!
//! Cue is a black box theatre. The window is the house: a vibrant frame (the desktop shows
//! through it, see `frame`). Work happens on the stage, an inset sheet a step darker than the
//! frame (see `Elevation::staged`). Things you press are lit from above:
//! - **Controls** (`raised`, `raised_on`): rounded rectangles with a soft top-lit gradient, a
//!   bright lip along the top edge, a crisp rim and a short shadow, so they sit up off the page.
//! - **Wells** (`sunken`): the trough under a segmented control, a slider or a field, pressed a
//!   step into its surface with a faint inner shade along the top.
//! - **Plates** (`floating`, `overlaid`): only things that really float over other things
//!   (menus, popovers, dialogs, windows over other apps) get a hairline and one soft shadow.
//! - **Sheets** (`grouped`): in-page groups (settings lists, inspector cards), a flat step up.

use super::{c, ca};
use gpui_kit::*;

/// UI text: Figtree, a clear geometric grotesk, bundled with the app (see `install_fonts`).
pub const SANS: &str = "Figtree";
/// Display: Instrument Serif, for page titles and the few big moments. Never below 22pt.
pub const SERIF: &str = "Instrument Serif";
/// Numbers and readouts: DM Mono, so timecodes and sizes never jitter.
pub const MONO: &str = "DM Mono";

// Type scale. Every UI text size comes from here; pick by role, not by eye.
/// Ruler ticks, badges inside timeline clips.
pub const T_MICRO: f32 = 10.5;
/// Secondary text: hints, values, captions, track labels.
pub const T_SMALL: f32 = 11.5;
/// Controls: inspector rows, menu items, fields.
pub const T_BODY: f32 = 13.0;
/// Buttons, window and section titles.
pub const T_LABEL: f32 = 13.5;
/// Dialog and sheet titles.
pub const T_TITLE: f32 = 17.0;
/// Page titles, set in the serif.
pub const T_DISPLAY: f32 = 34.0;

// Shapes. Soft rectangles throughout, no capsules: radii grow with the size of the thing.
/// Controls: buttons, fields, segments, rows.
pub const R_CONTROL: f32 = 9.0;
/// Pictures and tiles: thumbnails, wallpapers, swatches.
pub const R_TILE: f32 = 10.0;
/// Plates: cards, popovers, menus.
pub const R_PLATE: f32 = 14.0;
/// Sheets, dialogs and the stage.
pub const R_SHEET: f32 = 18.0;

/// Bundled faces, registered at startup so Cue never depends on installed fonts.
const FONT_FILES: &[&str] = &[
    "Figtree-Regular.ttf",
    "Figtree-Medium.ttf",
    "Figtree-SemiBold.ttf",
    "Figtree-Bold.ttf",
    "InstrumentSerif-Regular.ttf",
    "InstrumentSerif-Italic.ttf",
    "DMMono-Regular.ttf",
    "DMMono-Medium.ttf",
    // Content faces, not UI: the renderer paints captions, text and keystrokes in Geist, and
    // the editor previews them in the same faces.
    "Geist-Regular.ttf",
    "Geist-Medium.ttf",
    "Geist-SemiBold.ttf",
    "Geist-Bold.ttf",
    "GeistMono-Regular.ttf",
    "GeistMono-Medium.ttf",
    "GeistMono-SemiBold.ttf",
];

/// Load the bundled fonts and make Figtree the default for kit components.
pub fn install_fonts(cx: &mut App) {
    let dir = crate::resources::Resources::dir().join("fonts");
    let fonts: Vec<std::borrow::Cow<'static, [u8]>> = FONT_FILES
        .iter()
        .filter_map(|f| std::fs::read(dir.join(f)).ok())
        .map(std::borrow::Cow::Owned)
        .collect();
    if fonts.len() < FONT_FILES.len() {
        eprintln!(
            "Some of Cue's faces are missing from {}; text falls back to the system font.",
            dir.display()
        );
    }
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("Could not load Cue's fonts: {e}. Text falls back to the system font.");
    }
    let theme = gpui_kit::component::theme::Theme::global_mut(cx);
    theme.font_family = SANS.into();
    theme.mono_font_family = MONO.into();
}

fn drop(y: f32, blur: f32, alpha: f32) -> BoxShadow {
    let mut color: Hsla = rgb(0x000000).into();
    color.a = alpha;
    BoxShadow {
        color,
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

/// The one tight shadow small things use to sit on a surface: knobs, swatches, the selected
/// segment in light mode.
pub fn contact() -> BoxShadow {
    drop(1.0, 3.0, if super::theme::is_light() { 0.14 } else { 0.4 })
}

/// What a control casts: a close contact shadow and a short soft one under it.
pub fn lift() -> Vec<BoxShadow> {
    paper(vec![drop(1.0, 1.0, 0.35), drop(2.0, 5.0, 0.22)])
}

/// The lit lip along a control's top edge, and a faint shade along its bottom: what makes a
/// fill read as a rounded, glossy key. Inset, so it paints over the fill.
pub fn sheen(strength: f32) -> Vec<BoxShadow> {
    let light = super::theme::is_light();
    let lip = if light { 0.9 } else { 0.16 } * strength;
    vec![
        BoxShadow {
            color: super::raw(0xffffff).opacity(lip),
            offset: point(px(0.), px(1.)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: true,
        },
        BoxShadow {
            color: super::raw(0x000000).opacity(if light { 0.05 } else { 0.18 } * strength),
            offset: point(px(0.), px(-1.)),
            blur_radius: px(1.),
            spread_radius: px(0.),
            inset: true,
        },
    ]
}

/// A lit face of `base`: a touch brighter at the top, a touch deeper at the bottom.
pub fn gloss(base: u32) -> Background {
    let face = super::theme::map(base);
    linear_gradient(
        180.,
        linear_color_stop(super::raw(mix(face, 0xffffff, 0.12)), 0.),
        linear_color_stop(super::raw(mix(face, 0x000000, 0.06)), 1.),
    )
}

/// The rim of a lit face of `base`: its own colour, deepened, so coloured keys hold their edge.
pub fn rim(base: u32) -> Hsla {
    let face = super::theme::map(base);
    let (r, g, b) = ((face >> 16) & 0xff, (face >> 8) & 0xff, face & 0xff);
    if r.max(g).max(b) - r.min(g).min(b) > 24 {
        super::raw(mix(face, 0x000000, 0.22))
    } else {
        edge(0x12, 0x1c)
    }
}

/// The window's own fill: the frame, translucent so the desktop's vibrancy shows through (the
/// window is opened with `WindowBackgroundAppearance::Blurred`).
pub fn frame() -> Hsla {
    super::c(super::BASE).opacity(if super::theme::is_light() { 0.78 } else { 0.82 })
}

/// A picture resting on the page: a hairline so its edge holds on any backdrop, nothing else.
pub fn rest() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: edge(0x10, 0x14),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: false,
    }]
}

/// A plate over the page: one wide, soft shadow and a close one to seat it.
pub fn float() -> Vec<BoxShadow> {
    paper(vec![drop(1.0, 2.0, 0.28), drop(18.0, 40.0, 0.42)])
}

/// A plate in its own transparent window (capture bar, HUD, camera bubble, toast). The window
/// clips whatever falls past its padding, and a clipped shadow reads as a dark box behind the
/// plate, so this one stays within ~12pt of the edge.
pub fn overlay() -> Vec<BoxShadow> {
    paper(vec![drop(1.0, 2.0, 0.3), drop(5.0, 12.0, 0.26)])
}

/// A surface's fill: flat. Kept as a function so every surface still goes through the theme.
pub fn gradient(base: u32) -> Background {
    c(base).into()
}

/// An outline: translucent white on ink, translucent black on paper.
pub fn edge(dark: u8, light: u8) -> Hsla {
    if super::theme::is_light() {
        super::raw(0x000000).opacity(light as f32 / 255.0)
    } else {
        ca(0xffffff00 | dark as u32)
    }
}

/// Shadows on paper read far heavier than on ink: soften them, the wide ones most.
pub fn paper(mut shadows: Vec<BoxShadow>) -> Vec<BoxShadow> {
    if super::theme::is_light() {
        for s in &mut shadows {
            let k = if s.blur_radius > px(24.) { 0.32 } else { 0.5 };
            s.color.a *= k;
        }
    }
    shadows
}

pub trait Elevation: Styled + Sized {
    /// A neutral control (buttons, chips).
    fn raised(self) -> Self {
        self.raised_on(super::STACK)
    }

    /// A lit key of colour `base`, e.g. the accent or danger fill: gradient, lip, rim, shadow.
    fn raised_on(self, base: u32) -> Self {
        let mut shadows = lift();
        shadows.extend(sheen(1.0));
        self.bg(gloss(base))
            .border_1()
            .border_color(rim(base))
            .shadow(shadows)
    }

    /// Pressed a step into its surface: segmented troughs, slider tracks, fields.
    fn sunken(self) -> Self {
        let light = super::theme::is_light();
        self.bg(c(super::theme::WELL)).shadow(vec![
            BoxShadow {
                color: super::raw(0x000000).opacity(if light { 0.07 } else { 0.35 }),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: true,
            },
            // A catch-light along the bottom lip, where the well meets the surface.
            BoxShadow {
                color: super::raw(0xffffff).opacity(if light { 0.7 } else { 0.05 }),
                offset: point(px(0.), px(-1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
        ])
    }

    /// A plate that floats: menus, popovers, dialogs.
    fn floating(self, base: u32) -> Self {
        self.bg(c(base))
            .border_1()
            .border_color(edge(0x14, 0x10))
            .shadow(float())
    }

    /// An in-page group (settings lists, inspector cards): a flat step up from its surface.
    fn grouped(self) -> Self {
        self.bg(c(super::PANEL))
    }

    /// The stage: the inset sheet where the work sits, a step darker than the frame.
    fn staged(self) -> Self {
        self.bg(c(super::STAGE))
    }

    /// A plate that is a window of its own over other apps (see `overlay`).
    fn overlaid(self, base: u32) -> Self {
        self.bg(c(base))
            .border_1()
            .border_color(edge(0x16, 0x12))
            .shadow(overlay())
    }
}

impl<T: Styled> Elevation for T {}
