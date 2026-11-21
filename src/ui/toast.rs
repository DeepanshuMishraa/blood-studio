//! Screen-level toast in the bottom-right corner ("Copied to clipboard", "Capture deleted").
//! One at a time; a new toast replaces the old one. Clicks pass through it.

use super::*;
use gpui_kit::component::h_flex;
use std::time::Duration;

const SHOW_FOR: Duration = Duration::from_millis(1900);
const W: f32 = 340.0;
const H: f32 = 84.0;
const MARGIN: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Error,
    /// Work in progress: stays until something replaces it.
    Busy,
}

pub struct Toast {
    kind: ToastKind,
    msg: SharedString,
}

pub fn success(msg: impl Into<SharedString>, cx: &mut App) {
    show(ToastKind::Success, msg.into(), cx);
}

pub fn error(msg: impl Into<SharedString>, cx: &mut App) {
    show(ToastKind::Error, msg.into(), cx);
}

/// Announce work that may take a moment. The next toast replaces it; it never times out.
pub fn busy(msg: impl Into<SharedString>, cx: &mut App) {
    show(ToastKind::Busy, msg.into(), cx);
}

fn show(kind: ToastKind, msg: SharedString, cx: &mut App) {
    for w in cx.windows() {
        if let Some(h) = w.downcast::<Toast>() {
            let _ = h.update(cx, |_, window, _| window.remove_window());
        }
    }
    let Some(display) = cx.primary_display() else {
        return;
    };
    let b = display.bounds();
    // Toasts drop in at the top centre, under the menu bar, where the eye already is when a
    // capture lands, rather than off in a corner.
    let origin = point(
        b.origin.x + b.size.width / 2. - px(W / 2.),
        b.origin.y + px(MARGIN + 24.),
    );
    let opts = WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: size(px(W), px(H)),
        })),
        is_movable: false,
        focus: false,
        ..Default::default()
    };
    let opened = cx.open_window(opts, move |window, cx| {
        native::frameless(window);
        native::click_through(window);
        cx.new(|_| Toast {
            kind,
            msg: msg.clone(),
        })
    });
    let Ok(handle) = opened else { return };
    // Errors stay a little longer so they can be read. Busy toasts stay until replaced.
    let linger = match kind {
        ToastKind::Success => SHOW_FOR,
        ToastKind::Error => SHOW_FOR * 2,
        ToastKind::Busy => return,
    };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(linger).await;
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    })
    .detach();
}

impl Render for Toast {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (badge, glyph) = match self.kind {
            ToastKind::Success => (GREEN, "check"),
            ToastKind::Error => (DANGER, "x"),
            ToastKind::Busy => (SIGNAL, "scan-text"),
        };
        let busy = matches!(self.kind, ToastKind::Busy);
        div()
            .size_full()
            .font_family(SANS)
            .flex()
            .items_start()
            .justify_center()
            .p(px(12.))
            .child(
                h_flex()
                    .relative()
                    .h(px(44.))
                    .pl(px(8.))
                    .pr(px(18.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(R_PLATE - 2.))
                    .overlaid(PANEL)
                    // The status colour bleeds in from the left as dithered light.
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .h_full()
                            .w(px(120.))
                            .child(
                                dither::ramp(
                                    dither_core::Direction::Left,
                                    0.0,
                                    0.32,
                                    c(badge).opacity(0.45),
                                )
                                .cell(2.)
                                .radius(R_PLATE - 2.),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .size(px(28.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!busy, |d| d.raised_on(badge))
                            .when(busy, |d| {
                                d.sunken().child(
                                    dither::field(dither_core::Field::Ripple, 1.0, c(SIGNAL))
                                        .cell(1.5)
                                        .radius(8.),
                                )
                            })
                            .child(icon(glyph, 13.0, if busy { TEXT } else { 0xffffff })),
                    )
                    .child(
                        div()
                            .max_w(px(250.))
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(TEXT))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(self.msg.clone()),
                    )
                    // Drops from under the menu bar and settles a hair past its rest point.
                    .with_animation(
                        "toast-in",
                        Animation::new(Duration::from_millis(280)).with_easing(|t| {
                            let s = 1.2;
                            let t = t - 1.0;
                            1.0 + t * t * ((s + 1.0) * t + s)
                        }),
                        |d, t| d.opacity(t.min(1.0)).mt(px(-14.0 * (1.0 - t))),
                    ),
            )
    }
}
