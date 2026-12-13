//! Full-screen pickers for what to capture: a window, a display, or a dragged area.
//! One borderless overlay per display, all sharing one `Session`.

use super::capture_bar::CaptureMode;
use super::*;
use crate::media::{RecordOptions, Target};
use crate::screens::{self, Rect, Screen, WindowInfo};
use gpui_kit::component::{h_flex, v_flex};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickKind {
    Window,
    Display,
    Area,
}

/// What the picked region is for. Text reads it with Vision instead of saving a screenshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickPurpose {
    Capture,
    Text,
}

/// What runs once a target is picked.
#[derive(Clone, Debug)]
pub struct PickJob {
    pub mode: CaptureMode,
    pub opts: RecordOptions,
    pub countdown: u32,
    pub purpose: PickPurpose,
}

// Overlay tokens: fixed, not theme-mapped. The overlay sits on arbitrary screen content.
const TINT: u32 = 0x3b82f626;
/// Hairline just inside the hovered window's edge.
const WINDOW_EDGE: u32 = 0x3b82f6e6;
/// Close to macOS window corners, so the tint doesn't poke past them.
const WINDOW_RADIUS: f32 = 16.0;
const PILL: u32 = 0x141414f0;
const PILL_EDGE: u32 = 0x3b82f626;
const ON_PILL: u32 = 0xffffff;
const ON_PILL_DIM: u32 = 0xffffff8c;
/// Nearly clear but not fully: AppKit sends clicks on fully transparent pixels to the window
/// underneath, and the area picker must catch them.
const CATCH: u32 = 0x00000002;
/// Smallest area, in points, that counts as a drag rather than a click.
const MIN_AREA: f32 = 8.0;

fn hex(v: u32) -> Hsla {
    rgba(v).into()
}

#[derive(Clone, Copy, Debug)]
struct Drag {
    /// Index into `Session::screens`; the area stays on the display the drag began on.
    screen: usize,
    from: (f32, f32),
    to: (f32, f32),
}

impl Drag {
    /// Global rect, clamped to its display.
    fn rect(&self, s: &Screen) -> Rect {
        let f = s.frame;
        let clamp = |p: (f32, f32)| (p.0.clamp(f.x, f.x + f.w), p.1.clamp(f.y, f.y + f.h));
        let (a, b) = (clamp(self.from), clamp(self.to));
        Rect {
            x: a.0.min(b.0),
            y: a.1.min(b.1),
            w: (a.0 - b.0).abs(),
            h: (a.1 - b.1).abs(),
        }
    }
}

pub struct Session {
    kind: PickKind,
    job: PickJob,
    screens: Vec<Screen>,
    /// Front to back, snapshotted when the picker opened.
    windows: Vec<WindowInfo>,
    pointer: (f32, f32),
    drag: Option<Drag>,
    icons: HashMap<i32, Option<Arc<Image>>>,
    overlays: Vec<AnyWindowHandle>,
    /// Picked or cancelled; later events are ignored while the overlays close.
    closed: bool,
}

impl Session {
    fn hovered_window(&self) -> Option<&WindowInfo> {
        screens::window_at(&self.windows, self.pointer)
    }

    fn screen_at(&self, p: (f32, f32)) -> Option<usize> {
        self.screens.iter().position(|s| s.frame.contains(p))
    }

    fn load_icon(&mut self, pid: i32) {
        self.icons.entry(pid).or_insert_with(|| {
            screens::app_icon_png(pid, 72.0)
                .map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)))
        });
    }

    fn point_at(&mut self, p: (f32, f32)) {
        self.pointer = p;
        if let Some(d) = self.drag.as_mut() {
            d.to = p;
        }
        if self.kind == PickKind::Window {
            if let Some(pid) = self.hovered_window().map(|w| w.pid) {
                self.load_icon(pid);
            }
        }
    }

    /// Move to where the pointer is now. The mouse-move handler and the frame timer both call
    /// this, and both read the same source, so they never disagree and make labels jump
    /// between two positions.
    fn follow_pointer(&mut self, cx: &mut Context<Self>) {
        let p = screens::pointer();
        if !self.closed && p != self.pointer {
            self.point_at(p);
            cx.notify();
        }
    }

    /// Close every overlay, then run `then` once they are gone.
    fn close(&mut self, cx: &mut Context<Self>, then: impl FnOnce(&mut App) + 'static) {
        if self.closed {
            return;
        }
        self.closed = true;
        let overlays = std::mem::take(&mut self.overlays);
        // Deferred: one of these windows is mid-event right now.
        cx.defer(move |cx| {
            for h in overlays {
                let _ = h.update(cx, |_, window, _| window.remove_window());
            }
            then(cx);
        });
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.job.purpose == PickPurpose::Text {
            crate::media::log_ocr_event("picker: cancelled");
        }
        let release = self.job.mode == CaptureMode::Video && self.job.opts.camera.is_some();
        self.close(cx, move |cx| {
            if release {
                super::camera_bubble::release_feed(cx);
            }
        });
    }

    fn pick(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.job.purpose == PickPurpose::Text {
            crate::media::log_ocr_event("picker: dispatching text target");
        }
        let job = self.job.clone();
        self.close(cx, move |cx| super::capture_bar::capture(target, job, cx));
    }
}

/// The picker on screen, if any. A new one replaces it rather than stacking on top.
#[derive(Default)]
struct ActivePicker(Option<WeakEntity<Session>>);
impl Global for ActivePicker {}

/// Open the picker on every display. The display under the pointer takes the keyboard.
pub fn open(kind: PickKind, job: PickJob, cx: &mut App) {
    if let Some(old) = cx
        .default_global::<ActivePicker>()
        .0
        .take()
        .and_then(|w| w.upgrade())
    {
        old.update(cx, |s, cx| s.cancel(cx));
    }
    let screens = Screen::all();
    if screens.is_empty() {
        super::toast::error(
            "No display found to capture. Check that a display is connected, then try again.",
            cx,
        );
        return;
    }
    if job.mode == CaptureMode::Screenshot {
        // Refresh the helper's window list while the user picks.
        cx.background_spawn(async { crate::media::warm_screenshots() })
            .detach();
    }
    let pointer = screens::pointer();
    let session = cx.new(|_| {
        let mut s = Session {
            kind,
            job,
            windows: if kind == PickKind::Window {
                screens::windows()
            } else {
                vec![]
            },
            screens: screens.clone(),
            pointer,
            drag: None,
            icons: HashMap::new(),
            overlays: vec![],
            closed: false,
        };
        s.point_at(pointer);
        s
    });
    let key_screen = screens
        .iter()
        .position(|s| s.frame.contains(pointer))
        .unwrap_or(0);
    let mut overlays = vec![];
    for (i, screen) in screens.into_iter().enumerate() {
        let opts = WindowOptions {
            titlebar: None,
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(screen.frame.w), px(screen.frame.h)),
            })),
            display_id: Some(DisplayId::new(screen.id as u64)),
            is_movable: false,
            focus: i == key_screen,
            ..Default::default()
        };
        let session = session.clone();
        let opened = cx.open_window(opts, move |window, cx| {
            native::frameless(window);
            native::cover_screen(window);
            let focus = cx.focus_handle();
            if i == key_screen {
                window.focus(&focus, cx);
            }
            cx.new(|cx| Overlay {
                _observe: cx.observe(&session, |_, _, cx| cx.notify()),
                session,
                screen,
                focus,
            })
        });
        if let Ok(h) = opened {
            overlays.push(h.into());
        }
    }
    session.update(cx, |s, _| s.overlays = overlays);
    cx.set_global(ActivePicker(Some(session.downgrade())));
    // Overlays that aren't key may get no mouse-move events while Cue is in the background,
    // so follow the pointer every frame as well.
    let weak = session.downgrade();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let open = weak.update(cx, |s, cx| {
                s.follow_pointer(cx);
                !s.closed
            });
            if !matches!(open, Ok(true)) {
                break;
            }
        }
    })
    .detach();
}

struct Overlay {
    session: Entity<Session>,
    screen: Screen,
    focus: FocusHandle,
    _observe: Subscription,
}

impl Overlay {
    /// Global rect to this overlay's local space.
    fn local(&self, r: Rect) -> Rect {
        Rect {
            x: r.x - self.screen.frame.x,
            y: r.y - self.screen.frame.y,
            ..r
        }
    }

    fn mouse_down(&mut self, p: (f32, f32), cx: &mut Context<Self>) {
        let id = self.screen.id;
        self.session.update(cx, |s, cx| {
            if s.closed {
                return;
            }
            s.point_at(p);
            match s.kind {
                PickKind::Window => {
                    if let Some(w) = s.hovered_window() {
                        let target = Target::Window(w.id);
                        s.pick(target, cx);
                    }
                }
                PickKind::Display => s.pick(Target::Display(id), cx),
                PickKind::Area => {
                    if let Some(screen) = s.screen_at(p) {
                        s.drag = Some(Drag {
                            screen,
                            from: p,
                            to: p,
                        });
                    }
                }
            }
            cx.notify();
        });
    }

    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| {
            let Some(d) = s.drag.take() else { return };
            let Some(screen) = s.screens.get(d.screen) else {
                if s.job.purpose == PickPurpose::Text {
                    crate::media::log_ocr_event("picker: release ignored; source display missing");
                }
                return;
            };
            let r = d.rect(screen);
            if r.w < MIN_AREA || r.h < MIN_AREA {
                if s.job.purpose == PickPurpose::Text {
                    crate::media::log_ocr_event(
                        "picker: release ignored; selection smaller than minimum",
                    );
                }
                cx.notify();
                return;
            }
            let target = Target::Area {
                display: screen.id,
                x: r.x - screen.frame.x,
                y: r.y - screen.frame.y,
                w: r.w,
                h: r.h,
            };
            if s.job.purpose == PickPurpose::Text {
                crate::media::log_ocr_event("picker: area selected; closing picker");
            }
            s.pick(target, cx);
        });
    }
}

/// Dark rounded label used for hints and the size readout.
fn pill() -> Div {
    h_flex()
        .h(px(30.))
        .px(px(12.))
        .gap(px(7.))
        .items_center()
        .rounded(px(R_CONTROL))
        .bg(hex(PILL))
        .border_1()
        .border_color(hex(PILL_EDGE))
        .shadow(vec![
            BoxShadow {
                color: hsla(0., 0., 1., 0.08),
                offset: point(px(0.), px(1.)),
                blur_radius: px(0.),
                spread_radius: px(0.),
                inset: true,
            },
            BoxShadow {
                color: hsla(0., 0., 0., 0.35),
                offset: point(px(0.), px(6.)),
                blur_radius: px(18.),
                spread_radius: px(0.),
                inset: false,
            },
        ])
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hex(0xffffffff))
        .whitespace_nowrap()
}

fn hint(icon_name: &'static str, text: &'static str) -> Div {
    pill().child(icon(icon_name, 13.0, ON_PILL)).child(text)
}

/// "Tap to capture" under the pointer, centred on it.
fn pointer_tip(p: (f32, f32), text: &'static str) -> impl IntoElement {
    const W: f32 = 240.0;
    div()
        .absolute()
        .left(px(p.0 - W / 2.0))
        .top(px(p.1 + 28.0))
        .w(px(W))
        .flex()
        .justify_center()
        .child(
            pill()
                .h(px(26.))
                .px(px(10.))
                .rounded(px(R_CONTROL))
                .text_size(px(12.))
                .child(text),
        )
}

/// Name and pixel size centred in `r` (local), with an optional app icon above.
fn caption(
    r: Rect,
    image: Option<Arc<Image>>,
    title: String,
    dims: (u32, u32),
) -> impl IntoElement {
    div()
        .absolute()
        .left(px(r.x))
        .top(px(r.y))
        .w(px(r.w))
        .h(px(r.h))
        .flex()
        .items_center()
        .justify_center()
        .child(
            v_flex()
                .items_center()
                .gap(px(4.))
                .when_some(image, |d, image| {
                    d.child(img(image).size(px(72.)).mb(px(6.)))
                })
                .child(
                    div()
                        .max_w(px(r.w.max(120.0) - 24.0))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(24.))
                        .line_height(px(30.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(hex(0xffffffff))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hex(0xffffffe0))
                        .child(format!("{} \u{00d7} {}", dims.0, dims.1)),
                ),
        )
}

/// The dragged area: dashed outline, eight handles, and its pixel size underneath.
fn area_frame(r: Rect, scale: f32, screen_h: f32) -> impl IntoElement {
    // Crop marks: an L at each corner, like a viewfinder, instead of round knobs.
    const ARM: f32 = 16.0;
    const T: f32 = 3.0;
    let mark = |x: f32, y: f32, right: bool, down: bool| {
        let (hx, vy) = (
            if right {
                x - ARM + T / 2.0
            } else {
                x - T / 2.0
            },
            if down { y - ARM + T / 2.0 } else { y - T / 2.0 },
        );
        let bar = |l: f32, t: f32, w: f32, h: f32| {
            div()
                .absolute()
                .left(px(l))
                .top(px(t))
                .w(px(w))
                .h(px(h))
                .rounded_full()
                .bg(hex(0xffffffff))
        };
        div()
            .child(bar(hx, y - T / 2.0, ARM, T))
            .child(bar(x - T / 2.0, vy, T, ARM))
    };
    let (w, h) = (r.w, r.h);
    let readout = |label: &'static str, v: f32| {
        h_flex()
            .gap(px(6.))
            .items_baseline()
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(hex(ON_PILL_DIM))
                    .child(label),
            )
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(12.5))
                    .child(format!("{}", (v * scale).round() as u32)),
            )
    };
    // Below the area, or tucked inside its bottom edge when the screen ends first.
    let below = r.y + h + 50.0 < screen_h;
    let size_top = if below {
        r.y + h + 12.0
    } else {
        r.y + h - 42.0
    };
    div()
        .child(
            div()
                .absolute()
                .left(px(r.x))
                .top(px(r.y))
                .w(px(w))
                .h(px(h))
                .border(px(1.))
                .border_color(hex(0x3b82f6d9)),
        )
        .children([
            mark(r.x, r.y, false, false),
            mark(r.x + w, r.y, true, false),
            mark(r.x, r.y + h, false, true),
            mark(r.x + w, r.y + h, true, true),
        ])
        .child(
            div()
                .absolute()
                .left(px(r.x + w / 2.0 - 150.0))
                .top(px(size_top))
                .w(px(300.))
                .flex()
                .justify_center()
                .child(
                    pill()
                        .px(px(4.))
                        .gap(px(2.))
                        .child(div().px(px(8.)).child(readout("W", w)))
                        .child(div().w(px(1.)).h(px(16.)).bg(hex(PILL_EDGE)))
                        .child(div().px(px(8.)).child(readout("H", h))),
                ),
        )
}

impl Render for Overlay {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.session.read(cx);
        let here = self.screen.frame.contains(s.pointer);
        let p = (
            s.pointer.0 - self.screen.frame.x,
            s.pointer.1 - self.screen.frame.y,
        );
        let kind = s.kind;
        let dragging = s.drag.is_some();
        let capturing_text = s.job.purpose == PickPurpose::Text;

        let mut root = div()
            .id("picker")
            .font_family(SANS)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(hex(CATCH))
            .when(kind == PickKind::Area, |d| d.cursor_crosshair())
            .when(kind != PickKind::Area, |d| d.cursor_pointer())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    this.session.update(cx, |s, cx| s.cancel(cx));
                }
            }))
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                this.session.update(cx, |s, cx| s.follow_pointer(cx));
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.mouse_down(screens::pointer(), cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.mouse_up(cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| this.session.update(cx, |s, cx| s.cancel(cx))),
            );

        match kind {
            PickKind::Window => {
                // Only the window under the pointer is tinted, matching its frame exactly.
                if let Some(w) = s.hovered_window() {
                    let r = self.local(w.frame);
                    let id = w.id;
                    root = root.child(
                        div()
                            .absolute()
                            .left(px(r.x))
                            .top(px(r.y))
                            .w(px(r.w))
                            .h(px(r.h))
                            .rounded(px(WINDOW_RADIUS))
                            .bg(hex(TINT))
                            .border_2()
                            .border_color(hex(WINDOW_EDGE))
                            .with_animation(
                                ("hover", id as usize),
                                Animation::new(Duration::from_millis(140))
                                    .with_easing(ease_out_quint()),
                                |d, t| d.opacity(0.4 + 0.6 * t),
                            ),
                    );
                    // The caption goes on the display holding the window's centre.
                    let owner = s
                        .screens
                        .iter()
                        .find(|sc| sc.frame.contains(w.frame.center()))
                        .unwrap_or(&self.screen);
                    if owner.id == self.screen.id {
                        let dims = (
                            (w.frame.w * owner.scale).round() as u32,
                            (w.frame.h * owner.scale).round() as u32,
                        );
                        let image = s.icons.get(&w.pid).cloned().flatten();
                        root = root.child(caption(r, image, w.app.clone(), dims));
                    }
                    if here {
                        root = root.child(pointer_tip(p, "Tap to capture"));
                    }
                }
            }
            PickKind::Display => {
                if here {
                    let full = Rect {
                        x: 0.0,
                        y: 0.0,
                        w: self.screen.frame.w,
                        h: self.screen.frame.h,
                    };
                    root = root
                        .child(
                            div().absolute().size_full().bg(hex(TINT)).with_animation(
                                ("display", self.screen.id as usize),
                                Animation::new(Duration::from_millis(160))
                                    .with_easing(ease_out_quint()),
                                |d, t| d.opacity(t),
                            ),
                        )
                        .child(caption(
                            full,
                            None,
                            self.screen.name.clone(),
                            self.screen.pixels(),
                        ))
                        .child(pointer_tip(p, "Tap to capture display"));
                }
            }
            PickKind::Area => {
                let drag = s
                    .drag
                    .and_then(|d| s.screens.get(d.screen).map(|sc| (d, sc)))
                    .filter(|(_, sc)| sc.id == self.screen.id);
                if let Some((d, sc)) = drag {
                    let r = self.local(d.rect(sc));
                    root = root.child(area_frame(r, sc.scale, sc.frame.h));
                }
            }
        }

        let hints = v_flex()
            .absolute()
            .top(px(self.screen.top_inset + 12.0))
            .right(px(14.))
            .items_end()
            .gap(px(8.))
            .when(kind == PickKind::Area && !dragging, |d| {
                d.child(if capturing_text {
                    hint("scan-text", "Drag to capture text")
                } else {
                    hint("square-dashed", "Drag to draw area")
                })
            })
            .child(
                hint("rotate-ccw", "Esc to exit")
                    .id("picker-exit")
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(
                        cx.listener(|this, _, _, cx| this.session.update(cx, |s, cx| s.cancel(cx))),
                    ),
            );
        root.child(hints).with_animation(
            "picker-in",
            Animation::new(Duration::from_millis(120)).with_easing(ease_out_quint()),
            |d, t| d.opacity(t),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Drag, Rect, Screen};

    fn screen() -> Screen {
        Screen {
            id: 1,
            name: "Test".into(),
            frame: Rect {
                x: 100.0,
                y: 0.0,
                w: 1000.0,
                h: 800.0,
            },
            scale: 2.0,
            top_inset: 0.0,
        }
    }

    #[test]
    fn drag_rect_normalises_direction() {
        let d = Drag {
            screen: 0,
            from: (500.0, 400.0),
            to: (300.0, 100.0),
        };
        assert_eq!(
            d.rect(&screen()),
            Rect {
                x: 300.0,
                y: 100.0,
                w: 200.0,
                h: 300.0
            }
        );
    }

    #[test]
    fn drag_rect_stays_on_its_display() {
        let d = Drag {
            screen: 0,
            from: (1000.0, 700.0),
            to: (1500.0, 900.0),
        };
        let r = d.rect(&screen());
        assert_eq!((r.x + r.w, r.y + r.h), (1100.0, 800.0));
        let d = Drag {
            screen: 0,
            from: (150.0, 50.0),
            to: (-40.0, -10.0),
        };
        let r = d.rect(&screen());
        assert_eq!((r.x, r.y), (100.0, 0.0));
    }
}
