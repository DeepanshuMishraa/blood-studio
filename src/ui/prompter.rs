//! The teleprompter: a black glass island that grows out of the MacBook notch while recording
//! and lights the script word by word as it is spoken. It belongs to Cue, so recordings leave
//! it out (see `native::frameless`).

use super::*;
use crate::prompter::{Heard, Hearing, Listener, Pace, Script, Tracker};
use gpui_kit::component::h_flex;
use std::time::{Duration, Instant};

/// Island width.
const W: f32 = 600.0;
/// Concave flare where the island meets the top of the screen.
const EAR: f32 = 10.0;
const BOTTOM_R: f32 = 28.0;
const FONT: f32 = 22.0;
const LINE: f32 = 32.0;
const ROWS: usize = 3;
const PAD_X: f32 = 34.0;
const BODY_TOP: f32 = 12.0;
const BODY_BOTTOM: f32 = 20.0;
/// Notch size used on screens without one: the island hangs from the menu bar like a notch.
const FALLBACK_NOTCH: (f32, f32) = (190.0, 32.0);

const OPEN: Duration = Duration::from_millis(620);
const CLOSE: Duration = Duration::from_millis(360);
const GLIDE: Duration = Duration::from_millis(160);
const LIGHT: Duration = Duration::from_millis(120);
const FRAME: Duration = Duration::from_millis(16);
/// Microphone level that counts as a voice, and how long one counts after it.
const VOICE: f32 = 0.3;
const VOICE_HOLD: Duration = Duration::from_millis(300);
/// Extra window height below the island, for its overshoot as it opens.
const OVERSHOOT: f32 = 16.0;

/// Unread, read and next-word ink on the island's black glass (always dark, in either theme).
const INK_UNREAD: f32 = 0.34;
const INK_READ: f32 = 0.94;

fn white(a: f32) -> Hsla {
    hsla(0., 0., 1., a)
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// Overshoots a little and settles, like the island it imitates.
fn ease_out_back(t: f32) -> f32 {
    let (c1, c3) = (1.2_f32, 2.2_f32);
    let u = t - 1.0;
    1.0 + c3 * u * u * u + c1 * u * u
}

fn progress(since: Instant, over: Duration) -> f32 {
    (since.elapsed().as_secs_f32() / over.as_secs_f32()).clamp(0.0, 1.0)
}

/// A value easing toward a target.
#[derive(Clone, Copy)]
struct Glide {
    from: f32,
    to: f32,
    at: Instant,
}

impl Glide {
    fn new(v: f32) -> Glide {
        Glide {
            from: v,
            to: v,
            at: Instant::now(),
        }
    }

    fn value(&self) -> f32 {
        self.from + (self.to - self.from) * ease_out_cubic(progress(self.at, GLIDE))
    }

    fn set(&mut self, to: f32) {
        if (to - self.to).abs() > f32::EPSILON {
            *self = Glide {
                from: self.value(),
                to,
                at: Instant::now(),
            };
        }
    }
}

/// Where a token sits: its line and x in the text column, and its width.
#[derive(Clone, Copy)]
struct Placed {
    line: usize,
    x: f32,
    w: f32,
}

#[derive(Clone, Debug, PartialEq)]
enum Listen {
    Starting,
    Downloading,
    Live,
    Failed(String),
}

pub struct Prompter {
    script: Script,
    tracker: Tracker,
    /// Where the caret shows the speaker, a little ahead of `tracker` while they talk.
    pace: Pace,
    shown: usize,
    /// When the microphone last heard a voice.
    voiced_at: Option<Instant>,
    hearing: Hearing,
    listener: Option<Listener>,
    listen: Listen,
    paused: bool,
    /// Measured layout of the script; filled on first render.
    placed: Vec<Placed>,
    /// When each token turned read.
    lit: Vec<Option<Instant>>,
    scroll: Glide,
    caret_x: Glide,
    caret_y: Glide,
    caret_w: Glide,
    level: f32,
    heard_level: f32,
    notch: (f32, f32),
    opened: Instant,
    closing: Option<Instant>,
    /// Recording time, for the clock in the left wing.
    clock: Duration,
    clock_from: Option<Instant>,
    /// System glass under the island, when AppKit could make one.
    glass: Option<native::Glass>,
    /// The (x, w, h) the glass was last cut to.
    glass_shape: (f32, f32, f32),
}

/// The open teleprompter, so the recording HUD can pause, restart and close it.
#[derive(Default)]
struct ActivePrompter(Option<WindowHandle<Prompter>>);
impl Global for ActivePrompter {}

fn height(band: f32) -> f32 {
    band + BODY_TOP + LINE * ROWS as f32 + BODY_BOTTOM
}

/// Show the teleprompter for `text`, listening to microphone `mic` (the default input when
/// None). Does nothing for a script with no words.
pub fn open(text: &str, mic: Option<String>, cx: &mut App) {
    let script = Script::parse(text);
    if script.is_empty() {
        return;
    }
    close_now(cx);
    let notch = native::notch();
    let (nw, nh) = notch.map(|n| (n.width, n.height)).unwrap_or(FALLBACK_NOTCH);
    let display = notch
        .and_then(|n| {
            cx.displays()
                .into_iter()
                .find(|d| u64::from(d.id()) == u64::from(n.display))
        })
        .or_else(|| cx.primary_display());
    let Some(display) = display else { return };
    let b = display.bounds();
    // Room under the island for its settle past full height.
    let h = height(nh) + OVERSHOOT;
    let opts = WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(b.origin.x + b.size.width / 2.0 - px(W / 2.0), b.origin.y),
            size: size(px(W), px(h)),
        })),
        display_id: Some(display.id()),
        is_movable: false,
        focus: false,
        ..Default::default()
    };
    let (listener, listen) = match Listener::start(mic.as_deref(), &script.vocabulary()) {
        Ok(l) => (Some(l), Listen::Starting),
        Err(e) => (None, Listen::Failed(e.to_string())),
    };
    let mut listener = Some(listener);
    let opened = cx.open_window(opts, move |window, cx| {
        native::frameless(window);
        native::pin_top_center(window);
        native::click_through(window);
        let glass = native::Glass::behind(window);
        let tokens = script.tokens.len();
        cx.new(|_| Prompter {
            script,
            tracker: Tracker::default(),
            pace: Pace::default(),
            shown: 0,
            voiced_at: None,
            hearing: Hearing::default(),
            listener: listener.take().flatten(),
            listen,
            paused: false,
            placed: vec![],
            lit: vec![None; tokens],
            scroll: Glide::new(0.0),
            caret_x: Glide::new(0.0),
            caret_y: Glide::new(0.0),
            caret_w: Glide::new(0.0),
            level: 0.0,
            heard_level: 0.0,
            notch: (nw, nh),
            opened: Instant::now(),
            closing: None,
            clock: Duration::ZERO,
            clock_from: Some(Instant::now()),
            glass,
            glass_shape: (0.0, 0.0, 0.0),
        })
    });
    let Ok(handle) = opened else { return };
    cx.set_global(ActivePrompter(Some(handle)));
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(FRAME).await;
            let alive = handle.update(cx, |p, window, cx| p.tick(window, cx));
            if !matches!(alive, Ok(true)) {
                break;
            }
        }
    })
    .detach();
}

fn active(cx: &App) -> Option<WindowHandle<Prompter>> {
    cx.try_global::<ActivePrompter>()?.0
}

/// Fold the teleprompter back into the notch and close it.
pub fn close(cx: &mut App) {
    if let Some(h) = active(cx) {
        let _ = h.update(cx, |p, _, _| {
            p.listener = None;
            p.closing.get_or_insert_with(Instant::now);
        });
    }
    cx.set_global(ActivePrompter(None));
}

fn close_now(cx: &mut App) {
    if let Some(h) = active(cx) {
        let _ = h.update(cx, |_, window, _| window.remove_window());
    }
    cx.set_global(ActivePrompter(None));
}

/// Stop following speech while the recording is paused.
pub fn set_paused(paused: bool, cx: &mut App) {
    if let Some(h) = active(cx) {
        let _ = h.update(cx, |p, _, _| {
            if p.paused == paused {
                return;
            }
            p.paused = paused;
            match (paused, p.clock_from.take()) {
                (true, Some(from)) => p.clock += from.elapsed(),
                (false, _) => p.clock_from = Some(Instant::now()),
                (true, None) => {}
            }
        });
    }
}

/// Back to the first word, for a restarted take.
pub fn restart(cx: &mut App) {
    if let Some(h) = active(cx) {
        let _ = h.update(cx, |p, _, _| {
            p.tracker = Tracker::default();
            p.pace = Pace::default();
            p.shown = 0;
            p.hearing.clear();
            p.lit.iter_mut().for_each(|l| *l = None);
            p.clock = Duration::ZERO;
            p.clock_from = Some(Instant::now());
            p.paused = false;
            p.sync_targets();
        });
    }
}

impl Prompter {
    /// One frame: take what the listener heard, move the place, redraw. False once closed.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(c) = self.closing
            && c.elapsed() >= CLOSE
        {
            window.remove_window();
            return false;
        }
        let heard = self
            .listener
            .as_ref()
            .map(Listener::drain)
            .unwrap_or_default();
        let mut moved = false;
        for h in heard {
            match h {
                Heard::Ready => self.listen = Listen::Live,
                Heard::Downloading => self.listen = Listen::Downloading,
                Heard::Level(l) => {
                    self.heard_level = if self.paused { 0.0 } else { l };
                    if self.heard_level > VOICE {
                        self.voiced_at = Some(Instant::now());
                    }
                }
                Heard::Failed(m) => {
                    self.listen = Listen::Failed(m);
                    self.listener = None;
                }
                Heard::Words { text, settled } => {
                    if self.paused {
                        continue;
                    }
                    self.listen = Listen::Live;
                    self.hearing.apply(&text, settled);
                    moved |= self.tracker.follow(&self.script, &self.hearing);
                }
            }
        }
        if moved {
            self.light_to(self.script.read_tokens(self.tracker.pos));
        }
        let voiced = self.voiced_at.is_some_and(|t| t.elapsed() < VOICE_HOLD);
        let shown = self
            .pace
            .update(self.tracker.pos, voiced, Instant::now(), self.script.len());
        if moved || shown != self.shown {
            self.shown = shown;
            self.sync_targets();
        }
        // Meter: quick to rise, slow to fall.
        let k = if self.heard_level > self.level {
            0.5
        } else {
            0.12
        };
        self.level += (self.heard_level - self.level) * k;
        cx.notify();
        true
    }

    /// Mark tokens before `read` as read (timing their fade in) and later ones as unread.
    fn light_to(&mut self, read: usize) {
        for (i, l) in self.lit.iter_mut().enumerate() {
            match (i < read, l.is_some()) {
                (true, false) => *l = Some(Instant::now()),
                (false, true) => *l = None,
                _ => {}
            }
        }
    }

    /// The token the speaker says next, if any is left.
    fn next_token(&self) -> Option<usize> {
        let read = self.script.read_tokens(self.shown);
        (read..self.script.tokens.len()).find(|&i| !self.script.tokens[i].key.is_empty())
    }

    /// Point the scroll and the caret at the next word.
    fn sync_targets(&mut self) {
        let Some(last) = self.placed.last().copied() else {
            return;
        };
        let at = self
            .next_token()
            .and_then(|i| self.placed.get(i).copied())
            .unwrap_or(last);
        self.scroll.set(at.line.saturating_sub(1) as f32 * LINE);
        self.caret_x.set(at.x);
        self.caret_y.set(at.line as f32 * LINE);
        self.caret_w.set(at.w);
    }

    /// Lay the script out in lines `width` wide, measuring each word in the island's font.
    fn layout(&mut self, width: f32, window: &mut Window) {
        let font = Font {
            weight: FontWeight::SEMIBOLD,
            ..font(SANS)
        };
        let measure = |s: &str| {
            let run = TextRun {
                len: s.len(),
                font: font.clone(),
                color: white(1.0),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(
                window
                    .text_system()
                    .shape_line(SharedString::from(s.to_string()), px(FONT), &[run], None)
                    .width,
            )
        };
        let space = measure("a b") - measure("ab");
        let (mut line, mut x) = (0usize, 0.0f32);
        self.placed = self
            .script
            .tokens
            .iter()
            .map(|t| {
                let w = measure(&t.text);
                let starts_line = x == 0.0;
                if !starts_line && (t.break_before || x + w > width) {
                    line += 1;
                    x = 0.0;
                }
                let p = Placed { line, x, w };
                x += w + space;
                p
            })
            .collect();
        let now = Instant::now();
        // Jump straight to the place without gliding there from the top.
        self.sync_targets();
        for g in [
            &mut self.scroll,
            &mut self.caret_x,
            &mut self.caret_y,
            &mut self.caret_w,
        ] {
            *g = Glide {
                from: g.to,
                to: g.to,
                at: now,
            };
        }
    }

    fn elapsed(&self) -> Duration {
        self.clock + self.clock_from.map(|f| f.elapsed()).unwrap_or_default()
    }

    /// The island's size right now, as it grows out of the notch or folds back in.
    fn shape(&self) -> (f32, f32, f32) {
        let (nw, nh) = self.notch;
        let full = height(nh);
        let t = match self.closing {
            Some(c) => 1.0 - ease_out_cubic(progress(c, CLOSE)),
            None => ease_out_back(progress(self.opened, OPEN)),
        };
        let w = nw + (W - nw) * t;
        let h = nh + (full - nh) * t;
        // Content shows once the island has mostly opened, and leaves first when it folds.
        let content = match self.closing {
            Some(c) => 1.0 - progress(c, CLOSE / 2),
            None => ((progress(self.opened, OPEN) - 0.4) / 0.5).clamp(0.0, 1.0),
        };
        (w.min(W), h, ease_out_cubic(content))
    }

    fn wings(&self, alpha: f32) -> impl IntoElement {
        let (nw, nh) = self.notch;
        let wing = (W - nw) / 2.0 - EAR;
        let secs = self.elapsed().as_secs();
        let pulse = if self.paused {
            0.35
        } else {
            0.55 + 0.45
                * (Instant::now().duration_since(self.opened).as_secs_f32() * 3.2)
                    .sin()
                    .abs()
        };
        let left = h_flex()
            .w(px(wing))
            .h_full()
            .pl(px(22.))
            .gap(px(8.))
            .items_center()
            .child(
                div()
                    .size(px(8.))
                    .rounded_full()
                    .bg(raw(SIGNAL).opacity(pulse)),
            )
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(white(0.86))
                    .child(format!("{}:{:02}", secs / 60, secs % 60)),
            );
        let status = match &self.listen {
            Listen::Starting => Some("Listening…"),
            Listen::Downloading => Some("Getting voice model…"),
            Listen::Failed(_) => Some("Not listening"),
            Listen::Live if self.paused => Some("Paused"),
            Listen::Live => None,
        };
        let right = h_flex()
            .w(px(wing))
            .h_full()
            .pr(px(24.))
            .justify_end()
            .items_center()
            .child(match status {
                Some(s) => div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(white(0.5))
                    .child(s)
                    .into_any_element(),
                None => self.meter().into_any_element(),
            });
        h_flex()
            .absolute()
            .top_0()
            .left(px(EAR))
            .right(px(EAR))
            .h(px(nh))
            .justify_between()
            .opacity(alpha)
            .child(left)
            .child(right)
    }

    /// Five bars that breathe with the microphone.
    fn meter(&self) -> impl IntoElement {
        let t = self.opened.elapsed().as_secs_f32();
        h_flex()
            .h(px(16.))
            .gap(px(3.))
            .items_center()
            .children((0..5).map(|i| {
                let shape = [0.55, 0.85, 1.0, 0.75, 0.5][i];
                let wobble = 0.75 + 0.25 * (t * 9.0 + i as f32 * 1.7).sin();
                let h = 3.0 + 13.0 * (self.level * shape * wobble).clamp(0.0, 1.0);
                div()
                    .w(px(3.))
                    .h(px(h))
                    .rounded(px(1.5))
                    .bg(white(0.4 + 0.5 * self.level))
            }))
    }

    fn text(&self, alpha: f32) -> impl IntoElement {
        let (_, nh) = self.notch;
        let read = self.script.read_tokens(self.tracker.pos);
        let next = self.next_token();
        let scroll = self.scroll.value();
        let words = self.script.tokens.iter().enumerate().filter_map(|(i, t)| {
            let p = self.placed.get(i)?;
            let y = p.line as f32 * LINE - scroll;
            // Only the rows in view, plus one either side for the glide.
            if y < -LINE * 2.0 || y > LINE * (ROWS as f32 + 1.0) {
                return None;
            }
            let ink = match (i < read, self.lit.get(i).copied().flatten()) {
                (true, Some(at)) => {
                    INK_UNREAD + (INK_READ - INK_UNREAD) * ease_out_cubic(progress(at, LIGHT))
                }
                (true, None) => INK_READ,
                (false, _) if Some(i) == next => 0.72,
                (false, _) => INK_UNREAD,
            };
            // Words scrolling past the top or bottom row fade out on their own, without a band.
            let edge = ((y + LINE) / LINE).min((LINE * ROWS as f32 - y) / LINE);
            let ink = ink * edge.clamp(0.0, 1.0);
            Some(
                div()
                    .absolute()
                    .left(px(p.x))
                    .top(px(y))
                    .h(px(LINE))
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .text_color(white(ink))
                    .child(t.text.clone()),
            )
        });
        let caret = next.map(|_| {
            div()
                .absolute()
                .left(px(self.caret_x.value() - 7.0))
                .top(px(self.caret_y.value() - scroll + 3.0))
                .w(px(self.caret_w.value() + 14.0))
                .h(px(LINE - 6.0))
                .rounded(px(9.))
                .bg(white(0.11))
                .border_1()
                .border_color(white(0.09))
        });
        let failed = match &self.listen {
            Listen::Failed(m) => Some(m.clone()),
            _ => None,
        };
        div()
            .absolute()
            .top(px(nh + BODY_TOP))
            .left(px(EAR + PAD_X))
            .right(px(EAR + PAD_X))
            .h(px(LINE * ROWS as f32))
            .overflow_hidden()
            .opacity(alpha)
            .font_family(SANS)
            .text_size(px(FONT))
            .font_weight(FontWeight::SEMIBOLD)
            .children(caret)
            .children(words)
            .children(failed.map(|m| {
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(hsla(0., 0., 0., 0.82))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(white(0.7))
                    .text_center()
                    .child(m)
            }))
    }
}

/// The island's outline in a `w`×`h` box at `x`: flush with the top of the screen, flaring
/// out into it at the corners, rounded underneath. Open along the top edge.
fn island(x: f32, w: f32, h: f32) -> [native::Seg; 8] {
    use native::Seg::{Line, Move, Quad};
    let e = EAR.min(w / 4.0);
    let r = BOTTOM_R
        .min((h - e) / 2.0)
        .min((w - 2.0 * e) / 2.0)
        .max(0.0);
    [
        Move(x, 0.0),
        Quad {
            to: (x + e, e),
            ctrl: (x + e, 0.0),
        },
        Line(x + e, h - r),
        Quad {
            to: (x + e + r, h),
            ctrl: (x + e, h),
        },
        Line(x + w - e - r, h),
        Quad {
            to: (x + w - e, h - r),
            ctrl: (x + w - e, h),
        },
        Line(x + w - e, e),
        Quad {
            to: (x + w, 0.0),
            ctrl: (x + w - e, 0.0),
        },
    ]
}

/// `island` as a GPUI path in `b`, filled (closed) or as a 1px stroke along its edge.
fn outline(b: Bounds<Pixels>, x: f32, w: f32, h: f32, close: bool) -> PathBuilder {
    use native::Seg;
    let o = b.origin;
    let at = |(dx, dy): (f32, f32)| point(o.x + px(dx), o.y + px(dy));
    let mut p = if close {
        PathBuilder::fill()
    } else {
        PathBuilder::stroke(px(1.0))
    };
    for s in island(x, w, h) {
        match s {
            Seg::Move(x, y) => p.move_to(at((x, y))),
            Seg::Line(x, y) => p.line_to(at((x, y))),
            Seg::Quad { to, ctrl } => p.curve_to(at(to), at(ctrl)),
        }
    }
    if close {
        p.close();
    }
    p
}

impl Render for Prompter {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.placed.is_empty() {
            self.layout(W - 2.0 * (EAR + PAD_X), window);
        }
        let (w, h, alpha) = self.shape();
        let x = (W - w) / 2.0;
        if let Some(g) = &self.glass
            && self.glass_shape != (x, w, h)
        {
            g.shape(&island(x, w, h));
            self.glass_shape = (x, w, h);
        }
        // Solid black where the island meets the notch, clearing into the glass below it.
        let nh = self.notch.1;
        let black_to = (nh / h).clamp(0.0, 1.0);
        let clear_at = ((nh + 22.0) / h).clamp(black_to, 1.0);
        let base = if self.glass.is_some() { 0.0 } else { 0.92 };
        let body = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                if let Ok(path) = outline(bounds, x, w, h, true).build() {
                    window.paint_path(
                        path,
                        linear_gradient(
                            180.,
                            linear_color_stop(hsla(0., 0., 0., 1.), black_to),
                            linear_color_stop(hsla(0., 0., 0., base), clear_at),
                        ),
                    );
                }
                // Specular rim: light catching the lower edge of the glass.
                if let Ok(rim) = outline(bounds, x, w, h - 0.5, false).build() {
                    window.paint_path(
                        rim,
                        linear_gradient(
                            180.,
                            linear_color_stop(white(0.0), 0.35),
                            linear_color_stop(white(0.22), 1.),
                        ),
                    );
                }
            },
        )
        .absolute()
        .inset_0();
        div()
            .size_full()
            .relative()
            .font_family(SANS)
            .child(body)
            .when(alpha > 0.0, |d| {
                d.child(self.wings(alpha)).child(self.text(alpha))
            })
    }
}
