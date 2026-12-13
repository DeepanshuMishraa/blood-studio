//! Cue's look: "Stage". The window is a quiet frame; the work sits on the stage, an inset sheet
//! a step darker than the frame in dark mode and pure white in light mode (see `style`). The
//! interface is ink on graphite: no accent hue, no gloss, no bevels. The one ink fill marks the
//! primary action and the selection; recording keeps its tally red. Timeline clips wear stage
//! gels (amber, lavender, teal, rose) so content reads apart from chrome. Controls are capsules,
//! pictures are soft rectangles, titles are set in a serif. Motion does the rest (see `motion`).

pub mod params;

pub use motion::{Hover, glide, list_pill, reveal, segment_pill, veil};
pub use style::{
    Elevation, MONO, R_CONTROL, R_PLATE, R_SHEET, R_TILE, SANS, SERIF, T_BODY, T_DISPLAY,
    T_LABEL, T_MICRO, T_SMALL, T_TITLE,
};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

// Neutrals are authored as greys; `theme::map` maps them for the active mode.
pub const BASE: u32 = 0x161616; // the frame: window background and chrome
pub const STAGE: u32 = 0x0b0b0b; // the stage: the inset sheet the work sits on
pub const PANEL: u32 = 0x1f1f1f; // plates: menus, popovers, in-page groups
pub const STACK: u32 = 0x272727; // control fill
pub const STACK_HOVER: u32 = 0x313131;
pub const BORDER: u32 = 0x232323;
/// Dividers and outlines: translucent, so they read on any surface in both modes.
pub const HAIRLINE: u32 = 0xffffff10;
pub const TEXT: u32 = 0xf5f5f5;
pub const MUTED: u32 = 0x9e9e9e;
pub const FAINT: u32 = 0x646464;

/// The signal is ink itself: the primary action, the selection, the value being dragged.
pub const SIGNAL: u32 = TEXT;
/// The signal's softer end, for ramps.
pub const SIGNAL_LO: u32 = 0xd4d4d4;
/// Selection fills and primary buttons.
pub const ACCENT: u32 = SIGNAL;
/// Fill behind a selected card or option.
pub const ACCENT_DIM: u32 = 0x2c2c2c;
/// Text/icon on an ACCENT fill: the stage colour, so ink and stage swap places.
pub const ON_ACCENT: u32 = STAGE;
/// The tally: recording, the playhead, destructive actions.
pub const DANGER: u32 = 0xff453a;
pub const GREEN: u32 = 0x32d74b;
pub const ORANGE: u32 = 0xff9f0a;

/// Stage gels: timeline clip fills (content colours, same in both themes).
pub const GEL_AMBER: u32 = 0xf2a63b;
pub const CLIP_TEXT: u32 = 0xa58cf5;
pub const CLIP_CAMERA: u32 = 0x3cc4a6;
pub const CLIP_MUSIC: u32 = 0xee6f97;

/// Fill for a timeline clip of tone `base`: flat. Separate pieces part by their gaps.
pub fn clip_fill(base: u32) -> Background {
    raw(base).into()
}

/// Ramps for the big effects and video bars, `from` on the left to `to` on the right.
pub const SWEEP_ZOOM: (u32, u32) = (0xe8923a, GEL_AMBER);
pub const SWEEP_VIDEO: (u32, u32) = (0x3a3a3c, 0x4a4a4d);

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

/// Ticks on a dial.
const DIAL_TICKS: usize = 33;

/// Cue's slider is a dial, like an exposure scale on a camera: the label and its value on one
/// line, and under them a ruler of ticks. Ticks up to the value are lit, a slim marker stands at
/// the value, and while you drag the marker grows and the ruler brightens. No track, no knob.
/// The caller wires input; the whole element is the hit area.
pub fn slider_body(frac: f32, active: bool, label: SharedString, value: SharedString) -> Div {
    let frac = frac.clamp(0.0, 1.0);
    let lit_to = (frac * (DIAL_TICKS - 1) as f32).round() as usize;
    let ruler = div()
        .relative()
        .h(px(14.))
        .w_full()
        .flex()
        .items_end()
        .justify_between()
        .children((0..DIAL_TICKS).map(move |i| {
            let major = i % 8 == 0;
            let lit = i <= lit_to;
            div()
                .w(px(1.))
                .h(px(if major { 7. } else { 4. }))
                .rounded_full()
                .bg(if lit {
                    c(TEXT).opacity(if active { 0.95 } else { 0.7 })
                } else {
                    c(FAINT).opacity(0.55)
                })
        }))
        .child(
            div()
                .absolute()
                .bottom_0()
                .left(relative(frac))
                .ml(px(-1.5))
                .w(px(3.))
                .h(px(if active { 14. } else { 11. }))
                .rounded_full()
                .bg(c(TEXT)),
        );
    div()
        .relative()
        .w_full()
        .pt(px(4.))
        .pb(px(6.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .cursor_ew_resize()
        .group("dial")
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(T_BODY))
                        .text_color(c(if active { TEXT } else { MUTED }))
                        .group_hover("dial", |s| s.text_color(c(TEXT)))
                        .child(label),
                )
                .child(
                    div()
                        .font_family(MONO)
                        .text_size(px(T_SMALL))
                        .text_color(c(TEXT))
                        .child(value),
                ),
        )
        .child(ruler)
}

/// Cue's switch is a tally lamp with its word: "On" beside a lit dot, "Off" beside an empty
/// ring. It reads at a glance across a list and never pretends to be a physical toggle. Visual
/// only: the caller handles clicks.
pub fn switch(id: &'static str, on: bool) -> Div {
    let lamp = div()
        .relative()
        .size(px(9.))
        .flex_none()
        .rounded_full()
        .border(px(1.5))
        .border_color(c(if on { TEXT } else { FAINT }))
        .when(on, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .bg(c(TEXT))
                    .when(!theme::is_light(), |d| {
                        d.shadow(vec![BoxShadow {
                            color: c(TEXT).opacity(0.45),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(7.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                    })
                    .with_animation(
                        SharedString::from(format!("{id}-lamp")),
                        Animation::new(std::time::Duration::from_millis(220))
                            .with_easing(ease_out_quint()),
                        |d, t| d.opacity(t),
                    ),
            )
        });
    div()
        .flex()
        .flex_none()
        .w(px(44.))
        .h(px(22.))
        .items_center()
        .justify_end()
        .gap(px(7.))
        .child(
            div()
                .text_size(px(T_SMALL))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(if on { TEXT } else { FAINT }))
                .child(if on { "On" } else { "Off" }),
        )
        .child(lamp)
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
        .relative()
        .h(px(34.))
        .mx(px(-8.))
        .px(px(8.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .rounded(px(R_CONTROL))
        .cursor_pointer()
        .child(veil(R_CONTROL, Hover::Ink))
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

/// Keyboard keycap glyph (⌘, ⇧, A): a small flat tile set in mono.
pub fn keycap(glyph: impl Into<SharedString>) -> Div {
    div()
        .min_w(px(20.))
        .h(px(20.))
        .px(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .bg(c(STACK))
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

/// A page title in the serif, the one voice that isn't the interface's.
pub fn display(text: impl Into<SharedString>, size: f32) -> Div {
    div()
        .font_family(SERIF)
        .text_size(px(size))
        .line_height(px(size * 1.05))
        .text_color(c(TEXT))
        .child(text.into())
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
