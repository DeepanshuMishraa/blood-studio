//! Live preview for the Cursor > Movement settings: a cursor flicking between two marks,
//! driven by the same spring the renderer uses, so Tilt, Snappiness, Drag and Weight show
//! exactly as they will export. It is its own view because it animates forever; inside the
//! editor view it would re-render the whole editor every frame.

use super::*;
use crate::cursor::CursorTrack;
use crate::project::{Cursor, CursorMotion, Source, SourceKind};
use gpui_kit::prelude::FluentBuilder as _;
use std::rc::Rc;
use std::time::Duration;

/// How long the simulated hand takes to flick across, and how long it rests at each end.
const FLICK: f64 = 0.25;
const HOLD: f64 = 1.05;
const PERIOD: f64 = 2.0 * (FLICK + HOLD);
/// Samples per second of the precomputed loop.
const RATE: f64 = 120.0;
/// Where the two marks sit, as fractions of the pad width.
const LEFT: f32 = 0.16;
const RIGHT: f32 = 0.84;
const BOX: f32 = 56.0;
const MARK_BLUE: u32 = 0x0a9cf5;
const PAD: u32 = 0x3a3a3d;
/// Ghost copies drawn for the motion blur hint.
const GHOSTS: usize = 6;

#[derive(Clone, Copy)]
struct Frame {
    /// 0 at the left mark, 1 at the right (springs overshoot past either).
    x: f32,
    /// Lean in degrees, including the cursor's fixed rotation.
    angle: f32,
}

/// Everything the loop depends on; it's resimulated when any of it changes.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    motion: CursorMotion,
    rotate: f32,
}

pub struct MovementPreview {
    key: Option<Key>,
    frames: Rc<Vec<Frame>>,
    /// Shutter in seconds for the blur hint; 0 when motion blur is off.
    shutter: f64,
}

impl MovementPreview {
    pub fn new() -> MovementPreview {
        MovementPreview {
            key: None,
            frames: Rc::new(vec![]),
            shutter: 0.0,
        }
    }

    /// Follow the project's cursor settings. Cheap when nothing changed.
    pub fn sync(&mut self, cursor: &Cursor) {
        self.shutter = cursor.shutter_secs();
        let key = Key {
            motion: cursor.motion,
            rotate: cursor.rotate,
        };
        if self.key != Some(key) {
            self.frames = Rc::new(simulate(key));
            self.key = Some(key);
        }
    }
}

/// One loop of the cursor chasing a hand that flicks right, rests, flicks left, rests.
fn simulate(key: Key) -> Vec<Frame> {
    let src = Source {
        kind: SourceKind::Recording,
        width: 1,
        height: 1,
        fps: 60.0,
        duration: 4.0 * HOLD + 3.0 * FLICK,
        has_camera: false,
        camera_offset: 0.0,
        has_system_audio: false,
        has_mic: false,
        points_w: 1.0,
        points_h: 1.0,
    };
    // Rest, flick right, rest, flick left, rest, flick right. The loop is [HOLD, HOLD + PERIOD]:
    // it starts settled at the left mark and ends there just as the next flick begins.
    let (h, f) = (HOLD, FLICK);
    let events = [
        (0.0, 0.0),
        (h, 0.0),
        (h + f, 1.0),
        (2.0 * h + f, 1.0),
        (2.0 * h + 2.0 * f, 0.0),
        (3.0 * h + 2.0 * f, 0.0),
        (3.0 * h + 3.0 * f, 1.0),
        (4.0 * h + 3.0 * f, 1.0),
    ]
    .map(|(t, x)| (t, x as f32, 0.5f32, "move".to_string()))
    .to_vec();
    let mut track = CursorTrack::from_events(events, &src);
    track.rebuild(key.motion);
    let n = (PERIOD * RATE) as usize;
    (0..n)
        .map(|i| {
            let (x, _, vx, _) = track
                .at(HOLD + i as f64 / RATE)
                .unwrap_or((0.0, 0.5, 0.0, 0.0));
            // Same lean as the renderer: velocity-driven, scaled by Tilt.
            let lean = (vx * 6.0).clamp(-25.0, 25.0) * key.motion.tilt / 100.0;
            Frame {
                x,
                angle: key.rotate + lean,
            }
        })
        .collect()
}

fn frame_at(frames: &[Frame], i: isize) -> Frame {
    let n = frames.len() as isize;
    frames[i.rem_euclid(n.max(1)) as usize]
}

/// The cursor art: white outline under a black body, leaning by `angle` degrees.
fn cursor_art(angle: f32, opacity: f32) -> Div {
    let rot = Transformation::rotate(radians(angle.to_radians()));
    div()
        .absolute()
        .size(px(30.))
        .left(px((BOX - 30.0) / 2.0 + 3.0))
        .top(px((BOX - 30.0) / 2.0 + 2.0))
        .opacity(opacity)
        .child(
            svg()
                .path("icons/cursor-halo.svg")
                .absolute()
                .size_full()
                .text_color(rgb(0xffffff))
                .with_transformation(rot),
        )
        .child(
            svg()
                .path("icons/cursor-body.svg")
                .absolute()
                .size_full()
                .text_color(rgb(0x000000))
                .with_transformation(rot),
        )
}

/// A box-sized slot centred on the track at `f`'s position.
fn slot(f: Frame) -> Div {
    div()
        .absolute()
        .left(relative(LEFT + (RIGHT - LEFT) * f.x))
        .top(relative(0.5))
        .ml(px(-BOX / 2.0))
        .mt(px(-BOX / 2.0))
        .size(px(BOX))
}

/// Box around the cursor with crop marks at its corners, like the reference.
fn cursor_box(f: Frame) -> Div {
    let mark = |l: bool, t: bool| {
        icon("plus", 12.0, 0xffffff)
            .absolute()
            .when(l, |d| d.left(px(-6.)))
            .when(!l, |d| d.right(px(-6.)))
            .when(t, |d| d.top(px(-6.)))
            .when(!t, |d| d.bottom(px(-6.)))
    };
    slot(f)
        .rounded(px(4.))
        .bg(ca(0xffffff0f))
        .child(mark(true, true))
        .child(mark(false, true))
        .child(mark(true, false))
        .child(mark(false, false))
        .child(cursor_art(f.angle, 1.0))
}

impl Render for MovementPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let frames = self.frames.clone();
        let shutter = self.shutter;
        let line = ca(0xffffff38);
        div()
            .id("movement-preview")
            .relative()
            .w_full()
            .h(px(150.))
            .rounded(px(12.))
            // A raised well, lighter than the panel, like the reference.
            .bg(c(PAD))
            .overflow_hidden()
            // Track, centre tick and the two marks the cursor travels between.
            .child(
                div()
                    .absolute()
                    .left(relative(0.06))
                    .right(relative(0.06))
                    .top(relative(0.5))
                    .h(px(1.))
                    .bg(line),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(0.5))
                    .top(px(12.))
                    .bottom(px(12.))
                    .w(px(1.))
                    .bg(line),
            )
            .children([0.06f32, 0.94].map(|at| {
                div()
                    .absolute()
                    .left(relative(at))
                    .top(relative(0.5))
                    .ml(px(-4.5))
                    .mt(px(-4.5))
                    .size(px(9.))
                    .rounded_full()
                    // The marks stay blue whatever the app accent, as in the reference.
                    .bg(c(MARK_BLUE))
            }))
            .child(div().absolute().size_full().with_animation(
                "movement-loop",
                Animation::new(Duration::from_secs_f64(PERIOD)).repeat(),
                move |d, t| {
                    if frames.is_empty() {
                        return d;
                    }
                    let i = (t as f64 * frames.len() as f64) as isize;
                    let now = frame_at(&frames, i);
                    // Motion blur hint: faint copies at earlier instants in the shutter.
                    let span = shutter * RATE;
                    let ghosts = (1..=GHOSTS).filter(|_| span >= 1.0).filter_map(|k| {
                        let back = (span * k as f64 / GHOSTS as f64).round() as isize;
                        let g = frame_at(&frames, i - back);
                        ((g.x - now.x).abs() > 0.002)
                            .then(|| slot(g).child(cursor_art(g.angle, 0.14)))
                    });
                    d.children(ghosts).child(cursor_box(now))
                },
            ))
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui exports its own `test` attribute.
    use super::{CursorMotion, Frame, Key, simulate};

    fn run(motion: CursorMotion) -> Vec<Frame> {
        simulate(Key {
            motion,
            rotate: 0.0,
        })
    }

    #[test]
    fn loop_is_seamless_and_crosses_the_track() {
        let f = run(CursorMotion::DEFAULT);
        let (first, last) = (f[0], f[f.len() - 1]);
        assert!(first.x.abs() < 0.01, "starts at {}", first.x);
        assert!(last.x.abs() < 0.02, "ends at {}", last.x);
        assert!(f.iter().any(|s| s.x > 0.98), "never reached the right mark");
    }

    #[test]
    fn looser_spring_overshoots_and_leans() {
        let loose = CursorMotion {
            drag: 8.0,
            ..CursorMotion::DEFAULT
        };
        let peak = run(loose).iter().map(|s| s.x).fold(0.0f32, f32::max);
        assert!(peak > 1.02, "peak {peak}");
        let lean = run(CursorMotion::DEFAULT)
            .iter()
            .map(|s| s.angle.abs())
            .fold(0.0f32, f32::max);
        assert!(lean > 5.0, "max lean {lean}");
        let flat = run(CursorMotion {
            tilt: 0.0,
            ..CursorMotion::DEFAULT
        });
        assert!(flat.iter().all(|s| s.angle == 0.0));
    }
}
