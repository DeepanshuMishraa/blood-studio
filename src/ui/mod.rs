//! Cue's look: "Gloss". True neutral inks carry the interface (near-black in dark mode, clean
//! white in light mode, see `theme`); one blue signal marks what matters right now: what is
//! selected, the primary action, the playhead. Surfaces are lit from above: controls are glossy
//! and sit proud of the page, plates float on layered shadows, wells sink in (see `style`).
//! Recording keeps its own red. Motion does the rest (see `motion`).

pub mod params;

pub use motion::{Hover, glide, list_pill, reveal, segment_pill, veil};
pub use style::{
    Elevation, MONO, R_CONTROL, R_PLATE, R_SHEET, SANS, T_BODY, T_LABEL, T_MICRO, T_SMALL, T_TITLE,
};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

// Neutrals are authored as greys; `theme::map` maps them for the active mode.
pub const BASE: u32 = 0x0d0d0d; // the desk: window background
pub const PANEL: u32 = 0x151515; // plates: inspector, menus, cards
pub const STACK: u32 = 0x1f1f1f; // control fill
pub const STACK_HOVER: u32 = 0x292929;
pub const BORDER: u32 = 0x1d1d1d;
/// Dividers and outlines: translucent, so they read on any surface in both modes.
pub const HAIRLINE: u32 = 0xffffff0f;
pub const TEXT: u32 = 0xf2f2f2;
pub const MUTED: u32 = 0x9c9c9c;
pub const FAINT: u32 = 0x5e5e5e;

/// The signal colour, a clear azure blue: selection, the primary action and the playhead.
pub const SIGNAL: u32 = 0x3b82f6;
/// The signal's deeper end, for ramps.
pub const SIGNAL_LO: u32 = 0x1d5fd6;
/// Selection outlines and primary fills.
pub const ACCENT: u32 = SIGNAL;
/// Fill behind a selected card or option (ACCENT draws its outline).
pub const ACCENT_DIM: u32 = 0x14233d;
/// Text/icon on an ACCENT fill.
pub const ON_ACCENT: u32 = 0xffffff;
pub const DANGER: u32 = 0xff5a5f;
pub const GREEN: u32 = 0x4cc38a;
pub const ORANGE: u32 = 0xf5b83d;

/// Timeline clip fills (content colours, same in both themes).
pub const CLIP_TEXT: u32 = 0x8b7cf6;
pub const CLIP_CAMERA: u32 = 0x3fa07a;
pub const CLIP_MUSIC: u32 = 0xc9658f;

/// Fill for a timeline clip of tone `base`: nearly flat, with the faintest lift at the top so
/// stacked clips still read as separate pieces.
pub fn clip_fill(base: u32) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(raw(style::mix(base, 0xffffff, 0.06)), 0.),
        linear_color_stop(raw(base), 1.),
    )
}

/// Ramps for the big effects and video bars, `from` on the left to `to` on the right.
pub const SWEEP_ZOOM: (u32, u32) = (SIGNAL_LO, 0x6aa3ff);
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

/// Inspector slider: the whole row is the track. The amount fills it as a soft wash of ink, a
/// thin rule marks the value, and while you drag the rule grows to full height and turns blue.
/// Label left, value right (Geist Mono). The caller wires input.
pub fn slider_body(frac: f32, active: bool, label: SharedString, value: SharedString) -> Div {
    const H: f32 = 30.0;
    let frac = frac.clamp(0.0, 1.0);
    let wash = if active { 0xffffff1c } else { 0xffffff12 };
    div()
        .relative()
        .h(px(H))
        .w_full()
        .rounded(px(R_CONTROL))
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
                .bg(ca(wash))
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .top(px(if active { 5. } else { 9. }))
                        .bottom(px(if active { 5. } else { 9. }))
                        .w(px(2.))
                        .rounded_full()
                        .bg(c(if active { SIGNAL } else { MUTED })),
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

/// Cue's switch: a track with a knob that glides across. Turning it on fades the track to blue. Visual only: the caller handles clicks.
pub fn switch(id: &'static str, on: bool) -> Div {
    const W: f32 = 34.0;
    const H: f32 = 20.0;
    const K: f32 = 16.0;
    div()
        .relative()
        .flex_none()
        .w(px(W))
        .h(px(H))
        .rounded_full()
        .bg(c(STACK_HOVER))
        .border_1()
        .border_color(ca(HAIRLINE))
        .when(on, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .bg(c(SIGNAL))
                    .with_animation(
                        SharedString::from(format!("{id}-fill")),
                        Animation::new(std::time::Duration::from_millis(180))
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
                .bg(raw(0xffffff))
                .shadow(style::paper(vec![style::contact()])),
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
pub mod captions_panel;
pub mod capture_bar;
pub mod editor;
pub mod haptic;
pub mod inspector;
pub mod keys_panel;
pub mod library;
pub mod motion;
pub mod movement;
pub mod native;
pub mod overlays;
pub mod pair_panel;
pub mod picker;
pub mod preview_card;
pub mod prompter;
pub mod settings;
pub mod stage;
pub mod style;
pub mod theme;
pub mod timeline;
pub mod toast;
pub mod tools;
pub mod view;
