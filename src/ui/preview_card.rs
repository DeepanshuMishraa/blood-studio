//! Floating preview of the last capture in the bottom-left corner of the screen. Hover shows
//! Copy / Delete and corner actions; clicking the preview opens the editor. Closes on its own
//! after a few seconds unless hovered or pinned.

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
const LINGER: Duration = Duration::from_secs(8);
const COPIED_FOR: Duration = Duration::from_millis(1400);

pub struct PreviewCard {
    dir: PathBuf,
    kind: SourceKind,
    /// None until the still has been written.
    still: Option<PathBuf>,
    hovered: bool,
    pinned: bool,
    copied_at: Option<Instant>,
    /// Last moment the card was hovered or shown; it closes LINGER after this.
    last_active: Instant,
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
    let opened = cx.open_window(opts, move |_, cx| {
        cx.new(|_| PreviewCard {
            dir: dir.clone(),
            kind,
            still: (kind == SourceKind::Screenshot).then(|| store::screenshot_file(&dir)),
            hovered: false,
            pinned: false,
            copied_at: None,
            last_active: Instant::now(),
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
    // Close after LINGER of inactivity; redraw while the "copied" tick is showing.
    let weak = card.downgrade();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let done = weak.update(cx, |card, cx| {
                if card.hovered || card.pinned {
                    card.last_active = Instant::now();
                }
                if card.copied_at.is_some_and(|t| t.elapsed() > COPIED_FOR) {
                    card.copied_at = None;
                    cx.notify();
                }
                card.last_active.elapsed() > LINGER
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
                self.copied_at = Some(Instant::now());
                self.error = None;
            }
            Err(e) => self.error = Some(format!("Copy failed: {e}")),
        }
        cx.notify();
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match store::delete(&self.dir) {
            Ok(()) => {
                if let Some(p) = &self.still {
                    if p.starts_with(std::env::temp_dir()) {
                        let _ = std::fs::remove_file(p);
                    }
                }
                window.remove_window();
            }
            Err(e) => {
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
            .bg(ca(if active { 0xbae6fdf0 } else { 0xe4e4e7e6 }))
            .hover(|s| s.bg(c(0xbae6fd)))
            .active(|s| s.opacity(0.8))
            .cursor_pointer()
            .shadow_sm()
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
            .bg(ca(0xe4e4e7eb))
            .hover(|s| s.bg(c(0xf4f4f5)))
            .active(|s| s.opacity(0.8))
            .cursor_pointer()
            .shadow_sm()
            .text_size(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c(0x18181b))
            .child(content)
    }
}

impl Render for PreviewCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copied = self.copied_at.is_some();
        let show_controls = self.hovered || self.pinned;
        let copy_label: AnyElement = if copied {
            icon("check", 16.0, 0x18181b).into_any_element()
        } else {
            h_row()
                .child(icon("copy", 15.0, 0x18181b))
                .child("Copy")
                .into_any_element()
        };
        div()
            .id("preview-card")
            .relative()
            .size_full()
            .rounded(px(14.))
            .overflow_hidden()
            .bg(c(0x18181b))
            .border_1()
            .border_color(ca(0xffffff26))
            .cursor_pointer()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.hovered = *hovered;
                this.last_active = Instant::now();
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, window, cx| this.open_editor(window, cx)))
            .when_some(self.still.clone(), |d, p| {
                d.child(img(p).absolute().size_full().object_fit(ObjectFit::Cover))
            })
            .when(self.still.is_none(), |d| {
                d.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(c(MUTED))
                        .child("Preparing preview…"),
                )
            })
            .when(show_controls, |d| {
                d.child(
                    // Darken toward the bottom, like the reference card.
                    div().absolute().size_full().bg(linear_gradient(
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
                                h_row()
                                    .child(icon("trash", 15.0, 0x18181b))
                                    .child("Delete")
                                    .into_any_element(),
                            )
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
                        .text_size(px(11.))
                        .text_color(c(TEXT))
                        .child(e),
                )
            })
            .with_animation(
                "card-in",
                Animation::new(Duration::from_millis(260)).with_easing(ease_out_quint()),
                |d, t| d.opacity(t).ml(px(-24.0 * (1.0 - t))),
            )
    }
}

fn h_row() -> Div {
    div().flex().flex_row().items_center().gap(px(7.))
}

fn v_col() -> Div {
    div().flex().flex_col()
}
