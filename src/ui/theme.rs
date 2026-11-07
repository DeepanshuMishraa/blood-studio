//! Light / dark / system appearance.
//!
//! The UI is authored in one dark palette, and every UI colour goes through `c()` / `ca()`.
//! Neutral greys are de-tinted in both modes (older zinc literals carry a blue cast). In light
//! mode they are remapped: dark surfaces become a paper-white stack (window, white cards, grey
//! wells) and light text becomes ink. Chromatic colours pass through unchanged, as do pure white
//! and black (icons on coloured fills, scrims). User content colours use `raw()` instead.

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
/// wells (darkest) -> window -> cards (white) -> raised controls (white, then greying on hover).
fn light_surface(v: u32) -> u32 {
    const STOPS: [(u32, u32); 6] = [
        (0x00, 0xe4),
        (0x10, 0xe9),
        (0x14, 0xf2),
        (0x1c, 0xff),
        (0x2a, 0xfb),
        (0x50, 0xe8),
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

/// Map an opaque 0xRRGGBB for the current mode.
pub fn map(hex: u32) -> u32 {
    if hex == 0xffffff || hex == 0x000000 {
        return hex;
    }
    let (r, g, b) = channels(hex);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    if hi - lo > 24 {
        return hex; // chromatic: reds, greens, clip colours
    }
    // Pure grey with the same lightness: no blue cast.
    let v = (r + g + b) / 3;
    let out = if !is_light() {
        v
    } else if v < SURFACE_MAX {
        light_surface(v)
    } else {
        // Text and icons: ink, keeping the dark-mode contrast order.
        (255 - v + 0x14).min(0xff)
    };
    (out << 16) | (out << 8) | out
}

/// Map a 0xRRGGBBAA for the current mode. Translucent white (hairlines, hovers) becomes
/// translucent black; black scrims and shadows stay black.
pub fn map_rgba(hex: u32) -> u32 {
    let (rgb, a) = (hex >> 8, hex & 0xff);
    if is_light() && rgb == 0xffffff && a < 0xc0 {
        return a; // 0x000000AA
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

/// Apply the preferred theme if it changed (including macOS switching under System).
/// Cheap when nothing changed; called from the app's poll loop.
pub fn sync(cx: &mut App) {
    let pref = cx
        .try_global::<AppSettings>()
        .map(|s| s.settings.theme)
        .unwrap_or_default();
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
    // Theme::change rebuilds the kit theme; keep Geist.
    let theme = gpui_kit::component::theme::Theme::global_mut(cx);
    theme.font_family = super::SANS.into();
    theme.mono_font_family = super::MONO.into();
    super::native::set_app_appearance(pref);
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui exports its own `test` attribute.
    use super::{DARK, LIGHT, MODE, map, map_rgba};
    use std::sync::atomic::Ordering;

    fn lum(hex: u32) -> u32 {
        ((hex >> 16) & 0xff) + ((hex >> 8) & 0xff) + (hex & 0xff)
    }

    #[test]
    fn light_mode_maps_neutrals_and_keeps_colour() {
        MODE.store(LIGHT, Ordering::Relaxed);
        let (base, panel, stack) = (
            map(super::super::BASE),
            map(super::super::PANEL),
            map(super::super::STACK),
        );
        // Surfaces turn light: cards are whiter than the window; everything stays neutral.
        assert!(lum(base) > 3 * 0xd0, "{base:06x}");
        assert!(lum(base) < lum(panel) && lum(stack) > lum(base));
        for s in [base, panel, stack] {
            assert!(s >> 16 == s & 0xff, "{s:06x} is tinted");
        }
        // Light text turns dark.
        assert!(lum(map(0xfafafa)) < 3 * 0x20);
        // Accents, reds, pure white and black pass through.
        for hex in [0x00a6f4, 0xef4444, 0xffffff, 0x000000] {
            assert_eq!(map(hex), hex);
        }
        // Translucent white hairlines become translucent black; scrims stay.
        assert_eq!(map_rgba(0xffffff14), 0x00000014);
        assert_eq!(map_rgba(0x000000a0), 0x000000a0);
        MODE.store(DARK, Ordering::Relaxed);
        // Dark mode de-tints zinc to pure grey.
        assert_eq!(map(0x18181b), 0x191919); // mean of 0x18, 0x18, 0x1b
        assert_eq!(map_rgba(0xffffff14), 0xffffff14);
    }
}
