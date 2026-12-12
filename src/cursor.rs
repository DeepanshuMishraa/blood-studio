//! Recorded pointer track: spring smoothing, click detection, auto-zoom blocks.

use crate::project::{CursorMotion, Source, ZoomBlock};
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
struct RawFile {
    events: Vec<RawEvent>,
}

#[derive(Deserialize)]
pub(crate) struct RawEvent {
    t: f64,
    x: f32,
    y: f32,
    k: EventKind,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum EventKind {
    Down,
    Up,
    Scroll,
    #[serde(other)]
    Move,
}

#[derive(Clone, Copy, Debug)]
pub struct Pt {
    pub t: f64,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
}

const HZ: f64 = 240.0;
/// Time constant of the pre-filter on the raw pointer path, in seconds.
const PRE_TAU: f32 = 0.025;
/// Time constant of each camera-follow stage, in seconds. Two stages of 0.25 s lag about as
/// much as the old single 0.45 s stage, but start and stop gently.
const FOLLOW_TAU: f32 = 0.25;

/// Seconds a hidden cursor fades in over, ending as the pointer starts to move.
const IDLE_FADE_IN: f64 = 0.15;
/// Seconds a resting cursor stays after the pointer stops, while the spring settles.
const IDLE_HOLD: f64 = 0.6;
/// Seconds a resting cursor then fades out over.
const IDLE_FADE_OUT: f64 = 0.35;
/// Pauses shorter than this don't split a movement span.
const IDLE_GAP: f64 = 0.4;
/// Smallest step, in source-normalised units, that counts as moving (filters sensor jitter).
const MOVE_EPS: f32 = 0.0015;

/// Smoothstep of `x` clamped to 0..1.
fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Spans of `raw` (sorted by time) in which the pointer moved, merged across short pauses.
fn movement_spans(raw: &[Pt]) -> Vec<(f64, f64)> {
    let mut spans: Vec<(f64, f64)> = vec![];
    for w in raw.windows(2) {
        let (a, b) = (w[0], w[1]);
        if (b.x - a.x).abs().max((b.y - a.y).abs()) < MOVE_EPS {
            continue;
        }
        // Events only arrive while the pointer moves, so a long gap before `b` was rest: the
        // move happened just before `b`.
        let start = a.t.max(b.t - 1.0 / 60.0);
        match spans.last_mut() {
            Some(last) if start - last.1 < IDLE_GAP => last.1 = b.t,
            _ => spans.push((start, b.t)),
        }
    }
    spans
}

pub struct CursorTrack {
    pub raw: Vec<Pt>,
    pub clicks: Vec<Pt>,
    pub releases: Vec<Pt>,
    /// Counts of downs and ups strictly before each second, for direct seeks.
    button_offsets: Vec<(usize, usize)>,
    /// Source-time spans in which the pointer was moving, merged across short pauses.
    moves: Vec<(f64, f64)>,
    smooth: Vec<Sample>,
    follow: Vec<(f32, f32)>,
    motion: Option<CursorMotion>,
    duration: f64,
}

impl CursorTrack {
    pub fn load(path: &Path, src: &Source) -> Option<CursorTrack> {
        let f: RawFile = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        Some(Self::from_samples(f.events, src))
    }

    pub fn from_events(events: Vec<(f64, f32, f32, String)>, src: &Source) -> CursorTrack {
        Self::from_samples(
            events.into_iter().map(|(t, x, y, k)| RawEvent {
                t,
                x,
                y,
                k: match k.as_str() {
                    "down" => EventKind::Down,
                    "up" => EventKind::Up,
                    "scroll" => EventKind::Scroll,
                    _ => EventKind::Move,
                },
            }),
            src,
        )
    }

    fn from_samples(events: impl IntoIterator<Item = RawEvent>, src: &Source) -> CursorTrack {
        let (pw, ph) = (src.points_w.max(1.0), src.points_h.max(1.0));
        let events = events.into_iter();
        let mut raw = Vec::with_capacity(events.size_hint().0);
        let mut clicks = vec![];
        let mut releases = vec![];
        for RawEvent { t, x, y, k } in events {
            let p = Pt {
                t,
                x: (x / pw).clamp(0.0, 1.0),
                y: (y / ph).clamp(0.0, 1.0),
            };
            match k {
                EventKind::Down => clicks.push(p),
                EventKind::Up => releases.push(p),
                EventKind::Scroll => continue,
                EventKind::Move => {}
            }
            raw.push(p);
        }
        raw.sort_by(|a, b| a.t.total_cmp(&b.t));
        clicks.sort_by(|a, b| a.t.total_cmp(&b.t));
        releases.sort_by(|a, b| a.t.total_cmp(&b.t));
        // Bound the index by the number of events, even for a corrupt timestamp
        // or hours of silence. The final bucket covers the remaining time.
        let mut button_offsets = vec![(0, 0)];
        let (mut down, mut up) = (0, 0);
        for second in 1..=clicks.len().max(releases.len()) {
            while clicks.get(down).is_some_and(|p| p.t < second as f64) {
                down += 1;
            }
            while releases.get(up).is_some_and(|p| p.t < second as f64) {
                up += 1;
            }
            button_offsets.push((down, up));
            if down == clicks.len() && up == releases.len() {
                break;
            }
        }
        let moves = movement_spans(&raw);
        CursorTrack {
            raw,
            clicks,
            releases,
            button_offsets,
            moves,
            smooth: vec![],
            follow: vec![],
            motion: None,
            duration: src.duration,
        }
    }

    fn raw_at(&self, t: f64, next: &mut usize) -> (f32, f32) {
        if self.raw.is_empty() {
            return (0.5, 0.5);
        }
        // Spring samples visit increasing times, so walk the input only once.
        while self.raw.get(*next).is_some_and(|p| p.t <= t) {
            *next += 1;
        }
        let i = *next;
        if i == 0 {
            return (self.raw[0].x, self.raw[0].y);
        }
        if i >= self.raw.len() {
            let l = self.raw[self.raw.len() - 1];
            return (l.x, l.y);
        }
        let (a, b) = (self.raw[i - 1], self.raw[i]);
        let f = ((t - a.t) / (b.t - a.t).max(1e-6)) as f32;
        (a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f)
    }

    /// Run the spring (and the slower camera-follow filter) over the whole recording.
    pub fn rebuild(&mut self, m: CursorMotion) {
        if self.motion == Some(m) && !self.smooth.is_empty() {
            return;
        }
        let n = (self.duration * HZ).ceil() as usize + 1;
        let dt = (1.0 / HZ) as f32;
        let k = m.snappiness.max(1.0);
        let c = m.drag.max(0.0);
        let mass = m.weight.max(0.05);
        let mut next = 0;
        let (x0, y0) = self.raw_at(0.0, &mut next);
        let mut s = Sample {
            x: x0,
            y: y0,
            vx: 0.0,
            vy: 0.0,
        };
        let mut f = (x0, y0);
        let mut g = (x0, y0);
        let mut aim = (x0, y0);
        // Pointer events arrive at the mouse's report rate and jitter by a point or two; a
        // short low-pass turns the stepped path into a continuous one before the spring sees it.
        let pre = 1.0 - (-dt / PRE_TAU).exp();
        // Camera follow: two low-pass stages in a row (critically damped), so a pan gathers
        // pace and settles instead of leaving at full speed.
        let cam = 1.0 - (-dt / FOLLOW_TAU).exp();
        self.smooth.clear();
        self.follow.clear();
        self.smooth.reserve(n);
        self.follow.reserve(n);
        for i in 0..n {
            let (rx, ry) = self.raw_at(i as f64 / HZ, &mut next);
            aim.0 += (rx - aim.0) * pre;
            aim.1 += (ry - aim.1) * pre;
            let (tx, ty) = aim;
            // Sub-step for stability at high stiffness.
            for _ in 0..2 {
                let h = dt / 2.0;
                let ax = (k * (tx - s.x) - c * s.vx) / mass;
                let ay = (k * (ty - s.y) - c * s.vy) / mass;
                s.vx += ax * h;
                s.vy += ay * h;
                s.x += s.vx * h;
                s.y += s.vy * h;
            }
            g.0 += (s.x - g.0) * cam;
            g.1 += (s.y - g.1) * cam;
            f.0 += (g.0 - f.0) * cam;
            f.1 += (g.1 - f.1) * cam;
            self.smooth.push(s);
            self.follow.push(f);
        }
        self.motion = Some(m);
    }

    fn idx(&self, t: f64) -> (usize, f32) {
        let p = (t.max(0.0) * HZ).min((self.smooth.len().max(1) - 1) as f64);
        let i = p.floor() as usize;
        (i, (p - i as f64) as f32)
    }

    /// Smoothed position (source-normalised) and velocity (per second).
    pub fn at(&self, t: f64) -> Option<(f32, f32, f32, f32)> {
        if self.smooth.is_empty() {
            return None;
        }
        let (i, f) = self.idx(t);
        let a = self.smooth[i];
        let b = self.smooth[(i + 1).min(self.smooth.len() - 1)];
        Some((
            a.x + (b.x - a.x) * f,
            a.y + (b.y - a.y) * f,
            a.vx + (b.vx - a.vx) * f,
            a.vy + (b.vy - a.vy) * f,
        ))
    }

    pub fn follow_at(&self, t: f64) -> Option<(f32, f32)> {
        if self.follow.is_empty() {
            return None;
        }
        let (i, f) = self.idx(t);
        let a = self.follow[i];
        let b = self.follow[(i + 1).min(self.follow.len() - 1)];
        Some((a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f))
    }

    /// 0..1 visibility at source time `t` for a cursor that hides while it rests: it fades in
    /// just before the pointer starts moving, stays while it moves (and the spring settles),
    /// then fades out.
    pub fn idle_visibility(&self, t: f64) -> f32 {
        let i = self.moves.partition_point(|&(_, e)| e < t);
        // Only the spans on either side of `t` can reach it.
        let near = i.saturating_sub(1)..(i + 1).min(self.moves.len());
        self.moves[near]
            .iter()
            .map(|&(a, b)| {
                if t < a {
                    1.0 - smooth(((a - t) / IDLE_FADE_IN) as f32)
                } else if t <= b + IDLE_HOLD {
                    1.0
                } else {
                    1.0 - smooth(((t - b - IDLE_HOLD) / IDLE_FADE_OUT) as f32)
                }
            })
            .fold(0.0, f32::max)
    }

    fn button_counts(&self, t: f64) -> (usize, usize) {
        let second = (t as usize).min(self.button_offsets.len() - 1);
        let (d, u) = self.button_offsets[second];
        let (end_d, end_u) = self
            .button_offsets
            .get(second + 1)
            .copied()
            .unwrap_or((self.clicks.len(), self.releases.len()));
        (
            d + self.clicks[d..end_d].partition_point(|c| c.t <= t),
            u + self.releases[u..end_u].partition_point(|r| r.t <= t),
        )
    }

    pub fn pressed(&self, t: f64) -> bool {
        let (down, up) = self.button_counts(t);
        if down == 0 {
            return false;
        }
        let last = self.clicks[down - 1].t;
        up == 0 || self.releases[up - 1].t <= last
    }

    /// Click ripples alive at `t`: (x, y, age 0..1).
    pub fn ripples(&self, t: f64) -> Vec<(f32, f32, f32)> {
        const LIFE: f64 = 0.55;
        let (end, _) = self.button_counts(t);
        let mut first = end;
        while first > 0 && t - self.clicks[first - 1].t < LIFE {
            first -= 1;
        }
        self.clicks[first..end]
            .iter()
            .map(|c| (c.x, c.y, ((t - c.t) / LIFE) as f32))
            .collect()
    }

    pub fn auto_blocks(&self, duration: f64, scale: f32) -> Vec<ZoomBlock> {
        auto_blocks(self.clicks.iter().map(|p| p.t), duration, scale)
    }
}

/// During import only button times matter. Don't normalise, sort or compute
/// movement spans for the whole recording just to place its initial zooms.
pub(crate) fn recorded_blocks(events: &[RawEvent], duration: f64, scale: f32) -> Vec<ZoomBlock> {
    let mut times = events
        .iter()
        .filter(|e| e.k == EventKind::Down)
        .map(|e| e.t)
        .collect::<Vec<_>>();
    times.sort_by(f64::total_cmp);
    auto_blocks(times, duration, scale)
}

/// Zoom regions around click activity: nearby clicks share one block.
pub fn auto_blocks(
    times: impl IntoIterator<Item = f64>,
    duration: f64,
    scale: f32,
) -> Vec<ZoomBlock> {
    let mut blocks: Vec<ZoomBlock> = vec![];
    for t in times {
        let (s, e) = ((t - 0.7).max(0.0), (t + 1.6).min(duration));
        if e - s < 0.3 {
            continue;
        }
        match blocks.last_mut() {
            Some(b) if s <= b.end + 1.0 => b.end = e.max(b.end),
            _ => blocks.push(ZoomBlock {
                start: s,
                end: e,
                scale,
                focus: None,
                ..ZoomBlock::default()
            }),
        }
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::SourceKind;

    fn src() -> Source {
        Source {
            kind: SourceKind::Recording,
            width: 100,
            height: 100,
            fps: 60.0,
            duration: 10.0,
            has_camera: false,
            camera_offset: 0.0,
            has_system_audio: false,
            has_mic: false,
            points_w: 100.0,
            points_h: 100.0,
        }
    }

    fn track(events: &[(f64, f32, f32, &str)]) -> CursorTrack {
        CursorTrack::from_events(
            events
                .iter()
                .map(|(t, x, y, k)| (*t, *x, *y, k.to_string()))
                .collect(),
            &src(),
        )
    }

    #[test]
    fn idle_cursor_fades_out_and_returns_when_it_moves() {
        let t = track(&[
            (1.0, 10.0, 10.0, "move"),
            (1.1, 20.0, 10.0, "move"),
            (1.2, 30.0, 10.0, "move"),
            // Resting at the same spot (jitter-free repeats) ...
            (3.0, 30.0, 10.0, "move"),
            // ... then moving again after a long pause.
            (6.0, 40.0, 10.0, "move"),
            (6.1, 50.0, 10.0, "move"),
        ]);
        assert_eq!(t.idle_visibility(0.0), 0.0, "hidden before the first move");
        assert_eq!(t.idle_visibility(1.15), 1.0, "shown while moving");
        let fading = t.idle_visibility(1.2 + IDLE_HOLD + IDLE_FADE_OUT / 2.0);
        assert!(
            fading > 0.0 && fading < 1.0,
            "fades out after resting: {fading}"
        );
        assert_eq!(t.idle_visibility(4.5), 0.0, "hidden while resting");
        let arriving = t.idle_visibility(6.0 - 1.0 / 60.0 - IDLE_FADE_IN / 2.0);
        assert!(
            arriving > 0.0 && arriving < 1.0,
            "fades in before moving: {arriving}"
        );
        assert_eq!(t.idle_visibility(6.05), 1.0);
    }

    #[test]
    fn spring_converges_to_target() {
        let mut t = track(&[(0.0, 10.0, 10.0, "move"), (0.1, 90.0, 90.0, "move")]);
        t.rebuild(CursorMotion::DEFAULT);
        let (x, y, _, _) = t.at(3.0).unwrap();
        assert!(
            (x - 0.9).abs() < 0.01 && (y - 0.9).abs() < 0.01,
            "got {x},{y}"
        );
    }

    #[test]
    fn spring_lags_behind_raw_motion() {
        let mut t = track(&[(0.0, 0.0, 0.0, "move"), (0.05, 100.0, 100.0, "move")]);
        t.rebuild(CursorMotion::DEFAULT);
        let (x, _, vx, _) = t.at(0.05).unwrap();
        assert!(
            x < 0.9,
            "smoothed cursor should trail the raw jump, got {x}"
        );
        assert!(vx > 0.0);
    }

    #[test]
    fn weight_slows_response() {
        let ev = [(0.0, 0.0, 0.0, "move"), (0.01, 100.0, 0.0, "move")];
        let mut light = track(&ev);
        let mut heavy = track(&ev);
        light.rebuild(CursorMotion {
            weight: 0.5,
            ..CursorMotion::DEFAULT
        });
        heavy.rebuild(CursorMotion {
            weight: 2.4,
            ..CursorMotion::DEFAULT
        });
        assert!(light.at(0.2).unwrap().0 > heavy.at(0.2).unwrap().0);
    }

    /// Speed (normalised units per second) of `pos` at `t`, by central difference.
    fn speed(pos: impl Fn(f64) -> f32, t: f64) -> f32 {
        let h = 1.0 / 480.0;
        ((pos(t + h) - pos(t - h)) / (2.0 * h) as f32).abs()
    }

    #[test]
    fn camera_follow_eases_into_a_pan() {
        // The pointer jumps across the screen. The camera must not leave at full speed: it
        // gathers pace, peaks, then settles, so a pan reads as a glide rather than a jolt.
        let mut t = track(&[
            (0.0, 10.0, 50.0, "move"),
            (1.0, 10.0, 50.0, "move"),
            (1.01, 90.0, 50.0, "move"),
        ]);
        t.rebuild(CursorMotion::DEFAULT);
        let fx = |s: f64| t.follow_at(s).unwrap().0;
        let peak = (0..300)
            .map(|i| speed(fx, 1.0 + i as f64 / 200.0))
            .fold(0.0f32, f32::max);
        let early = speed(fx, 1.02);
        assert!(early < peak * 0.35, "leaves at {early}, peaks at {peak}");
        assert!(
            (fx(5.0) - 0.9).abs() < 0.01,
            "settles on the pointer, got {}",
            fx(5.0)
        );
    }

    #[test]
    fn default_cursor_glides_without_overshoot() {
        // A flick across the screen: the smoothed cursor arrives without sailing past the
        // target and bouncing back, and takes a beat to get there.
        let mut t = track(&[
            (0.0, 10.0, 50.0, "move"),
            (0.5, 10.0, 50.0, "move"),
            (0.51, 90.0, 50.0, "move"),
        ]);
        t.rebuild(CursorMotion::DEFAULT);
        let max = (0..800)
            .map(|i| t.at(0.5 + i as f64 / 400.0).unwrap().0)
            .fold(0.0f32, f32::max);
        assert!(max <= 0.9 + 0.004, "overshoots to {max}");
        let x = |s: f64| t.at(s).unwrap().0;
        assert!(x(0.6) < 0.8, "arrives too abruptly: {} after 0.1s", x(0.6));
    }

    #[test]
    fn import_zooms_agree_with_the_editor_on_unsorted_events() {
        let log: RawFile = serde_json::from_str(
            r#"{"events":[
            {"t":8.0,"x":1,"y":2,"k":"down","b":0},
            {"t":1.0,"x":3,"y":4,"k":"move"},
            {"t":2.0,"x":5,"y":6,"k":"down","b":1},
            {"t":2.5,"x":7,"y":8,"k":"up"},
            {"t":3.0,"x":9,"y":10,"k":"scroll"}
        ]}"#,
        )
        .unwrap();
        let blocks = recorded_blocks(&log.events, 10.0, 1.8);
        let track = CursorTrack::from_samples(log.events, &src());
        assert_eq!(blocks.len(), 2);
        assert_eq!(track.raw.len(), 4);
        assert_eq!(blocks, track.auto_blocks(10.0, 1.8));
    }

    #[test]
    fn indexed_button_seeks_match_a_full_scan_across_seconds_and_long_gaps() {
        let mut events = vec![];
        for i in 0..60 {
            let t = i as f64 / 4.;
            events.push((t, 13., 28., "down"));
            events.push((t + 0.1, 13., 28., "up"));
        }
        events.push((86400., 50., 90., "down"));
        let c = track(&events);
        assert!(c.button_offsets.len() <= c.clicks.len() + 1);
        for t in (0..320)
            .rev()
            .map(|i| i as f64 / 20.)
            .chain([-1., 86400., 86401., 62.])
        {
            let down = c.clicks.iter().rfind(|p| p.t <= t);
            let held = down.is_some_and(|d| !c.releases.iter().any(|u| u.t > d.t && u.t <= t));
            let alive: Vec<_> = c
                .clicks
                .iter()
                .filter(|p| t >= p.t && t - p.t < 0.55)
                .map(|p| (p.x, p.y, ((t - p.t) / 0.55) as f32))
                .collect();
            assert_eq!(c.pressed(t), held, "pressed at {t}");
            assert_eq!(c.ripples(t), alive, "ripples at {t}");
        }
    }

    #[test]
    fn out_of_order_clicks_keep_exact_release_and_ripple_boundaries() {
        let t = track(&[
            (0.9, 40., 20., "up"),
            (0.5, 25., 30., "down"),
            (0.2, 10., 20., "up"),
            (0.0, 15., 20., "down"),
        ]);
        assert!(t.pressed(0.0));
        assert!(!t.pressed(0.2));
        assert!(t.pressed(0.5));
        assert_eq!(t.ripples(0.5).len(), 2);
        assert_eq!(t.ripples(0.55).len(), 1);
        assert!(!t.pressed(0.9));
        assert!(t.ripples(1.1).is_empty());
    }

    #[test]
    fn pressed_tracks_down_and_up() {
        let t = track(&[(1.0, 5.0, 5.0, "down"), (2.0, 5.0, 5.0, "up")]);
        assert!(!t.pressed(0.5));
        assert!(t.pressed(1.5));
        assert!(!t.pressed(2.5));
    }

    #[test]
    fn nearby_clicks_merge_into_one_zoom_block() {
        let t = track(&[
            (2.0, 1.0, 1.0, "down"),
            (3.0, 1.0, 1.0, "down"),
            (8.0, 1.0, 1.0, "down"),
        ]);
        let b = t.auto_blocks(10.0, 1.8);
        assert_eq!(b.len(), 2);
        assert!(b[0].end >= 4.5);
    }

    #[test]
    fn ripples_expire() {
        let t = track(&[(1.0, 50.0, 50.0, "down")]);
        assert_eq!(t.ripples(1.2).len(), 1);
        assert!(t.ripples(2.0).is_empty());
    }
}
