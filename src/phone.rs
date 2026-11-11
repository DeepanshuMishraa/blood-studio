//! iPhones and iPads on a cable: which ones are connected, and where the user tapped.
//!
//! The cable carries the screen, not the touches. While recording, the helper logs how much of
//! each frame changed and where (`Activity`); `Activity::taps` reads taps back out of that log so
//! phone recordings get click-style auto zoom.

use crate::media::{self, DeviceInfo, MediaError};
use serde::Deserialize;
use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};

/// How one recorded frame differs from the one before it. Everything is 0..1 of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Activity {
    /// Seconds from the start of the recording.
    pub t: f64,
    /// Share of the screen that changed.
    pub a: f32,
    /// Centre of the change.
    pub x: f32,
    pub y: f32,
    /// Bounding box of the change.
    pub w: f32,
    pub h: f32,
}

/// A touch inferred from the activity log.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tap {
    pub t: f64,
    pub x: f32,
    pub y: f32,
}

impl Activity {
    /// Smaller changes are the clock ticking or a caret blinking, not a response to a touch.
    const MIN_AREA: f32 = 0.002;
    /// A touch answers in one place first (a pressed button, a highlighted row). A change this
    /// wide from its first frame is a scroll, a page transition or a video.
    const MAX_AREA: f32 = 0.2;
    const MAX_BOX: f32 = 0.3;
    /// Stillness that has to come before a change for it to count as a new touch.
    const QUIET: f64 = 0.35;
    /// How long after its first frame a change still shows where it began.
    const ONSET: f64 = 0.1;
    /// The screen answers a touch about this long after the finger lands.
    const RESPONSE: f64 = 0.05;

    fn significant(&self) -> bool {
        self.a >= Self::MIN_AREA
    }

    fn local(&self) -> bool {
        self.a <= Self::MAX_AREA && self.w * self.h <= Self::MAX_BOX
    }

    /// Taps in a recording: every change that starts small and local after the screen was still.
    /// `samples` must be in time order.
    pub fn taps(samples: &[Activity]) -> Vec<Tap> {
        let mut taps = vec![];
        let mut last_change = f64::NEG_INFINITY;
        let mut i = 0;
        while i < samples.len() {
            let s = samples[i];
            if !s.significant() {
                i += 1;
                continue;
            }
            let fresh = s.t - last_change >= Self::QUIET;
            last_change = s.t;
            i += 1;
            if !fresh || !s.local() {
                continue;
            }
            // Average over the onset while the change is still local: one frame can catch only
            // half of a highlight fading in.
            let (mut x, mut y, mut weight) = (s.x * s.a, s.y * s.a, s.a);
            while let Some(n) = samples.get(i).filter(|n| n.t - s.t <= Self::ONSET) {
                if n.significant() {
                    if !n.local() {
                        break;
                    }
                    x += n.x * n.a;
                    y += n.y * n.a;
                    weight += n.a;
                    last_change = n.t;
                }
                i += 1;
            }
            taps.push(Tap {
                t: (s.t - Self::RESPONSE).max(0.0),
                x: x / weight,
                y: y / weight,
            });
        }
        taps
    }
}

impl Tap {
    /// How long a tap holds the pointer down.
    const HOLD: f64 = 0.12;
    /// The pointer leaves for the next tap this long before it lands.
    const TRAVEL: f64 = 0.3;

    /// Taps as the pointer events `cursor.json` holds, in a `points_w`×`points_h` space. The
    /// pointer rests on each tap and travels to the next one just before it lands, so zoom
    /// follows the touches instead of drifting between them.
    pub fn pointer_events(taps: &[Tap], points_w: f32, points_h: f32) -> Vec<serde_json::Value> {
        let event = |t: f64, at: &Tap, kind: &str| {
            serde_json::json!({
                "t": t, "x": at.x * points_w, "y": at.y * points_h, "k": kind, "b": 0,
            })
        };
        let mut out = vec![];
        for (i, tap) in taps.iter().enumerate() {
            match i.checked_sub(1).and_then(|p| taps.get(p)) {
                None => out.push(event(0.0, tap, "move")),
                Some(prev) => {
                    let leave = tap.t - Self::TRAVEL;
                    if leave > prev.t + Self::HOLD {
                        out.push(event(leave, prev, "move"));
                    }
                }
            }
            out.push(event(tap.t, tap, "down"));
            out.push(event(tap.t + Self::HOLD, tap, "up"));
        }
        out
    }
}

/// Live list of connected iOS devices, from the helper's `phone-watch` command. Dropping it stops
/// the helper.
pub struct PhoneWatch {
    child: Child,
    /// The newest list the UI has not taken yet.
    fresh: Arc<Mutex<Option<Vec<DeviceInfo>>>>,
}

impl PhoneWatch {
    pub fn start() -> Result<PhoneWatch, MediaError> {
        let mut child = media::helper_cmd()?
            .arg("phone-watch")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|source| MediaError::Spawn {
                tool: "cue-helper",
                source,
            })?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            return Err(MediaError::Helper(
                "The device watcher started without an output pipe. Reopen the capture bar to try again.".into(),
            ));
        };
        let fresh = Arc::new(Mutex::new(None));
        let slot = fresh.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Some(devices) = parse_phones(&line) else {
                    continue;
                };
                match slot.lock() {
                    Ok(mut s) => *s = Some(devices),
                    Err(_) => return,
                }
            }
        });
        Ok(PhoneWatch { child, fresh })
    }

    /// The connected devices, if the list changed since the last call.
    pub fn take(&self) -> Option<Vec<DeviceInfo>> {
        self.fresh.lock().ok()?.take()
    }
}

/// The iPhones and iPads connected right now. Blocks while the helper looks: it answers as soon
/// as it sees a device, or with an empty list after about two seconds.
pub fn connected() -> Result<Vec<DeviceInfo>, MediaError> {
    const WAIT: std::time::Duration = std::time::Duration::from_secs(4);
    let watch = PhoneWatch::start()?;
    let started = std::time::Instant::now();
    while started.elapsed() < WAIT {
        if let Some(list) = watch.take() {
            return Ok(list);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(MediaError::Helper(
        "The device watcher did not report connected iPhones within 4 seconds. Try again; if it keeps failing, reconnect the cable.".into(),
    ))
}

impl Drop for PhoneWatch {
    fn drop(&mut self) {
        // Closing stdin asks the helper to exit; kill covers a stuck one.
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn parse_phones(line: &str) -> Option<Vec<DeviceInfo>> {
    #[derive(Deserialize)]
    struct Phones {
        event: String,
        devices: Vec<DeviceInfo>,
    }
    let p: Phones = serde_json::from_str(line).ok()?;
    (p.event == "phones").then_some(p.devices)
}

#[cfg(test)]
mod tests {
    use super::{Activity, Tap, parse_phones};

    fn change(t: f64, a: f32, x: f32, y: f32) -> Activity {
        let side = a.sqrt();
        Activity {
            t,
            a,
            x,
            y,
            w: side,
            h: side,
        }
    }

    #[test]
    fn a_local_change_after_stillness_is_a_tap_where_it_began() {
        // A button highlights at (0.3, 0.8), then the whole screen transitions.
        let taps = Activity::taps(&[
            change(2.0, 0.02, 0.3, 0.8),
            change(2.016, 0.02, 0.3, 0.8),
            change(2.2, 0.9, 0.5, 0.5),
            change(2.25, 0.9, 0.5, 0.5),
        ]);
        assert_eq!(taps.len(), 1);
        assert!((taps[0].x - 0.3).abs() < 1e-4 && (taps[0].y - 0.8).abs() < 1e-4);
        assert!(taps[0].t < 2.0 && taps[0].t > 1.9);
    }

    #[test]
    fn whole_screen_changes_and_tiny_flickers_are_not_taps() {
        let scroll = [change(1.0, 0.7, 0.5, 0.5), change(1.02, 0.7, 0.5, 0.5)];
        assert!(Activity::taps(&scroll).is_empty());
        // The status-bar clock ticking over.
        assert!(Activity::taps(&[change(5.0, 0.0005, 0.5, 0.02)]).is_empty());
    }

    #[test]
    fn continuous_motion_yields_one_tap_at_most() {
        // A spinner: local, but never still, so only its first frame can be a touch.
        let spinner: Vec<Activity> = (0..120)
            .map(|i| change(1.0 + i as f64 / 60.0, 0.01, 0.5, 0.5))
            .collect();
        assert_eq!(Activity::taps(&spinner).len(), 1);
    }

    #[test]
    fn separate_touches_each_count() {
        let taps = Activity::taps(&[
            change(1.0, 0.01, 0.2, 0.2),
            change(3.0, 0.01, 0.8, 0.9),
        ]);
        assert_eq!(taps.len(), 2);
        assert!(taps[1].x > 0.7);
    }

    #[test]
    fn pointer_rests_on_a_tap_until_just_before_the_next() {
        let taps = [
            Tap {
                t: 1.0,
                x: 0.25,
                y: 0.5,
            },
            Tap {
                t: 4.0,
                x: 0.75,
                y: 0.5,
            },
        ];
        let ev = Tap::pointer_events(&taps, 400.0, 800.0);
        let kinds: Vec<&str> = ev.iter().filter_map(|e| e["k"].as_str()).collect();
        assert_eq!(kinds, ["move", "down", "up", "move", "down", "up"]);
        // Starts on the first tap, in points.
        assert_eq!(ev[0]["t"], 0.0);
        assert_eq!(ev[0]["x"], 100.0);
        // Still on the first tap shortly before the second lands.
        assert_eq!(ev[3]["x"], 100.0);
        assert!(ev[3]["t"].as_f64().is_some_and(|t| t > 3.5 && t < 4.0));
        assert_eq!(ev[4]["x"], 300.0);
    }

    #[test]
    fn phone_lists_parse_and_other_lines_are_ignored() {
        let d = parse_phones(r#"{"event":"phones","devices":[{"id":"a1","name":"iPhone"}]}"#)
            .expect("a phones event");
        assert_eq!((d[0].id.as_str(), d[0].name.as_str()), ("a1", "iPhone"));
        assert!(parse_phones(r#"{"event":"error","message":"x"}"#).is_none());
        assert!(parse_phones("not json").is_none());
    }
}
