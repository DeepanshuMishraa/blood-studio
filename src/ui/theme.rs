//! Light / dark / system appearance.
//!
//! The UI is authored in one dark zinc palette, and every UI colour goes through `c()` / `ca()`.
//! In light mode those map neutral greys: dark surfaces become light surfaces with their layer
//! order kept (raised stays lighter than the base), and light text becomes dark text. Accents,
//! reds and other chromatic colours pass through unchanged, as do pure white and black (icons on
//! accent fills, scrims). User content colours (swatches, picked colours) use `raw()` instead.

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
const SURFACE_MAX: u32 = 0x60;

/// Map an opaque 0xRRGGBB for the current mode.
pub fn map(hex: u32) -> u32 {
    if !is_light() || hex == 0xffffff || hex == 0x000000 {
        return hex;
    }
    let (r, g, b) = channels(hex);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    if hi - lo > 24 {
        return hex; // chromatic: accents, reds, greens
    }
    let shift = |v: u32| -> u32 {
        if hi < SURFACE_MAX {
            // Surfaces: darker-in-dark stays darker-in-light, all in a soft light band.
            0xe4 + v * (0xff - 0xe4) / SURFACE_MAX
        } else {
            255 - v
        }
    };
    (shift(r) << 16) | (shift(g) << 8) | shift(b)
}

/// Map a 0xRRGGBBAA for the current mode. Translucent white (hairlines, hovers) becomes
/// translucent black; black scrims and shadows stay black.
pub fn map_rgba(hex: u32) -> u32 {
    if !is_light() {
        return hex;
    }
    let (rgb, a) = (hex >> 8, hex & 0xff);
    if rgb == 0xffffff && a < 0xc0 {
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
        let (base, panel, stack) = (map(0x18181b), map(0x27272a), map(0x3f3f46));
        // Surfaces turn light and keep their layer order (raised stays lighter).
        assert!(lum(base) > 3 * 0xd0, "{base:06x}");
        assert!(lum(base) < lum(panel) && lum(panel) < lum(stack));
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
        assert_eq!(map(0x18181b), 0x18181b);
        assert_eq!(map_rgba(0xffffff14), 0xffffff14);
    }
}
