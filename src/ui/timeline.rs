//! Motion-mode timeline: ruler, effect/text/layout tracks and the segmented video track.

use super::editor::*;
use super::*;
use crate::project::*;
use crate::project::{Fill, Mode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;

const GUTTER_LABELS: f32 = 48.0;
const GUTTER_PLAIN: f32 = 10.0;
const ROW_H: f32 = 32.0;
/// Source seconds a zoom block added from the effects track lasts.
const NEW_ZOOM_LEN: f64 = 1.8;
/// Space before 0:00 so the first tick label and trim handle aren't clipped.
const TL_INSET: f32 = 12.0;

fn fmt_time(t: f64) -> String {
    let t = t.max(0.0);
    format!("{}:{:04.1}", (t / 60.0) as u32, t % 60.0)
}

impl Editor {
    pub fn src_to_out(&self, t: f64) -> f64 {
        self.project.out_time(t).unwrap_or(t)
    }

    pub fn out_to_src(&self, t: f64) -> f64 {
        self.project.source_time(t).map(|(s, _)| s).unwrap_or(t)
    }

    fn x_of(&self, t: f64) -> f32 {
        t as f32 * self.tl_px_per_sec - self.tl_scroll + TL_INSET
    }

    fn t_of_x(&self, x: Pixels) -> Option<f64> {
        let b = self.bounds_of(bkey("tl-area", 0))?;
        Some(
            ((f32::from(x) - f32::from(b.origin.x) - TL_INSET + self.tl_scroll)
                / self.tl_px_per_sec) as f64,
        )
    }

    /// Scale the timeline so the whole clip fits the visible width (done once per layout change).
    pub fn fit_timeline(&mut self) -> bool {
        let Some(b) = self.bounds_of(bkey("tl-area", 0)) else {
            return false;
        };
        let w = f32::from(b.size.width) - TL_INSET * 2.0;
        if w <= 40.0 {
            return false;
        }
        self.tl_px_per_sec = (w / self.out_duration() as f32).clamp(20.0, 800.0);
        self.tl_scroll = 0.0;
        true
    }

    pub fn split_at_playhead(&mut self, cx: &mut Context<Self>) {
        let Some((src, _)) = self.project.source_time(self.playhead) else {
            return;
        };
        self.edit(cx, |p| {
            p.split_at(src);
        });
    }

    pub fn delete_selected_timeline_item(&mut self, cx: &mut Context<Self>) {
        match self.sel.take() {
            Some(Sel::Zoom(i)) => self.edit(cx, |p| {
                if i < p.zoom.blocks.len() {
                    p.zoom.blocks.remove(i);
                }
            }),
            Some(Sel::Text(id)) => self.edit(cx, |p| p.annotations.retain(|a| a.id != id)),
            Some(Sel::CamClip(i)) => self.edit(cx, |p| {
                if i < p.camera.clips.len() {
                    p.camera.clips.remove(i);
                }
            }),
            Some(Sel::Segment(i)) => self.edit(cx, |p| {
                p.remove_segment(i);
            }),
            None => {}
        }
    }

    // ------------------------------------------------------------ drag handling

    pub fn timeline_drag(&mut self, d: TlDrag, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(t) = self.t_of_x(pos.x) else { return };
        let total = self.out_duration();
        match d {
            TlDrag::Playhead => self.seek(t, cx),
            TlDrag::ZoomMove { idx, grab } => {
                let Some(b) = self.project.zoom.blocks.get(idx).copied() else {
                    return;
                };
                let len_out = self.src_to_out(b.end) - self.src_to_out(b.start);
                let start_out = (t - grab).clamp(0.0, (total - len_out).max(0.0));
                let (s, e) = (
                    self.out_to_src(start_out),
                    self.out_to_src(start_out + len_out),
                );
                self.edit_continuing(cx, |p| {
                    p.zoom.blocks[idx].start = s;
                    p.zoom.blocks[idx].end = e;
                });
            }
            TlDrag::ZoomResize { idx, left } => {
                let src = self.out_to_src(t.clamp(0.0, total));
                self.edit_continuing(cx, |p| {
                    let b = &mut p.zoom.blocks[idx];
                    if left {
                        b.start = src.min(b.end - 0.3).max(0.0);
                    } else {
                        b.end = src.max(b.start + 0.3);
                    }
                });
            }
            TlDrag::TextMove { id, grab } => {
                self.edit_continuing(cx, |p| {
                    if let Some(a) = p.annotations.iter_mut().find(|a| a.id == id) {
                        if let Some((s, e)) = a.time {
                            let len = e - s;
                            let ns = (t - grab).clamp(0.0, (total - len).max(0.0));
                            a.time = Some((ns, ns + len));
                        }
                    }
                });
            }
            TlDrag::TextResize { id, left } => {
                self.edit_continuing(cx, |p| {
                    if let Some(a) = p.annotations.iter_mut().find(|a| a.id == id) {
                        if let Some((s, e)) = a.time {
                            a.time = Some(if left {
                                (t.min(e - 0.2).max(0.0), e)
                            } else {
                                (s, t.max(s + 0.2).min(total))
                            });
                        }
                    }
                });
            }
            TlDrag::ClipMove { idx, grab } => {
                self.edit_continuing(cx, |p| {
                    if let Some(c) = p.camera.clips.get_mut(idx) {
                        let len = c.end - c.start;
                        let ns = (t - grab).clamp(0.0, (total - len).max(0.0));
                        c.start = ns;
                        c.end = ns + len;
                    }
                });
            }
            TlDrag::ClipResize { idx, left } => {
                self.edit_continuing(cx, |p| {
                    if let Some(c) = p.camera.clips.get_mut(idx) {
                        if left {
                            c.start = t.min(c.end - 0.2).max(0.0);
                        } else {
                            c.end = t.max(c.start + 0.2).min(total);
                        }
                    }
                });
            }
            TlDrag::TrimSegment { idx, left } => {
                let src = self.out_to_src(t.clamp(0.0, total));
                let dur = self.project.source.duration;
                self.edit_continuing(cx, |p| {
                    let lo = if idx > 0 {
                        p.segments[idx - 1].end
                    } else {
                        0.0
                    };
                    let hi = p.segments.get(idx + 1).map(|s| s.start).unwrap_or(dur);
                    let s = &mut p.segments[idx];
                    if left {
                        s.start = src.clamp(lo, s.end - 0.1);
                    } else {
                        s.end = src.clamp(s.start + 0.1, hi);
                    }
                });
            }
        }
    }

    fn begin_tl(&mut self, d: TlDrag, cx: &mut Context<Self>) {
        self.snapshot_for_undo();
        self.drag = Some(Drag::Timeline(d));
        cx.notify();
    }

    // ------------------------------------------------------------ rendering

    fn tl_tool_btn(
        &self,
        id: &'static str,
        name: &'static str,
        on: bool,
        tip: &'static str,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(30.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(on, |d| d.raised_on(ACCENT))
            .when(!on, |d| d.hover(|s| s.raised()))
            .active(|s| s.opacity(0.8))
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(icon(name, 15.0, if on { ON_ACCENT } else { MUTED }))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
    }

    pub fn timeline(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let total = self.out_duration();
        let pps = self.tl_px_per_sec;
        let playing = self.playing.is_some();
        let tl_tool = self.tl_tool;

        let toolbar = h_flex()
            .h(px(44.))
            .w_full()
            .px(px(10.))
            .items_center()
            .gap_1()
            .child(
                self.tl_tool_btn(
                    "tl-select",
                    "mouse-pointer-2",
                    tl_tool == TlTool::Select,
                    "Select",
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.tl_tool = TlTool::Select;
                    cx.notify();
                })),
            )
            .child(
                self.tl_tool_btn("tl-cut", "scissors", tl_tool == TlTool::Cut, "Cut (C)")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tl_tool = TlTool::Cut;
                        cx.notify();
                    })),
            )
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(ca(0xffffff14)))
            .child(
                self.tl_tool_btn("tl-text", "type", false, "Add text")
                    .on_click(cx.listener(|this, _, window, cx| this.add_text_clip(window, cx))),
            )
            .child(
                self.tl_tool_btn("tl-layout", "layout-template", false, "Add camera layout")
                    .on_click(cx.listener(|this, _, _, cx| this.add_camera_clip(cx))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .w(px(64.))
                    .mr_2()
                    .flex()
                    .justify_end()
                    .text_size(px(11.))
                    .text_color(c(MUTED))
                    .child(fmt_time(self.playhead)),
            )
            .child(
                self.tl_tool_btn("tl-prev", "skip-back", false, "Start")
                    .on_click(cx.listener(|this, _, _, cx| this.seek(0.0, cx))),
            )
            .child(
                self.tl_tool_btn(
                    "tl-play",
                    if playing { "pause" } else { "play" },
                    false,
                    "Play / Pause",
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
            )
            .child(
                self.tl_tool_btn("tl-next", "skip-forward", false, "End")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let end = this.out_duration();
                        this.seek(end, cx)
                    })),
            )
            .child(
                div()
                    .w(px(64.))
                    .ml_2()
                    .text_size(px(11.))
                    .text_color(c(MUTED))
                    .child(fmt_time(total)),
            )
            .child(div().flex_1())
            .child(
                self.tl_tool_btn("tl-undo", "undo-2", false, "Undo")
                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
            .child(
                self.tl_tool_btn("tl-redo", "redo-2", false, "Redo")
                    .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
            )
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(ca(0xffffff14)))
            .child(
                self.tl_tool_btn("tl-zout", "zoom-out", false, "Zoom out")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tl_px_per_sec = (this.tl_px_per_sec / 1.25).clamp(30.0, 800.0);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("tl-zoom-slider")
                    .relative()
                    .w(px(80.))
                    .h(px(5.))
                    .rounded_full()
                    .sunken()
                    .child(
                        div()
                            .absolute()
                            .left(relative(
                                ((pps.ln() - 30f32.ln()) / (800f32.ln() - 30f32.ln()))
                                    .clamp(0.0, 1.0),
                            ))
                            .top(px(-4.))
                            .ml(px(-6.))
                            .size(px(12.))
                            .rounded_full()
                            .raised_on(0xe4e4e7),
                    ),
            )
            .child(
                self.tl_tool_btn("tl-zin", "zoom-in", false, "Zoom in")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tl_px_per_sec = (this.tl_px_per_sec * 1.25).clamp(30.0, 800.0);
                        cx.notify();
                    })),
            );

        // Ruler ticks.
        let step = if pps > 240.0 {
            0.5
        } else if pps > 90.0 {
            1.0
        } else if pps > 45.0 {
            2.0
        } else {
            5.0
        };
        let n_ticks = (total / step).ceil() as usize + 1;
        let ticks = (0..n_ticks).map(|i| {
            let t = i as f64 * step;
            let x = self.x_of(t);
            let label = if step < 1.0 {
                format!("{}:{:04.1}", (t / 60.0) as u32, t % 60.0)
            } else {
                format!("{}:{:02}", (t / 60.0) as u32, (t % 60.0) as u32)
            };
            div()
                .absolute()
                .left(px(x - 20.0))
                .w(px(40.))
                .top_0()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .pb(px(2.))
                .child(div().text_size(px(9.)).text_color(c(FAINT)).child(label))
                .child(div().w(px(1.)).h(px(3.)).bg(c(0x52525b)))
        });

        // Zoom blocks.
        let blocks = self
            .project
            .zoom
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let (s, e) = (self.src_to_out(b.start), self.src_to_out(b.end));
                if e <= s {
                    return None;
                }
                Some(self.clip_el(
                    ("zoom", i),
                    self.x_of(s),
                    (e - s) as f32 * pps,
                    0xff6a00,
                    0xffb000,
                    Some("zoom-in"),
                    Some(format!("{:.1}x", b.scale)),
                    matches!(self.sel, Some(Sel::Zoom(x)) if x == i),
                    cx,
                    move |this, grab, cx| {
                        this.sel = Some(Sel::Zoom(i));
                        this.panel = Panel::Zoom;
                        this.begin_tl(TlDrag::ZoomMove { idx: i, grab }, cx);
                    },
                    move |this, left, cx| {
                        this.sel = Some(Sel::Zoom(i));
                        this.panel = Panel::Zoom;
                        this.begin_tl(TlDrag::ZoomResize { idx: i, left }, cx);
                    },
                ))
            })
            .collect::<Vec<_>>();
        // Text clips.
        let texts = self
            .project
            .annotations
            .iter()
            .filter_map(|a| {
                a.time.map(|t| {
                    (
                        a.id,
                        t,
                        matches!(&a.kind, AnnotationKind::Text { text, .. } if !text.is_empty()),
                    )
                })
            })
            .map(|(id, (s, e), _)| {
                let label = self
                    .project
                    .annotations
                    .iter()
                    .find(|a| a.id == id)
                    .and_then(|a| {
                        if let AnnotationKind::Text { text, .. } = &a.kind {
                            Some(format!("{:.1}s  {}", e - s, text))
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                self.clip_el(
                    ("text", id as usize),
                    self.x_of(s),
                    (e - s) as f32 * pps,
                    0x9b20f5,
                    0xc43dff,
                    Some("type"),
                    Some(label),
                    matches!(self.sel, Some(Sel::Text(x)) if x == id),
                    cx,
                    move |this, grab, cx| {
                        this.sel = Some(Sel::Text(id));
                        this.selected_annotation = Some(id);
                        this.begin_tl(TlDrag::TextMove { id, grab }, cx);
                    },
                    move |this, left, cx| {
                        this.sel = Some(Sel::Text(id));
                        this.begin_tl(TlDrag::TextResize { id, left }, cx);
                    },
                )
            })
            .collect::<Vec<_>>();
        // Layout clips.
        let clips = self
            .project
            .camera
            .clips
            .iter()
            .enumerate()
            .map(|(i, cl)| {
                self.clip_el(
                    ("clip", i),
                    self.x_of(cl.start),
                    (cl.end - cl.start) as f32 * pps,
                    0x16b34a,
                    0x2fd567,
                    Some("layout-template"),
                    Some(layout_name(cl.layout).to_string()),
                    matches!(self.sel, Some(Sel::CamClip(x)) if x == i),
                    cx,
                    move |this, grab, cx| {
                        this.sel = Some(Sel::CamClip(i));
                        this.begin_tl(TlDrag::ClipMove { idx: i, grab }, cx);
                    },
                    move |this, left, cx| {
                        this.sel = Some(Sel::CamClip(i));
                        this.begin_tl(TlDrag::ClipResize { idx: i, left }, cx);
                    },
                )
            })
            .collect::<Vec<_>>();

        // Video segments.
        let mut acc = 0.0f64;
        let mut seg_els = vec![];
        for (i, s) in self.project.segments.iter().enumerate() {
            let len = s.out_len();
            let sel = matches!(self.sel, Some(Sel::Segment(x)) if x == i);
            let x = self.x_of(acc);
            let w = (len as f32 * pps).max(8.0);
            seg_els.push(
                div()
                    .id(("segment", i))
                    .absolute()
                    .left(px(x))
                    .top_0()
                    .w(px(w))
                    .h_full()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .border_2()
                    .border_color(if sel { c(0xffffff) } else { ca(0x00000000) })
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(c(0x0866ff), 0.),
                        linear_color_stop(c(0x22a6ff), 1.),
                    ))
                    .shadow(style::lift())
                    .hover(|s| s.opacity(0.95))
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(
                        h_flex()
                            .absolute()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .gap(px(5.))
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(0xffffff))
                            .child(icon("video", 11.0, 0xffffff))
                            .child(format!("{:.1}s", len))
                            .child(icon("gauge", 11.0, 0xffffff))
                            .child(format!("{}x", s.speed)),
                    )
                    .child(
                        div()
                            .id(("trim-l", i))
                            .absolute()
                            .left_0()
                            .top_0()
                            .w(px(12.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_ew_resize()
                            .child(trim_grip())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.sel = Some(Sel::Segment(i));
                                    this.begin_tl(TlDrag::TrimSegment { idx: i, left: true }, cx);
                                }),
                            ),
                    )
                    .child(
                        div()
                            .id(("trim-r", i))
                            .absolute()
                            .right_0()
                            .top_0()
                            .w(px(12.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_ew_resize()
                            .child(trim_grip())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.sel = Some(Sel::Segment(i));
                                    this.begin_tl(
                                        TlDrag::TrimSegment {
                                            idx: i,
                                            left: false,
                                        },
                                        cx,
                                    );
                                }),
                            ),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.sel = Some(Sel::Segment(i));
                            if this.tl_tool == TlTool::Cut {
                                if let Some(t) = this.t_of_x(e.position.x) {
                                    let src = this.out_to_src(t);
                                    this.edit(cx, |p| {
                                        p.split_at(src);
                                    });
                                }
                            } else if let Some(t) = this.t_of_x(e.position.x) {
                                this.seek(t, cx);
                                this.begin_tl(TlDrag::Playhead, cx);
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.sel = Some(Sel::Segment(i));
                            this.menu = Some(Popup::Segment(i));
                            this.menu_pos = e.position;
                            cx.notify();
                        }),
                    ),
            );
            acc += len;
        }

        // Preview of the zoom block a click would add, shown while hovering empty effects track.
        let ghost = self.tl_hover.and_then(|t| {
            let src = self.out_to_src(t);
            let end = self.src_to_out((src + NEW_ZOOM_LEN).min(self.project.source.duration));
            let overlaps = self
                .project
                .zoom
                .blocks
                .iter()
                .any(|b| self.src_to_out(b.start) < end && self.src_to_out(b.end) > t);
            (end - t > 0.3 && !overlaps).then(|| {
                div()
                    .absolute()
                    .left(px(self.x_of(t)))
                    .top(px(2.))
                    .bottom(px(2.))
                    .w(px((end - t) as f32 * pps))
                    .rounded(px(8.))
                    .opacity(0.75)
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(c(0xff7a00), 0.),
                        linear_color_stop(c(0xffb000), 1.),
                    ))
                    .shadow_sm()
            })
        });

        let has_texts = self.project.annotations.iter().any(|a| a.time.is_some());
        let has_clips = !self.project.camera.clips.is_empty();
        // Row labels only earn their space once there's more than one kind of row.
        let gutter = if has_texts || has_clips {
            GUTTER_LABELS
        } else {
            GUTTER_PLAIN
        };
        let row = move |label: &'static str, body: AnyElement, h: f32| {
            h_flex()
                .h(px(h))
                .w_full()
                .items_center()
                .child(
                    div()
                        .w(px(gutter))
                        .pl(px(12.))
                        .text_size(px(9.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(FAINT))
                        .when(gutter > GUTTER_PLAIN, |d| d.child(label)),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .h_full()
                        .overflow_hidden()
                        .child(body),
                )
        };
        let ph_x = self.x_of(self.playhead);
        let tracks = v_flex()
            .id("tl-tracks")
            .relative()
            .w_full()
            .pr(px(10.))
            .pb(px(12.))
            .gap(px(6.))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let d = e.delta.pixel_delta(px(16.));
                this.tl_scroll = (this.tl_scroll - f32::from(d.x) - f32::from(d.y)).max(0.0);
                cx.notify();
            }))
            .child(row(
                "",
                div()
                    .relative()
                    .size_full()
                    .children(ticks)
                    .into_any_element(),
                20.0,
            ))
            .when(has_texts, |d| {
                d.child(row(
                    "Text",
                    div()
                        .relative()
                        .size_full()
                        .children(texts)
                        .into_any_element(),
                    ROW_H,
                ))
            })
            .when(has_clips, |d| {
                d.child(row(
                    "Layout",
                    div()
                        .relative()
                        .size_full()
                        .children(clips)
                        .into_any_element(),
                    ROW_H,
                ))
            })
            .child(row(
                "Effects",
                div()
                    .relative()
                    .size_full()
                    .when(ghost.is_none() && blocks.is_empty(), |d| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(TL_INSET))
                                .right_0()
                                .top(px(2.))
                                .bottom(px(2.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(10.))
                                .text_color(c(FAINT))
                                .child("Click to add a zoom effect"),
                        )
                    })
                    .child(
                        div()
                            .id("effects-bg")
                            .absolute()
                            .size_full()
                            .cursor_pointer()
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if !*hovered && this.tl_hover.take().is_some() {
                                    cx.notify();
                                }
                            }))
                            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                                let t = this.t_of_x(e.position.x);
                                if this.tl_hover != t {
                                    this.tl_hover = t;
                                    cx.notify();
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                    if let Some(t) = this.t_of_x(e.position.x) {
                                        this.tl_hover = None;
                                        this.add_zoom_block(t, cx);
                                    }
                                }),
                            ),
                    )
                    .children(ghost)
                    .children(blocks)
                    .into_any_element(),
                ROW_H,
            ))
            .child(row(
                "",
                div()
                    .relative()
                    .size_full()
                    .children(seg_els)
                    .into_any_element(),
                42.0,
            ))
            .child(
                // Scrub surface + playhead share the area right of the gutter.
                div()
                    .absolute()
                    .left(px(gutter))
                    .right(px(10.))
                    .top_0()
                    .bottom_0()
                    .child(self.track(bkey("tl-area", 0)))
                    .child(
                        div()
                            .id("scrub")
                            .absolute()
                            .left_0()
                            .right_0()
                            .top_0()
                            .h(px(20.))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                    if let Some(t) = this.t_of_x(e.position.x) {
                                        this.seek(t, cx);
                                        this.begin_tl(TlDrag::Playhead, cx);
                                    }
                                }),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(ph_x))
                            .top_0()
                            .bottom(px(12.))
                            .w(px(1.5))
                            .bg(c(ACCENT))
                            .child(
                                div()
                                    .absolute()
                                    .top(px(1.))
                                    .left(px(-5.))
                                    .w(px(11.))
                                    .h(px(14.))
                                    .rounded(px(4.))
                                    .raised_on(ACCENT),
                            ),
                    ),
            );

        v_flex()
            .w_full()
            .flex_none()
            .bg(c(BASE))
            .border_t_1()
            .border_color(c(0x27272a))
            .child(toolbar)
            .child(tracks)
    }

    #[allow(clippy::too_many_arguments)]
    fn clip_el(
        &self,
        id: (&'static str, usize),
        x: f32,
        w: f32,
        base: u32,
        light: u32,
        glyph: Option<&'static str>,
        label: Option<String>,
        selected: bool,
        cx: &mut Context<Self>,
        on_body: impl Fn(&mut Self, f64, &mut Context<Self>) + 'static,
        on_edge: impl Fn(&mut Self, bool, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        let on_edge_r = on_edge.clone();
        div()
            .id(id)
            .absolute()
            .left(px(x))
            .top(px(2.))
            .w(px(w.max(10.)))
            .bottom(px(2.))
            .rounded(px(8.))
            .overflow_hidden()
            .border_2()
            .border_color(if selected {
                c(0xffffff)
            } else {
                ca(0x00000000)
            })
            .bg(linear_gradient(
                90.,
                linear_color_stop(c(base), 0.),
                linear_color_stop(c(light), 1.),
            ))
            .shadow(style::lift())
            .cursor_grab()
            .hover(|s| s.opacity(0.94))
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(
                h_flex()
                    .absolute()
                    .size_full()
                    .px(px(14.))
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(0xffffff))
                    .children(glyph.map(|g| icon(g, 11.0, 0xffffff)))
                    .children(label),
            )
            .child(
                div()
                    .id((id.0, id.1 + 100_000))
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(12.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_ew_resize()
                    .child(trim_grip())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| on_edge(this, true, cx)),
                    ),
            )
            .child(
                div()
                    .id((id.0, id.1 + 200_000))
                    .absolute()
                    .right_0()
                    .top_0()
                    .w(px(12.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_ew_resize()
                    .child(trim_grip())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| on_edge_r(this, false, cx)),
                    ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let grab = this
                        .t_of_x(e.position.x)
                        .map(|t| (t - this.clip_start_for(e.position.x, x, w)).max(0.0))
                        .unwrap_or(0.0);
                    on_body(this, grab, cx);
                }),
            )
            .into_any_element()
    }

    /// Start time (output seconds) of the clip drawn at `x`; used to compute the grab offset.
    fn clip_start_for(&self, _mouse_x: Pixels, clip_x: f32, _w: f32) -> f64 {
        ((clip_x + self.tl_scroll) / self.tl_px_per_sec) as f64
    }

    pub fn add_zoom_block(&mut self, t: f64, cx: &mut Context<Self>) {
        let src = self.out_to_src(t);
        // The add-surface sits under the blocks and also sees clicks on them: a click inside a
        // block selects it rather than stacking another one on top.
        let hit = self
            .project
            .zoom
            .blocks
            .iter()
            .position(|b| src >= b.start && src <= b.end);
        if let Some(i) = hit {
            self.sel = Some(Sel::Zoom(i));
            self.panel = Panel::Zoom;
            cx.notify();
            return;
        }
        // Stop short of the next block instead of overlapping it.
        let next = self
            .project
            .zoom
            .blocks
            .iter()
            .map(|b| b.start)
            .filter(|s| *s > src)
            .fold(f64::INFINITY, f64::min);
        let end = (src + NEW_ZOOM_LEN)
            .min(self.project.source.duration)
            .min(next);
        self.sel = None;
        self.edit(cx, |p| {
            if p.zoom.mode == ZoomMode::None || p.zoom.mode == ZoomMode::Auto {
                p.zoom.mode = ZoomMode::Manual;
            }
            if end - src > 0.3 {
                p.zoom.blocks.push(ZoomBlock {
                    start: src,
                    end,
                    scale: 1.8,
                    focus: None,
                });
                p.zoom.blocks.sort_by(|a, b| a.start.total_cmp(&b.start));
            }
        });
        if let Some(i) = self.project.zoom.blocks.iter().position(|b| b.start == src) {
            self.sel = Some(Sel::Zoom(i));
            self.panel = Panel::Zoom;
        }
    }

    pub fn add_text_clip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_text_edit(cx);
        let t = self.playhead;
        let end = (t + 2.0).min(self.out_duration());
        self.snapshot_for_undo();
        let id = self.insert_text(0.5, 0.2, true, Some((t, end.max(t + 0.5))));
        self.sel = Some(Sel::Text(id));
        self.begin_text_edit(id, window, cx);
    }

    pub fn add_camera_clip(&mut self, cx: &mut Context<Self>) {
        if !self.project.source.has_camera {
            self.toast(
                "This recording has no camera track, so there are no camera layouts to place."
                    .into(),
                cx,
            );
            return;
        }
        let t = self.playhead;
        let end = (t + 2.0).min(self.out_duration());
        self.edit(cx, |p| {
            p.camera.clips.push(CameraClip {
                start: t,
                end: end.max(t + 0.5),
                layout: CameraLayout::Default,
            })
        });
        let idx = self.project.camera.clips.len() - 1;
        self.sel = Some(Sel::CamClip(idx));
        self.panel = Panel::Camera;
    }
}

/// White pill shown inside a clip's trim edge.
fn trim_grip() -> Div {
    div()
        .w(px(3.))
        .h(relative(0.5))
        .rounded_full()
        .bg(ca(0xffffffe6))
}

pub fn layout_name(l: CameraLayout) -> &'static str {
    match l {
        CameraLayout::Default => "Default",
        CameraLayout::Fullscreen => "Fullscreen",
        CameraLayout::Presenter => "Presenter",
        CameraLayout::ShortForm => "Short-form",
        CameraLayout::SplitScreen => "Split Screen",
    }
}
