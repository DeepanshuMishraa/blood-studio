//! Teleprompter: a script, where the speaker is in it, and the helper that listens.
//!
//! The helper's `listen` command transcribes the microphone live. `Hearing` keeps the newest
//! words it reported; `Tracker` lines the tail of what was heard up with the script and moves
//! forward only when the words match, so the highlight keeps the speaker's pace, waits through
//! pauses and ignores asides.

use crate::media::{self, MediaError};
use serde::Deserialize;
use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// One whitespace-separated piece of the script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    /// As written, punctuation included.
    pub text: String,
    /// What speech is compared against; empty for punctuation-only pieces like "—".
    pub key: String,
    /// The script had a line break before this token.
    pub break_before: bool,
}

/// A script split into tokens, plus the tokens that can be spoken.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Script {
    pub tokens: Vec<Token>,
    /// Token index of each spoken word, in order.
    spoken: Vec<usize>,
}

impl Script {
    pub fn parse(text: &str) -> Script {
        let mut tokens = vec![];
        for (n, line) in text.lines().enumerate() {
            for (i, w) in line.split_whitespace().enumerate() {
                tokens.push(Token {
                    text: w.to_string(),
                    key: key(w),
                    break_before: n > 0 && i == 0 && !tokens.is_empty(),
                });
            }
        }
        let spoken = (0..tokens.len())
            .filter(|&i| !tokens[i].key.is_empty())
            .collect();
        Script { tokens, spoken }
    }

    pub fn is_empty(&self) -> bool {
        self.spoken.is_empty()
    }

    /// Spoken words in the script.
    pub fn len(&self) -> usize {
        self.spoken.len()
    }

    /// The script's distinct words, punctuation trimmed, for the recogniser to favour.
    pub fn vocabulary(&self) -> Vec<String> {
        const MAX: usize = 100;
        let mut seen = std::collections::HashSet::new();
        self.spoken
            .iter()
            .map(|&i| {
                self.tokens[i]
                    .text
                    .trim_matches(|c: char| !c.is_alphanumeric())
                    .to_string()
            })
            .filter(|w| !w.is_empty() && seen.insert(w.to_lowercase()))
            .take(MAX)
            .collect()
    }

    fn keys(&self) -> impl Iterator<Item = &str> {
        self.spoken.iter().map(|&i| self.tokens[i].key.as_str())
    }

    /// Tokens read so far when `pos` words have been spoken. Punctuation right after the last
    /// spoken word counts as read too.
    pub fn read_tokens(&self, pos: usize) -> usize {
        let Some(&last) = pos.checked_sub(1).and_then(|p| self.spoken.get(p)) else {
            return 0;
        };
        let mut end = last + 1;
        while self.tokens.get(end).is_some_and(|t| t.key.is_empty()) {
            end += 1;
        }
        end
    }
}

/// Comparison form of a word: lower case letters and digits only, small numbers spelled out.
pub fn key(word: &str) -> String {
    let k: String = word
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    const NUMBERS: [&str; 21] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
    ];
    match k.parse::<usize>().ok().and_then(|n| NUMBERS.get(n)) {
        Some(w) => (*w).to_string(),
        None => k,
    }
}

/// Whether a heard word is the script word, allowing for a recogniser's near misses: one
/// wrong letter in a longer word, or a word still being spoken ("wel" for "welcome").
fn same(heard: &str, script: &str) -> bool {
    if heard == script {
        return true;
    }
    let (h, s) = (heard.chars().count(), script.chars().count());
    if h >= 3 && s > h && script.starts_with(heard) {
        return true;
    }
    let allowed = match h.min(s) {
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    };
    allowed > 0 && h.abs_diff(s) <= allowed && edit_distance(heard, script) <= allowed
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != b[j]))
                .min(row[j] + 1)
                .min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// Longest common subsequence of `heard` and `script` under `same`.
fn common(heard: &[String], script: &[&str]) -> usize {
    let mut row = vec![0usize; script.len() + 1];
    for h in heard {
        let mut diag = 0;
        for (j, s) in script.iter().enumerate() {
            let up = row[j + 1];
            row[j + 1] = if same(h, s) { diag + 1 } else { up.max(row[j]) };
            diag = up;
        }
    }
    row[script.len()]
}

/// Words heard so far: the finished ones and the guess for what is being said right now.
#[derive(Default)]
pub struct Hearing {
    settled: Vec<String>,
    guess: Vec<String>,
}

impl Hearing {
    /// Words kept; matching only ever looks at the tail.
    const KEEP: usize = 32;

    pub fn apply(&mut self, text: &str, settled: bool) {
        let words: Vec<String> = text
            .split_whitespace()
            .map(key)
            .filter(|k| !k.is_empty())
            .collect();
        if settled {
            self.settled.extend(words);
            self.guess.clear();
            let over = self.settled.len().saturating_sub(Self::KEEP);
            self.settled.drain(..over);
        } else {
            self.guess = words;
        }
    }

    pub fn tail(&self, n: usize) -> Vec<String> {
        let all: Vec<&String> = self.settled.iter().chain(&self.guess).collect();
        all[all.len().saturating_sub(n)..]
            .iter()
            .map(|s| (*s).clone())
            .collect()
    }

    pub fn clear(&mut self) {
        self.settled.clear();
        self.guess.clear();
    }
}

/// Where the speaker is: how many of the script's spoken words have been said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tracker {
    pub pos: usize,
}

impl Tracker {
    /// Heard words compared at a time.
    const TAIL: usize = 6;
    /// How far ahead a match may land without a stronger agreement.
    const NEAR: usize = 24;

    /// Move to the end of the best match of `heard`'s tail. Returns true when `pos` changed.
    pub fn follow(&mut self, script: &Script, heard: &Hearing) -> bool {
        let tail = heard.tail(Self::TAIL);
        let Some(last) = tail.last() else {
            return false;
        };
        let keys: Vec<&str> = script.keys().collect();
        if keys.is_empty() {
            return false;
        }
        let score = |end: usize| {
            if !same(last, keys[end]) {
                return 0;
            }
            let from = (end + 1).saturating_sub(tail.len() + 2);
            common(&tail, &keys[from..=end])
        };
        // Near: the next words, plus the last few already read so a repeated phrase anchors
        // where it is instead of pulling ahead to a later copy. Jumping further takes more
        // matching words, so one misheard word can't skip a sentence.
        let lo = self.pos.saturating_sub(3);
        let hi = (self.pos + Self::NEAR).min(keys.len());
        let mut best: Option<(usize, usize)> = None;
        for end in lo..hi {
            let ahead = end.saturating_sub(self.pos);
            let needed = match ahead {
                0 => 1,
                1..=3 => 2.min(tail.len()),
                _ => 3.min(tail.len()),
            };
            let s = score(end);
            if s >= needed && best.is_none_or(|(_, b)| s > b) {
                best = Some((end, s));
            }
        }
        // Far: the speaker skipped ahead or went back. Only a run of matching words moves
        // the place that far.
        if best.is_none() && tail.len() >= 4 {
            best = (0..keys.len())
                .map(|end| (end, score(end)))
                .filter(|&(_, s)| s >= 4)
                .max_by_key(|&(end, s)| (s, std::cmp::Reverse(end.abs_diff(self.pos))));
        }
        let Some((end, _)) = best else {
            return false;
        };
        let near = end + 3 >= self.pos;
        let next = if near { self.pos.max(end + 1) } else { end + 1 };
        let changed = next != self.pos;
        self.pos = next;
        changed
    }
}

/// Where to show the speaker, which is ahead of where recognition has them. Words are
/// recognised about `LAG` after they're spoken, so while the speaker keeps talking the place
/// runs that far ahead at their own pace. A lead holds through a pause while recognition
/// catches up, and is dropped if recognition never confirms it (an aside, a fumble).
#[derive(Clone, Debug, Default)]
pub struct Pace {
    /// Recent moves of the recognised place: when, and to where.
    moves: std::collections::VecDeque<(Instant, usize)>,
    shown: usize,
    /// When the lead last grew.
    led_at: Option<Instant>,
}

impl Pace {
    /// How far recognition trails speech, measured with the helper's dictation model.
    const LAG: f32 = 0.5;
    const MAX_LEAD: usize = 2;
    /// Moves this recent set the speaking rate.
    const WINDOW: Duration = Duration::from_secs(3);
    /// No recognised word for this long: the speaker isn't reading on, so don't lead.
    const STALE: Duration = Duration::from_millis(900);
    /// A lead recognition hasn't reached in this long was wrong.
    const HOLD: Duration = Duration::from_millis(1200);

    /// The place to show, given the recognised place `pos`, whether the microphone hears a
    /// voice right now, and the script's `len` spoken words.
    pub fn update(&mut self, pos: usize, voiced: bool, now: Instant, len: usize) -> usize {
        let last = self.moves.back().map(|&(_, p)| p);
        if last != Some(pos) {
            if last.is_some_and(|l| pos < l) {
                // Went back: start over from there.
                self.moves.clear();
                self.shown = pos;
                self.led_at = None;
            }
            self.moves.push_back((now, pos));
        }
        while self
            .moves
            .front()
            .is_some_and(|&(t, _)| now.duration_since(t) > Self::WINDOW)
            && self.moves.len() > 1
        {
            self.moves.pop_front();
        }
        let fresh = self
            .moves
            .back()
            .is_some_and(|&(t, _)| now.duration_since(t) < Self::STALE);
        if voiced && fresh {
            let target = (pos + self.lead()).min(len);
            if target > self.shown {
                self.shown = target;
                self.led_at = Some(now);
            }
        }
        let unconfirmed = self
            .led_at
            .is_none_or(|t| now.duration_since(t) > Self::HOLD);
        if self.shown < pos || unconfirmed {
            self.shown = pos;
        }
        self.shown
    }

    /// Words the speaker is ahead of recognition, from their recent rate.
    fn lead(&self) -> usize {
        let (Some(&(t0, p0)), Some(&(t1, p1))) = (self.moves.front(), self.moves.back()) else {
            return 0;
        };
        let span = t1.duration_since(t0).as_secs_f32();
        if span < 0.4 || p1 <= p0 {
            return 0;
        }
        let rate = (p1 - p0) as f32 / span;
        ((rate * Self::LAG).round() as usize).min(Self::MAX_LEAD)
    }
}

/// What the `listen` helper reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// Listening started; the speech model is ready.
    Ready,
    /// The speech model is being downloaded (first use of a language).
    Downloading,
    Words {
        text: String,
        settled: bool,
    },
    /// Microphone loudness, 0..1.
    Level(f32),
    Failed(String),
}

impl Heard {
    fn parse(line: &str) -> Option<Heard> {
        #[derive(Deserialize)]
        struct Line {
            event: String,
            #[serde(default)]
            text: String,
            #[serde(default, rename = "final")]
            settled: bool,
            #[serde(default)]
            level: f32,
            #[serde(default)]
            message: String,
            #[serde(default)]
            stage: String,
        }
        let l: Line = serde_json::from_str(line).ok()?;
        Some(match l.event.as_str() {
            "ready" => Heard::Ready,
            "progress" if l.stage == "download" => Heard::Downloading,
            "heard" => Heard::Words {
                text: l.text,
                settled: l.settled,
            },
            "level" => Heard::Level(l.level.clamp(0.0, 1.0)),
            "error" => Heard::Failed(l.message),
            _ => return None,
        })
    }
}

/// The helper transcribing the microphone. Dropping it stops listening.
pub struct Listener {
    child: Child,
    rx: Receiver<Heard>,
}

impl Listener {
    /// Listen to microphone `mic` (an AVCaptureDevice id), or the system default input,
    /// favouring the words in `hint`.
    pub fn start(mic: Option<&str>, hint: &[String]) -> Result<Listener, MediaError> {
        let mut cmd = media::helper_cmd()?;
        cmd.arg("listen");
        if let Some(m) = mic {
            cmd.args(["--mic", m]);
        }
        if !hint.is_empty() {
            cmd.args(["--hint", &hint.join(" ")]);
        }
        let mut child = cmd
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
                "The teleprompter's listener started without an output pipe. Start the recording again to retry.".into(),
            ));
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(h) = Heard::parse(&line)
                    && tx.send(h).is_err()
                {
                    return;
                }
            }
        });
        Ok(Listener { child, rx })
    }

    /// Everything reported since the last call.
    pub fn drain(&self) -> Vec<Heard> {
        self.rx.try_iter().collect()
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Closing stdin asks the helper to exit; kill covers a stuck one.
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "Hello everyone, and welcome to Cue.\nToday I'll show you how to record your screen — in 3 easy steps. The first step is to open the capture bar.";

    fn say(t: &mut Tracker, s: &Script, h: &mut Hearing, words: &str) -> usize {
        for w in words.split_whitespace() {
            h.apply(w, true);
            t.follow(s, h);
        }
        t.pos
    }

    #[test]
    fn parse_keeps_text_and_line_breaks() {
        let s = Script::parse(SCRIPT);
        assert_eq!(s.tokens[1].text, "everyone,");
        assert_eq!(s.tokens[1].key, "everyone");
        assert!(s.tokens[6].break_before && s.tokens[6].text == "Today");
        let dash = s
            .tokens
            .iter()
            .position(|t| t.text == "—")
            .expect("dash token");
        assert!(s.tokens[dash].key.is_empty());
        assert_eq!(key("3"), "three");
        assert_eq!(key("I'll"), "ill");
    }

    #[test]
    fn follows_word_by_word() {
        let s = Script::parse(SCRIPT);
        let (mut t, mut h) = (Tracker::default(), Hearing::default());
        assert_eq!(say(&mut t, &s, &mut h, "hello"), 1);
        assert_eq!(say(&mut t, &s, &mut h, "everyone and welcome"), 4);
        assert_eq!(say(&mut t, &s, &mut h, "to cue today"), 7);
    }

    #[test]
    fn waits_through_asides_and_silence() {
        let s = Script::parse(SCRIPT);
        let (mut t, mut h) = (Tracker::default(), Hearing::default());
        say(&mut t, &s, &mut h, "hello everyone");
        assert_eq!(say(&mut t, &s, &mut h, "um sorry let me cough"), 2);
        assert_eq!(say(&mut t, &s, &mut h, "and welcome"), 4);
    }

    #[test]
    fn a_repeated_word_does_not_pull_ahead() {
        let s = Script::parse(SCRIPT);
        let (mut t, mut h) = (Tracker::default(), Hearing::default());
        let p = say(&mut t, &s, &mut h, "hello everyone and welcome to");
        // Re-reporting the same words (a refreshed guess) keeps the place.
        h.apply("to", false);
        assert!(!t.follow(&s, &h));
        assert_eq!(t.pos, p);
    }

    #[test]
    fn tolerates_misheard_and_numeric_words() {
        let s = Script::parse(SCRIPT);
        let (mut t, mut h) = (Tracker::default(), Hearing::default());
        say(&mut t, &s, &mut h, "hello everyone and welcome to queue");
        // "queue" for "Cue" is missed, but the next words carry the place on.
        let p = say(
            &mut t,
            &s,
            &mut h,
            "today ill show you how to record your screen in 3 easy",
        );
        let easy = s.keys().position(|k| k == "easy").expect("easy");
        assert_eq!(p, easy + 1);
    }

    #[test]
    fn partial_guesses_move_and_settle() {
        let s = Script::parse("Recognition happens on device");
        let (mut t, mut h) = (Tracker::default(), Hearing::default());
        h.apply("recog", false);
        t.follow(&s, &h);
        assert_eq!(t.pos, 1);
        h.apply("recognition happens", true);
        t.follow(&s, &h);
        assert_eq!(t.pos, 2);
    }

    #[test]
    fn moves_on_the_first_syllables_of_a_word() {
        let s = Script::parse(SCRIPT);
        let (mut t, mut h) = (Tracker::default(), Hearing::default());
        h.apply("hello everyone and wel", false);
        t.follow(&s, &h);
        assert_eq!(t.pos, 4);
    }

    #[test]
    fn script_vocabulary_is_distinct_bare_words() {
        let s = Script::parse("Hello, hello — Cue's great. Great!");
        assert_eq!(s.vocabulary(), ["Hello", "Cue's", "great"]);
    }

    #[test]
    fn skipping_ahead_resyncs_after_a_run_of_words() {
        let s = Script::parse(SCRIPT);
        let (mut t, mut h) = (Tracker::default(), Hearing::default());
        say(&mut t, &s, &mut h, "hello");
        let p = say(&mut t, &s, &mut h, "first step is to open");
        let open = s.keys().position(|k| k == "open").expect("open");
        assert_eq!(p, open + 1);
    }

    #[test]
    fn read_tokens_include_trailing_punctuation() {
        let s = Script::parse("Wait — now go");
        assert_eq!(s.read_tokens(0), 0);
        assert_eq!(s.read_tokens(1), 2);
        assert_eq!(s.read_tokens(3), 4);
    }

    #[test]
    fn follows_a_real_recogniser_stream() {
        // As the helper reported `say` reading the script: guesses that grow, then settle.
        let s = Script::parse(SCRIPT);
        let (mut t, mut h) = (Tracker::default(), Hearing::default());
        let mut feed = |text: &str, settled: bool| {
            h.apply(text, settled);
            t.follow(&s, &h);
            t.pos
        };
        assert_eq!(feed("Hello", false), 1);
        assert_eq!(feed("Hello everyone", false), 2);
        assert_eq!(feed("Hello everyone and welcome to", false), 5);
        feed("Hello everyone and welcome to Q.", false);
        assert_eq!(feed("Hello, everyone, and welcome to Q.", true), 5);
        feed(" Today I will", false);
        feed(" Today I will show you how to record", false);
        let p = feed(
            " Today, I will show you how to record your screen in 3 easy steps.",
            true,
        );
        let steps = s.keys().position(|k| k == "steps").expect("steps");
        assert_eq!(p, steps + 1);
    }

    #[test]
    fn follows_a_dictation_stream() {
        // As the helper's dictation model reported `say` reading the script: one unpunctuated
        // guess that grows a word at a time, numbers spelled out.
        let s = Script::parse(SCRIPT);
        let (mut t, mut h) = (Tracker::default(), Hearing::default());
        let said = "Hello everyone and welcome to Q today I will show you how to record your screen in three easy step steps the first step is to open the cap capture";
        let words: Vec<&str> = said.split(' ').collect();
        for n in 1..=words.len() {
            h.apply(&words[..n].join(" "), false);
            t.follow(&s, &h);
        }
        let capture = s.keys().position(|k| k == "capture").expect("capture");
        assert_eq!(t.pos, capture + 1);
    }

    /// Feed `pace` the recognised place `pos` at `ms` milliseconds.
    fn at(pace: &mut Pace, t0: Instant, ms: u64, pos: usize, voiced: bool) -> usize {
        pace.update(pos, voiced, t0 + Duration::from_millis(ms), 100)
    }

    #[test]
    fn pace_leads_while_speaking_steadily() {
        let (mut p, t0) = (Pace::default(), Instant::now());
        // A first word gives no rate yet, so no lead.
        assert_eq!(at(&mut p, t0, 0, 1, true), 1);
        // ~3 words a second: recognition trails by ~1.5 words, so the place shows 1-2 on.
        for (i, ms) in [330, 660, 1000, 1330].into_iter().enumerate() {
            at(&mut p, t0, ms, i + 2, true);
        }
        let shown = at(&mut p, t0, 1340, 5, true);
        assert!((6..=7).contains(&shown), "shown {shown}");
    }

    #[test]
    fn pace_holds_its_lead_when_the_speaker_stops_then_recognition_catches_up() {
        let (mut p, t0) = (Pace::default(), Instant::now());
        for (i, ms) in [0, 330, 660, 1000, 1330].into_iter().enumerate() {
            at(&mut p, t0, ms, i + 1, true);
        }
        let led = at(&mut p, t0, 1340, 5, true);
        assert!(led > 5);
        // Silence: the place doesn't jump back while recognition finishes the last words.
        assert_eq!(at(&mut p, t0, 1500, 5, false), led);
        assert_eq!(at(&mut p, t0, 1700, led, false), led);
    }

    #[test]
    fn pace_drops_a_lead_recognition_never_confirms() {
        let (mut p, t0) = (Pace::default(), Instant::now());
        for (i, ms) in [0, 330, 660, 1000, 1330].into_iter().enumerate() {
            at(&mut p, t0, ms, i + 1, true);
        }
        assert!(at(&mut p, t0, 1340, 5, true) > 5);
        // An aside: the voice goes on but no script word follows.
        assert_eq!(at(&mut p, t0, 3000, 5, true), 5);
    }

    #[test]
    fn pace_follows_the_speaker_back() {
        let (mut p, t0) = (Pace::default(), Instant::now());
        for (i, ms) in [0, 330, 660, 1000].into_iter().enumerate() {
            at(&mut p, t0, ms, i + 10, true);
        }
        assert_eq!(at(&mut p, t0, 1100, 2, true), 2);
    }

    #[test]
    fn pace_stops_at_the_end_of_the_script() {
        let (mut p, t0) = (Pace::default(), Instant::now());
        for (i, ms) in [0, 200, 400, 600].into_iter().enumerate() {
            p.update(i + 7, true, t0 + Duration::from_millis(ms), 10);
        }
        assert_eq!(p.update(10, true, t0 + Duration::from_millis(800), 10), 10);
    }

    #[test]
    fn helper_lines_parse() {
        assert_eq!(
            Heard::parse(r#"{"event":"heard","text":"hi there","final":true}"#),
            Some(Heard::Words {
                text: "hi there".into(),
                settled: true
            })
        );
        assert_eq!(
            Heard::parse(r#"{"event":"level","level":0.5}"#),
            Some(Heard::Level(0.5))
        );
        assert_eq!(Heard::parse(r#"{"event":"ready"}"#), Some(Heard::Ready));
        assert!(Heard::parse("garbage").is_none());
    }
}
