//! Shared look and small widgets. One neutral, monochrome palette: ink on graphite in dark mode,
//! ink on paper in light mode (see `theme`). Colour is reserved for content and timeline clips.

pub mod params;

pub use motion::{Hover, glide, list_pill, reveal, segment_pill, veil};
pub use style::{Elevation, MONO, SANS, T_BODY, T_HEADING, T_LABEL, T_MICRO, T_SMALL, T_TITLE};

use gpui_kit::*;

pub const BASE: u32 = 0x141414; // window
pub const PANEL: u32 = 0x1c1c1c; // inspector, rail, cards
pub const STACK: u32 = 0x2a2a2a; // raised control fill
pub const STACK_HOVER: u32 = 0x333333;
pub const BORDER: u32 = 0x262626;
/// Dividers and outlines: translucent, so they read on any surface in both modes.
pub const HAIRLINE: u32 = 0xffffff14;
pub const TEXT: u32 = 0xededed;
pub const MUTED: u32 = 0x9b9b9b;
pub const FAINT: u32 = 0x6b6b6b;
/// Selection and primary actions: ink (near-white on dark, near-black on light).
pub const ACCENT: u32 = 0xededed;
/// Fill behind a selected card or option (ACCENT draws its outline).
pub const ACCENT_DIM: u32 = 0x262626;
/// Text/icon on an ACCENT fill.
pub const ON_ACCENT: u32 = 0x141414;
pub const DANGER: u32 = 0xef4444;
pub const GREEN: u32 = 0x22c55e;
pub const ORANGE: u32 = 0xf59e0b;
pub const PURPLE: u32 = 0xa21caf;

/// Timeline transport and tool selection, the playhead and the primary (Done) button.
pub const BLUE: u32 = 0x2f8cf6;

/// Timeline clip fills (content colours, same in both themes).
pub const CLIP_TEXT: u32 = 0x8467e0;
pub const CLIP_CAMERA: u32 = 0x3a9a6c;

/// Fill for a timeline clip of tone `base`: a whisper of vertical light, no rainbow sweep.
pub fn clip_fill(base: u32) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(raw(style::mix(base, 0xffffff, 0.08)), 0.),
        linear_color_stop(raw(base), 1.),
    )
}

/// Left-to-right sweeps for the big effects and video bars.
pub const SWEEP_ZOOM: (u32, u32) = (0xe8792c, 0xf8b934);
pub const SWEEP_VIDEO: (u32, u32) = (0x3a7cf2, 0x5d9ff8);

/// Fill for the big effects and video bars: `from` on the left to `to` on the right.
pub fn clip_sweep((from, to): (u32, u32)) -> Background {
    linear_gradient(
        90.,
        linear_color_stop(raw(from), 0.),
        linear_color_stop(raw(to), 1.),
    )
}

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
    const R: f32 = 8.0;
    // Wide enough at 0% that the grip still has a pill around it.
    const MIN_FILL: f32 = 20.0;
    let frac = frac.clamp(0.0, 1.0);
    let fill = if active { 0x3a3a3a } else { 0x303030 };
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
                        .bg(c(if active { TEXT } else { MUTED })),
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
                .text_size(px(T_BODY))
                .child(div().text_color(c(MUTED)).child(label))
                .child(
                    div()
                        .font_family(MONO)
                        .text_size(px(T_SMALL))
                        .text_color(c(TEXT))
                        .child(value),
                ),
        )
}

/// Icon from the bundled `assets/icons` set (custom rounded-fill pack for every name the UI uses), e.g. `icon("scissors", 16.0, TEXT)`.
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
pub mod motion;
pub mod movement;
pub mod native;
pub mod overlays;
pub mod picker;
pub mod preview_card;
pub mod settings;
pub mod style;
pub mod theme;
pub mod timeline;
pub mod toast;
pub mod tools;
pub mod view;
