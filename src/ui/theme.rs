//! Light / dark / system appearance.
//!
//! The UI is authored in one dark palette of plain greys, and every UI colour goes through `c()` /
//! `ca()`. Neutrals are true neutrals in both modes: ink in dark mode, white in light mode. In
//! light mode surfaces are remapped to a white stack (desk, white plates, wells a breath below)
//! and light text becomes ink. Chromatic colours pass through unchanged, as do pure white and
//! black (icons on coloured fills, scrims). User content colours use `raw()` instead.

use crate::settings::{AppSettings, ThemePref};
use gpui_kit::*;
use std::sync::atomic::{AtomicU8, Ordering};

const UNSET: u8 = 0;
const DARK: u8 = 1;
const LIGHT: u8 = 2;

static MODE: AtomicU8 = AtomicU8::new(UNSET);

pub fn is_light() -> bool {
    MODE.load(Ordering::Relaxed) == LIGHT
}

fn channels(hex: u32) -> (u32, u32, u32) {
    ((hex >> 16) & 0xff, (hex >> 8) & 0xff, hex & 0xff)
}

/// Below this a neutral is a surface; at or above it, text or an icon.
const SURFACE_MAX: u32 = 0x50;

/// Light-mode value for a dark-mode surface grey `v` (< SURFACE_MAX). Piecewise linear through
/// wells (darkest) -> desk -> plates (white) -> keycaps (white, then greying on hover).
fn light_surface(v: u32) -> u32 {
    const STOPS: [(u32, u32); 6] = [
        (0x00, 0xe2),
        (0x10, 0xe8),
        (0x14, 0xf0),
        (0x1c, 0xfd),
        (0x2a, 0xff),
        (0x50, 0xe6),
    ];
    for w in STOPS.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if v <= x1 {
            let t = (v.saturating_sub(x0)) as f32 / (x1 - x0) as f32;
            return (y0 as f32 + (y1 as f32 - y0 as f32) * t).round() as u32;
        }
    }
    0xf0
}

/// A neutral grey of lightness `v`.
fn grey(v: u32) -> u32 {
    (v << 16) | (v << 8) | v
}

/// One of Cue's two palettes, token by token. Dark is the palette the UI is authored in; light is
/// designed to match it role for role, not just inverted. Colours the UI uses that aren't tokens
/// (one-off greys) still map through the neutral ramp below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// Window background.
    pub desk: u32,
    /// Floating plates: inspector, deck, menus, cards.
    pub plate: u32,
    /// Raised keycaps, and their hover.
    pub key: u32,
    pub key_hover: u32,
    /// Sunken wells: tracks, inputs, segmented backgrounds.
    pub well: u32,
    pub text: u32,
    pub muted: u32,
    pub faint: u32,
    /// The signal colour (selection, recording, the primary action, the playhead).
    pub signal: u32,
    pub signal_lo: u32,
    /// Fill behind a selected option.
    pub signal_dim: u32,
    pub on_signal: u32,
    pub danger: u32,
    pub green: u32,
    pub orange: u32,
}

/// Gloss: the authored palette.
pub const DARK_PALETTE: Palette = Palette {
    desk: super::BASE,
    plate: super::PANEL,
    key: super::STACK,
    key_hover: super::STACK_HOVER,
    well: WELL,
    text: super::TEXT,
    muted: super::MUTED,
    faint: super::FAINT,
    signal: super::SIGNAL,
    signal_lo: super::SIGNAL_LO,
    signal_dim: super::ACCENT_DIM,
    on_signal: super::ON_ACCENT,
    danger: super::DANGER,
    green: super::GREEN,
    orange: super::ORANGE,
};

/// White and cobalt: one family of neutral whites. Plates and controls are pure white; the desk
/// and wells sit a breath below it. Light mode carries the blue a shade deeper, so a thin
/// playhead or outline still holds on white.
pub const LIGHT_PALETTE: Palette = Palette {
    desk: 0xf7f7f7,
    plate: 0xffffff,
    key: 0xffffff,
    key_hover: 0xf2f2f2,
    well: 0xefefef,
    text: 0x111111,
    muted: 0x6a6a6a,
    faint: 0xa3a3a3,
    signal: 0x2563eb,
    signal_lo: 0x1d4fc4,
    signal_dim: 0xe6efff,
    on_signal: 0xffffff,
    danger: 0xe0393f,
    green: 0x1f8f58,
    orange: 0xc9821a,
};

/// The well colour wells are authored in (see `style::Elevation::sunken`).
pub const WELL: u32 = 0x0a0a0a;

/// The light-mode colour of a dark-palette token, if `hex` is one.
fn light_token(hex: u32) -> Option<u32> {
    let (d, l) = (DARK_PALETTE, LIGHT_PALETTE);
    [
        (d.desk, l.desk),
        (d.plate, l.plate),
        (d.key, l.key),
        (d.key_hover, l.key_hover),
        (d.well, l.well),
        (d.text, l.text),
        (d.muted, l.muted),
        (d.faint, l.faint),
        (d.signal, l.signal),
        (d.signal_lo, l.signal_lo),
        (d.signal_dim, l.signal_dim),
        (d.on_signal, l.on_signal),
        (d.danger, l.danger),
        (d.green, l.green),
        (d.orange, l.orange),
    ]
    .into_iter()
    .find_map(|(dark, light)| (dark == hex).then_some(light))
}

/// Map an opaque 0xRRGGBB for the current mode.
pub fn map(hex: u32) -> u32 {
    if hex == 0xffffff || hex == 0x000000 {
        return hex;
    }
    if is_light()
        && let Some(t) = light_token(hex)
    {
        return t;
    }
    let (r, g, b) = channels(hex);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    if hi - lo > 24 {
        return hex; // chromatic: blue, reds, greens, clip colours
    }
    let v = (r + g + b) / 3;
    grey(if !is_light() {
        v
    } else if v < SURFACE_MAX {
        light_surface(v)
    } else {
        // Text and icons: ink, keeping the dark-mode contrast order.
        (255 - v + 0x12).min(0xff)
    })
}

/// Map a 0xRRGGBBAA for the current mode. Translucent white (hairlines, hovers) becomes
/// translucent ink; black scrims and shadows stay black.
pub fn map_rgba(hex: u32) -> u32 {
    let (rgb, a) = (hex >> 8, hex & 0xff);
    if is_light() && rgb == 0xffffff && a < 0xc0 {
        return (0x111111 << 8) | a; // neutral ink, matching the light palette
    }
    (map(rgb) << 8) | a
}

/// The mode the app should show for `pref`, resolving System from macOS.
fn resolve(pref: ThemePref, cx: &App) -> u8 {
    match pref {
        ThemePref::Dark => DARK,
        ThemePref::Light => LIGHT,
        ThemePref::System => match cx.window_appearance() {
            WindowAppearance::Light | WindowAppearance::VibrantLight => LIGHT,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => DARK,
        },
    }
}

/// The preference last handed to AppKit, as `pref_code`; UNSET before the first sync.
static APPLIED_PREF: AtomicU8 = AtomicU8::new(UNSET);

fn pref_code(pref: ThemePref) -> u8 {
    match pref {
        ThemePref::System => 3,
        ThemePref::Light => LIGHT,
        ThemePref::Dark => DARK,
    }
}

/// GPUI delivers the initial appearance on open and later system changes.
pub fn watch(window: &Window) {
    window.observe_window_appearance(|_, cx| sync(cx)).detach();
}

/// Apply the preferred theme if it changed (including macOS switching under System).
pub fn sync(cx: &mut App) {
    let pref = cx
        .try_global::<AppSettings>()
        .map(|s| s.settings.theme)
        .unwrap_or_default();
    // Hand the preference to AppKit first, whether or not the visible mode changes. Under Light
    // or Dark the app's appearance is pinned; System must unpin it, or macOS switching later
    // never reaches us (Dark -> System on a dark Mac changes no mode, yet must unpin).
    if APPLIED_PREF.swap(pref_code(pref), Ordering::Relaxed) != pref_code(pref) {
        super::native::set_app_appearance(pref);
    }
    let want = resolve(pref, cx);
    if MODE.swap(want, Ordering::Relaxed) == want {
        return;
    }
    let mode = if want == LIGHT {
        gpui_kit::component::theme::ThemeMode::Light
    } else {
        gpui_kit::component::theme::ThemeMode::Dark
    };
    gpui_kit::component::theme::Theme::change(mode, None, cx);
    // Theme::change rebuilds the kit theme; keep Cue's faces.
    let theme = gpui_kit::component::theme::Theme::global_mut(cx);
    theme.font_family = super::SANS.into();
    theme.mono_font_family = super::MONO.into();
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui exports its own `test` attribute.
    use super::{DARK, DARK_PALETTE, LIGHT, LIGHT_PALETTE, MODE, Palette, map, map_rgba};
    use std::sync::atomic::Ordering;

    fn lum(hex: u32) -> u32 {
        ((hex >> 16) & 0xff) + ((hex >> 8) & 0xff) + (hex & 0xff)
    }

    /// WCAG relative luminance.
    fn rel(hex: u32) -> f32 {
        let lin = |c: u32| {
            let c = c as f32 / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin((hex >> 16) & 0xff)
            + 0.7152 * lin((hex >> 8) & 0xff)
            + 0.0722 * lin(hex & 0xff)
    }

    fn contrast(a: u32, b: u32) -> f32 {
        let (x, y) = (rel(a), rel(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// A true neutral: no cast at all.
    fn is_neutral(hex: u32) -> bool {
        let (r, g, b) = ((hex >> 16) & 0xff, (hex >> 8) & 0xff, hex & 0xff);
        r == g && g == b
    }

    #[test]
    fn both_palettes_keep_text_and_signal_legible() {
        for (name, p) in [("dark", DARK_PALETTE), ("light", LIGHT_PALETTE)] {
            let Palette {
                desk,
                plate,
                text,
                muted,
                signal,
                on_signal,
                ..
            } = p;
            for bg in [desk, plate] {
                assert!(contrast(text, bg) >= 7.0, "{name}: text on {bg:06x}");
                assert!(contrast(muted, bg) >= 4.0, "{name}: muted on {bg:06x}");
                assert!(contrast(signal, bg) >= 2.8, "{name}: signal on {bg:06x}");
            }
            assert!(
                contrast(on_signal, signal) >= 2.8,
                "{name}: label on the signal fill"
            );
        }
    }

    #[test]
    fn light_mode_uses_the_light_palette_and_true_neutrals() {
        MODE.store(LIGHT, Ordering::Relaxed);
        // Every token lands on its designed light value.
        let (d, l) = (DARK_PALETTE, LIGHT_PALETTE);
        for (dark, light) in [
            (d.desk, l.desk),
            (d.plate, l.plate),
            (d.key, l.key),
            (d.well, l.well),
            (d.text, l.text),
            (d.signal, l.signal),
            (d.danger, l.danger),
        ] {
            assert_eq!(map(dark), light, "{dark:06x}");
        }
        // Surfaces turn white: plates are whiter than the desk, wells darker; no cast.
        assert!(lum(l.desk) > 3 * 0xd0);
        assert!(lum(l.desk) < lum(l.plate) && lum(l.well) < lum(l.desk));
        for s in [l.desk, l.plate, l.key, l.well, l.text] {
            assert!(is_neutral(s), "{s:06x} is not neutral");
        }
        // Other greys still go through the ramp; reds and pure white/black pass through.
        assert!(lum(map(0xfafafa)) < 3 * 0x24);
        assert!(is_neutral(map(0x333333)));
        for hex in [0xef4444, 0xffffff, 0x000000] {
            assert_eq!(map(hex), hex);
        }
        // Translucent white hairlines become translucent ink; scrims stay.
        assert_eq!(map_rgba(0xffffff14) & 0xff, 0x14);
        assert!(lum(map_rgba(0xffffff14) >> 8) < 3 * 0x30);
        assert_eq!(map_rgba(0x000000a0), 0x000000a0);
        MODE.store(DARK, Ordering::Relaxed);
        // Dark mode is the authored palette: tokens and colours pass through, greys neutralise.
        assert_eq!(map(super::super::SIGNAL), super::super::SIGNAL);
        for hex in [0x18181b, 0x181818, 0xededed] {
            let m = map(hex);
            assert!(is_neutral(m), "{m:06x}");
            assert_eq!((m >> 8) & 0xff, lum(hex) / 3);
        }
        assert_eq!(map_rgba(0xffffff14), 0xffffff14);
    }
}
