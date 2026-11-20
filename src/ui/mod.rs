//! Cue's look: "Ember on graphite". Warm, low-chroma neutrals (graphite in dark mode, paper in
//! light mode, see `theme`) carry the interface; one signal colour, ember, marks the things that
//! matter right now: what is selected, what is recording, the primary action, the playhead.
//! Controls float over the stage as raised plates (see `style`); dithering is kept to small
//! accents (see `dither`), never laid over content or whole surfaces.

pub mod params;

pub use motion::{Hover, glide, list_pill, reveal, segment_pill, veil};
pub use style::{
    Elevation, MONO, R_CONTROL, R_PLATE, R_SHEET, SANS, T_BODY, T_HEADING, T_LABEL, T_MICRO,
    T_SMALL, T_TITLE,
};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

// Neutrals are authored as greys; `theme::map` warms them for the active mode.
pub const BASE: u32 = 0x121212; // the desk: window background
pub const PANEL: u32 = 0x1b1b1b; // plates: inspector, dock, cards
pub const STACK: u32 = 0x2b2b2b; // keycaps: raised control fill
pub const STACK_HOVER: u32 = 0x353535;
pub const BORDER: u32 = 0x252525;
/// Dividers and outlines: translucent, so they read on any surface in both modes.
pub const HAIRLINE: u32 = 0xffffff12;
pub const TEXT: u32 = 0xeeeeee;
pub const MUTED: u32 = 0x9a9a9a;
pub const FAINT: u32 = 0x666666;

/// The signal colour, ember: selection, recording, the primary action and the playhead.
pub const SIGNAL: u32 = 0xff7a3d;
/// Ember's deeper end, for ramps.
pub const SIGNAL_LO: u32 = 0xd8521f;
/// Selection outlines and primary fills.
pub const ACCENT: u32 = SIGNAL;
/// Fill behind a selected card or option (ACCENT draws its outline).
pub const ACCENT_DIM: u32 = 0x2a211b;
/// Text/icon on an ACCENT fill.
pub const ON_ACCENT: u32 = 0x1f0f05;
pub const DANGER: u32 = 0xf2555a;
pub const GREEN: u32 = 0x4cc38a;
pub const ORANGE: u32 = 0xf5b83d;

/// Timeline clip fills (content colours, same in both themes).
pub const CLIP_TEXT: u32 = 0x8b7cf6;
pub const CLIP_CAMERA: u32 = 0x3fa07a;

/// Fill for a timeline clip of tone `base`: lit from above, like a lacquered tab.
pub fn clip_fill(base: u32) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(raw(style::mix(base, 0xffffff, 0.14)), 0.),
        linear_color_stop(raw(style::mix(base, 0x000000, 0.06)), 1.),
    )
}

/// Ramps for the big effects and video bars, `from` on the left to `to` on the right.
pub const SWEEP_ZOOM: (u32, u32) = (SIGNAL_LO, SIGNAL);
pub const SWEEP_VIDEO: (u32, u32) = (0x4b5fd8, 0x6a7ef0);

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

/// Inspector slider: a well whose filled part is dithered ink, sparse at the left and dense at
/// the value, so the amount reads as weight rather than a bar. A thin rule marks the value; it
/// turns ember while you drag. Label left, value right (Geist Mono). The caller wires input.
pub fn slider_body(frac: f32, active: bool, label: SharedString, value: SharedString) -> Div {
    const H: f32 = 30.0;
    let frac = frac.clamp(0.0, 1.0);
    let ink = if active { 0xffffff5c } else { 0xffffff3a };
    div()
        .relative()
        .h(px(H))
        .w_full()
        .rounded(px(R_CONTROL - 1.))
        .sunken()
        .cursor_ew_resize()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(relative(frac))
                .child(
                    dither::ramp(dither_core::Direction::Right, 0.04, 0.62, ca(ink))
                        .cell(2.)
                        .radius(R_CONTROL - 2.),
                )
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .top(px(if active { 4. } else { 7. }))
                        .bottom(px(if active { 4. } else { 7. }))
                        .w(px(2.))
                        .rounded_full()
                        .bg(c(if active { SIGNAL } else { TEXT })),
                ),
        )
        .child(
            div()
                .absolute()
                .size_full()
                .pl(px(12.))
                .pr(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(T_BODY))
                .child(
                    div()
                        .text_color(c(if active { TEXT } else { MUTED }))
                        .child(label),
                )
                .child(
                    div()
                        .font_family(MONO)
                        .text_size(px(T_SMALL))
                        .text_color(c(if active { SIGNAL } else { TEXT }))
                        .child(value),
                ),
        )
}

/// Cue's switch: a well holding a keycap that slides across. When on, the well fills with
/// dithered ember and the keycap's LED lights. Visual only: the caller handles clicks.
pub fn switch(id: &'static str, on: bool) -> Div {
    const W: f32 = 36.0;
    const H: f32 = 20.0;
    const K: f32 = 16.0;
    div()
        .relative()
        .flex_none()
        .w(px(W))
        .h(px(H))
        .rounded_full()
        .sunken()
        .when(on, |d| {
            d.child(
                div()
                    .absolute()
                    .size_full()
                    .child(
                        dither::ramp(dither_core::Direction::Right, 0.15, 0.85, c(SIGNAL))
                            .cell(1.5)
                            .radius(H / 2.),
                    )
                    .with_animation(
                        SharedString::from(format!("{id}-fill")),
                        Animation::new(std::time::Duration::from_millis(200))
                            .with_easing(ease_out_quint()),
                        |d, t| d.opacity(t),
                    ),
            )
        })
        .child(glide(
            SharedString::from(format!("{id}-thumb")),
            if on { W - K - 4. } else { 0. },
            0.,
            div()
                .absolute()
                .top(px(1.))
                .left(px(1.))
                .size(px(K))
                .rounded_full()
                .raised()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px(4.))
                        .rounded_full()
                        .bg(c(if on { SIGNAL } else { FAINT })),
                ),
        ))
}

/// A switch with a label: the whole row toggles. `on_toggle` gets the new value.
pub fn switch_row(
    id: &'static str,
    label: impl Into<SharedString>,
    on: bool,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(32.))
        .px(px(2.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .cursor_pointer()
        .child(
            div()
                .text_size(px(T_BODY))
                .text_color(c(if on { TEXT } else { MUTED }))
                .child(label.into()),
        )
        .child(switch(id, on))
        .on_click(move |_, window, cx| {
            haptic::play(if on {
                haptic::Haptic::Tick
            } else {
                haptic::Haptic::Tap
            });
            on_toggle(!on, window, cx)
        })
}

/// Section heading: small, quiet, with a short rule after it, so groups read without boxes.
pub fn eyebrow(text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(T_SMALL))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(FAINT))
                .child(text.into()),
        )
        .child(div().flex_1().h(px(1.)).bg(ca(HAIRLINE)))
}

/// Keyboard keycap glyph (⌘, ⇧, A): a tiny raised key.
pub fn keycap(glyph: impl Into<SharedString>) -> Div {
    div()
        .min_w(px(20.))
        .h(px(20.))
        .px(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .raised()
        .font_family(MONO)
        .text_size(px(T_SMALL))
        .text_color(c(TEXT))
        .child(glyph.into())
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
pub mod dither;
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
pub mod stage;
pub mod style;
pub mod theme;
pub mod timeline;
pub mod toast;
pub mod tools;
pub mod view;
