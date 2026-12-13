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
        // An inverted pill: ink with stage-coloured words, so it reads over any window. The only
        // colour it carries is one small dot.
        let tone = match self.kind {
            ToastKind::Success => c(GREEN),
            ToastKind::Error => c(DANGER),
            ToastKind::Busy => c(ON_ACCENT),
        };
        let mark = div().size(px(7.)).flex_none().rounded_full().bg(tone);
        // Working: the dot breathes until the job lands.
        let dot = if matches!(self.kind, ToastKind::Busy) {
            mark.with_animation(
                "toast-busy",
                Animation::new(Duration::from_millis(1200))
                    .repeat()
                    .with_easing(ease_in_out),
                |d, t| d.opacity(0.25 + 0.75 * (1. - (2. * t - 1.).abs())),
            )
            .into_any_element()
        } else {
            mark.into_any_element()
        };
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
                    .h(px(36.))
                    .pl(px(14.))
                    .pr(px(16.))
                    .gap(px(9.))
                    .items_center()
                    .rounded(px(R_CONTROL))
                    .bg(c(TEXT))
                    .shadow(style::overlay())
                    .child(dot)
                    .child(
                        div()
                            .max_w(px(260.))
                            .text_size(px(T_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ON_ACCENT))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(self.msg.clone()),
                    )
                    // Rises a few points while it fades in; no overshoot.
                    .with_animation(
                        "toast-in",
                        Animation::new(Duration::from_millis(240)).with_easing(ease_out_quint()),
                        |d, t| d.opacity(t).mt(px(-8.0 * (1.0 - t))),
                    ),
            )
    }
}
