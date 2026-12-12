//! Keystrokes: the keys pressed during a recording, how they group into what shows on screen
//! along the output timeline, and the style the compositor draws them in.

use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

// ---------------------------------------------------------------- recorded presses

/// Modifiers held with a press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
}

impl Mods {
    /// Held modifiers as cap labels, in the order macOS menus list them.
    pub fn labels(self) -> Vec<&'static str> {
        [
            (self.ctrl, "⌃"),
            (self.alt, "⌥"),
            (self.shift, "⇧"),
            (self.cmd, "⌘"),
        ]
        .into_iter()
        .filter_map(|(on, l)| on.then_some(l))
        .collect()
    }

    /// A modifier that makes a press a command rather than typing.
    pub fn commanding(self) -> bool {
        self.ctrl || self.alt || self.cmd
    }
}

/// One key press, timed in source (recording) seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyPress {
    pub start: f64,
    pub end: f64,
    /// What the key types on the recording's layout ("a", "7", "ß"), or a special key's name
    /// ("return", "left", "F5").
    pub key: String,
    #[serde(default)]
    pub mods: Mods,
}

impl KeyPress {
    /// The cap label: a symbol for special keys, the character upper-cased otherwise.
    pub fn label(&self) -> String {
        match self.key.as_str() {
            "return" | "enter" => "⏎".into(),
            "tab" => "⇥".into(),
            "space" => "space".into(),
            "delete" => "⌫".into(),
            "fwd-delete" => "⌦".into(),
            "esc" => "esc".into(),
            "left" => "←".into(),
            "right" => "→".into(),
            "up" => "↑".into(),
            "down" => "↓".into(),
            "home" => "↖".into(),
            "end" => "↘".into(),
            "pageup" => "⇞".into(),
            "pagedown" => "⇟".into(),
            k => k.to_uppercase(),
        }
    }

    /// A key that types a character (letters, digits, punctuation, space).
    fn types(&self) -> bool {
        self.key == "space" || self.key.chars().count() == 1
    }

    /// Function keys and Escape count as shortcuts even on their own.
    fn standalone_shortcut(&self) -> bool {
        self.key == "esc" || (self.key.starts_with('F') && self.key.len() > 1)
    }
}

/// Whether a recording asked for keys, and what came of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Capture {
    /// Keys were not recorded (switched off, a phone, or a project from before keys).
    #[default]
    Off,
    Recorded,
    /// Keys were asked for but macOS refused Input Monitoring.
    Denied,
}

#[derive(Deserialize)]
struct RawKey {
    t: f64,
    k: String,
    code: u16,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    mods: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct RawFile {
    #[serde(default)]
    keys: Option<Vec<RawKey>>,
    #[serde(default)]
    keys_access: Option<bool>,
}

/// Read the presses the recorder logged in `cursor.json`. A press still down when recording
/// stopped ends at `duration`.
pub fn load(path: &Path, duration: f64) -> (Capture, Vec<KeyPress>) {
    let Some(f) = std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<RawFile>(&b).ok())
    else {
        return (Capture::Off, vec![]);
    };
    f.into_presses(duration)
}

impl RawFile {
    pub(crate) fn into_presses(self, duration: f64) -> (Capture, Vec<KeyPress>) {
        match (self.keys, self.keys_access) {
            (_, Some(false)) => (Capture::Denied, vec![]),
            (Some(raw), _) => (Capture::Recorded, pair(raw, duration)),
            (None, _) => (Capture::Off, vec![]),
        }
    }
}

fn pair(raw: Vec<RawKey>, duration: f64) -> Vec<KeyPress> {
    let mut open: Vec<(u16, KeyPress)> = vec![];
    let mut out = vec![];
    for e in raw {
        match e.k.as_str() {
            "down" => {
                let Some(key) = e.key.filter(|k| !k.is_empty()) else {
                    continue;
                };
                let has = |m: &str| e.mods.iter().any(|x| x == m);
                open.push((
                    e.code,
                    KeyPress {
                        start: e.t,
                        end: duration.max(e.t),
                        key,
                        mods: Mods {
                            ctrl: has("ctrl"),
                            alt: has("alt"),
                            shift: has("shift"),
                            cmd: has("cmd"),
                        },
                    },
                ));
            }
            "up" => {
                if let Some(i) = open.iter().position(|(c, _)| *c == e.code) {
                    let (_, mut p) = open.remove(i);
                    p.end = e.t.max(p.start);
                    out.push(p);
                }
            }
            _ => {}
        }
    }
    out.extend(open.into_iter().map(|(_, p)| p));
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

// ---------------------------------------------------------------- style

/// What the caps are made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Finish {
    /// A raised, glossy keycap on a darker lip that sinks while the key is held.
    #[default]
    Keycap,
    /// Frosted glass over the video.
    Glass,
    /// A flat tile.
    Flat,
    /// Just an outline.
    Outline,
}

impl Finish {
    pub const ALL: [Finish; 4] = [Finish::Keycap, Finish::Glass, Finish::Flat, Finish::Outline];

    pub fn label(self) -> &'static str {
        match self {
            Finish::Keycap => "Keycap",
            Finish::Glass => "Glass",
            Finish::Flat => "Flat",
            Finish::Outline => "Outline",
        }
    }
}

/// The caps' colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tone {
    #[default]
    Dark,
    Light,
    Ember,
}

impl Tone {
    pub const ALL: [Tone; 3] = [Tone::Dark, Tone::Light, Tone::Ember];

    pub fn label(self) -> &'static str {
        match self {
            Tone::Dark => "Dark",
            Tone::Light => "Light",
            Tone::Ember => "Ember",
        }
    }
}

/// How the keys come and go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Motion {
    /// Spring up from small.
    #[default]
    Pop,
    /// Rise into place from below.
    Rise,
    Fade,
}

impl Motion {
    pub const ALL: [Motion; 3] = [Motion::Pop, Motion::Rise, Motion::Fade];

    pub fn label(self) -> &'static str {
        match self {
            Motion::Pop => "Pop",
            Motion::Rise => "Rise",
            Motion::Fade => "Fade",
        }
    }
}

/// Which presses show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Filter {
    /// Combinations with ⌘, ⌃ or ⌥, plus Escape and function keys. Typing stays private.
    #[default]
    Shortcuts,
    /// Every key; typing gathers into one cap that grows as you type.
    All,
}

/// How a combination is laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    /// A cap per key: ⌘ ⇧ K.
    #[default]
    Separate,
    /// One cap holding the whole combination: ⌘⇧K.
    Joined,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyStyle {
    pub finish: Finish,
    pub tone: Tone,
    pub motion: Motion,
    pub filter: Filter,
    pub layout: Layout,
    /// Glyph height in px on a 1080-short-side canvas.
    pub size: f32,
    /// Seconds a combination stays after its keys are released.
    pub linger: f32,
    /// Centre of the keys on the canvas: fractions across and down, 0..=1.
    pub position: (f32, f32),
}

impl Default for KeyStyle {
    fn default() -> Self {
        Preset::Keycap.style()
    }
}

impl KeyStyle {
    pub const SIZE: (f32, f32) = (18.0, 80.0);
    pub const LINGER: (f32, f32) = (0.2, 3.0);

    pub fn clamped(self) -> KeyStyle {
        KeyStyle {
            size: self.size.clamp(Self::SIZE.0, Self::SIZE.1),
            linger: self.linger.clamp(Self::LINGER.0, Self::LINGER.1),
            position: (
                self.position.0.clamp(0.0, 1.0),
                self.position.1.clamp(0.0, 1.0),
            ),
            ..self
        }
    }
}

/// A built-in look; a starting point the user can tune.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Keycap,
    Porcelain,
    Ember,
    Glass,
    Ink,
    Outline,
}

impl Preset {
    pub const ALL: [Preset; 6] = [
        Preset::Keycap,
        Preset::Porcelain,
        Preset::Ember,
        Preset::Glass,
        Preset::Ink,
        Preset::Outline,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Preset::Keycap => "Keycap",
            Preset::Porcelain => "Porcelain",
            Preset::Ember => "Ember",
            Preset::Glass => "Glass",
            Preset::Ink => "Ink",
            Preset::Outline => "Outline",
        }
    }

    pub fn style(self) -> KeyStyle {
        let base = KeyStyle {
            finish: Finish::Keycap,
            tone: Tone::Dark,
            motion: Motion::Pop,
            filter: Filter::Shortcuts,
            layout: Layout::Separate,
            size: 34.0,
            linger: 0.9,
            position: (0.5, 0.86),
        };
        match self {
            Preset::Keycap => base,
            Preset::Porcelain => KeyStyle {
                tone: Tone::Light,
                ..base
            },
            Preset::Ember => KeyStyle {
                tone: Tone::Ember,
                ..base
            },
            Preset::Glass => KeyStyle {
                finish: Finish::Glass,
                motion: Motion::Rise,
                layout: Layout::Joined,
                ..base
            },
            Preset::Ink => KeyStyle {
                finish: Finish::Flat,
                motion: Motion::Fade,
                layout: Layout::Joined,
                size: 30.0,
                ..base
            },
            Preset::Outline => KeyStyle {
                finish: Finish::Outline,
                tone: Tone::Light,
                motion: Motion::Fade,
                ..base
            },
        }
    }

    /// The preset this style is, if it hasn't been tuned away from one.
    pub fn of(style: &KeyStyle) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.style() == *style)
    }
}

/// Keystrokes for one project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    /// Drawn on the video.
    pub visible: bool,
    pub capture: Capture,
    /// Recorded once. All undo entries and preview frames share the same events.
    pub presses: Arc<[KeyPress]>,
    pub style: KeyStyle,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            visible: false,
            capture: Capture::Off,
            presses: Arc::default(),
            style: KeyStyle::default(),
        }
    }
}

// ---------------------------------------------------------------- on screen

/// What is on screen for a stretch of the output timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// Cap labels, left to right.
    pub caps: Vec<String>,
    /// Output seconds this shows from and until.
    pub start: f64,
    pub end: f64,
    /// When the group it belongs to first appeared; enter motion runs from here, so a word
    /// growing as it is typed doesn't pop on every letter.
    pub enter: f64,
    /// Until when the keys are held down (the caps sink while held).
    pub held: f64,
}

/// Typing this long after the last key starts a new word cap.
const TYPING_GAP: f64 = 1.2;
/// Most characters a typing cap holds; older ones scroll off the left.
const TYPING_CHARS: usize = 18;
/// Shortest time a press stays down on screen, so a quick tap still reads as a press.
const MIN_HELD: f64 = 0.12;

/// Everything that shows, in order, along the output timeline. Presses in cut-out spans are
/// dropped; speed changes move the rest.
pub fn shown(p: &Project) -> Vec<Shown> {
    if p.keys.presses.is_empty() {
        return vec![];
    }
    let out_time = p.out_time_lookup();
    let style = &p.keys.style;
    let mut out: Vec<Shown> = vec![];
    // The word being typed: its text and when it started.
    let mut typing: Option<(String, f64)> = None;
    for k in p.keys.presses.iter() {
        let Some(start) = out_time(k.start) else {
            continue;
        };
        let held = out_time(k.end).unwrap_or(start).max(start + MIN_HELD);
        let is_typing = k.types() && !k.mods.commanding();
        let is_edit = k.key == "delete" && !k.mods.commanding();
        let shortcut = k.mods.commanding() || k.standalone_shortcut();
        if style.filter == Filter::Shortcuts && !shortcut {
            continue;
        }
        let last_end = out.last().map_or(f64::NEG_INFINITY, |s| s.held);
        let continues = typing.is_some() && start - last_end < TYPING_GAP;
        let caps = if style.filter == Filter::All && (is_typing || (is_edit && continues)) {
            let (mut text, enter) = match typing.take() {
                Some(w) if continues => w,
                _ => (String::new(), start),
            };
            if is_edit {
                text.pop();
            } else if k.key == "space" {
                text.push(' ');
            } else if k.mods.shift {
                text.push_str(&k.key.to_uppercase());
            } else {
                text.push_str(&k.key);
            }
            // Keep the full word for backspace, but visit only the visible suffix.
            let begin = text
                .char_indices()
                .rev()
                .nth(TYPING_CHARS - 1)
                .map_or(0, |(i, _)| i);
            let tail = text[begin..].to_owned();
            typing = Some((text, enter));
            close(&mut out, start);
            out.push(Shown {
                caps: vec![if tail.trim().is_empty() {
                    "␣".into()
                } else {
                    tail
                }],
                start,
                end: held + style.linger as f64,
                enter,
                held,
            });
            continue;
        } else {
            typing = None;
            let mut caps: Vec<String> = k.mods.labels().into_iter().map(String::from).collect();
            caps.push(k.label());
            match style.layout {
                Layout::Separate => caps,
                Layout::Joined => vec![caps.join(" ")],
            }
        };
        close(&mut out, start);
        out.push(Shown {
            caps,
            start,
            end: held + style.linger as f64,
            enter: start,
            held,
        });
    }
    out
}

/// A new group replaces what's showing.
fn close(out: &mut [Shown], at: f64) {
    if let Some(last) = out.last_mut() {
        last.end = last.end.min(at);
    }
}

/// What shows at output time `t`.
pub fn shown_at(list: &[Shown], t: f64) -> Option<&Shown> {
    list.iter().rev().find(|s| t >= s.start && t < s.end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Project, Source, SourceKind};

    fn press(start: f64, key: &str, mods: Mods) -> KeyPress {
        KeyPress {
            start,
            end: start + 0.1,
            key: key.into(),
            mods,
        }
    }

    const CMD: Mods = Mods {
        cmd: true,
        ctrl: false,
        alt: false,
        shift: false,
    };

    fn project(presses: Vec<KeyPress>, filter: Filter) -> Project {
        let mut p = Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Recording,
                width: 1920,
                height: 1080,
                fps: 60.0,
                duration: 20.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: false,
                points_w: 960.0,
                points_h: 540.0,
            },
        );
        p.keys.presses = presses.into();
        p.keys.style.filter = filter;
        p
    }

    #[test]
    fn shortcuts_hide_typing_and_show_combinations() {
        let p = project(
            vec![
                press(1.0, "h", Mods::default()),
                press(1.2, "i", Mods::default()),
                press(2.0, "k", CMD),
                press(5.0, "esc", Mods::default()),
            ],
            Filter::Shortcuts,
        );
        let s = shown(&p);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].caps, vec!["⌘", "K"]);
        assert_eq!(s[1].caps, vec!["esc"]);
        assert!(shown_at(&s, 1.1).is_none(), "typing stays private");
        assert!(shown_at(&s, 2.5).is_some());
    }

    #[test]
    fn typing_grows_one_cap_and_delete_edits_it() {
        let p = project(
            vec![
                press(1.0, "h", Mods::default()),
                press(1.2, "e", Mods::default()),
                press(1.4, "y", Mods::default()),
                press(1.6, "delete", Mods::default()),
                press(1.8, "space", Mods::default()),
                press(5.0, "o", Mods::default()),
            ],
            Filter::All,
        );
        let s = shown(&p);
        let caps: Vec<_> = s.iter().map(|x| x.caps[0].as_str()).collect();
        assert_eq!(caps, vec!["h", "he", "hey", "he", "he ", "o"]);
        assert!(
            s[..5].iter().all(|x| x.enter == 1.0),
            "one word enters once"
        );
        assert_eq!(s[5].enter, 5.0, "a pause starts a new word");
        // Each replaces the one before.
        assert!(s[0].end <= s[1].start);
    }

    #[test]
    fn presses_in_cut_spans_are_dropped() {
        let mut p = project(vec![press(3.0, "k", CMD)], Filter::Shortcuts);
        assert!(p.split_at(2.0) && p.split_at(4.0));
        assert!(p.remove_segment(1));
        assert!(shown(&p).is_empty());
    }

    #[test]
    fn joined_layout_and_presets_round_trip() {
        let mut p = project(
            vec![press(1.0, "z", Mods { shift: true, ..CMD })],
            Filter::Shortcuts,
        );
        p.keys.style.layout = Layout::Joined;
        assert_eq!(shown(&p)[0].caps, vec!["⇧ ⌘ Z"]);
        for pr in Preset::ALL {
            assert_eq!(Preset::of(&pr.style()), Some(pr));
        }
    }

    #[test]
    fn raw_events_pair_into_presses() {
        let raw = r#"{"keys":[
            {"t":1.0,"k":"down","code":40,"key":"k","mods":["cmd"]},
            {"t":1.3,"k":"up","code":40},
            {"t":2.0,"k":"down","code":36,"key":"return","mods":[]}
        ],"keys_access":true}"#;
        let dir = std::env::temp_dir().join(format!("cue-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("cursor.json");
        std::fs::write(&f, raw).unwrap();
        let (cap, ps) = load(&f, 9.0);
        assert_eq!(cap, Capture::Recorded);
        assert_eq!(ps.len(), 2);
        assert_eq!((ps[0].start, ps[0].end), (1.0, 1.3));
        assert!(ps[0].mods.cmd);
        assert_eq!(ps[1].end, 9.0, "still down at stop");
        std::fs::write(&f, r#"{"keys":[],"keys_access":false}"#).unwrap();
        assert_eq!(load(&f, 9.0).0, Capture::Denied);
        std::fs::write(&f, r#"{"events":[]}"#).unwrap();
        assert_eq!(load(&f, 9.0).0, Capture::Off);
        let _ = std::fs::remove_dir_all(dir);
    }
}
