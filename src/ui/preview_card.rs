//! Floating preview of the last capture in the bottom-left corner of the screen. At rest it is
//! just the picture; hover reveals Copy / Delete and the corner actions. Clicking the preview
//! opens the editor. After LINGER without the pointer on it (and not pinned) it slides down and
//! closes.

use super::*;
use crate::export;
use crate::media;
use crate::project::SourceKind;
use crate::store;
use gpui_kit::prelude::FluentBuilder as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const WIDTH: f32 = 248.0;
const MARGIN: f32 = 18.0;
const LINGER: Duration = Duration::from_secs(3);
/// Length of the slide-down exit.
const EXIT: Duration = Duration::from_millis(380);

pub struct PreviewCard {
    dir: PathBuf,
    kind: SourceKind,
    /// None until the still has been written.
    still: Option<PathBuf>,
    hovered: bool,
    pinned: bool,
    /// Delete was pressed once; the next press deletes. Reset when the pointer leaves.
    confirm_delete: bool,
    /// Last moment the card was hovered or shown; it closes LINGER after this.
    last_active: Instant,
    /// Set when the exit animation started; the window closes EXIT later.
    closing: Option<Instant>,
    error: Option<String>,
}

/// Show the card for a finished capture, replacing any card already on screen.
pub fn show(dir: PathBuf, cx: &mut App) {
    let project = match store::load(&dir) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return crate::open_editor(dir, cx);
        }
    };
    for w in cx.windows() {
        if let Some(h) = w.downcast::<PreviewCard>() {
            let _ = h.update(cx, |_, window, _| window.remove_window());
        }
    }
    let Some(display) = cx.primary_display() else {
        return crate::open_editor(dir, cx);
    };
    let (sw, sh) = (
        project.source.width.max(1) as f32,
        project.source.height.max(1) as f32,
    );
    let height = (WIDTH * sh / sw).clamp(132.0, 220.0);
    let b = display.bounds();
    let origin = point(
        b.origin.x + px(MARGIN),
        b.origin.y + b.size.height - px(height + MARGIN),
    );
    let opts = WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: size(px(WIDTH), px(height)),
        })),
        is_movable: false,
        focus: false,
        ..Default::default()
    };
    let kind = project.source.kind;
    let first = project.segments.first().map(|s| s.start).unwrap_or(0.0);
    let (w, h) = (project.source.width, project.source.height);
    let opened = cx.open_window(opts, move |window, cx| {
        super::native::frameless(window);
        cx.new(|_| PreviewCard {
            dir: dir.clone(),
            kind,
            still: (kind == SourceKind::Screenshot).then(|| store::screenshot_file(&dir)),
            hovered: false,
            pinned: false,
            confirm_delete: false,
            last_active: Instant::now(),
            closing: None,
            error: None,
        })
    });
    let Ok(handle) = opened else { return };
    let Ok(card) = handle.entity(cx) else { return };
    if kind == SourceKind::Recording {
        let dir = card.read(cx).dir.clone();
        let weak = card.downgrade();
        cx.spawn(async move |cx| {
            let out = still_path(&dir);
            let o2 = out.clone();
            let ok = cx
                .background_spawn(async move {
                    let scale = (640.0 / w.max(1) as f32).min(1.0);
                    let (tw, th) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
                    media::frame_at(&store::screen_video(&dir), first, tw.max(2), th.max(2))
                        .is_some_and(|pm| pm.save_png(&o2).is_ok())
                })
                .await;
            let _ = weak.update(cx, |card, cx| {
                if ok {
                    card.still = Some(out);
                }
                cx.notify();
            });
        })
        .detach();
    }
    // Track hover from the real pointer position, and close after LINGER of inactivity.
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let done = handle.update(cx, |card, window, cx| {
                let inside = super::native::pointer_inside(window);
                if inside != card.hovered {
                    card.hovered = inside;
                    if !inside {
                        card.confirm_delete = false;
                    }
                    cx.notify();
                }
                if card.hovered || card.pinned {
                    card.last_active = Instant::now();
                }
                match card.closing {
                    Some(at) => at.elapsed() >= EXIT,
                    None => {
                        if card.last_active.elapsed() > LINGER {
                            card.closing = Some(Instant::now());
                            cx.notify();
                        }
                        false
                    }
                }
            });
            match done {
                Ok(false) => continue,
                Ok(true) => {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                    break;
                }
                Err(_) => break,
            }
        }
    })
    .detach();
}

fn still_path(dir: &std::path::Path) -> PathBuf {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "capture".into());
    std::env::temp_dir().join(format!("rec-card-{name}.png"))
}

impl PreviewCard {
    fn open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        crate::open_editor(self.dir.clone(), cx);
        cx.activate(true);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let res = match self.kind {
            SourceKind::Screenshot => {
                export::copy_png_to_clipboard(&store::screenshot_file(&self.dir))
            }
            SourceKind::Recording => {
                export::copy_file_to_clipboard(&store::screen_video(&self.dir))
            }
        };
        match res {
            Ok(()) => {
                crate::sound::play(crate::settings::SoundEvent::Copied, cx);
                super::toast::success("Copied to clipboard", cx);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Copy failed: {e}")),
        }
        cx.notify();
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.confirm_delete {
            self.confirm_delete = true;
            cx.notify();
            return;
        }
        match store::delete(&self.dir) {
            Ok(()) => {
                if let Some(p) = &self.still {
                    if p.starts_with(std::env::temp_dir()) {
                        let _ = std::fs::remove_file(p);
                    }
                }
                window.remove_window();
                super::toast::success("Capture deleted", cx);
            }
            Err(e) => {
                self.confirm_delete = false;
                self.error = Some(format!(
                    "Could not delete {}: {e}. The capture is still there.",
                    self.dir.display()
                ));
                cx.notify();
            }
        }
    }

    fn corner(
        id: &'static str,
        name: &'static str,
        active: bool,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(30.))
            .rounded(px(9.))
            .flex()
            .items_center()
            .justify_center()
            .raised_on(if active { 0xffffff } else { 0xe8e8e8 })
            .hover(|s| s.bg(style::hover_bg(0xf4f4f4)))
            .active(|s| s.opacity(0.8))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(icon(name, 14.0, 0x18181b))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                f(this, window, cx)
            }))
    }

    fn pill(id: &'static str, content: AnyElement) -> Stateful<Div> {
        div()
            .id(id)
            .w(px(112.))
            .h(px(36.))
            .rounded(px(10.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .raised_on(0xe4e4e7)
            .hover(|s| s.bg(style::hover_bg(0xe4e4e7)))
            .active(|s| s.opacity(0.8))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .text_size(px(T_LABEL))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c(0x18181b))
            .child(content)
    }
}

impl Render for PreviewCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_controls = self.hovered || self.pinned;
        let copy_label: AnyElement = h_row()
            .child(icon("copy", 15.0, 0x18181b))
            .child("Copy")
            .into_any_element();
        let confirm = self.confirm_delete;
        let card = div()
            .id("preview-card")
            .font_family(SANS)
            .relative()
            .size_full()
            .rounded(px(14.))
            .bg(c(0x18181b))
            .cursor_pointer()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hovered = *hovered;
                if !*hovered {
                    this.confirm_delete = false;
                }
                this.last_active = Instant::now();
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, window, cx| this.open_editor(window, cx)))
            .when_some(self.still.clone(), |d, p| {
                d.child(
                    img(p)
                        .absolute()
                        .size_full()
                        .rounded(px(14.))
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when(self.still.is_none(), |d| {
                d.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(T_BODY))
                        .text_color(c(MUTED))
                        .child("Preparing preview…"),
                )
            })
            .when(show_controls, |d| {
                d.child(
                    // Darken toward the bottom, like the reference card.
                    div()
                        .absolute()
                        .size_full()
                        .rounded(px(14.))
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(ca(0x18181b8c), 0.0),
                            linear_color_stop(ca(0x09090bd9), 1.0),
                        )),
                )
                .child(
                    v_col()
                        .absolute()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .child(Self::pill("pc-copy", copy_label).on_click(cx.listener(
                            |this, _, _, cx| {
                                cx.stop_propagation();
                                this.copy(cx)
                            },
                        )))
                        .child(
                            Self::pill(
                                "pc-delete",
                                if confirm {
                                    div().child("Confirm").into_any_element()
                                } else {
                                    h_row()
                                        .child(icon("trash", 15.0, 0x18181b))
                                        .child("Delete")
                                        .into_any_element()
                                },
                            )
                            .when(confirm, |d| {
                                d.raised_on(0x9b1c1c)
                                    .text_color(c(0xfde2e2))
                                    .hover(|s| s.bg(style::hover_bg(0x9b1c1c)))
                            })
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.delete(window, cx)
                                },
                            )),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left(px(8.))
                        .child(Self::corner(
                            "pc-close",
                            "x",
                            false,
                            |_, window, _| window.remove_window(),
                            cx,
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .right(px(8.))
                        .child(Self::corner(
                            "pc-pin",
                            if self.pinned { "pin-off" } else { "pin" },
                            self.pinned,
                            |this, _, cx| {
                                this.pinned = !this.pinned;
                                cx.notify();
                            },
                            cx,
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(8.))
                        .left(px(8.))
                        .child(Self::corner(
                            "pc-edit",
                            "pencil",
                            false,
                            |this, window, cx| this.open_editor(window, cx),
                            cx,
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(8.))
                        .right(px(8.))
                        .child(Self::corner(
                            "pc-reveal",
                            "folder",
                            false,
                            |this, _, _| {
                                let _ = std::process::Command::new("open")
                                    .arg("-R")
                                    .arg(this.dir.clone())
                                    .spawn();
                            },
                            cx,
                        )),
                )
            })
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .right(px(8.))
                        .bottom(px(44.))
                        .p(px(6.))
                        .rounded(px(8.))
                        .bg(ca(0x7f1d1df0))
                        .text_size(px(T_SMALL))
                        .text_color(c(TEXT))
                        .child(e),
                )
            })
            // Hairline on top of the picture; GPUI clips children to a rectangle, not the radius.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(14.))
                    .border_1()
                    .border_color(ca(0xffffff26)),
            )
            .with_animation(
                "card-in",
                Animation::new(Duration::from_millis(260)).with_easing(ease_out_quint()),
                |d, t| d.opacity(t).ml(px(-24.0 * (1.0 - t))),
            );
        if self.closing.is_some() {
            // Slide all the way past the screen edge, fading only at the very end.
            let travel = f32::from(window.bounds().size.height) + MARGIN;
            div()
                .size_full()
                .child(card)
                .with_animation(
                    "card-out",
                    Animation::new(EXIT).with_easing(ease_in_out),
                    move |d, t| d.opacity(1.0 - t * t).mt(px(travel * t)),
                )
                .into_any_element()
        } else {
            card.into_any_element()
        }
    }
}

fn h_row() -> Div {
    div().flex().flex_row().items_center().gap(px(7.))
}

fn v_col() -> Div {
    div().flex().flex_col()
}
