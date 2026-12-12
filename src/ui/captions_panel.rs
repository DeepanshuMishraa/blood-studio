//! The Captions panel: the transcript (search, click a word to jump there) and caption styles
//! (templates, saved styles, and the style editor).

use super::editor::*;
use super::inspector::ColorTarget;
use super::params::Param;
use super::*;
use crate::captions::{
    Active, Backdrop, CaptionFont, CaptionStyle, Growth, LetterCase, Reveal, SavedStyle, Stroke,
    Template,
};
use crate::project::Rgb;
use crate::settings::AppSettings;
use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex};
use std::cell::OnceCell;
use std::ops::Range;
use std::time::Duration;

/// Background of a style preview: a dark screen, as captions usually sit on video.
const PREVIEW_WELL: u32 = 0x303034;

/// Keep search, wrapping groups and output times out of the playback loop.
/// An unpunctuated transcript can be one paragraph many thousands of words long.
pub(super) struct TranscriptRows {
    rows: Vec<Range<usize>>,
    times: Vec<(Option<f64>, Option<f64>)>,
    pub(super) hits: OnceCell<Vec<usize>>,
    list: ListState,
}

impl TranscriptRows {
    fn new(t: &crate::captions::Transcript, p: &crate::project::Project) -> Self {
        let rows: Vec<_> = t
            .paragraphs()
            .into_iter()
            .flat_map(|r| {
                let end = r.end;
                r.step_by(128).map(move |i| i..(i + 128).min(end))
            })
            .collect();
        let out = p.out_time_lookup();
        Self {
            list: ListState::new(rows.len(), ListAlignment::Top, px(120.)),
            rows,
            times: t.words.iter().map(|w| (out(w.start), out(w.end))).collect(),
            hits: OnceCell::new(),
        }
    }
}

impl Editor {
    pub(super) fn transcript_open(&self) -> bool {
        self.panel == Panel::Captions
            && self.caption_tab == CaptionTab::Transcript
            && self.project.captions.transcript.is_some()
    }

    pub fn captions_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tab = self.caption_tab;
        let tabs = self.segmented_gated(
            "caption-tabs",
            [
                ("Transcript", tab == CaptionTab::Transcript),
                ("Style", tab == CaptionTab::Style),
            ],
            [false, false],
            cx,
            |this, i, cx| {
                this.caption_tab = if i == 0 {
                    CaptionTab::Transcript
                } else {
                    CaptionTab::Style
                };
                this.caption_editing = false;
                cx.notify();
            },
        );
        let body = match tab {
            CaptionTab::Transcript => self.transcript_tab(cx),
            CaptionTab::Style if self.caption_editing => self.style_editor(cx),
            CaptionTab::Style => self.style_list(cx),
        };
        v_flex()
            .gap_4()
            .when(self.transcript_open(), |d| d.h_full())
            .child(tabs)
            .child(body)
    }

    // ------------------------------------------------------------ transcript

    fn transcript_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = &self.project.captions.transcript else {
            return self.transcript_status(cx);
        };
        let query = self.caption_search.read(cx).value().to_string();
        let view = self
            .transcript_rows
            .get_or_init(|| TranscriptRows::new(t, &self.project));
        let matches = view.hits.get_or_init(|| t.search(&query));
        // The word under the playhead.
        let active = view.times.iter().position(|&time| match time {
            (Some(a), Some(b)) => self.playhead >= a && self.playhead < b.max(a + 0.05),
            _ => false,
        });
        let paragraphs = list(
            view.list.clone(),
            cx.processor(move |this, row, _, cx| this.transcript_row(row, active, cx)),
        )
        .w_full()
        .flex_1()
        .min_h(px(100.));
        let more = div()
            .id("caption-more")
            .relative()
            .flex_none()
            .size(px(30.))
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(self.caption_menu, |d| d.sunken())
            .child(veil(R_CONTROL, Hover::Ink))
            .child(icon("ellipsis", 15.0, MUTED))
            .on_click(cx.listener(|this, _, _, cx| {
                this.caption_menu = !this.caption_menu;
                cx.notify();
            }));
        let menu_row = |id: &'static str, glyph: &'static str, label: &'static str| {
            h_flex()
                .id(id)
                .relative()
                .h(px(30.))
                .px(px(8.))
                .gap(px(8.))
                .items_center()
                .rounded(px(R_CONTROL - 3.))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                .child(veil(R_CONTROL - 3., Hover::Ink))
                .child(icon(glyph, 13.0, MUTED))
                .child(div().text_size(px(T_BODY)).text_color(c(TEXT)).child(label))
        };
        let menu = v_flex()
            .p(px(4.))
            .rounded(px(R_CONTROL))
            .sunken()
            .child(menu_row("cap-copy", "copy", "Copy transcript").on_click(cx.listener(
                move |this, _, _, cx| {
                    this.caption_menu = false;
                    let Some(transcript) = &this.project.captions.transcript else { return };
                    match crate::clipboard::copy_string(&transcript.text()) {
                        Ok(()) => this.toast_ok("Transcript copied".into(), cx),
                        Err(e) => this.toast(
                            format!("Couldn't copy the transcript: {e}. It's still here in Captions."),
                            cx,
                        ),
                    }
                },
            )))
            .child(menu_row("cap-edit", "pencil", "Edit transcript").on_click(cx.listener(
                |this, _, window, cx| {
                    this.caption_menu = false;
                    this.open_transcript_edit(window, cx);
                },
            )))
            .child(menu_row("cap-redo", "refresh-cw", "Transcribe again").on_click(
                cx.listener(|this, _, _, cx| {
                    this.caption_menu = false;
                    this.start_transcription(cx);
                }),
            ))
            .child(menu_row("cap-delete", "trash", "Delete transcript").on_click(
                cx.listener(|this, _, _, cx| {
                    this.caption_menu = false;
                    // Back to Idle would start a new transcription straight away.
                    this.transcribing = Transcribing::Failed(
                        "Transcript deleted. Transcribe the microphone track to bring captions back."
                            .into(),
                    );
                    this.edit(cx, |p| p.captions.transcript = None);
                }),
            ));
        let busy = matches!(self.transcribing, Transcribing::Running(_));
        v_flex()
            .gap_3()
            .flex_1()
            .min_h_0()
            .child(self.toggle_row(
                "captions-visible",
                "Show captions",
                self.project.captions.visible,
                cx,
                |p, v| p.captions.visible = v,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.caption_search)))
                    .child(more),
            )
            .when(self.caption_menu, |d| d.child(menu))
            .when(busy, |d| d.child(self.transcript_status(cx)))
            .when(!query.trim().is_empty(), |d| {
                d.child(note(match matches.len() {
                    0 => "No matches".to_string(),
                    1 => "1 match".to_string(),
                    n => format!("{n} matches"),
                }))
            })
            .child(paragraphs)
            .child(note(
                "Click a word to jump there. Words in cut parts of the video are struck through.",
            ))
            .into_any_element()
    }

    fn transcript_row(
        &self,
        row: usize,
        active: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(view) = self.transcript_rows.get() else {
            return div().into_any_element();
        };
        let Some(t) = &self.project.captions.transcript else {
            return div().into_any_element();
        };
        let Some(range) = view.rows.get(row) else {
            return div().into_any_element();
        };
        h_flex()
            .w_full()
            .flex_wrap()
            .gap_x(px(3.))
            .gap_y(px(2.))
            .pb_3()
            .children(range.clone().map(|i| {
                let start = view.times[i].0;
                let cut = start.is_none();
                let on = active == Some(i);
                let hit = view
                    .hits
                    .get()
                    .is_some_and(|hits| hits.binary_search(&i).is_ok());
                div()
                    .id(("cap-word", i))
                    .relative()
                    .px(px(2.))
                    .rounded(px(4.))
                    .text_size(px(T_BODY))
                    .line_height(px(20.))
                    .text_color(c(if cut { FAINT } else { TEXT }))
                    .when(cut, |d| d.line_through())
                    .when(hit, |d| d.bg(ca(0xffd43b40)))
                    .when(on, |d| d.bg(ca((SIGNAL << 8) | 0x26)).text_color(c(SIGNAL)))
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|s| s.bg(ca(0xffffff1f))))
                    .child(t.words[i].text.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(o) = start {
                            haptic::tap();
                            this.seek(o, cx);
                        }
                    }))
            }))
            .into_any_element()
    }

    fn open_transcript_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = &self.project.captions.transcript else {
            return;
        };
        let text = t.text();
        self.transcript_edit = Some(None);
        self.transcript_input.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// Replace the transcript with the edited text, each word kept at its spoken time, or say
    /// why it can't be used and keep the dialog open.
    pub fn save_transcript_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = &self.project.captions.transcript else {
            self.close_transcript_edit(window, cx);
            return;
        };
        let typed = self.transcript_input.read(cx).value().to_string();
        match t.edited(&typed) {
            Ok(new) => {
                self.close_transcript_edit(window, cx);
                if self.project.captions.transcript.as_deref() != Some(&new) {
                    self.edit(cx, |p| p.captions.transcript = Some(new.into()));
                    self.toast_ok("Transcript updated".into(), cx);
                }
            }
            Err(e) => {
                haptic::play(haptic::Haptic::Edge);
                self.transcript_edit = Some(Some(e.to_string()));
                cx.notify();
            }
        }
    }

    pub fn close_transcript_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.transcript_edit = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// No transcript yet: progress while transcribing, the error and a retry when it failed.
    fn transcript_status(&self, cx: &mut Context<Self>) -> AnyElement {
        let retry = |label: &'static str, cx: &mut Context<Self>| {
            div()
                .id("transcribe")
                .relative()
                .h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(R_CONTROL))
                .raised()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                .text_size(px(T_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(TEXT))
                .child(veil(R_CONTROL, Hover::Ink))
                .child(label)
                .on_click(cx.listener(|this, _, _, cx| this.start_transcription(cx)))
        };
        match &self.transcribing {
            Transcribing::Running(progress) => {
                let f = progress.lock().map(|p| *p).unwrap_or(0.0).clamp(0.0, 1.0);
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .justify_between()
                            .text_size(px(T_BODY))
                            .child(div().text_color(c(TEXT)).child("Transcribing…"))
                            .child(
                                div()
                                    .font_family(MONO)
                                    .text_size(px(T_SMALL))
                                    .text_color(c(MUTED))
                                    .child(format!("{}%", (f * 100.0).round() as i32)),
                            ),
                    )
                    .child(
                        div()
                            .h(px(6.))
                            .w_full()
                            .rounded(px(3.))
                            .sunken()
                            .overflow_hidden()
                            .child(div().h_full().w(relative(f.max(0.02))).bg(c(SIGNAL))),
                    )
                    .child(note(
                        "On this Mac with Apple's speech model. Your audio isn't uploaded.",
                    ))
                    .into_any_element()
            }
            Transcribing::Failed(m) => v_flex()
                .gap_3()
                .items_start()
                .child(
                    div()
                        .text_size(px(T_BODY))
                        .text_color(c(MUTED))
                        .child(m.clone()),
                )
                .child(retry("Transcribe", cx))
                .into_any_element(),
            Transcribing::Idle => v_flex()
                .gap_3()
                .items_start()
                .child(note("Turn the microphone track into captions."))
                .child(retry("Transcribe", cx))
                .into_any_element(),
        }
    }

    // ------------------------------------------------------------ styles

    fn style_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.project.captions.style;
        let saved: Vec<SavedStyle> = cx
            .try_global::<AppSettings>()
            .map(|s| s.settings.caption_styles.clone())
            .unwrap_or_default();
        let saved_body = if saved.is_empty() {
            v_flex()
                .py(px(10.))
                .gap(px(6.))
                .items_center()
                .child(icon("captions-fill", 18.0, FAINT))
                .child(
                    div()
                        .text_size(px(T_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(MUTED))
                        .child("Nothing saved"),
                )
                .child(note("Edit a template and save it to keep it here."))
                .into_any_element()
        } else {
            v_flex()
                .gap_3()
                .children(saved.into_iter().enumerate().map(|(i, s)| {
                    self.style_tile(
                        ("saved-style", i),
                        s.style,
                        s.name,
                        current == s.style,
                        Some(i),
                        cx,
                    )
                }))
                .into_any_element()
        };
        let templates = v_flex()
            .gap_3()
            .children(Template::ALL.iter().enumerate().map(|(i, t)| {
                let style = t.style();
                self.style_tile(
                    ("template", i),
                    style,
                    t.name().into(),
                    current == style,
                    None,
                    cx,
                )
            }));
        v_flex()
            .gap_4()
            .child(self.section("caption-saved", "Saved", saved_body, cx))
            .child(self.section("caption-templates", "Templates", templates, cx))
            .into_any_element()
    }

    /// A style preview card: click to use it, the pencil to edit it, and for a saved style a
    /// cross to forget it.
    fn style_tile(
        &self,
        id: (&'static str, usize),
        style: CaptionStyle,
        name: String,
        selected: bool,
        saved: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = SharedString::from(format!("{}-{}", id.0, id.1));
        let edit_name = name.clone();
        let corner = |cid: (&'static str, usize), glyph: &'static str| {
            div()
                .id(cid)
                .size(px(24.))
                .rounded(px(R_CONTROL - 4.))
                .flex()
                .items_center()
                .justify_center()
                .bg(raw(0xffffff))
                .cursor_pointer()
                .shadow(style::lift())
                .child(
                    svg()
                        .path(format!("icons/{glyph}.svg"))
                        .size(px(12.))
                        .text_color(raw(0x303034)),
                )
        };
        let actions = h_flex()
            .absolute()
            .top(px(6.))
            .right(px(6.))
            .gap(px(4.))
            .opacity(0.)
            .group_hover(group.clone(), |s| s.opacity(1.))
            .child(
                corner(("style-edit", id.1 + id.0.len() * 100), "pencil").on_click(cx.listener(
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.apply_caption_style(style, cx);
                        let name = edit_name.clone();
                        this.caption_name
                            .update(cx, |s, cx| s.set_value(name, window, cx));
                        this.caption_editing = true;
                        cx.notify();
                    },
                )),
            )
            .when_some(saved, |d, i| {
                d.child(corner(("style-forget", i), "x").on_click(cx.listener(
                    move |_, _, _, cx| {
                        cx.stop_propagation();
                        super::settings::update_settings(cx, |s| {
                            if i < s.caption_styles.len() {
                                s.caption_styles.remove(i);
                            }
                        });
                    },
                )))
            });
        v_flex()
            .gap(px(6.))
            .child(
                self.tile(
                    id,
                    selected,
                    0.,
                    64.,
                    preview(style, SharedString::from(format!("prev-{}-{}", id.0, id.1))),
                )
                .w_full()
                .group(group)
                .child(actions)
                .on_click(cx.listener(move |this, _, _, cx| this.apply_caption_style(style, cx))),
            )
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .text_color(c(if selected { TEXT } else { MUTED }))
                    .text_center()
                    .child(name),
            )
            .into_any_element()
    }

    fn apply_caption_style(&mut self, style: CaptionStyle, cx: &mut Context<Self>) {
        // Keep where the user put the captions when switching looks.
        self.edit(cx, |p| {
            p.captions.style = style;
            p.captions.visible = true;
        });
    }

    // ------------------------------------------------------------ editor

    fn style_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let st = self.project.captions.style;
        let back = h_flex()
            .id("caption-back")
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
            .child(
                div()
                    .text_size(px(T_BODY))
                    .text_color(c(MUTED))
                    .child("Styles"),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.caption_editing = false;
                cx.notify();
            }));
        let save = div()
            .id("caption-save")
            .relative()
            .flex_none()
            .h(px(30.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded(px(R_CONTROL))
            .raised()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .text_size(px(T_BODY))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(TEXT))
            .child(veil(R_CONTROL, Hover::Ink))
            .child("Save")
            .on_click(cx.listener(|this, _, _, cx| this.save_caption_style(cx)));

        let layout = v_flex()
            .gap_2()
            .child(self.pos_grid(PosTarget::Captions, st.position, false, cx))
            .child(label("Word reveal"))
            .child(self.segmented_gated(
                "caption-reveal",
                [
                    ("Line", st.reveal == Reveal::Line),
                    ("Word by word", st.reveal == Reveal::Word),
                    ("One word", st.reveal == Reveal::Single),
                ],
                [false; 3],
                cx,
                |this, i, cx| {
                    let r = [Reveal::Line, Reveal::Word, Reveal::Single][i];
                    this.edit(cx, |p| p.captions.style.reveal = r)
                },
            ))
            .when(st.reveal == Reveal::Word, |d| {
                d.child(label("Line growth")).child(self.segmented_gated(
                    "caption-growth",
                    [
                        ("Full line", st.growth == Growth::Full),
                        ("Expanding", st.growth == Growth::Expanding),
                        ("Centered", st.growth == Growth::Centered),
                    ],
                    [false; 3],
                    cx,
                    |this, i, cx| {
                        let g = [Growth::Full, Growth::Expanding, Growth::Centered][i];
                        this.edit(cx, |p| p.captions.style.growth = g)
                    },
                ))
            });

        let fonts = CaptionFont::ALL;
        let text = v_flex()
            .gap_2()
            .child(self.segmented_gated(
                "caption-font",
                fonts.map(|f| (f.label(), st.font == f)),
                [false; 5],
                cx,
                move |this, i, cx| this.edit(cx, |p| p.captions.style.font = fonts[i]),
            ))
            .child(self.slider(Param::CaptionSize, cx))
            .child(self.segmented_gated(
                "caption-case",
                [
                    ("As spoken", st.case == LetterCase::AsSpoken),
                    ("AA", st.case == LetterCase::Upper),
                    ("Aa", st.case == LetterCase::Title),
                    ("aa", st.case == LetterCase::Lower),
                ],
                [false; 4],
                cx,
                |this, i, cx| {
                    let k = [
                        LetterCase::AsSpoken,
                        LetterCase::Upper,
                        LetterCase::Title,
                        LetterCase::Lower,
                    ][i];
                    this.edit(cx, |p| p.captions.style.case = k)
                },
            ))
            .child(self.color_field("caption-fill", ColorTarget::CaptionFill, st.fill, cx))
            .child(self.slider(Param::CaptionRest, cx));

        let effects = v_flex()
            .gap_2()
            .child(self.toggle_row(
                "caption-stroke",
                "Outline",
                st.stroke.is_some(),
                cx,
                |p, v| {
                    p.captions.style.stroke = v.then_some(Stroke {
                        width: 3.0,
                        color: Rgb::BLACK,
                    });
                },
            ))
            .when_some(st.stroke, |d, s| {
                d.child(self.slider(Param::CaptionStroke, cx))
                    .child(self.color_field(
                        "caption-stroke-color",
                        ColorTarget::CaptionStroke,
                        s.color,
                        cx,
                    ))
            })
            .child(self.toggle_row(
                "caption-backdrop",
                "Background",
                st.backdrop.is_some(),
                cx,
                |p, v| {
                    p.captions.style.backdrop = v.then_some(Backdrop {
                        color: Rgb(0x12, 0x12, 0x14),
                        opacity: 80.0,
                    });
                },
            ))
            .when_some(st.backdrop, |d, b| {
                d.child(self.color_field("caption-bg-color", ColorTarget::CaptionBg, b.color, cx))
                    .child(self.slider(Param::CaptionBg, cx))
            })
            .child(self.slider(Param::CaptionShadow, cx));

        let kind = match st.active {
            Active::Plain => 0,
            Active::Fill(_) => 1,
            Active::Marker { .. } => 2,
        };
        let active = v_flex()
            .gap_2()
            .child(self.segmented_gated(
                "caption-active",
                [
                    ("Same", kind == 0),
                    ("Color", kind == 1),
                    ("Marker", kind == 2),
                ],
                [false; 3],
                cx,
                |this, i, cx| {
                    let a = match i {
                        0 => Active::Plain,
                        1 => Active::Fill(Rgb(0xff, 0x7a, 0x3d)),
                        _ => Active::Marker {
                            swatch: Rgb(0xd7, 0xf5, 0x4a),
                            text: Rgb(0x12, 0x12, 0x14),
                        },
                    };
                    this.edit(cx, |p| p.captions.style.active = a)
                },
            ))
            .when(kind > 0, |d| {
                d.child(self.color_field(
                    "caption-active-color",
                    ColorTarget::CaptionActive,
                    match st.active {
                        Active::Fill(c) => c,
                        Active::Marker { swatch, .. } => swatch,
                        Active::Plain => Rgb::WHITE,
                    },
                    cx,
                ))
            })
            .child(note("How the word being spoken stands out."));

        v_flex()
            .gap_3()
            .child(back)
            .child(
                self.tile(
                    "caption-preview",
                    false,
                    0.,
                    76.,
                    preview(st, "prev-editing".into()),
                )
                .w_full(),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&self.caption_name)))
                    .child(save),
            )
            .child(self.section("caption-layout", "Layout", layout, cx))
            .child(self.section("caption-text", "Text", text, cx))
            .child(self.section("caption-effects", "Effects", effects, cx))
            .child(self.section("caption-active-word", "Active word", active, cx))
            .into_any_element()
    }

    /// Save the current style under the name in the editor; a style with the same name is
    /// replaced.
    fn save_caption_style(&mut self, cx: &mut Context<Self>) {
        let typed = self.caption_name.read(cx).value().trim().to_string();
        let style = self.project.captions.style;
        super::settings::update_settings(cx, |s| {
            let name = if typed.is_empty() {
                format!("Style {}", s.caption_styles.len() + 1)
            } else {
                typed
            };
            s.caption_styles.retain(|x| x.name != name);
            s.caption_styles.insert(0, SavedStyle { name, style });
        });
        self.caption_editing = false;
        self.toast_ok("Caption style saved".into(), cx);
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

/// A live sample of `style`: "Every word tells", spoken over and over.
fn preview(style: CaptionStyle, id: SharedString) -> impl IntoElement {
    const WORDS: [&str; 3] = ["Every", "word", "tells"];
    let size = (style.size * 0.4).clamp(13.0, 26.0);
    div()
        .size_full()
        .bg(raw(PREVIEW_WELL))
        .flex()
        .items_center()
        .justify_center()
        .with_animation(
            id,
            gpui_kit::Animation::new(Duration::from_millis(2400)).repeat(),
            move |d, t| {
                // Each word gets a third of the loop; the last beat holds the full line.
                let active = ((t * 4.0) as usize).min(WORDS.len() - 1);
                let range = match style.reveal {
                    Reveal::Line => 0..WORDS.len(),
                    Reveal::Word => 0..active + 1,
                    Reveal::Single => active..active + 1,
                };
                let line = h_flex()
                    .gap(px(size * 0.28))
                    .px(px(size * 0.42))
                    .py(px(size * 0.18))
                    .rounded(px(size * 0.3))
                    .when_some(style.backdrop, |d, b| {
                        d.bg(gpui_kit::rgba(
                            (b.color.u32() << 8) | (b.opacity / 100.0 * 255.0) as u32,
                        ))
                    })
                    .font_family(style.font.family())
                    .when(style.font == CaptionFont::Bold, |d| {
                        d.font_weight(FontWeight::BOLD)
                    })
                    .text_size(px(size))
                    .children(range.map(|i| {
                        let on = i == active;
                        let word = style.case.apply(WORDS[i]);
                        let w = div().px(px(2.)).rounded(px(3.)).child(word);
                        match style.active {
                            Active::Fill(col) if on => w.text_color(raw(col.u32())),
                            Active::Marker { swatch, text } if on => {
                                w.bg(raw(swatch.u32())).text_color(raw(text.u32()))
                            }
                            _ => w
                                .text_color(raw(style.fill.u32()))
                                .when(!on && style.reveal != Reveal::Single, |w| {
                                    w.opacity(style.rest_opacity / 100.0)
                                }),
                        }
                    }));
                d.child(line)
            },
        )
}
