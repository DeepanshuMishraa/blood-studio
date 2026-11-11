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
    let origin = point(
        b.origin.x + b.size.width - px(W + MARGIN),
        b.origin.y + b.size.height - px(H + MARGIN),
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
            ToastKind::Success => (0x3f9142, "check"),
            ToastKind::Error => (DANGER, "x"),
            ToastKind::Busy => (0x3f3f46, "scan-text"),
        };
        div()
            .size_full()
            .font_family(SANS)
            .flex()
            .items_center()
            .justify_end()
            .p(px(12.))
            .child(
                h_flex()
                    .h(px(48.))
                    .pl(px(16.))
                    .pr(px(20.))
                    .gap(px(12.))
                    .items_center()
                    .rounded(px(14.))
                    .bg(c(0x0b0b0c))
                    .border_1()
                    .border_color(ca(0xffffff14))
                    .shadow_md()
                    .child(
                        div()
                            .size(px(18.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(c(badge))
                            .child(icon(glyph, 11.0, 0x0b0b0c)),
                    )
                    .child(
                        div()
                            .max_w(px(250.))
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(0xd4d4d8))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(self.msg.clone()),
                    )
                    .with_animation(
                        "toast-in",
                        Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()),
                        |d, t| d.opacity(t).mt(px(10.0 * (1.0 - t))),
                    ),
            )
    }
}
