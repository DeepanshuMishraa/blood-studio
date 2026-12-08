//! User preferences: global and editor shortcuts, sounds. Persisted as JSON in Application Support.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// System-wide capture actions (registered with the OS).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum GlobalAction {
    ShowBar,
    ScreenshotArea,
    /// Drag an area, read the text with Vision, and copy it.
    CaptureText,
    ScreenshotDisplay,
    ScreenshotWindow,
    RecordDisplay,
    RecordArea,
    StopRecording,
}

impl GlobalAction {
    pub const ALL: [GlobalAction; 8] = [
        GlobalAction::ShowBar,
        GlobalAction::ScreenshotArea,
        GlobalAction::CaptureText,
        GlobalAction::ScreenshotDisplay,
        GlobalAction::ScreenshotWindow,
        GlobalAction::RecordArea,
        GlobalAction::RecordDisplay,
        GlobalAction::StopRecording,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GlobalAction::ShowBar => "Open capture bar",
            GlobalAction::ScreenshotArea => "Screenshot area",
            GlobalAction::CaptureText => "Capture text",
            GlobalAction::ScreenshotDisplay => "Screenshot display",
            GlobalAction::ScreenshotWindow => "Screenshot window",
            GlobalAction::RecordDisplay => "Record display",
            GlobalAction::RecordArea => "Record area",
            GlobalAction::StopRecording => "Stop recording",
        }
    }

    fn default_shortcut(self) -> Shortcut {
        let cs = |key: &str| Shortcut::new(Mods::CTRL_SHIFT, key);
        match self {
            GlobalAction::ShowBar => cs("Space"),
            GlobalAction::ScreenshotArea => cs("A"),
            GlobalAction::CaptureText => Shortcut::new(Mods::CMD_SHIFT, "T"),
            GlobalAction::ScreenshotDisplay => cs("F"),
            GlobalAction::ScreenshotWindow => cs("W"),
            GlobalAction::RecordDisplay => cs("D"),
            GlobalAction::RecordArea => cs("R"),
            GlobalAction::StopRecording => cs("S"),
        }
    }
}

/// Commands available inside the editor window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EditorCommand {
    Undo,
    Redo,
    PlayPause,
    SplitAtPlayhead,
    DeleteSelection,
    StepBack,
    StepForward,
    ToolSelect,
    ToolShapes,
    ToolText,
    ToolPixelate,
    ToolSpotlight,
    ToolPen,
    ToolHighlighter,
    Crop,
    Export,
    CopyToClipboard,
    ZoomIn,
    ZoomOut,
}

impl EditorCommand {
    pub const ALL: [EditorCommand; 19] = [
        EditorCommand::ToolSelect,
        EditorCommand::ToolShapes,
        EditorCommand::ToolText,
        EditorCommand::ToolPixelate,
        EditorCommand::ToolSpotlight,
        EditorCommand::ToolPen,
        EditorCommand::ToolHighlighter,
        EditorCommand::Undo,
        EditorCommand::Redo,
        EditorCommand::DeleteSelection,
        EditorCommand::PlayPause,
        EditorCommand::SplitAtPlayhead,
        EditorCommand::StepBack,
        EditorCommand::StepForward,
        EditorCommand::ZoomIn,
        EditorCommand::ZoomOut,
        EditorCommand::Crop,
        EditorCommand::Export,
        EditorCommand::CopyToClipboard,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EditorCommand::Undo => "Undo",
            EditorCommand::Redo => "Redo",
            EditorCommand::PlayPause => "Play / pause",
            EditorCommand::SplitAtPlayhead => "Split at playhead",
            EditorCommand::DeleteSelection => "Delete selection",
            EditorCommand::StepBack => "Previous frame",
            EditorCommand::StepForward => "Next frame",
            EditorCommand::ToolSelect => "Select",
            EditorCommand::ToolShapes => "Shapes",
            EditorCommand::ToolText => "Text",
            EditorCommand::ToolPixelate => "Blur",
            EditorCommand::ToolSpotlight => "Spotlight",
            EditorCommand::ToolPen => "Draw",
            EditorCommand::ToolHighlighter => "Highlighter",
            EditorCommand::Crop => "Crop",
            EditorCommand::Export => "Export",
            EditorCommand::CopyToClipboard => "Copy to clipboard",
            EditorCommand::ZoomIn => "Zoom in",
            EditorCommand::ZoomOut => "Zoom out",
        }
    }

    fn default_shortcut(self) -> Shortcut {
        let k = |key: &str| Shortcut::new(Mods::NONE, key);
        let cmd = |key: &str| Shortcut::new(Mods::CMD, key);
        match self {
            EditorCommand::Undo => cmd("Z"),
            EditorCommand::Redo => Shortcut::new(Mods::CMD_SHIFT, "Z"),
            EditorCommand::PlayPause => k("Space"),
            EditorCommand::SplitAtPlayhead => k("C"),
            EditorCommand::DeleteSelection => k("Backspace"),
            EditorCommand::StepBack => k("Left"),
            EditorCommand::StepForward => k("Right"),
            EditorCommand::ToolSelect => k("V"),
            EditorCommand::ToolShapes => k("S"),
            EditorCommand::ToolText => k("T"),
            EditorCommand::ToolPixelate => k("B"),
            EditorCommand::ToolSpotlight => k("F"),
            EditorCommand::ToolPen => k("P"),
            EditorCommand::ToolHighlighter => k("H"),
            EditorCommand::Crop => k("R"),
            EditorCommand::Export => cmd("E"),
            EditorCommand::CopyToClipboard => Shortcut::new(Mods::CMD_SHIFT, "C"),
            EditorCommand::ZoomIn => cmd("="),
            EditorCommand::ZoomOut => cmd("-"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
}

impl Mods {
    pub const NONE: Mods = Mods {
        ctrl: false,
        alt: false,
        shift: false,
        cmd: false,
    };
    pub const CMD: Mods = Mods {
        cmd: true,
        ..Mods::NONE
    };
    pub const CMD_SHIFT: Mods = Mods {
        cmd: true,
        shift: true,
        ..Mods::NONE
    };
    pub const CTRL_SHIFT: Mods = Mods {
        ctrl: true,
        shift: true,
        ..Mods::NONE
    };

    pub fn any(self) -> bool {
        self.ctrl || self.alt || self.shift || self.cmd
    }

    pub fn from_gpui(m: &gpui_kit::Modifiers) -> Mods {
        Mods {
            ctrl: m.control,
            alt: m.alt,
            shift: m.shift,
            cmd: m.platform,
        }
    }

    /// Glyphs in macOS order: ⌃⌥⇧⌘.
    pub fn glyphs(self) -> Vec<String> {
        [
            (self.ctrl, "\u{2303}"),
            (self.alt, "\u{2325}"),
            (self.shift, "\u{21e7}"),
            (self.cmd, "\u{2318}"),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, g)| g.to_string())
        .collect()
    }
}

/// A key chord. `key` uses the global-hotkey token names ("A", "Space", "F5", "Left", "=").
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Shortcut {
    pub mods: Mods,
    pub key: String,
}

impl Shortcut {
    pub fn new(mods: Mods, key: &str) -> Shortcut {
        Shortcut {
            mods,
            key: key.to_string(),
        }
    }

    /// From a GPUI keystroke. None for bare modifier presses and keys we can't register.
    pub fn from_keystroke(ks: &gpui_kit::Keystroke) -> Option<Shortcut> {
        let mut mods = Mods::from_gpui(&ks.modifiers);
        // macOS reports Shift+digit/symbol as the shifted character with shift consumed
        // (⌘⇧2 arrives as ⌘"@"); map it back to the physical key (US layout).
        let key = match unshift(&ks.key) {
            Some(base) => {
                mods.shift = true;
                base.to_string()
            }
            None => key_token(&ks.key)?,
        };
        Some(Shortcut { mods, key })
    }

    pub fn matches(&self, ks: &gpui_kit::Keystroke) -> bool {
        Shortcut::from_keystroke(ks).is_some_and(|s| {
            s.mods == self.mods
                && (s.key == self.key
                    || (self.key == "Backspace" && s.key == "Delete")
                    || (self.key == "Delete" && s.key == "Backspace"))
        })
    }

    /// String understood by `global_hotkey::hotkey::HotKey::from_str`.
    pub fn hotkey_string(&self) -> String {
        let mut parts = vec![];
        if self.mods.ctrl {
            parts.push("ctrl");
        }
        if self.mods.alt {
            parts.push("alt");
        }
        if self.mods.shift {
            parts.push("shift");
        }
        if self.mods.cmd {
            parts.push("cmd");
        }
        let key = match self.key.as_str() {
            "=" => "Equal",
            "-" => "Minus",
            k => k,
        };
        let mut s = parts.join("+");
        if !s.is_empty() {
            s.push('+');
        }
        s.push_str(key);
        s
    }

    /// Glyphs in macOS order: ⌃⌥⇧⌘ then the key.
    pub fn glyphs(&self) -> Vec<String> {
        let mut out = self.mods.glyphs();
        out.push(
            match self.key.as_str() {
                "Space" => "Space",
                "Left" => "\u{2190}",
                "Right" => "\u{2192}",
                "Up" => "\u{2191}",
                "Down" => "\u{2193}",
                "Backspace" => "\u{232b}",
                "Delete" => "\u{2326}",
                "Enter" => "\u{21a9}",
                "Tab" => "\u{21e5}",
                "Escape" => "Esc",
                k => k,
            }
            .to_string(),
        );
        out
    }

    pub fn display(&self) -> String {
        self.glyphs().concat()
    }
}

/// The unshifted key for a shifted character on a US layout, e.g. "@" -> "2".
fn unshift(key: &str) -> Option<&'static str> {
    Some(match key {
        "!" => "1",
        "@" => "2",
        "#" => "3",
        "$" => "4",
        "%" => "5",
        "^" => "6",
        "&" => "7",
        "*" => "8",
        "(" => "9",
        ")" => "0",
        "_" => "-",
        "+" => "=",
        "{" => "[",
        "}" => "]",
        "|" => "\\",
        ":" => ";",
        "\"" => "'",
        "<" => ",",
        ">" => ".",
        "?" => "/",
        "~" => "`",
        _ => return None,
    })
}

/// Map a GPUI key name to the token used in settings.
fn key_token(key: &str) -> Option<String> {
    let named = match key {
        "space" => "Space",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "enter" => "Enter",
        "tab" => "Tab",
        "escape" => "Escape",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.to_string());
    }
    if let Some(n) = key.strip_prefix('f') {
        if let Ok(n) = n.parse::<u8>() {
            if (1..=20).contains(&n) {
                return Some(format!("F{n}"));
            }
        }
    }
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) if ch.is_ascii_alphanumeric() => Some(ch.to_ascii_uppercase().to_string()),
        (Some(ch), None) if "`\\[],=-.';/".contains(ch) => Some(ch.to_string()),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SoundEvent {
    Screenshot,
    CountdownTick,
    RecordingStarted,
    RecordingStopped,
    ExportFinished,
    Copied,
}

impl SoundEvent {
    pub const ALL: [SoundEvent; 6] = [
        SoundEvent::Screenshot,
        SoundEvent::CountdownTick,
        SoundEvent::RecordingStarted,
        SoundEvent::RecordingStopped,
        SoundEvent::ExportFinished,
        SoundEvent::Copied,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SoundEvent::Screenshot => "Screenshot taken",
            SoundEvent::CountdownTick => "Countdown tick",
            SoundEvent::RecordingStarted => "Recording started",
            SoundEvent::RecordingStopped => "Recording stopped",
            SoundEvent::ExportFinished => "Export finished",
            SoundEvent::Copied => "Copied to clipboard",
        }
    }

    fn default_sound(self) -> &'static str {
        match self {
            SoundEvent::Screenshot => "Screenshot Sound 01.mp3",
            SoundEvent::CountdownTick => "timer-tick.mp3",
            SoundEvent::RecordingStarted => "Item Collide Hit 01.wav",
            SoundEvent::RecordingStopped => "Item Collide Hit 02.wav",
            SoundEvent::ExportFinished => "Lego build 1.wav",
            SoundEvent::Copied => "Lego build 2.wav",
        }
    }
}

/// Files in `assets/sounds` offered for app events (click sounds stay with the cursor panel).
pub const SOUND_CHOICES: [(&str, &str); 9] = [
    ("Screenshot Sound 01.mp3", "Shutter"),
    ("Screenshot Sound 02.mp3", "Shutter soft"),
    ("Screenshot Sound 03.mp3", "Shutter snap"),
    ("timer-tick.mp3", "Tick"),
    ("Item Collide Hit 01.wav", "Tap"),
    ("Item Collide Hit 02.wav", "Tap low"),
    ("Lego build 1.wav", "Build"),
    ("Lego build 2.wav", "Build short"),
    ("Impact Particles.wav", "Sparkle"),
];

pub fn sound_name(file: &str) -> &str {
    SOUND_CHOICES
        .iter()
        .find(|(f, _)| *f == file)
        .map(|(_, n)| *n)
        .unwrap_or(file)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sounds {
    pub enabled: bool,
    /// 0..=1
    pub volume: f32,
    /// None = silent for that event.
    pub events: BTreeMap<SoundEvent, Option<String>>,
}

impl Default for Sounds {
    fn default() -> Sounds {
        Sounds {
            enabled: true,
            volume: 0.6,
            events: SoundEvent::ALL
                .iter()
                .map(|e| (*e, Some(e.default_sound().to_string())))
                .collect(),
        }
    }
}

impl Sounds {
    pub fn file_for(&self, e: SoundEvent) -> Option<String> {
        match self.events.get(&e) {
            Some(v) => v.clone(),
            None => Some(e.default_sound().to_string()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub global: BTreeMap<GlobalAction, Option<Shortcut>>,
    pub editor: BTreeMap<EditorCommand, Option<Shortcut>>,
    pub sounds: Sounds,
    /// Seconds; 0 = off. Remembered from the capture bar.
    pub countdown: u32,
    /// Record system audio. Remembered from the capture bar; hotkey recordings use it too.
    pub system_audio: bool,
    /// Log key presses while recording, for the editor's Keys panel. Remembered from the
    /// capture bar; hotkey recordings use it too.
    pub record_keys: bool,
    /// Copy each new screenshot to the clipboard as soon as it's taken.
    pub auto_copy_screenshot: bool,
    /// Show the live camera bubble before and during a recording when a camera is selected.
    pub camera_preview: bool,
    /// Show Cue in the Dock. Off keeps it in the menu bar only.
    pub show_dock_icon: bool,
    /// Screen edge the recording controls sit on.
    pub hud_edge: HudEdge,
    pub theme: ThemePref,
    /// Caption styles saved from the editor, newest first.
    pub caption_styles: Vec<crate::captions::SavedStyle>,
    /// Show the teleprompter in the notch while recording.
    pub prompter_on: bool,
    /// The teleprompter script, kept between recordings.
    pub prompter_script: String,
}

/// App theme. System follows macOS as it changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HudEdge {
    #[default]
    Right,
    Left,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            global: GlobalAction::ALL
                .iter()
                .map(|a| (*a, Some(a.default_shortcut())))
                .collect(),
            editor: EditorCommand::ALL
                .iter()
                .map(|a| (*a, Some(a.default_shortcut())))
                .collect(),
            sounds: Sounds::default(),
            countdown: 0,
            system_audio: false,
            record_keys: true,
            auto_copy_screenshot: true,
            camera_preview: true,
            show_dock_icon: true,
            hud_edge: HudEdge::Right,
            theme: ThemePref::System,
            caption_styles: vec![],
            prompter_on: false,
            prompter_script: String::new(),
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("cue")
            .join("settings.json")
    }

    /// Missing or unreadable file gives defaults; the error is reported so a broken file isn't silently lost.
    pub fn load() -> (Settings, Option<String>) {
        let path = Settings::path();
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return (Settings::default(), None);
            }
            Err(e) => {
                return (
                    Settings::default(),
                    Some(format!(
                        "Could not read {}: {e}. Using default settings.",
                        path.display()
                    )),
                );
            }
        };
        match serde_json::from_slice::<Settings>(&bytes) {
            Ok(mut s) => {
                // New actions added since the file was written get their defaults.
                for a in GlobalAction::ALL {
                    s.global
                        .entry(a)
                        .or_insert_with(|| Some(a.default_shortcut()));
                }
                for c in EditorCommand::ALL {
                    s.editor
                        .entry(c)
                        .or_insert_with(|| Some(c.default_shortcut()));
                }
                (s, None)
            }
            Err(e) => (
                Settings::default(),
                Some(format!(
                    "{} is not valid ({e}). Using default settings; the file is left as is until you change a setting.",
                    path.display()
                )),
            ),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Settings::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| {
            format!(
                "Could not save settings to {}: {e}. The change applies until Cue quits.",
                path.display()
            )
        })
    }

    pub fn editor_shortcut(&self, c: EditorCommand) -> Option<&Shortcut> {
        self.editor.get(&c).and_then(|s| s.as_ref())
    }

    pub fn editor_command_for(&self, ks: &gpui_kit::Keystroke) -> Option<EditorCommand> {
        EditorCommand::ALL
            .into_iter()
            .find(|c| self.editor_shortcut(*c).is_some_and(|s| s.matches(ks)))
    }

    /// Other global action already using `s`, if any.
    pub fn global_conflict(&self, s: &Shortcut, except: GlobalAction) -> Option<GlobalAction> {
        self.global
            .iter()
            .find(|(a, v)| **a != except && v.as_ref() == Some(s))
            .map(|(a, _)| *a)
    }

    pub fn editor_conflict(&self, s: &Shortcut, except: EditorCommand) -> Option<EditorCommand> {
        self.editor
            .iter()
            .find(|(a, v)| **a != except && v.as_ref() == Some(s))
            .map(|(a, _)| *a)
    }

    pub fn reset_shortcuts(&mut self) {
        let d = Settings::default();
        self.global = d.global;
        self.editor = d.editor;
    }
}

/// Process-wide settings plus the last load/save problem to show in the UI.
pub struct AppSettings {
    pub settings: Settings,
    pub problem: Option<String>,
}

impl gpui_kit::Global for AppSettings {}

#[cfg(test)]
mod tests {
    use super::*;
    use global_hotkey::hotkey::HotKey;
    use std::str::FromStr;

    #[test]
    fn every_default_global_shortcut_parses() {
        for (a, s) in Settings::default().global {
            let s = s.expect("default set");
            assert!(
                HotKey::from_str(&s.hotkey_string()).is_ok(),
                "{a:?} -> {}",
                s.hotkey_string()
            );
        }
    }

    #[test]
    fn punctuation_keys_parse() {
        for k in ["=", "-", "/", "F5", "Left", "Space", "7"] {
            let s = Shortcut::new(Mods::CMD, k);
            assert!(HotKey::from_str(&s.hotkey_string()).is_ok(), "{k}");
        }
    }

    #[test]
    fn settings_round_trip() {
        let mut s = Settings::default();
        s.global.insert(GlobalAction::ShowBar, None);
        s.sounds.volume = 0.25;
        let json = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn keystroke_mapping() {
        let ks = gpui_kit::Keystroke::parse("cmd-shift-z").unwrap();
        let s = Shortcut::from_keystroke(&ks).unwrap();
        assert_eq!(s, Shortcut::new(Mods::CMD_SHIFT, "Z"));
        assert_eq!(s.display(), "\u{21e7}\u{2318}Z");
        let space = gpui_kit::Keystroke::parse("space").unwrap();
        assert_eq!(
            Settings::default().editor_command_for(&space),
            Some(EditorCommand::PlayPause)
        );
    }

    #[test]
    fn shifted_symbols_map_back_to_their_key() {
        // macOS reports ⌘⇧2 as "@" with shift already consumed.
        let mut ks = gpui_kit::Keystroke::parse("cmd-2").unwrap();
        ks.key = "@".into();
        assert_eq!(
            Shortcut::from_keystroke(&ks),
            Some(Shortcut::new(Mods::CMD_SHIFT, "2"))
        );
        let mut ks = gpui_kit::Keystroke::parse("ctrl-1").unwrap();
        ks.key = "!".into();
        assert_eq!(
            Shortcut::from_keystroke(&ks),
            Some(Shortcut::new(
                Mods {
                    ctrl: true,
                    shift: true,
                    ..Mods::NONE
                },
                "1"
            ))
        );
    }

    #[test]
    fn conflicts_are_found() {
        let s = Settings::default();
        let taken = Shortcut::new(Mods::CTRL_SHIFT, "A");
        assert_eq!(
            s.global_conflict(&taken, GlobalAction::ShowBar),
            Some(GlobalAction::ScreenshotArea)
        );
        assert_eq!(
            s.global_conflict(&taken, GlobalAction::ScreenshotArea),
            None
        );
    }
}
