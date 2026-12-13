//! Floating preview of the last capture in the bottom-left corner of the screen. At rest it is
//! just the picture; hover reveals Copy / Delete and the corner actions. Clicking the preview
//! opens the editor. After LINGER without the pointer on it (and not pinned) it slides down and
//! closes. A recording plays its first PLAY_MAX with every edit applied, under a progress bar
//! along the top, and the card stays up while it plays.

use super::*;
use crate::app::AppState;
use crate::export;
use crate::preview::{Previewer, Request, Snapshot, Update};
use crate::project::SourceKind;
use crate::store;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WIDTH: f32 = 248.0;
const MARGIN: f32 = 18.0;
const LINGER: Duration = Duration::from_secs(3);
/// Length of the slide-down exit.
const EXIT: Duration = Duration::from_millis(380);
/// How much of a recording the card plays.
const PLAY_MAX: f64 = 30.0;
/// Decode width for the card. Plenty for a 248pt card at 2x with some zoom.
const DECODE_MAX_W: u32 = 1280;
/// How often the card checks the pointer and advances playback.
const TICK: Duration = Duration::from_millis(33);

/// A recording playing in the card through its own background renderer.
struct Playback {
    previewer: Previewer,
    snapshot: Arc<Snapshot>,
    /// Pixel size frames are rendered at.
    size: (u32, u32),
    /// Output seconds played.
    len: f64,
    /// Set by the first frame, so decoder start-up does not eat into the preview.
    started: Option<Instant>,
    req_id: u64,
    in_flight: bool,
}

pub struct PreviewCard {
    dir: PathBuf,
    kind: SourceKind,
    /// The screenshot. None for a recording, which shows `frame` instead.
    still: Option<PathBuf>,
    /// None once the recording has played through, or when it could not be played.
    playback: Option<Playback>,
    /// Newest rendered recording frame; the last one stays up after playback ends.
    frame: Option<Arc<RenderImage>>,
    /// 0..1 through the played span.
    progress: f32,
    /// Why the recording could not be previewed.
    preview_error: Option<String>,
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
    // A recording shows the rendered canvas (background, device and all); a screenshot the capture.
    let (sw, sh) = match project.source.kind {
        SourceKind::Recording => {
            let a = project.canvas_aspect();
            (a.w.max(1) as f32, a.h.max(1) as f32)
        }
        SourceKind::Screenshot => (
            project.source.width.max(1) as f32,
            project.source.height.max(1) as f32,
        ),
    };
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
    let renderer = cx.global::<AppState>().renderer.clone();
    let opened = cx.open_window(opts, move |window, cx| {
        super::native::frameless(window);
        let scale = window.scale_factor().min(2.0);
        let playback = (kind == SourceKind::Recording).then(|| Playback {
            previewer: Previewer::spawn(renderer),
            size: (
                ((WIDTH * scale).round() as u32).max(2) & !1,
                ((height * scale).round() as u32).max(2) & !1,
            ),
            len: project.out_duration().min(PLAY_MAX),
            snapshot: Arc::new(Snapshot::new(project)),
            started: None,
            req_id: 0,
            in_flight: false,
        });
        cx.new(|_| PreviewCard {
            dir: dir.clone(),
            kind,
            still: (kind == SourceKind::Screenshot).then(|| store::screenshot_file(&dir)),
            playback,
            frame: None,
            progress: 0.0,
            preview_error: None,
            hovered: false,
            pinned: false,
            confirm_delete: false,
            last_active: Instant::now(),
            closing: None,
            error: None,
        })
    });
    let Ok(handle) = opened else { return };
    // Track hover from the real pointer position, advance playback, and close after LINGER of
    // inactivity.
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(TICK).await;
            let done = handle.update(cx, |card, window, cx| {
                card.tick(window, cx);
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

impl PreviewCard {
    /// Take the newest rendered frame and ask for the next one at the wall-clock time. Frames
    /// that fall behind are skipped rather than queued, so playback keeps real speed.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(play) = self.playback.as_mut() else {
            return;
        };
        let mut newest = None;
        while let Ok(f) = play.previewer.rx.try_recv() {
            newest = Some(f);
        }
        if let Some((_, result)) = newest {
            play.in_flight = false;
            match result {
                Ok(Update::Draw(f)) => {
                    if let Some(buf) = image::RgbaImage::from_raw(f.w, f.h, f.bgra) {
                        let img = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
                        if let Some(old) = self.frame.replace(img) {
                            window.drop_image(old).ok();
                        }
                        play.started.get_or_insert_with(Instant::now);
                    }
                }
                // Nothing to show at all: stop and say why. A single bad frame mid-play is
                // skipped; the last good one stays up.
                Err(e) if self.frame.is_none() => {
                    self.playback = None;
                    self.preview_error = Some(e);
                    cx.notify();
                    return;
                }
                Ok(Update::Unchanged) | Err(_) => {}
            }
        }
        let t = play.started.map_or(0.0, |s| s.elapsed().as_secs_f64());
        if t >= play.len {
            // Dropping the previewer ends its render thread and decoder.
            self.playback = None;
            self.progress = 1.0;
            cx.notify();
            return;
        }
        self.progress = (t / play.len) as f32;
        // The card stays up while it plays; LINGER counts from the end.
        self.last_active = Instant::now();
        if !play.in_flight {
            play.req_id += 1;
            play.in_flight = true;
            play.previewer.request(Request {
                id: play.req_id,
                dir: self.dir.clone(),
                snapshot: play.snapshot.clone(),
                t,
                size: play.size,
                mask_rev: 0,
                decode_max_w: DECODE_MAX_W,
            });
        }
        cx.notify();
    }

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
        // A round key in the dock. Always dark glass over the picture, whatever the theme.
        div()
            .id(id)
            .size(px(30.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .bg(raw(if active { 0x3a3a3a } else { 0x262626 }))
            .border_1()
            .border_color(raw(0xffffff).opacity(0.14))
            .shadow(style::lift())
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(8., Hover::Wash(raw(0xffffff))))
            .child(
                svg()
                    .path(format!("icons/{name}.svg"))
                    .size(px(14.))
                    .text_color(raw(if active { SIGNAL } else { 0xeeeeee })),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                f(this, window, cx)
            }))
    }

    /// The dock's wide key.
    fn pill(id: &'static str, content: AnyElement) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(30.))
            .px(px(12.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .raised_on(SIGNAL)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .text_size(px(T_BODY))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c(ON_ACCENT))
            .child(veil(8., Hover::Wash(raw(0xffffff))))
            .child(content)
    }
}

impl Render for PreviewCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_controls = self.hovered || self.pinned;
        let copy_label: AnyElement = h_row()
            .gap(px(5.))
            .child(icon("copy", 13.0, ON_ACCENT))
            .child("Copy")
            .into_any_element();
        let confirm = self.confirm_delete;
        let card = div()
            .id("preview-card")
            .font_family(SANS)
            .relative()
            .size_full()
            .rounded(px(R_PLATE))
            .bg(c(BASE))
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
                        .rounded(px(R_PLATE))
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when_some(self.frame.clone(), |d, f| {
                d.child(
                    img(f)
                        .absolute()
                        .size_full()
                        .rounded(px(R_PLATE))
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when(self.still.is_none() && self.frame.is_none(), |d| {
                d.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px(px(14.))
                        .text_center()
                        .text_size(px(T_BODY))
                        .text_color(c(MUTED))
                        .child(match &self.preview_error {
                            Some(e) => format!("No preview: {e}"),
                            None => "Preparing preview…".to_string(),
                        }),
                )
            })
            .when(self.playback.is_some() && self.frame.is_some(), |d| {
                // Inset by the corner radius so the bar never crosses a rounded corner.
                d.child(
                    div()
                        .absolute()
                        .top(px(5.))
                        .left(px(14.))
                        .right(px(14.))
                        .h(px(3.))
                        .rounded_full()
                        .bg(raw(0x000000).opacity(0.35))
                        .child(
                            div()
                                .h_full()
                                .w(relative(self.progress))
                                .rounded_full()
                                .bg(c(SIGNAL)),
                        ),
                )
            })
            .when(show_controls, |d| {
                // Hovering lifts a soft shade along the bottom edge, under the dock only, and
                // raises the dock: one row of keys with Copy, the likely next step, as the ember
                // key. The picture above stays clear.
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(relative(0.5))
                        .rounded_b(px(R_PLATE))
                        .bg(linear_gradient(
                            0.,
                            linear_color_stop(raw(0x000000).opacity(0.55), 0.),
                            linear_color_stop(raw(0x000000).opacity(0.0), 1.),
                        ))
                        .with_animation(
                            "shade-in",
                            Animation::new(Duration::from_millis(180))
                                .with_easing(ease_out_quint()),
                            |d, t| d.opacity(t),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .right(px(8.))
                        .child(Self::corner(
                            "pc-close",
                            "x",
                            false,
                            |_, window, _| window.remove_window(),
                            cx,
                        )),
                )
                .child(
                    h_row()
                        .absolute()
                        .left(px(8.))
                        .right(px(8.))
                        .bottom(px(8.))
                        .gap(px(5.))
                        .justify_center()
                        .child(Self::corner(
                            "pc-edit",
                            "pencil",
                            false,
                            |this, window, cx| this.open_editor(window, cx),
                            cx,
                        ))
                        .child(Self::corner(
                            "pc-pin",
                            if self.pinned { "pin-off" } else { "pin" },
                            self.pinned,
                            |this, _, cx| {
                                this.pinned = !this.pinned;
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(Self::pill("pc-copy", copy_label).on_click(cx.listener(
                            |this, _, _, cx| {
                                cx.stop_propagation();
                                this.copy(cx)
                            },
                        )))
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
                        ))
                        .child(
                            Self::corner(
                                "pc-delete",
                                if confirm { "check" } else { "trash" },
                                false,
                                |this, window, cx| this.delete(window, cx),
                                cx,
                            )
                            .when(confirm, |d| d.raised_on(DANGER))
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(if confirm {
                                    "Click again to delete"
                                } else {
                                    "Delete"
                                })
                                .build(window, cx)
                            }),
                        )
                        .with_animation(
                            "dock-in",
                            Animation::new(Duration::from_millis(220))
                                .with_easing(ease_out_quint()),
                            |d, t| d.opacity(t).bottom(px(2. + 6. * t)),
                        ),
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
                        .rounded(px(R_TILE))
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
                    .rounded(px(R_PLATE))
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
