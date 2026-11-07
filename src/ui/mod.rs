//! Shared look and small widgets. Colours follow the reference app's dark zinc palette.

pub mod params;

pub use style::{Elevation, MONO, SANS};

use gpui_kit::*;

pub const BASE: u32 = 0x18181b; // zinc.900, editor base
pub const PANEL: u32 = 0x27272a; // zinc.800, inspector card
pub const STACK: u32 = 0x3f3f46; // zinc.700, field fill
pub const STACK_HOVER: u32 = 0x4a4a52;
pub const BORDER: u32 = 0x2f2f33;
pub const TEXT: u32 = 0xfafafa;
pub const MUTED: u32 = 0xa1a1aa;
pub const FAINT: u32 = 0x71717a;
pub const ACCENT: u32 = 0x00a6f4; // sky.500, text & icon/primary
pub const ACCENT_DIM: u32 = 0x052f4a; // sky.950, active modifier base
/// Text/icon on an ACCENT fill.
pub const ON_ACCENT: u32 = 0xfafafa;
pub const DANGER: u32 = 0xef4444;
pub const GREEN: u32 = 0x22c55e;
pub const ORANGE: u32 = 0xf59e0b;
pub const PURPLE: u32 = 0xa21caf;
pub const BLUE_CLIP: u32 = 0x1e7bf0;

/// UI colour from 0xRRGGBB, adapted to the current theme.
pub fn c(hex: u32) -> Hsla {
    rgb(theme::map(hex)).into()
}

/// UI colour with alpha from 0xRRGGBBAA, adapted to the current theme.
pub fn ca(hex: u32) -> Hsla {
    rgba(theme::map_rgba(hex)).into()
}

/// Content colour (a user's picked colour, a swatch): shown as is in every theme.
pub fn raw(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Inspector slider: a recessed track, a raised fill pill running from the left edge to the
/// value, and a short grip just inside the fill's end. Label left, value right (Geist Mono).
/// Interaction is wired by the caller.
pub fn slider_body(frac: f32, active: bool, label: SharedString, value: SharedString) -> Div {
    const H: f32 = 30.0;
    const R: f32 = 10.0;
    // Wide enough at 0% that the grip still has a pill around it.
    const MIN_FILL: f32 = 20.0;
    let frac = frac.clamp(0.0, 1.0);
    let fill = if active { 0x5c5c66 } else { 0x4b4b53 };
    div()
        .relative()
        .h(px(H))
        .w_full()
        .rounded(px(R))
        .sunken()
        .cursor_ew_resize()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(relative(frac))
                .min_w(px(MIN_FILL))
                .rounded(px(R))
                .raised_on(fill)
                .child(
                    div()
                        .absolute()
                        .right(px(8.))
                        .top(px(if active { 7. } else { 8.5 }))
                        .bottom(px(if active { 7. } else { 8.5 }))
                        .w(px(3.))
                        .rounded_full()
                        .bg(c(if active { 0xffffff } else { 0xd4d4d8 }))
                        .shadow(style::lift()),
                ),
        )
        .child(
            div()
                .absolute()
                .size_full()
                .pl(px(24.))
                .pr(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(11.))
                .child(div().text_color(c(0x9a9aa3)).child(label))
                .child(
                    div()
                        .font_family(MONO)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(TEXT))
                        .child(value),
                ),
        )
}

/// Lucide icon from the bundled asset set, e.g. `icon("scissors", 16.0, TEXT)`.
pub fn icon(name: &str, size: f32, color: u32) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(size))
        .flex_none()
        .text_color(c(color))
}
pub mod camera_bubble;
pub mod capture_bar;
pub mod editor;
pub mod haptic;
pub mod inspector;
pub mod library;
pub mod native;
pub mod overlays;
pub mod preview_card;
pub mod settings;
pub mod style;
pub mod theme;
pub mod timeline;
pub mod toast;
pub mod tools;
pub mod view;
