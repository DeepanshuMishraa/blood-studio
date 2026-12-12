//! The Pair panel: put another capture in the same frame, and arrange and time the two.

use super::editor::*;
use super::params::Param;
use super::*;
use crate::pair::{Align, Arrangement, Look, Pair, PairError};
use crate::project::SourceKind;
use crate::store;
use gpui_kit::component::{h_flex, v_flex};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// How often the paired capture's project file is checked for edits made in its own editor.
const CHECK_EVERY: Duration = Duration::from_millis(400);

/// The paired capture as last read.
#[derive(Clone, Debug)]
pub struct PairInfo {
    pub capture: String,
    pub stamp: Option<SystemTime>,
    pub state: Result<Paired, PairError>,
}

#[derive(Clone, Debug)]
pub struct Paired {
    pub dir: PathBuf,
    pub name: String,
    pub kind: SourceKind,
    /// Output length in seconds.
    pub len: f64,
}

fn stamp_of(pair: &Pair) -> Option<SystemTime> {
    std::fs::metadata(store::project_path(&pair.dir()))
        .and_then(|m| m.modified())
        .ok()
}

impl Editor {
    /// Re-read the paired capture when it changes (edited in its own editor, deleted), and
    /// redraw the preview so the edit shows here too.
    pub fn sync_pair(&mut self, cx: &mut Context<Self>) {
        let Some(pair) = self.project.pair.clone() else {
            if self.pair_info.take().is_some() {
                cx.notify();
            }
            return;
        };
        let same = self
            .pair_info
            .as_ref()
            .is_some_and(|i| i.capture == pair.capture);
        if same && self.pair_checked.elapsed() < CHECK_EVERY {
            return;
        }
        self.pair_checked = Instant::now();
        let stamp = stamp_of(&pair);
        if same && self.pair_info.as_ref().is_some_and(|i| i.stamp == stamp) {
            return;
        }
        let state = crate::pair::load(&pair).map(|(dir, p)| {
            super::library::refresh_thumbs([dir.clone()], cx);
            Paired {
                dir,
                name: p.name.clone(),
                kind: p.source.kind,
                len: p.out_duration(),
            }
        });
        self.pair_info = Some(PairInfo {
            capture: pair.capture,
            stamp,
            state,
        });
        self.dirty = true;
        cx.notify();
    }

    fn open_pair_list(&mut self, cx: &mut Context<Self>) {
        let me = self.dir.clone();
        cx.spawn(async move |this, cx| {
            let choices = cx
                .background_spawn(async move {
                    store::list().into_iter().filter(|c| c.dir != me).collect()
                })
                .await;
            let _ = this.update(cx, |ed, cx| {
                if ed.panel != Panel::Pair {
                    return;
                }
                ed.pair_choices = choices;
                ed.pair_thumbs.clear();
                ed.pair_picking = true;
                cx.notify();
            });
        })
        .detach();
    }

    /// Pair with the capture in `dir`. A first pairing also picks a frame shape that suits the
    /// arrangement; later picks keep the arrangement and shape the user chose.
    fn pair_with(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let Some(capture) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        self.pair_picking = false;
        let probe = Pair::new(capture.clone());
        let paired = match crate::pair::load(&probe) {
            Ok((_, p)) => p,
            Err(e) => return self.toast(e.to_string(), cx),
        };
        self.edit(cx, |p| {
            match p.pair.as_mut() {
                Some(pair) => {
                    pair.capture = capture;
                    pair.offset = 0.0;
                }
                None => {
                    p.appearance.aspect = probe.arrangement.suggested_aspect();
                    p.pair = Some(probe);
                }
            }
            // A still beside a recording plays for as long as the recording does.
            if p.source.kind == SourceKind::Screenshot
                && paired.source.kind == SourceKind::Recording
            {
                p.play_still_for(paired.out_duration());
            }
        });
        // The still may have just gained a timeline.
        self.tl_fit_pending = true;
        self.sync_pair(cx);
    }

    pub fn pair_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        match (&self.project.pair, self.pair_picking) {
            (None, _) | (_, true) => self.pair_list(cx),
            (Some(pair), false) => self.pair_settings(pair.clone(), cx),
        }
    }

    // ------------------------------------------------------------ choosing

    fn pair_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let head = v_flex()
            .flex_none()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(T_BODY))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(TEXT))
                    .child("Show another capture beside this one"),
            )
            .child(note(
                "Like a phone recording next to a laptop one. Each keeps the look from its own editor.",
            ));
        // Back to where the list was opened from: the pairing's settings, or the start.
        let back = h_flex()
            .id("pair-list-back")
            .flex_none()
            .relative()
            .h(px(28.))
            .mx(px(-6.))
            .px(px(6.))
            .gap(px(6.))
            .items_center()
            .rounded(px(7.))
            .cursor_pointer()
            .child(veil(7., Hover::Ink))
            .child(icon("chevron-left", 13.0, MUTED))
            .child(div().text_size(px(T_BODY)).text_color(c(MUTED)).child(
                if self.project.pair.is_some() {
                    "Pair settings"
                } else {
                    "Pair"
                },
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.pair_picking = false;
                this.pair_choices.clear();
                cx.notify();
            }));
        if self.pair_choices.is_empty() && !self.pair_picking {
            // First visit: the list is read on demand so the panel opens instantly.
            return v_flex()
                .gap_3()
                .child(head)
                .child(
                    primary("pair-choose", "Choose a capture…")
                        .on_click(cx.listener(|this, _, _, cx| this.open_pair_list(cx))),
                )
                .into_any_element();
        }
        let list = if self.pair_choices.is_empty() {
            note("There are no other captures yet. Record or screenshot something else first.")
                .into_any_element()
        } else {
            uniform_list(
                "pair-choices",
                self.pair_choices.len().div_ceil(2),
                cx.processor(|this, rows: std::ops::Range<usize>, _, cx| {
                    let end = (rows.end * 2).min(this.pair_choices.len());
                    let dirs = (rows.start * 2..end)
                        .filter(|i| this.pair_thumbs.insert(*i))
                        .map(|i| this.pair_choices[i].dir.clone());
                    super::library::refresh_thumbs(dirs, cx);
                    rows.map(|row| this.pair_row(row, cx)).collect()
                }),
            )
            .w_full()
            .flex_1()
            .min_h(px(118.))
            .into_any_element()
        };
        v_flex()
            .gap_3()
            .when(self.inspector_list_open(), |d| d.h_full())
            .child(back)
            .child(head)
            .child(list)
            .into_any_element()
    }

    fn pair_row(&self, row: usize, cx: &mut Context<Self>) -> Div {
        let paired_now = self.project.pair.as_ref().map(|p| p.capture.as_str());
        h_flex()
            .gap_2()
            .pb_2()
            .children(
                (row * 2..(row * 2 + 2).min(self.pair_choices.len())).map(|i| {
                    let cap = &self.pair_choices[i];
                    let on =
                        paired_now == cap.dir.file_name().map(|n| n.to_string_lossy()).as_deref();
                    let dir = cap.dir.clone();
                    let thumb = super::library::thumb_path(&cap.dir);
                    let meta = match (cap.kind, cap.duration) {
                        (SourceKind::Recording, Some(d)) => store::format_duration(d),
                        (SourceKind::Recording, None) => "Recording".into(),
                        (SourceKind::Screenshot, _) => "Screenshot".into(),
                    };
                    v_flex()
                        .w(px(118.))
                        .gap(px(4.))
                        .child(
                            self.tile(
                                ("pair-choice", i),
                                on,
                                118.,
                                72.,
                                div()
                                    .size_full()
                                    .bg(c(STACK))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .map(|d| {
                                        if thumb.exists() {
                                            d.child(
                                                img(thumb.clone())
                                                    .size_full()
                                                    .object_fit(ObjectFit::Cover),
                                            )
                                        } else {
                                            d.child(icon(
                                                if cap.kind == SourceKind::Recording {
                                                    "video"
                                                } else {
                                                    "image"
                                                },
                                                16.0,
                                                FAINT,
                                            ))
                                        }
                                    }),
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.pair_with(dir.clone(), cx)),
                            ),
                        )
                        .child(
                            div()
                                .w_full()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(px(T_SMALL))
                                .text_color(c(if on { TEXT } else { MUTED }))
                                .child(cap.name.clone()),
                        )
                        .child(
                            div()
                                .font_family(MONO)
                                .text_size(px(T_MICRO))
                                .text_color(c(FAINT))
                                .child(meta),
                        )
                }),
            )
    }

    // ------------------------------------------------------------ arranging

    fn pair_settings(&self, pair: Pair, cx: &mut Context<Self>) -> AnyElement {
        let info = self
            .pair_info
            .as_ref()
            .filter(|i| i.capture == pair.capture);
        let paired = match info.map(|i| &i.state) {
            Some(Ok(p)) => p.clone(),
            Some(Err(e)) => return self.pair_broken(e.to_string(), cx),
            // Not read yet; the next tick reads it.
            None => {
                return note("Reading the paired capture…").into_any_element();
            }
        };

        let thumb = super::library::thumb_path(&paired.dir);
        let edit_dir = paired.dir.clone();
        let card = h_flex()
            .p(px(8.))
            .gap(px(10.))
            .items_center()
            .rounded(px(R_CONTROL))
            .sunken()
            .child(
                div()
                    .flex_none()
                    .w(px(56.))
                    .h(px(36.))
                    .rounded(px(5.))
                    .overflow_hidden()
                    .bg(c(STACK))
                    .when(thumb.exists(), |d| {
                        d.child(img(thumb).size_full().object_fit(ObjectFit::Cover))
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(T_BODY))
                            .text_color(c(TEXT))
                            .child(paired.name.clone()),
                    )
                    .child(
                        div()
                            .font_family(MONO)
                            .text_size(px(T_MICRO))
                            .text_color(c(FAINT))
                            .child(match paired.kind {
                                SourceKind::Recording => store::format_duration(paired.len),
                                SourceKind::Screenshot => "Screenshot".into(),
                            }),
                    ),
            )
            .child(
                icon_button("pair-remove", "x", "Remove from this frame").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.pair_picking = false;
                        this.edit(cx, |p| p.pair = None)
                    },
                )),
            );
        let actions =
            h_flex()
                .gap_2()
                .child(text_button("pair-edit", "Edit its look…").on_click(
                    cx.listener(move |_, _, _, cx| crate::open_editor(edit_dir.clone(), cx)),
                ))
                .child(
                    text_button("pair-change", "Change…")
                        .on_click(cx.listener(|this, _, _, cx| this.open_pair_list(cx))),
                );

        let looks = [Look::AsEdited, Look::Shared];
        let look = v_flex()
            .gap_2()
            .child(self.segmented_gated(
                "pair-look",
                [
                    ("As edited", pair.look == Look::AsEdited),
                    ("Shared background", pair.look == Look::Shared),
                ],
                [false; 2],
                cx,
                move |this, i, cx| {
                    this.edit(cx, |p| {
                        if let Some(x) = p.pair.as_mut() {
                            x.look = looks[i];
                        }
                    })
                },
            ))
            .child(note(match pair.look {
                Look::AsEdited => {
                    "Each shows exactly as in its own editor, background and all, on a card."
                }
                Look::Shared => "Each shows its picture and frame over this capture's background.",
            }));

        let arrangement =
            h_flex()
                .flex_wrap()
                .gap_2()
                .children(Arrangement::ALL.into_iter().enumerate().map(|(i, a)| {
                    let on = pair.arrangement == a;
                    v_flex()
                        .w(px(58.))
                        .gap(px(4.))
                        .child(
                            self.tile(("pair-arr", i), on, 58., 44., diagram(a, pair.swap))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.edit(cx, |p| {
                                        let Some(x) = p.pair.as_mut() else { return };
                                        if x.arrangement != a {
                                            x.arrangement = a;
                                            p.appearance.aspect = a.suggested_aspect();
                                        }
                                    })
                                })),
                        )
                        .child(
                            div()
                                .text_size(px(T_MICRO))
                                .text_color(c(if on { TEXT } else { MUTED }))
                                .text_center()
                                .child(a.label()),
                        )
                }));
        let arr = pair.arrangement;
        let lined_up = matches!(arr, Arrangement::Side | Arrangement::Stack);
        let order = h_flex().gap_2().child(
            text_button(
                "pair-swap",
                if arr == Arrangement::Front {
                    "Swap front and back"
                } else {
                    "Swap places"
                },
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.edit(cx, |p| {
                    if let Some(x) = p.pair.as_mut() {
                        x.swap = !x.swap;
                    }
                })
            })),
        );
        let layout = v_flex()
            .gap_2()
            .child(arrangement)
            .child(order)
            .when(
                arr.can_overlap(pair.gap) && arr != Arrangement::Front,
                |d| {
                    d.child(self.toggle_row(
                        "pair-host-top",
                        "This capture on top",
                        pair.host_on_top,
                        cx,
                        |p, v| {
                            if let Some(x) = p.pair.as_mut() {
                                x.host_on_top = v;
                            }
                        },
                    ))
                },
            )
            .child(note(
                "The frame shape follows the arrangement. Change it in Canvas.",
            ));

        let aligns = Align::ALL;
        let align_labels = if arr == Arrangement::Stack {
            ["Left", "Center", "Right"]
        } else {
            ["Top", "Middle", "Bottom"]
        };
        let spacing = v_flex()
            .gap_2()
            .when(lined_up, |d| {
                d.child(self.slider(Param::PairGap, cx))
                    .child(note("Below zero they overlap."))
            })
            .child(self.slider(Param::PairMargin, cx))
            .when(arr != Arrangement::Front, |d| {
                d.child(self.slider(Param::PairBalance, cx))
            })
            .when(
                matches!(arr, Arrangement::Front | Arrangement::Cascade),
                |d| d.child(self.slider(Param::PairSize, cx)),
            )
            .when(lined_up && pair.balance.abs() >= 1.0, |d| {
                d.child(label("Line up the smaller one"))
                    .child(self.segmented_gated(
                        "pair-align",
                        [
                            (align_labels[0], pair.align == Align::Start),
                            (align_labels[1], pair.align == Align::Center),
                            (align_labels[2], pair.align == Align::End),
                        ],
                        [false; 3],
                        cx,
                        move |this, i, cx| {
                            this.edit(cx, |p| {
                                if let Some(x) = p.pair.as_mut() {
                                    x.align = aligns[i];
                                }
                            })
                        },
                    ))
            })
            .when(arr == Arrangement::Front, |d| {
                d.child(self.slider(Param::PairX, cx))
                    .child(self.slider(Param::PairY, cx))
            });

        let host_moves = self.has_timeline();
        let still_len = paired.len;
        let timing = match (paired.kind, host_moves) {
            (SourceKind::Screenshot, _) => None,
            (SourceKind::Recording, false) => Some(
                v_flex()
                    .gap_2()
                    .child(note(
                        "This capture is a still, so the paired recording shows one frame.",
                    ))
                    .child(
                        text_button("pair-play-still", "Play the recording").on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.edit(cx, |p| p.play_still_for(still_len));
                                this.tl_fit_pending = true;
                            },
                        )),
                    )
                    .into_any_element(),
            ),
            (SourceKind::Recording, true) => Some(self.pair_timing(&pair, &paired, cx)),
        };

        v_flex()
            .gap_4()
            .child(v_flex().gap_2().child(card).child(actions))
            .child(self.section("pair-look", "Look", look, cx))
            .child(self.section("pair-layout", "Arrangement", layout, cx))
            .child(self.section("pair-spacing", "Size and spacing", spacing, cx))
            .when_some(timing, |d, t| {
                d.child(self.section("pair-timing", "Timing", t, cx))
            })
            .into_any_element()
    }

    /// When the paired recording starts, nudged or set from the playhead.
    fn pair_timing(&self, pair: &Pair, paired: &Paired, cx: &mut Context<Self>) -> AnyElement {
        let nudge = |id: &'static str, glyph: &'static str, by: f64| {
            icon_button(id, glyph, if by < 0.0 { "Earlier" } else { "Later" }).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.edit(cx, |p| {
                        if let Some(x) = p.pair.as_mut() {
                            x.offset = ((x.offset + by) * 10.0).round() / 10.0;
                        }
                    })
                }),
            )
        };
        let starts = if pair.offset < 0.0 {
            format!("From {} in", super::timeline::fmt_time(-pair.offset))
        } else {
            format!("Starts at {}", super::timeline::fmt_time(pair.offset))
        };
        let end = pair.offset + paired.len;
        let host_len = self.out_duration();
        let tail = if end < host_len - 0.05 {
            format!(
                "It ends at {} and holds its last frame after.",
                super::timeline::fmt_time(end)
            )
        } else if end > host_len + 0.05 {
            "It runs longer than this video and is cut at the end.".to_string()
        } else {
            "Both end together.".to_string()
        };
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .h(px(32.))
                    .gap(px(6.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .font_family(MONO)
                            .text_size(px(T_SMALL))
                            .text_color(c(TEXT))
                            .child(starts),
                    )
                    .child(nudge("pair-earlier", "minus", -0.1))
                    .child(nudge("pair-later", "plus", 0.1)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        text_button("pair-at-playhead", "Start at playhead").on_click(cx.listener(
                            |this, _, _, cx| {
                                let t = (this.playhead * 10.0).round() / 10.0;
                                this.edit(cx, |p| {
                                    if let Some(x) = p.pair.as_mut() {
                                        x.offset = t;
                                    }
                                })
                            },
                        )),
                    )
                    .when(pair.offset != 0.0, |d| {
                        d.child(text_button("pair-sync-start", "Start together").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.edit(cx, |p| {
                                    if let Some(x) = p.pair.as_mut() {
                                        x.offset = 0.0;
                                    }
                                })
                            }),
                        ))
                    }),
            )
            .child(note(format!(
                "{tail} Sound and length come from this capture."
            )))
            .into_any_element()
    }

    fn pair_broken(&self, msg: String, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_start()
                    .child(icon("triangle-alert", 15.0, SIGNAL))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(T_SMALL))
                            .text_color(c(TEXT))
                            .child(msg),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        text_button("pair-broken-change", "Pick another…")
                            .on_click(cx.listener(|this, _, _, cx| this.open_pair_list(cx))),
                    )
                    .child(
                        text_button("pair-broken-remove", "Remove").on_click(
                            cx.listener(|this, _, _, cx| this.edit(cx, |p| p.pair = None)),
                        ),
                    ),
            )
            .into_any_element()
    }
}

/// A tiny drawing of an arrangement: the host as a wide screen, the pair as a phone; the
/// ember one is this capture.
fn diagram(a: Arrangement, swap: bool) -> impl IntoElement {
    let host = |w: f32, h: f32| {
        div()
            .w(px(w))
            .h(px(h))
            .rounded(px(2.5))
            .bg(c(SIGNAL))
            .opacity(0.9)
    };
    let other = |w: f32, h: f32| div().w(px(w)).h(px(h)).rounded(px(2.5)).bg(c(MUTED));
    let well = div()
        .size_full()
        .bg(c(STACK))
        .flex()
        .items_center()
        .justify_center()
        .relative();
    match a {
        Arrangement::Side => {
            let (l, r) = (host(30., 20.), other(10., 20.));
            let row = h_flex().gap(px(3.)).items_center();
            well.child(if swap {
                row.child(r).child(l)
            } else {
                row.child(l).child(r)
            })
        }
        Arrangement::Stack => {
            let (t, b) = (host(24., 13.), other(24., 13.));
            let col = v_flex().gap(px(3.));
            well.child(if swap {
                col.child(b).child(t)
            } else {
                col.child(t).child(b)
            })
        }
        Arrangement::Front => {
            let (back, front) = if swap {
                (other(44., 28.), host(11., 18.))
            } else {
                (host(44., 28.), other(11., 18.))
            };
            well.child(back).child(
                div()
                    .absolute()
                    .right(px(9.))
                    .bottom(px(6.))
                    .shadow(style::lift())
                    .child(front),
            )
        }
        Arrangement::Cascade => {
            let (a, b) = if swap {
                (other(26., 17.), host(26., 17.))
            } else {
                (host(26., 17.), other(26., 17.))
            };
            well.child(div().absolute().left(px(7.)).top(px(6.)).child(a))
                .child(
                    div()
                        .absolute()
                        .right(px(7.))
                        .bottom(px(6.))
                        .shadow(style::lift())
                        .child(b),
                )
        }
    }
}

fn label(text: &'static str) -> Div {
    div()
        .pt(px(4.))
        .text_size(px(T_SMALL))
        .text_color(c(MUTED))
        .child(text)
}

fn note(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(T_MICRO))
        .text_color(c(FAINT))
        .child(text.into())
}

fn text_button(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .h(px(28.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(R_CONTROL - 2.))
        .raised()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
        .text_size(px(T_SMALL))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c(TEXT))
        .child(veil(R_CONTROL - 2., Hover::Ink))
        .child(label)
}

fn primary(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .h(px(32.))
        .px(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(R_CONTROL))
        .raised_on(SIGNAL)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
        .text_size(px(T_BODY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c(ON_ACCENT))
        .child(veil(R_CONTROL, Hover::Wash(raw(0xffffff))))
        .child(label)
}

fn icon_button(id: &'static str, glyph: &'static str, tip: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex_none()
        .size(px(28.))
        .rounded(px(R_CONTROL - 3.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
        .child(veil(R_CONTROL - 3., Hover::Ink))
        .child(icon(glyph, 13.0, TEXT))
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
        })
}
