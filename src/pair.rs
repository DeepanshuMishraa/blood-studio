//! Pairing: another capture shown beside this one in the same frame, like a laptop recording
//! next to a phone recording. Each keeps its own look (device, zoom, cursor, crop) from its
//! own editor, as a card with its own background or over the host's; the host's timeline sets
//! the length.

use crate::project::{AspectRatio, Project};
use crate::render::gfx::R;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// How the two captures share the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Arrangement {
    /// Left and right, lined up along a row.
    #[default]
    Side,
    /// Top and bottom, lined up in a column.
    Stack,
    /// The first fills the frame; the second stands in front of it, anywhere.
    Front,
    /// Overlapping diagonally, like cards fanned out.
    Cascade,
}

impl Arrangement {
    pub const ALL: [Arrangement; 4] = [
        Arrangement::Side,
        Arrangement::Stack,
        Arrangement::Front,
        Arrangement::Cascade,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Arrangement::Side => "Side by side",
            Arrangement::Stack => "Stacked",
            Arrangement::Front => "In front",
            Arrangement::Cascade => "Cascade",
        }
    }

    /// The frame shape this arrangement reads best in.
    pub fn suggested_aspect(self) -> AspectRatio {
        match self {
            Arrangement::Stack => AspectRatio { w: 9, h: 16 },
            _ => AspectRatio { w: 16, h: 9 },
        }
    }

    /// The two can overlap, so which is on top matters.
    pub fn can_overlap(self, gap: f32) -> bool {
        match self {
            Arrangement::Side | Arrangement::Stack => gap < 0.0,
            Arrangement::Front | Arrangement::Cascade => true,
        }
    }
}

/// Where the smaller of two side-by-side (or stacked) captures lines up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Align {
    Start,
    #[default]
    Center,
    End,
}

impl Align {
    pub const ALL: [Align; 3] = [Align::Start, Align::Center, Align::End];

    fn frac(self) -> f32 {
        match self {
            Align::Start => 0.0,
            Align::Center => 0.5,
            Align::End => 1.0,
        }
    }
}

/// How much of each capture's editor look is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    /// Exactly as in its own editor, background included, as a card.
    #[default]
    AsEdited,
    /// Its picture and frame only, over this capture's background.
    Shared,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pair {
    /// Folder name of the paired capture inside the library.
    pub capture: String,
    pub arrangement: Arrangement,
    pub look: Look,
    /// The paired capture comes first: left, on top, or filling the frame behind.
    pub swap: bool,
    /// Space between the two, as % of the frame's short side. Below zero they overlap.
    pub gap: f32,
    /// Space around the two, as % of the frame's short side.
    pub margin: f32,
    /// Which is bigger: below zero the first, above the second.
    pub balance: f32,
    /// Side and stacked: where the smaller one lines up.
    pub align: Align,
    /// In front and cascade: height as % of the frame's.
    pub size: f32,
    /// In front: where the front capture sits, as fractions of the free space across and down.
    pub place: (f32, f32),
    /// Where they overlap, this capture is drawn over the paired one.
    pub host_on_top: bool,
    /// Seconds into this video at which the paired one starts playing. Before it, the paired
    /// capture holds its first frame; after it ends, its last.
    pub offset: f64,
}

impl Default for Pair {
    fn default() -> Self {
        Pair {
            capture: String::new(),
            arrangement: Arrangement::Side,
            look: Look::AsEdited,
            swap: false,
            gap: 3.0,
            margin: 4.0,
            balance: 0.0,
            align: Align::Center,
            size: 62.0,
            place: (0.95, 0.92),
            host_on_top: false,
            offset: 0.0,
        }
    }
}

impl Pair {
    pub const GAP: (f32, f32) = (-50.0, 30.0);
    pub const MARGIN: (f32, f32) = (0.0, 20.0);
    pub const BALANCE: (f32, f32) = (-60.0, 60.0);
    pub const SIZE: (f32, f32) = (25.0, 95.0);

    pub fn new(capture: String) -> Pair {
        Pair {
            capture,
            ..Pair::default()
        }
    }

    pub fn clamped(self) -> Pair {
        let unit = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.5
            }
        };
        Pair {
            gap: self.gap.clamp(Self::GAP.0, Self::GAP.1),
            margin: self.margin.clamp(Self::MARGIN.0, Self::MARGIN.1),
            balance: self.balance.clamp(Self::BALANCE.0, Self::BALANCE.1),
            size: self.size.clamp(Self::SIZE.0, Self::SIZE.1),
            place: (unit(self.place.0), unit(self.place.1)),
            offset: if self.offset.is_finite() {
                self.offset
            } else {
                0.0
            },
            ..self
        }
    }

    /// The paired capture's folder.
    pub fn dir(&self) -> PathBuf {
        crate::store::root().join(&self.capture)
    }

    /// Output time in the paired capture at host time `t`, held at its ends.
    pub fn time_in(&self, t: f64, paired_len: f64) -> f64 {
        (t - self.offset).clamp(0.0, paired_len.max(0.0))
    }
}

/// Why a pairing can't be shown.
#[derive(Clone, Debug, PartialEq)]
pub enum PairError {
    Missing(String),
    Unreadable(String),
}

impl std::fmt::Display for PairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PairError::Missing(name) => write!(
                f,
                "The paired capture \"{name}\" is no longer in the library. Remove it from the Pair panel or pick another; this capture is unchanged."
            ),
            PairError::Unreadable(e) => write!(
                f,
                "The paired capture can't be opened: {e} Remove it from the Pair panel or pick another."
            ),
        }
    }
}

/// Load the paired capture's project. Its own pairing is ignored: pairs don't nest.
pub fn load(pair: &Pair) -> Result<(PathBuf, Project), PairError> {
    let dir = pair.dir();
    load_from(&dir).map(|p| (dir, p))
}

fn load_from(dir: &Path) -> Result<Project, PairError> {
    if !crate::store::project_path(dir).exists() {
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Err(PairError::Missing(name));
    }
    let mut p = crate::store::load(dir).map_err(PairError::Unreadable)?;
    p.pair = None;
    p.sanitize();
    Ok(p)
}

/// The shape a capture is drawn in: its whole edited frame, or just its picture.
pub fn drawn_aspect(p: &Project, look: Look) -> f32 {
    match look {
        Look::AsEdited => {
            let a = p.solo_canvas_aspect();
            (a.w.max(1) as f32 / a.h.max(1) as f32).clamp(0.1, 10.0)
        }
        Look::Shared => content_aspect(p),
    }
}

/// Width over height of a capture's picture after its crop.
pub fn content_aspect(p: &Project) -> f32 {
    let (cw, chh) = p
        .appearance
        .crop
        .map_or((1.0, 1.0), |c| (c.w.max(0.01), c.h.max(0.01)));
    let w = p.source.width.max(1) as f32 * cw;
    let h = p.source.height.max(1) as f32 * chh;
    (w / h).clamp(0.1, 10.0)
}

/// Where the host and the paired capture sit on a `w`×`h` canvas, and whether the paired one
/// is drawn on top. `host_aspect` and `pair_aspect` are the shapes (width over height) each is
/// drawn in.
pub fn panes(pair: &Pair, (w, h): (f32, f32), host_aspect: f32, pair_aspect: f32) -> Panes {
    let short = w.min(h);
    let gap = pair.gap / 100.0 * short;
    let margin = pair.margin / 100.0 * short;
    let inner = R::new(
        margin,
        margin,
        (w - margin * 2.0).max(2.0),
        (h - margin * 2.0).max(2.0),
    );
    // First and second in reading order, and how much bigger each is than even.
    let (a1, a2) = if pair.swap {
        (pair_aspect, host_aspect)
    } else {
        (host_aspect, pair_aspect)
    };
    let (s1, s2) = (
        2f32.powf(-pair.balance / 100.0),
        2f32.powf(pair.balance / 100.0),
    );
    let along = pair.align.frac();
    let (first, second) = match pair.arrangement {
        Arrangement::Side => {
            // Heights by balance; widths follow each picture's shape. Scaled to fit the row.
            let (w1, w2) = (s1 * a1, s2 * a2);
            let room = (inner.w - gap).max(2.0);
            let f = (room / (w1 + w2)).min(inner.h / s1.max(s2));
            let row = f * (w1 + w2) + gap;
            let band = f * s1.max(s2);
            let x0 = inner.cx() - row / 2.0;
            let y0 = inner.cy() - band / 2.0;
            let place = |x: f32, pw: f32, ph: f32| R::new(x, y0 + (band - ph) * along, pw, ph);
            (
                place(x0, f * w1, f * s1),
                place(x0 + f * w1 + gap, f * w2, f * s2),
            )
        }
        Arrangement::Stack => {
            // Widths by balance; heights follow each picture's shape.
            let (h1, h2) = (s1 / a1, s2 / a2);
            let room = (inner.h - gap).max(2.0);
            let f = (room / (h1 + h2)).min(inner.w / s1.max(s2));
            let col = f * (h1 + h2) + gap;
            let band = f * s1.max(s2);
            let x0 = inner.cx() - band / 2.0;
            let y0 = inner.cy() - col / 2.0;
            let place = |y: f32, pw: f32, ph: f32| R::new(x0 + (band - pw) * along, y, pw, ph);
            (
                place(y0, f * s1, f * h1),
                place(y0 + f * h1 + gap, f * s2, f * h2),
            )
        }
        Arrangement::Front => {
            let back = inner.fit(a1);
            let (pw, ph) = sized(inner, pair.size, a2, 0.9);
            let x = inner.x + (inner.w - pw) * pair.place.0;
            let y = inner.y + (inner.h - ph) * pair.place.1;
            (back, R::new(x, y, pw, ph))
        }
        Arrangement::Cascade => {
            let (w1, h1) = sized(inner, pair.size * s1, a1, 0.8);
            let (w2, h2) = sized(inner, pair.size * s2, a2, 0.8);
            (
                R::new(inner.x, inner.y, w1, h1),
                R::new(inner.x + inner.w - w2, inner.y + inner.h - h2, w2, h2),
            )
        }
    };
    let (host, paired) = if pair.swap {
        (second, first)
    } else {
        (first, second)
    };
    // In front, the second one stands in front by definition; elsewhere it's a choice.
    let paired_on_top = match pair.arrangement {
        Arrangement::Front => !pair.swap,
        _ => !pair.host_on_top,
    };
    Panes {
        host,
        paired,
        paired_on_top,
    }
}

/// Width and height of a picture of shape `aspect` that is `pct` % of `inner`'s height, held
/// to at most `max_w` of its width.
fn sized(inner: R, pct: f32, aspect: f32, max_w: f32) -> (f32, f32) {
    let ph = inner.h * (pct / 100.0).min(1.0);
    let pw = (ph * aspect).min(inner.w * max_w);
    (pw, pw / aspect)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panes {
    pub host: R,
    pub paired: R,
    pub paired_on_top: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.5
    }

    fn pair(f: impl FnOnce(&mut Pair)) -> Pair {
        let mut p = Pair::new("x".into());
        p.gap = 0.0;
        p.margin = 0.0;
        f(&mut p);
        p
    }

    const LAPTOP: f32 = 16.0 / 9.0;
    const PHONE: f32 = 9.0 / 19.5;

    fn inside(r: R, w: f32, h: f32) -> bool {
        r.x >= -0.5 && r.y >= -0.5 && r.x + r.w <= w + 0.5 && r.y + r.h <= h + 0.5
    }

    #[test]
    fn side_by_side_lines_up_at_one_height_and_keeps_each_shape() {
        let p = panes(&pair(|_| {}), (1920.0, 1080.0), LAPTOP, PHONE);
        assert!(close(p.host.h, p.paired.h), "same height");
        assert!(close(p.host.w / p.host.h * 100.0, LAPTOP * 100.0));
        assert!(close(p.paired.w / p.paired.h * 100.0, PHONE * 100.0));
        assert!(close(p.host.x + p.host.w, p.paired.x), "no gap, touching");
        assert!(inside(p.host, 1920.0, 1080.0) && inside(p.paired, 1920.0, 1080.0));
        let s = panes(&pair(|p| p.swap = true), (1920.0, 1080.0), LAPTOP, PHONE);
        assert!(s.paired.x < s.host.x, "swap puts the pair first");
    }

    #[test]
    fn gap_spaces_them_and_negative_gap_overlaps() {
        let apart = panes(&pair(|p| p.gap = 5.0), (1920.0, 1080.0), 1.0, 1.0);
        assert!(close(apart.paired.x - (apart.host.x + apart.host.w), 54.0));
        let over = panes(&pair(|p| p.gap = -10.0), (1920.0, 1080.0), 1.0, 1.0);
        assert!(close((over.host.x + over.host.w) - over.paired.x, 108.0));
        assert!(over.paired_on_top);
        let host_top = panes(
            &pair(|p| {
                p.gap = -10.0;
                p.host_on_top = true
            }),
            (1920.0, 1080.0),
            1.0,
            1.0,
        );
        assert!(!host_top.paired_on_top);
    }

    #[test]
    fn balance_and_align_size_and_line_up_the_smaller_one() {
        let big = panes(
            &pair(|p| {
                p.balance = 50.0;
                p.align = Align::End
            }),
            (1920.0, 1080.0),
            1.0,
            1.0,
        );
        assert!(
            big.paired.h > big.host.h * 1.9,
            "+50 makes the second twice the first"
        );
        assert!(
            close(big.host.y + big.host.h, big.paired.y + big.paired.h),
            "bottoms line up"
        );
        let top = panes(
            &pair(|p| {
                p.balance = 50.0;
                p.align = Align::Start
            }),
            (1920.0, 1080.0),
            1.0,
            1.0,
        );
        assert!(close(top.host.y, top.paired.y));
    }

    #[test]
    fn margin_keeps_everything_inside() {
        for arrangement in Arrangement::ALL {
            for balance in [-60.0, 0.0, 60.0] {
                let pp = pair(|p| {
                    p.arrangement = arrangement;
                    p.margin = 5.0;
                    p.balance = balance;
                    p.size = 95.0;
                });
                let r = panes(&pp, (1080.0, 1920.0), LAPTOP, PHONE);
                for pane in [r.host, r.paired] {
                    assert!(
                        pane.x >= 53.5
                            && pane.y >= 53.5
                            && pane.x + pane.w <= 1026.5
                            && pane.y + pane.h <= 1866.5,
                        "{arrangement:?} {balance}: {pane:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn stacked_shares_a_column() {
        let p = panes(
            &pair(|p| p.arrangement = Arrangement::Stack),
            (1080.0, 1920.0),
            LAPTOP,
            LAPTOP,
        );
        assert!(close(p.host.w, p.paired.w) && close(p.host.x, p.paired.x));
        assert!(close(p.host.y + p.host.h, p.paired.y));
    }

    #[test]
    fn front_goes_where_it_is_placed() {
        let at = |place| {
            panes(
                &pair(|p| {
                    p.arrangement = Arrangement::Front;
                    p.place = place
                }),
                (1920.0, 1080.0),
                LAPTOP,
                PHONE,
            )
        };
        let tl = at((0.0, 0.0));
        assert!(close(tl.paired.x, 0.0) && close(tl.paired.y, 0.0));
        let br = at((1.0, 1.0));
        assert!(
            close(br.paired.x + br.paired.w, 1920.0) && close(br.paired.y + br.paired.h, 1080.0)
        );
        assert!(br.paired_on_top);
        assert!(close(br.paired.w / br.paired.h * 100.0, PHONE * 100.0));
    }

    #[test]
    fn cascade_fans_from_corner_to_corner() {
        let p = panes(
            &pair(|p| p.arrangement = Arrangement::Cascade),
            (1920.0, 1080.0),
            LAPTOP,
            LAPTOP,
        );
        assert!(close(p.host.x, 0.0) && close(p.host.y, 0.0));
        assert!(close(p.paired.x + p.paired.w, 1920.0) && close(p.paired.y + p.paired.h, 1080.0));
    }

    #[test]
    fn paired_time_holds_at_its_ends() {
        let pair = Pair {
            offset: 2.0,
            ..Pair::new("x".into())
        };
        assert_eq!(pair.time_in(1.0, 10.0), 0.0);
        assert_eq!(pair.time_in(5.0, 10.0), 3.0);
        assert_eq!(pair.time_in(50.0, 10.0), 10.0);
    }

    #[test]
    fn a_missing_capture_says_so() {
        let e = load_from(Path::new("/definitely/not/here/rec-1")).unwrap_err();
        assert_eq!(e, PairError::Missing("rec-1".into()));
        assert!(e.to_string().contains("rec-1"));
    }
}
