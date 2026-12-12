//! Captions: the microphone transcript, how it is grouped into lines on the output timeline,
//! and the style the compositor draws it in.

use crate::media;
use crate::project::{Project, Rgb};
use crate::store;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

// ---------------------------------------------------------------- transcript

/// One spoken word, timed in source (recording) seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub locale: String,
    pub words: Vec<Word>,
}

impl Transcript {
    /// The words as plain paragraphs: a new paragraph after a sentence end followed by a pause.
    pub fn paragraphs(&self) -> Vec<std::ops::Range<usize>> {
        let mut out = vec![];
        let mut start = 0;
        for i in 0..self.words.len() {
            let w = &self.words[i];
            let gap = self
                .words
                .get(i + 1)
                .map_or(f64::INFINITY, |n| n.start - w.end);
            if ends_sentence(&w.text) && gap > PARAGRAPH_PAUSE || i + 1 == self.words.len() {
                out.push(start..i + 1);
                start = i + 1;
            }
        }
        out
    }

    /// Indices of words that contain `query` (case-insensitive). Empty for an empty query.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        self.words
            .iter()
            .enumerate()
            .filter(|(_, w)| w.text.to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }

    pub fn text(&self) -> String {
        self.paragraphs()
            .into_iter()
            .map(|r| {
                self.words[r]
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// The transcript rewritten as `text`, keeping each word where it was spoken.
    ///
    /// The new words are lined up against the old ones. A word that survives (ignoring case
    /// and punctuation) keeps its exact timing. Replaced words share the time of the words
    /// they replace, and inserted words squeeze in beside their neighbours.
    pub fn edited(&self, text: &str) -> Result<Transcript, EditError> {
        let new: Vec<&str> = text.split_whitespace().collect();
        if new.is_empty() {
            return Err(EditError::Empty);
        }
        if self.words.is_empty() {
            return Err(EditError::Untimed);
        }
        let old: Vec<String> = self.words.iter().map(|w| word_key(&w.text)).collect();
        let keys: Vec<String> = new.iter().map(|w| word_key(w)).collect();
        let mut out: Vec<Word> = Vec::with_capacity(new.len());
        let (mut i, mut j) = (0, 0);
        // Each match, then a sentinel past the end so the trailing gap is placed too.
        for (ai, aj) in matches(&old, &keys)
            .into_iter()
            .chain([(old.len(), new.len())])
        {
            let next = self.words.get(ai);
            let shared = place(&mut out, &self.words[i..ai], &new[j..aj], next);
            match (next, out.last_mut()) {
                // `place` already timed the matched word's slot; give it the edited spelling.
                (Some(_), Some(last)) if shared => last.text = new[aj].to_string(),
                (Some(n), _) => out.push(Word {
                    text: new[aj].to_string(),
                    start: n.start,
                    end: n.end,
                }),
                (None, _) => {}
            }
            (i, j) = (ai + 1, aj + 1);
        }
        Ok(Transcript {
            locale: self.locale.clone(),
            words: out,
        })
    }
}

/// Why an edited transcript can't replace the current one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The edited text has no words.
    Empty,
    /// The current transcript has no timed words to line the edit up against.
    Untimed,
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            EditError::Empty => {
                "The transcript is empty. Type some words, or use Delete transcript to remove it."
            }
            EditError::Untimed => {
                "This transcript has no timed words to edit. Transcribe again, then edit it."
            }
        })
    }
}

/// How a word is compared when lining up an edit: case and punctuation don't count.
fn word_key(w: &str) -> String {
    let k: String = w
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    if k.is_empty() { w.to_string() } else { k }
}

/// Above this many cells the middle of an edit is retimed as one block instead of diffed.
const DIFF_CELLS: usize = 4_000_000;

/// Index pairs of words common to `a` and `b`, in order: the shared prefix and suffix, and a
/// longest common subsequence of what lies between.
fn matches(a: &[String], b: &[String]) -> Vec<(usize, usize)> {
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let mut out: Vec<(usize, usize)> = (0..pre).map(|k| (k, k)).collect();
    let cols = mb.len() + 1;
    if ma.len() * mb.len() <= DIFF_CELLS {
        // lcs[i * cols + j]: length of the longest common subsequence of ma[i..] and mb[j..].
        let mut lcs = vec![0u32; (ma.len() + 1) * cols];
        for i in (0..ma.len()).rev() {
            for j in (0..mb.len()).rev() {
                lcs[i * cols + j] = if ma[i] == mb[j] {
                    lcs[(i + 1) * cols + j + 1] + 1
                } else {
                    lcs[(i + 1) * cols + j].max(lcs[i * cols + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < ma.len() && j < mb.len() {
            if ma[i] == mb[j] {
                out.push((pre + i, pre + j));
                (i, j) = (i + 1, j + 1);
            } else if lcs[(i + 1) * cols + j] >= lcs[i * cols + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out.extend((0..suf).map(|k| (a.len() - suf + k, b.len() - suf + k)));
    out
}

/// Longest an inserted word is given when there is silence to put it in.
const INSERT_WORD: f64 = 0.3;

/// Time the new words `new`, which stand where the old words `old` were, onto `out`. `next`
/// is the old word just after the gap. Returns true when there was no room and `next`'s slot
/// was shared with the inserted words; it is then already the last word in `out`.
fn place(out: &mut Vec<Word>, old: &[Word], new: &[&str], next: Option<&Word>) -> bool {
    if new.is_empty() {
        return false;
    }
    if let (Some(a), Some(b)) = (old.first(), old.last()) {
        spread(out, a.start, b.end, new.iter().copied());
        return false;
    }
    let want = INSERT_WORD * new.len() as f64;
    match (out.last().map(|w| w.end), next.map(|w| w.start)) {
        (Some(lo), hi) => {
            let hi = hi.unwrap_or(lo + want).min(lo + want);
            if hi - lo >= MIN_INSERT * new.len() as f64 {
                spread(out, lo, hi, new.iter().copied());
            } else if let Some(prev) = out.pop() {
                // No silence here: the previous word shares its slot.
                let texts = std::iter::once(prev.text.as_str()).chain(new.iter().copied());
                let texts: Vec<String> = texts.map(str::to_string).collect();
                spread(out, prev.start, prev.end, texts.iter().map(String::as_str));
            }
            false
        }
        (None, Some(hi)) => {
            let lo = (hi - want).max(0.0);
            if hi - lo >= MIN_INSERT * new.len() as f64 {
                spread(out, lo, hi, new.iter().copied());
                false
            } else if let Some(n) = next {
                // The very start, with no lead-in: the first spoken word shares its slot.
                let texts = new.iter().copied().chain([n.text.as_str()]);
                let texts: Vec<String> = texts.map(str::to_string).collect();
                spread(out, n.start, n.end, texts.iter().map(String::as_str));
                true
            } else {
                false
            }
        }
        // Unreachable: a non-empty transcript always has a word before or after a gap.
        (None, None) => false,
    }
}

/// Shortest slot an inserted word may get from silence before it shares a neighbour's.
const MIN_INSERT: f64 = 0.08;

/// Split `start..end` over `texts`, each word's share by its length.
fn spread<'a>(out: &mut Vec<Word>, start: f64, end: f64, texts: impl Iterator<Item = &'a str>) {
    let texts: Vec<&str> = texts.collect();
    let weight = |t: &str| t.chars().count() as f64 + 1.0;
    let total: f64 = texts.iter().map(|t| weight(t)).sum();
    let (mut at, last) = (start, texts.len().saturating_sub(1));
    for (k, t) in texts.into_iter().enumerate() {
        // The last word ends exactly on `end`, so the next word's start isn't overrun.
        let to = if k == last {
            end
        } else {
            at + (end - start) * weight(t) / total
        };
        out.push(Word {
            text: t.to_string(),
            start: at,
            end: to,
        });
        at = to;
    }
}

/// Pause after a sentence that starts a new transcript paragraph.
const PARAGRAPH_PAUSE: f64 = 0.45;

fn ends_sentence(t: &str) -> bool {
    t.ends_with(['.', '?', '!'])
}

// ---------------------------------------------------------------- style

/// Typeface a caption is set in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptionFont {
    #[default]
    Simple,
    Bold,
    Mono,
    Serif,
    Hand,
}

impl CaptionFont {
    pub const ALL: [CaptionFont; 5] = [
        CaptionFont::Simple,
        CaptionFont::Bold,
        CaptionFont::Mono,
        CaptionFont::Serif,
        CaptionFont::Hand,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CaptionFont::Simple => "Simple",
            CaptionFont::Bold => "Bold",
            CaptionFont::Mono => "Mono",
            CaptionFont::Serif => "Serif",
            CaptionFont::Hand => "Hand",
        }
    }

    /// Font family the UI previews this face with.
    pub fn family(self) -> &'static str {
        match self {
            CaptionFont::Simple | CaptionFont::Bold => "Geist",
            CaptionFont::Mono => "Geist Mono",
            CaptionFont::Serif => "Georgia",
            CaptionFont::Hand => "Noteworthy",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LetterCase {
    #[default]
    AsSpoken,
    Upper,
    Title,
    Lower,
}

impl LetterCase {
    pub fn apply(self, s: &str) -> String {
        match self {
            LetterCase::AsSpoken => s.to_string(),
            LetterCase::Upper => s.to_uppercase(),
            LetterCase::Lower => s.to_lowercase(),
            LetterCase::Title => {
                let mut c = s.chars();
                match c.next() {
                    Some(f) => f
                        .to_uppercase()
                        .chain(c.flat_map(char::to_lowercase))
                        .collect(),
                    None => String::new(),
                }
            }
        }
    }
}

/// How much of a line shows before it is spoken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reveal {
    /// The whole line at once.
    #[default]
    Line,
    /// Words appear as they are spoken.
    Word,
    /// Only the word being spoken.
    Single,
}

/// Where a line's words sit while it reveals word by word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Growth {
    /// Laid out as the full line; words fill their final places.
    #[default]
    Full,
    /// Grows rightward from where the full line starts.
    Expanding,
    /// Stays centred as it grows.
    Centered,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub width: f32,
    pub color: Rgb,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Backdrop {
    pub color: Rgb,
    /// 0..=100
    pub opacity: f32,
}

/// How the word being spoken stands out.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Active {
    /// Like the rest.
    Plain,
    /// In its own colour.
    Fill(Rgb),
    /// On a marker swatch, with `text` over it.
    Marker { swatch: Rgb, text: Rgb },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaptionStyle {
    pub font: CaptionFont,
    /// Text height in px on a 1080-short-side canvas.
    pub size: f32,
    pub case: LetterCase,
    pub fill: Rgb,
    /// Opacity (0..=100) of words other than the one being spoken.
    pub rest_opacity: f32,
    pub stroke: Option<Stroke>,
    pub backdrop: Option<Backdrop>,
    /// Drop shadow strength, 0..=100; 0 is none.
    pub shadow: f32,
    pub active: Active,
    pub reveal: Reveal,
    pub growth: Growth,
    /// Centre of the caption on the canvas: fractions across and down, 0..=1.
    pub position: (f32, f32),
}

impl CaptionStyle {
    pub fn clamped(self) -> CaptionStyle {
        CaptionStyle {
            size: self.size.clamp(16.0, 120.0),
            rest_opacity: self.rest_opacity.clamp(0.0, 100.0),
            shadow: self.shadow.clamp(0.0, 100.0),
            stroke: self.stroke.map(|s| Stroke {
                width: s.width.clamp(0.0, 12.0),
                ..s
            }),
            backdrop: self.backdrop.map(|b| Backdrop {
                opacity: b.opacity.clamp(0.0, 100.0),
                ..b
            }),
            position: (
                self.position.0.clamp(0.0, 1.0),
                self.position.1.clamp(0.0, 1.0),
            ),
            ..self
        }
    }
}

/// A built-in look. The style it produces is a starting point the user can edit and save.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Template {
    Clarity,
    Shade,
    Signal,
    Highlighter,
    Rally,
    Dispatch,
    Folio,
    Jot,
    Beat,
}

const WHITE: Rgb = Rgb(0xff, 0xff, 0xff);
const INK: Rgb = Rgb(0x12, 0x12, 0x14);
const EMBER: Rgb = Rgb(0xff, 0x7a, 0x3d);

impl Template {
    pub const ALL: [Template; 9] = [
        Template::Clarity,
        Template::Shade,
        Template::Signal,
        Template::Highlighter,
        Template::Rally,
        Template::Dispatch,
        Template::Folio,
        Template::Jot,
        Template::Beat,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Template::Clarity => "Clarity",
            Template::Shade => "Shade",
            Template::Signal => "Signal",
            Template::Highlighter => "Highlighter",
            Template::Rally => "Rally",
            Template::Dispatch => "Dispatch",
            Template::Folio => "Folio",
            Template::Jot => "Jot",
            Template::Beat => "Beat",
        }
    }

    pub fn style(self) -> CaptionStyle {
        let base = CaptionStyle {
            font: CaptionFont::Simple,
            size: 44.0,
            case: LetterCase::AsSpoken,
            fill: WHITE,
            rest_opacity: 100.0,
            stroke: None,
            backdrop: None,
            shadow: 45.0,
            active: Active::Plain,
            reveal: Reveal::Line,
            growth: Growth::Full,
            position: (0.5, 0.86),
        };
        match self {
            Template::Clarity => CaptionStyle {
                reveal: Reveal::Word,
                growth: Growth::Centered,
                ..base
            },
            Template::Shade => CaptionStyle {
                rest_opacity: 45.0,
                backdrop: Some(Backdrop {
                    color: INK,
                    opacity: 82.0,
                }),
                shadow: 0.0,
                ..base
            },
            Template::Signal => CaptionStyle {
                active: Active::Fill(EMBER),
                ..base
            },
            Template::Highlighter => CaptionStyle {
                active: Active::Marker {
                    swatch: Rgb(0xd7, 0xf5, 0x4a),
                    text: INK,
                },
                ..base
            },
            Template::Rally => CaptionStyle {
                font: CaptionFont::Bold,
                size: 54.0,
                case: LetterCase::Upper,
                active: Active::Fill(Rgb(0xff, 0xd4, 0x3b)),
                stroke: Some(Stroke {
                    width: 3.0,
                    color: INK,
                }),
                ..base
            },
            Template::Dispatch => CaptionStyle {
                font: CaptionFont::Mono,
                size: 40.0,
                backdrop: Some(Backdrop {
                    color: Rgb(0, 0, 0),
                    opacity: 92.0,
                }),
                shadow: 0.0,
                active: Active::Fill(Rgb(0x5f, 0xe3, 0x8f)),
                ..base
            },
            Template::Folio => CaptionStyle {
                font: CaptionFont::Serif,
                fill: Rgb(0x2a, 0x24, 0x1c),
                rest_opacity: 70.0,
                backdrop: Some(Backdrop {
                    color: Rgb(0xf6, 0xef, 0xdc),
                    opacity: 96.0,
                }),
                shadow: 0.0,
                ..base
            },
            Template::Jot => CaptionStyle {
                font: CaptionFont::Hand,
                size: 46.0,
                active: Active::Fill(Rgb(0xff, 0x6b, 0x9d)),
                ..base
            },
            Template::Beat => CaptionStyle {
                font: CaptionFont::Bold,
                size: 76.0,
                case: LetterCase::Upper,
                fill: Rgb(0xff, 0xe0, 0x4a),
                stroke: Some(Stroke {
                    width: 5.0,
                    color: INK,
                }),
                reveal: Reveal::Single,
                ..base
            },
        }
    }
}

/// A style the user saved from the editor, kept across projects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedStyle {
    pub name: String,
    pub style: CaptionStyle,
}

/// Captions for one project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Captions {
    pub visible: bool,
    /// Editing replaces the transcript, so prior undo states can share it.
    pub transcript: Option<Arc<Transcript>>,
    pub style: CaptionStyle,
}

impl Default for Captions {
    fn default() -> Self {
        Captions {
            visible: true,
            transcript: None,
            style: Template::Clarity.style(),
        }
    }
}

// ---------------------------------------------------------------- lines

/// A word placed on the output timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct TimedWord {
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// Index into the transcript's words.
    pub index: usize,
}

/// A caption line: shown from its first word until the next line (or a short hold).
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub words: Vec<TimedWord>,
    pub start: f64,
    pub end: f64,
}

/// Longest a caption line gets before it breaks, in characters.
const LINE_CHARS: usize = 32;
/// A silence this long ends a line.
const LINE_PAUSE: f64 = 0.7;
/// How long a line stays up after its last word when nothing follows straight away.
const LINE_HOLD: f64 = 0.6;

/// Group the transcript into caption lines along the output timeline. Words in cut-out spans
/// are dropped; speed changes move the rest.
pub fn lines(p: &Project) -> Vec<Line> {
    let Some(t) = &p.captions.transcript else {
        return vec![];
    };
    let out_time = p.out_time_lookup();
    let words: Vec<TimedWord> = t
        .words
        .iter()
        .enumerate()
        .filter_map(|(index, w)| {
            let start = out_time(w.start)?;
            let end = out_time(w.end).unwrap_or(start + 0.2).max(start + 0.05);
            Some(TimedWord {
                text: w.text.clone(),
                start,
                end,
                index,
            })
        })
        .collect();
    group(words)
}

fn group(words: Vec<TimedWord>) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![];
    let mut cur: Vec<TimedWord> = vec![];
    let mut chars = 0;
    for w in words {
        let breaks = cur.last().is_some_and(|last| {
            w.start - last.end > LINE_PAUSE
                || ends_sentence(&last.text)
                || chars + 1 + w.text.chars().count() > LINE_CHARS
        });
        if breaks {
            push_line(&mut lines, std::mem::take(&mut cur));
            chars = 0;
        }
        chars += w.text.chars().count() + usize::from(chars > 0);
        cur.push(w);
    }
    push_line(&mut lines, cur);
    // Hold each line until the next one starts, but not for long through a silence.
    for i in 0..lines.len() {
        let last = lines[i].words.last().map_or(lines[i].end, |w| w.end);
        let next = lines.get(i + 1).map_or(f64::INFINITY, |l| l.start);
        lines[i].end = next.min(last + LINE_HOLD);
    }
    lines
}

fn push_line(lines: &mut Vec<Line>, words: Vec<TimedWord>) {
    if let (Some(f), Some(l)) = (words.first(), words.last()) {
        let (start, end) = (f.start, l.end);
        lines.push(Line { words, start, end });
    }
}

/// The line on screen at output time `t`.
pub fn line_at(lines: &[Line], t: f64) -> Option<&Line> {
    lines.iter().find(|l| t >= l.start && t < l.end)
}

// ---------------------------------------------------------------- transcribing

#[derive(Debug, Clone, PartialEq)]
pub enum TranscribeError {
    NoMic,
    FfmpegMissing,
    Extract(String),
    Helper(String),
    Empty,
}

impl std::fmt::Display for TranscribeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TranscribeError::NoMic => write!(
                f,
                "This recording has no microphone track, so there's nothing to transcribe."
            ),
            TranscribeError::FfmpegMissing => write!(
                f,
                "Can't read the microphone track: ffmpeg was not found. Install it with Homebrew (brew install ffmpeg) and try again."
            ),
            TranscribeError::Extract(m) => write!(
                f,
                "Couldn't read the microphone track ({m}). The recording is unchanged; try again."
            ),
            TranscribeError::Helper(m) => write!(f, "{m} The recording is unchanged."),
            TranscribeError::Empty => write!(
                f,
                "No speech was found in the microphone track. Check the mic was on while recording."
            ),
        }
    }
}

/// Transcribe the project's microphone track on device. `progress` gets 0..1 as it goes.
pub fn transcribe(
    dir: &Path,
    p: &Project,
    progress: &dyn Fn(f32),
) -> Result<Transcript, TranscribeError> {
    if !p.source.has_mic {
        return Err(TranscribeError::NoMic);
    }
    let ff = media::ffmpeg_path().ok_or(TranscribeError::FfmpegMissing)?;
    let mic = usize::from(p.source.has_system_audio);
    let wav = dir.join("transcript-audio.wav");
    // Pad a late-starting mic track from 0 so word times line up with the video.
    let out = Command::new(ff)
        .args(["-v", "error", "-y", "-nostdin", "-i"])
        .arg(store::screen_video(dir))
        .args([
            "-map",
            &format!("0:a:{mic}"),
            "-af",
            "aresample=async=1:first_pts=0",
            "-ac",
            "1",
            "-ar",
            "16000",
        ])
        .arg(&wav)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| TranscribeError::Extract(e.to_string()))?;
    if !out.status.success() {
        return Err(TranscribeError::Extract(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    let result = run_helper(&wav, progress);
    let _ = std::fs::remove_file(&wav);
    let t = result?;
    if t.words.is_empty() {
        return Err(TranscribeError::Empty);
    }
    Ok(t)
}

fn run_helper(wav: &Path, progress: &dyn Fn(f32)) -> Result<Transcript, TranscribeError> {
    use std::io::BufRead;
    let mut child = Command::new(media::helper_path())
        .args(["transcribe", "--in"])
        .arg(wav)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| TranscribeError::Helper(format!("Couldn't start the speech helper ({e}).")))?;
    let Some(stdout) = child.stdout.take() else {
        return Err(TranscribeError::Helper(
            "The speech helper gave no output.".into(),
        ));
    };
    let mut found = None;
    let mut failure = None;
    for line in std::io::BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        match parse_event(&line) {
            Some(Event::Progress(f)) => progress(f),
            Some(Event::Transcript(t)) => found = Some(t),
            Some(Event::Error(m)) => failure = Some(m),
            None => {}
        }
    }
    let _ = child.wait();
    match (found, failure) {
        (Some(t), _) => Ok(t),
        (None, Some(m)) => Err(TranscribeError::Helper(m)),
        (None, None) => Err(TranscribeError::Helper(
            "The speech helper stopped without a transcript.".into(),
        )),
    }
}

#[derive(Debug, PartialEq)]
enum Event {
    Progress(f32),
    Transcript(Transcript),
    Error(String),
}

fn parse_event(line: &str) -> Option<Event> {
    #[derive(Deserialize)]
    #[serde(tag = "event", rename_all = "lowercase")]
    enum Raw {
        Progress { fraction: f32 },
        Transcript { locale: String, words: Vec<Word> },
        Error { message: String },
    }
    Some(match serde_json::from_str::<Raw>(line).ok()? {
        Raw::Progress { fraction } => Event::Progress(fraction.clamp(0.0, 1.0)),
        Raw::Transcript { locale, words } => Event::Transcript(Transcript { locale, words }),
        Raw::Error { message } => Event::Error(message),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Source, SourceKind};

    fn w(text: &str, start: f64, end: f64) -> Word {
        Word {
            text: text.into(),
            start,
            end,
        }
    }

    fn project(words: Vec<Word>) -> Project {
        let mut p = Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Recording,
                width: 10,
                height: 10,
                fps: 30.0,
                duration: 20.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: true,
                points_w: 10.0,
                points_h: 10.0,
            },
        );
        p.captions.transcript = Some(Arc::new(Transcript {
            locale: "en_US".into(),
            words,
        }));
        p
    }

    #[test]
    fn lines_break_on_sentences_pauses_and_length() {
        let p = project(vec![
            w("Hello", 0.3, 0.6),
            w("everyone.", 0.6, 1.4),
            w("I", 1.5, 1.6),
            w("hope", 1.6, 1.8),
            w("so", 3.0, 3.2),
        ]);
        let l = lines(&p);
        let texts: Vec<Vec<&str>> = l
            .iter()
            .map(|l| l.words.iter().map(|w| w.text.as_str()).collect())
            .collect();
        assert_eq!(
            texts,
            [vec!["Hello", "everyone."], vec!["I", "hope"], vec!["so"]]
        );
        // Held until the next line starts, or briefly through a pause.
        assert_eq!(l[0].end, 1.5);
        assert!((l[1].end - 2.4).abs() < 1e-9);
        assert_eq!(
            line_at(&l, 1.55).map(|l| l.words[0].text.as_str()),
            Some("I")
        );
        assert!(line_at(&l, 2.7).is_none());
    }

    #[test]
    fn long_runs_wrap_and_cut_words_vanish() {
        let words: Vec<Word> = (0..12)
            .map(|i| w("word", i as f64 * 0.3, i as f64 * 0.3 + 0.25))
            .collect();
        let mut p = project(words);
        for l in lines(&p) {
            let len: usize = l.words.iter().map(|w| w.text.len() + 1).sum::<usize>() - 1;
            assert!(len <= LINE_CHARS);
        }
        // Cut 0.5..1.0 out: words starting in it are gone; later ones move earlier.
        assert!(p.split_at(0.5) && p.split_at(1.0) && p.remove_segment(1));
        let all: Vec<TimedWord> = lines(&p).into_iter().flat_map(|l| l.words).collect();
        assert_eq!(all.len(), 10);
        assert!((all[2].start - 0.7).abs() < 1e-9);
    }

    #[test]
    fn paragraphs_and_search() {
        let t = Transcript {
            locale: "en_US".into(),
            words: vec![
                w("Hi", 0.0, 0.2),
                w("there.", 0.2, 0.5),
                w("Out", 1.5, 1.7),
                w("loud", 1.7, 2.0),
            ],
        };
        assert_eq!(t.paragraphs(), [0..2, 2..4]);
        assert_eq!(t.text(), "Hi there.\n\nOut loud");
        assert_eq!(t.search("OU"), [2, 3]);
        assert!(t.search("  ").is_empty());
    }

    fn words(t: &Transcript) -> Vec<(&str, f64, f64)> {
        t.words
            .iter()
            .map(|w| (w.text.as_str(), w.start, w.end))
            .collect()
    }

    fn spoken() -> Transcript {
        Transcript {
            locale: "en_US".into(),
            words: vec![
                w("Hello", 1.0, 1.4),
                w("wrld", 1.4, 1.8),
                w("this", 2.5, 2.7),
                w("is", 2.7, 2.8),
                w("Cue.", 2.8, 3.2),
            ],
        }
    }

    #[test]
    fn edit_keeps_timings_and_retimes_only_what_changed() {
        let t = spoken();
        assert_eq!(t.edited(&t.text()).unwrap(), t);
        // Case and punctuation fixes keep the exact timing.
        let e = t.edited("hello, wrld this is cue!").unwrap();
        assert_eq!(e.words[0].text, "hello,");
        assert_eq!(
            e.words.iter().map(|w| (w.start, w.end)).collect::<Vec<_>>(),
            t.words.iter().map(|w| (w.start, w.end)).collect::<Vec<_>>()
        );
        // A fixed word takes the slot of the one it replaces.
        let e = t.edited("Hello world this is Cue.").unwrap();
        assert_eq!(words(&e)[1], ("world", 1.4, 1.8));
        // Two words for one share its slot; the rest don't move.
        let e = t.edited("Hello big world this is Cue.").unwrap();
        assert_eq!(words(&e)[0], ("Hello", 1.0, 1.4));
        assert_eq!((e.words[1].start, e.words[2].end), (1.4, 1.8));
        assert_eq!(words(&e)[3], ("this", 2.5, 2.7));
        // Deleting drops words without moving the others.
        let e = t.edited("Hello this is Cue.").unwrap();
        assert_eq!(words(&e)[1], ("this", 2.5, 2.7));
    }

    #[test]
    fn edit_inserts_into_silence_or_shares_a_neighbour() {
        let t = spoken();
        // Into the pause after "wrld".
        let e = t.edited("Hello wrld, so, this is Cue.").unwrap();
        let so = &e.words[2];
        assert_eq!(so.text, "so,");
        assert!(so.start >= 1.8 && so.end <= 2.5, "{so:?}");
        // No pause between "this" and "is": "this" shares its slot.
        let e = t.edited("Hello wrld this really is Cue.").unwrap();
        assert_eq!((e.words[2].start, e.words[3].end), (2.5, 2.7));
        assert_eq!(words(&e)[4], ("is", 2.7, 2.8));
        // Before the first word, in the lead-in.
        let e = t.edited("Well Hello wrld this is Cue.").unwrap();
        assert!(e.words[0].start >= 0.0 && e.words[0].end <= 1.0);
        // After the last word.
        let e = t.edited("Hello wrld this is Cue. Bye").unwrap();
        assert!(e.words[5].start >= 3.2);
        // Times never run backwards.
        for e in [
            t.edited("A b c d e f g").unwrap(),
            t.edited("Now Hello wrld this is Cue. Bye bye").unwrap(),
        ] {
            assert!(e.words.windows(2).all(|p| p[0].end <= p[1].start + 1e-9));
            assert!(e.words.iter().all(|w| w.start <= w.end));
        }
    }

    #[test]
    fn edit_with_no_lead_in_shares_the_first_word() {
        let t = Transcript {
            locale: "en_US".into(),
            words: vec![w("Hi", 0.0, 0.4), w("there", 0.4, 0.8)],
        };
        let e = t.edited("Oh hi there").unwrap();
        assert_eq!(words(&e)[1].0, "hi");
        assert_eq!((e.words[0].start, e.words[1].end), (0.0, 0.4));
        assert_eq!(words(&e)[2], ("there", 0.4, 0.8));
    }

    #[test]
    fn edit_refuses_empty_text() {
        assert_eq!(spoken().edited(" \n ").unwrap_err(), EditError::Empty);
    }

    #[test]
    fn case_and_helper_events() {
        assert_eq!(LetterCase::Title.apply("hELLO"), "Hello");
        assert_eq!(LetterCase::Upper.apply("go"), "GO");
        assert_eq!(
            parse_event(r#"{"event":"progress","stage":"transcribe","fraction":0.5}"#),
            Some(Event::Progress(0.5))
        );
        assert_eq!(
            parse_event(
                r#"{"event":"transcript","locale":"en_US","words":[{"text":"Hi","start":0.1,"end":0.4}]}"#
            ),
            Some(Event::Transcript(Transcript {
                locale: "en_US".into(),
                words: vec![w("Hi", 0.1, 0.4)]
            }))
        );
        assert_eq!(
            parse_event(r#"{"event":"error","message":"nope"}"#),
            Some(Event::Error("nope".into()))
        );
        assert_eq!(parse_event("garbage"), None);
    }

    #[test]
    fn old_projects_load_with_default_captions() {
        let p = project(vec![]);
        let mut v = serde_json::to_value(&p).unwrap();
        v.as_object_mut().unwrap().remove("captions");
        let back: Project = serde_json::from_value(v).unwrap();
        assert_eq!(back.captions, Captions::default());
    }
}
