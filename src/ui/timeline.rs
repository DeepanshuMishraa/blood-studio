//! Motion-mode timeline: ruler, effect/text/layout tracks and the segmented video track.

use super::editor::*;
use super::*;
use crate::project::*;
use gpui_kit::component::{h_flex, v_flex};

const GUTTER_LABELS: f32 = 48.0;
const GUTTER_PLAIN: f32 = 10.0;
const ROW_H: f32 = 34.0;
/// The effects and video bars: the two big tracks every recording has.
const BAR_H: f32 = 52.0;
const RULER_H: f32 = 24.0;
/// Source seconds a zoom block added from the effects track lasts.
const NEW_ZOOM_LEN: f64 = 1.8;
/// Space before 0:00 so the first tick label and trim handle aren't clipped.
const TL_INSET: f32 = 12.0;
/// Timeline scale limits, in pixels per output second.
const MIN_PPS: f32 = 20.0;
const MAX_PPS: f32 = 800.0;
/// Corner radius of a clip: soft rectangles, so short clips never collapse into dots.
const CLIP_R: f32 = 8.0;

// Reveal only requests its child's layout while opening, open or closing.
// Building the tracks here lets a folded deck skip all clip and ruler work.
#[derive(IntoElement)]
struct TimelineTracks(WeakEntity<Editor>);

impl RenderOnce for TimelineTracks {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.0
            .update(cx, |ed, cx| {
                ed.timeline_tracks(window, cx).into_any_element()
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}

/// Indices of evenly spaced samples intersecting the viewport. Keep the original
/// indices so scrolling never shifts the ruler or changes a waveform's buckets.
fn visible_samples(x: f32, step: f32, count: usize, width: f32) -> std::ops::Range<usize> {
    let first = (-x / step).floor() as usize;
    let end = ((width - x) / step).ceil() as usize;
    first.min(count)..end.min(count)
}

/// Paint the visible bars in one element. A zoomed-in hour of audio can have
/// nearly a million bars, regardless of how few fit in the window.
fn waveform(
    width: f32,
    height: f32,
    max_bar: f32,
    color: Hsla,
    level: impl Fn(usize, usize) -> f32 + 'static,
) -> AnyElement {
    const STEP: f32 = 3.0;
    let count = (width / STEP).floor() as usize;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let clip = window.content_mask().bounds;
            let x = f32::from(bounds.origin.x - clip.origin.x);
            for i in visible_samples(x, STEP, count, f32::from(clip.size.width)) {
                let h = (level(i, count) * max_bar).max(1.5);
                let bar = Bounds::new(
                    bounds.origin + point(px(i as f32 * STEP), px((height - h) / 2.0)),
                    size(px(2.), px(h)),
                );
                window.paint_quad(fill(bar, color).corner_radii(px(1.)));
            }
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

pub fn fmt_time(t: f64) -> String {
    let t = t.max(0.0);
    format!("{}:{:04.1}", (t / 60.0) as u32, t % 60.0)
}

/// `fmt_time(t)` split into the whole part ("1:05") and the tenths (".3"), so the two can be
/// drawn differently.
pub fn split_timecode(t: f64) -> (String, String) {
    let s = fmt_time(t);
    match s.rfind('.') {
        Some(i) => (s[..i].to_string(), s[i..].to_string()),
        None => (s, String::new()),
    }
}

#[cfg(test)]
mod timecode_tests {
    use super::{fmt_time, split_timecode, visible_samples};

    #[test]
    fn visible_bars_keep_their_bucket_at_fractional_and_extreme_scroll() {
        assert_eq!(visible_samples(-4.5, 3., 20, 9.), 1..5);
        assert_eq!(visible_samples(-6., 3., 20, 9.), 2..5);
        assert_eq!(visible_samples(10., 3., 20, 9.), 0..0);
        assert_eq!(visible_samples(-60., 3., 20, 9.), 20..20);
        assert_eq!(visible_samples(-12., 3., 0, 9.), 0..0);
        assert_eq!(
            visible_samples(-1_200_000., 3., 960_000, 1200.),
            400_000..400_400
        );
    }

    #[test]
    fn split_keeps_every_character_and_puts_tenths_last() {
        for t in [0.0, 0.05, 9.96, 59.95, 61.3, 3599.9] {
            let (whole, tenths) = split_timecode(t);
            assert_eq!(format!("{whole}{tenths}"), fmt_time(t), "t = {t}");
            assert!(tenths.starts_with('.') && tenths.len() == 2, "{tenths:?}");
            assert!(!whole.contains('.'));
        }
        assert_eq!(split_timecode(65.3), ("1:05".into(), ".3".into()));
    }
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

    /// Output time a Cut-tool click at `pos` would split at: below the ruler and inside the clip.
    fn cut_target(&self, pos: Point<Pixels>) -> Option<f64> {
        let b = self.bounds_of(bkey("tl-area", 0))?;
        let below_ruler = f32::from(pos.y) > f32::from(b.origin.y) + RULER_H + 4.0;
        let t = self.t_of_x(pos.x)?;
        (below_ruler && t > 0.0 && t < self.out_duration()).then_some(t)
    }

    /// Pixels per second at which the whole clip exactly fills the visible track width.
    pub fn fit_pps(&self) -> Option<f32> {
        let b = self.bounds_of(bkey("tl-area", 0))?;
        let w = f32::from(b.size.width) - TL_INSET * 2.0;
        (w > 40.0).then(|| (w / self.out_duration() as f32).min(MAX_PPS))
    }

    /// Furthest the track can scroll: the clip end lands at the right edge, never past it.
    pub fn max_scroll(&self) -> f32 {
        let Some(b) = self.bounds_of(bkey("tl-area", 0)) else {
            return 0.0;
        };
        let content = self.out_duration() as f32 * self.tl_px_per_sec + TL_INSET * 2.0;
        (content - f32::from(b.size.width)).max(0.0)
    }

    /// Change the timeline scale, keeping the playhead's on-screen position where possible.
    /// Zooming out stops once the whole clip fits; there is nothing past the end to show.
    pub fn set_tl_zoom(&mut self, pps: f32, cx: &mut Context<Self>) {
        let min = self.fit_pps().unwrap_or(MIN_PPS);
        let pps = pps.clamp(min, MAX_PPS.max(min));
        let anchor = self.x_of(self.playhead);
        self.tl_px_per_sec = pps;
        self.tl_scroll =
            (self.playhead as f32 * pps + TL_INSET - anchor).clamp(0.0, self.max_scroll());
        cx.notify();
    }

    /// While playing, page the track so the playhead stays in view.
    pub fn follow_playhead(&mut self) {
        let Some(b) = self.bounds_of(bkey("tl-area", 0)) else {
            return;
        };
        let w = f32::from(b.size.width);
        let x = self.x_of(self.playhead);
        if x > w - TL_INSET || x < 0.0 {
            let target = self.playhead as f32 * self.tl_px_per_sec - TL_INSET * 2.0;
            self.tl_scroll = target.clamp(0.0, self.max_scroll());
        }
    }

    /// 0..1 position of the timeline-zoom slider for the current scale (log scale, fit..max).
    fn tl_zoom_frac(&self) -> f32 {
        let min = self.fit_pps().unwrap_or(MIN_PPS);
        if MAX_PPS <= min {
            return 0.0;
        }
        ((self.tl_px_per_sec.ln() - min.ln()) / (MAX_PPS.ln() - min.ln())).clamp(0.0, 1.0)
    }

    /// Timeline zoom relative to the whole clip fitting, e.g. "1x" (fit) or "4.5x".
    fn tl_zoom_label(&self) -> String {
        let fit = self.fit_pps().unwrap_or(MIN_PPS);
        let z = self.tl_px_per_sec / fit;
        if z < 9.95 {
            format!("{:.1}x", z).replace(".0x", "x")
        } else {
            format!("{:.0}x", z)
        }
    }

    pub fn drag_tl_zoom(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(f) = self.frac_x(bkey("tl-zoom", 0), pos.x) else {
            return;
        };
        // Same detents and end bumps as the inspector sliders.
        super::editor::slider_haptic(self.tl_zoom_frac(), f.clamp(0.0, 1.0), 0.0, 1.0);
        let min = self.fit_pps().unwrap_or(MIN_PPS);
        let pps = (min.ln() + (MAX_PPS.max(min).ln() - min.ln()) * f).exp();
        self.set_tl_zoom(pps, cx);
    }

    /// Scale the timeline so the whole clip fits the visible width (done once per layout change).
    pub fn fit_timeline(&mut self) -> bool {
        let Some(pps) = self.fit_pps() else {
            return false;
        };
        self.tl_px_per_sec = pps;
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
            Some(Sel::Zoom(i)) => {
                self.keyframe_end = None;
                self.edit(cx, |p| {
                    if i < p.zoom.blocks.len() {
                        p.zoom.blocks.remove(i);
                    }
                })
            }
            Some(Sel::Text(id)) => self.edit(cx, |p| p.annotations.retain(|a| a.id != id)),
            Some(Sel::CamClip(i)) => self.edit(cx, |p| {
                if i < p.camera.clips.len() {
                    p.camera.clips.remove(i);
                }
            }),
            Some(Sel::Segment(i)) => self.edit(cx, |p| {
                p.remove_segment(i);
            }),
            Some(Sel::Music(i)) => self.remove_music_clip(i, cx),
            None => {}
        }
    }

    /// Delete music clip `i`; deleting the last one removes the music.
    pub fn remove_music_clip(&mut self, i: usize, cx: &mut Context<Self>) {
        let last = self
            .project
            .audio
            .music
            .as_ref()
            .is_some_and(|m| m.clips.len() <= 1);
        if last {
            self.music_preview = None;
        }
        self.edit(cx, |p| {
            if last {
                p.audio.music = None;
            } else if let Some(m) = p.audio.music.as_mut() {
                m.remove_clip(i);
            }
        });
    }

    /// Split the music clip under the playhead.
    pub fn split_music_at_playhead(&mut self, cx: &mut Context<Self>) {
        let t = self.playhead;
        let fits = self
            .project
            .audio
            .music
            .as_ref()
            .is_some_and(|m| m.splittable_at(t).is_some());
        if !fits {
            self.toast(
                "Move the playhead inside a music clip, away from its edges, to split it.".into(),
                cx,
            );
            return;
        }
        self.edit(cx, |p| {
            if let Some(m) = p.audio.music.as_mut() {
                m.split_at(t);
            }
        });
    }

    /// Current speed of a video segment or music clip.
    pub fn speed_of(&self, t: SpeedTarget) -> Option<f32> {
        match t {
            SpeedTarget::Segment(i) => self.project.segments.get(i).map(|s| s.speed),
            SpeedTarget::Music(i) => self
                .project
                .audio
                .music
                .as_ref()
                .and_then(|m| m.clips.get(i))
                .map(|c| c.speed),
        }
    }

    pub fn set_speed(&mut self, t: SpeedTarget, speed: f32, cx: &mut Context<Self>) {
        self.edit(cx, |p| match t {
            SpeedTarget::Segment(i) => {
                if let Some(s) = p.segments.get_mut(i) {
                    s.speed = speed;
                }
            }
            SpeedTarget::Music(i) => {
                if let Some(c) = p.audio.music.as_mut().and_then(|m| m.clips.get_mut(i)) {
                    c.speed = speed;
                }
            }
        });
    }

    /// Open the custom speed dialog for `t`, filled with its current speed.
    pub fn open_custom_speed(
        &mut self,
        t: SpeedTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let cur = self.speed_of(t).unwrap_or(1.0);
        self.speed_dialog = Some(SpeedDialog {
            target: t,
            error: None,
        });
        self.speed_input.update(cx, |s, cx| {
            s.set_value(format!("{cur}"), window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    /// Apply the typed speed, or say why it can't be used and keep the dialog open.
    pub fn apply_custom_speed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.speed_dialog.clone() else {
            return;
        };
        let typed = self.speed_input.read(cx).value().to_string();
        match crate::project::parse_speed(&typed) {
            Ok(v) => {
                self.close_custom_speed(window, cx);
                self.set_speed(d.target, v, cx);
            }
            Err(e) => {
                haptic::play(haptic::Haptic::Edge);
                self.speed_dialog = Some(SpeedDialog {
                    error: Some(e.to_string()),
                    ..d
                });
                cx.notify();
            }
        }
    }

    pub fn close_custom_speed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.speed_dialog = None;
        self.focus.focus(window, cx);
        cx.notify();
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
                    let limit = p.source.duration;
                    let b = &mut p.zoom.blocks[idx];
                    if left {
                        b.start = src.min(b.end - 0.3).max(0.0);
                    } else {
                        b.end = src.max(b.start + 0.3).min(limit.max(b.start + 0.3));
                    }
                });
            }
            TlDrag::ZoomCreate { idx, origin } => {
                let src = self.out_to_src(t.clamp(0.0, total));
                self.edit_continuing(cx, |p| {
                    let Some(b) = p.zoom.blocks.get_mut(idx) else {
                        return;
                    };
                    let limit = p.source.duration.max(origin + 0.3);
                    if (src - origin).abs() < 0.12 {
                        b.start = origin;
                        b.end = (origin + NEW_ZOOM_LEN).min(limit);
                    } else if src >= origin {
                        b.start = origin;
                        b.end = src.max(origin + 0.3).min(limit);
                    } else {
                        b.end = origin.min(limit);
                        b.start = src.min(b.end - 0.3).max(0.0);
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
            TlDrag::MusicMove { idx, grab } => {
                self.edit_continuing(cx, |p| {
                    if let Some(m) = p.audio.music.as_mut() {
                        m.move_to(idx, t - grab, total);
                    }
                });
            }
            TlDrag::MusicTrim { idx, left } => {
                self.edit_continuing(cx, |p| {
                    if let Some(m) = p.audio.music.as_mut() {
                        m.trim(idx, left, t, total);
                    }
                });
            }
            TlDrag::TrimSegment {
                idx,
                left,
                origin_x,
                pps,
                start,
                end,
            } => {
                let dur = self.project.source.duration;
                self.edit_continuing(cx, |p| {
                    let lo = if idx > 0 {
                        p.segments[idx - 1].end
                    } else {
                        0.0
                    };
                    let hi = p.segments.get(idx + 1).map(|s| s.start).unwrap_or(dur);
                    let Some(s) = p.segments.get_mut(idx) else {
                        return;
                    };
                    // Mouse travel in output seconds, scaled to source seconds by the speed.
                    let delta = ((f32::from(pos.x) - origin_x) / pps) as f64 * s.speed as f64;
                    if left {
                        s.start = (start + delta).clamp(lo, s.end - 0.1);
                    } else {
                        s.end = (end + delta).clamp(s.start + 0.1, hi);
                    }
                });
            }
        }
    }

    fn begin_tl(&mut self, d: TlDrag, cx: &mut Context<Self>) {
        if !matches!(d, TlDrag::Playhead) {
            self.snapshot_for_undo();
        }
        self.tl_hover = None;
        self.drag = Some(Drag::Timeline(d));
        cx.notify();
    }

    fn begin_trim(&mut self, idx: usize, left: bool, x: Pixels, cx: &mut Context<Self>) {
        let Some(s) = self.project.segments.get(idx) else {
            return;
        };
        let d = TlDrag::TrimSegment {
            idx,
            left,
            origin_x: f32::from(x),
            pps: self.tl_px_per_sec,
            start: s.start,
            end: s.end,
        };
        self.sel = Some(Sel::Segment(idx));
        self.begin_tl(d, cx);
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
            .relative()
            .size(px(32.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(R_CONTROL, Hover::Ink).selected(on, STACK_HOVER))
            .child(icon(name, 15.0, if on { TEXT } else { MUTED }))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
    }

    /// The deck's footer, under the tracks. Left: the transport and a rolling timecode, the
    /// things you reach for most. Centre: the timeline tools. Right: history and scale.
    fn deck_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let total = self.out_duration();
        let playing = self.playing.is_some();
        let tl_tool = self.tl_tool;
        // Play is the one ink disc on the deck.
        let play = div()
            .id("tl-play")
            .relative()
            .size(px(38.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(c(SIGNAL))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(R_CONTROL, Hover::Wash(c(ON_ACCENT))))
            .child(motion::swap_in(
                SharedString::from(if playing { "tl-pause-g" } else { "tl-play-g" }),
                icon(
                    if playing { "pause-fill" } else { "play-fill" },
                    15.0,
                    ON_ACCENT,
                ),
            ))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Play / Pause  space").build(window, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx)));
        let transport = h_flex()
            .gap(px(2.))
            .items_center()
            .child(
                self.tl_tool_btn("tl-prev", "skip-back-fill", false, "Start")
                    .on_click(cx.listener(|this, _, _, cx| this.seek(0.0, cx))),
            )
            .child(play)
            .child(
                self.tl_tool_btn("tl-next", "skip-forward-fill", false, "End")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let end = this.out_duration();
                        this.seek(end, cx)
                    })),
            );
        // Timecode: the playhead in rolling digits on the left of the transport, the length on
        // its right, so the deck's middle reads "where · play · how long".
        let timecode = h_flex()
            .w(px(92.))
            .justify_end()
            .items_baseline()
            .font_family(MONO)
            .child(
                div()
                    .text_size(px(T_TITLE - 1.))
                    .text_color(c(TEXT))
                    // Minutes and seconds roll over like a clock face; tenths just change. They
                    // tick ~30 times a second while playing, faster than a roll can finish, so
                    // rolling them restarted every frame and the readout shimmered.
                    .child({
                        let (whole, tenths) = split_timecode(self.playhead);
                        h_flex()
                            .child(motion::roll_text(&self.labels.timecode, "timecode", whole))
                            .child(div().text_color(c(MUTED)).child(tenths))
                    }),
            );
        let length = div()
            .w(px(92.))
            .font_family(MONO)
            .text_size(px(T_SMALL))
            .text_color(c(FAINT))
            .child(fmt_time(total));
        // Select and Cut share a trough with a sliding segment; adding things sits beside it.
        let mode_btn = |id: &'static str, name: &'static str, on: bool, tip: &'static str| {
            div()
                .id(id)
                .h(px(26.))
                .w(px(36.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, _| {
                    haptic::play(haptic::Haptic::Tick)
                })
                .child(icon(name, 14.0, if on { TEXT } else { FAINT }))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                })
        };
        let tools = h_flex()
            .gap(px(6.))
            .items_center()
            .child(
                h_flex()
                    .relative()
                    .p(px(3.))
                    .gap(px(2.))
                    .rounded(px(R_CONTROL + 1.))
                    .sunken()
                    .child(segment_pill(
                        usize::from(tl_tool == TlTool::Cut),
                        2,
                        3.,
                        2.,
                        R_CONTROL - 2.,
                    ))
                    .child(
                        mode_btn(
                            "tl-select",
                            "cursor-fill",
                            tl_tool == TlTool::Select,
                            "Select",
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tl_tool = TlTool::Select;
                            cx.notify();
                        })),
                    )
                    .child(
                        mode_btn("tl-cut", "scissors-fill", tl_tool == TlTool::Cut, "Cut (C)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.tl_tool = TlTool::Cut;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                self.tl_tool_btn("tl-text", "text-aa-fill", false, "Add text")
                    .on_click(cx.listener(|this, _, window, cx| this.add_text_clip(window, cx))),
            )
            // Camera layers only exist for recordings with a camera track. Its own key, apart
            // from the tools: it adds a layer, it doesn't change what the pointer does.
            .when(self.project.source.has_camera, |d| {
                d.child(groove()).child(
                    h_flex()
                        .id("tl-camera-layer")
                        .relative()
                        .h(px(30.))
                        .pl(px(10.))
                        .pr(px(13.))
                        .gap(px(7.))
                        .items_center()
                        .rounded_full()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                        .child(veil(R_CONTROL, Hover::Raise))
                        .child(div().size(px(7.)).rounded_full().bg(raw(CLIP_CAMERA)))
                        .child(
                            div()
                                .text_size(px(T_SMALL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(TEXT))
                                .child("Camera"),
                        )
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(
                                "Add a camera layer at the playhead: its own layout and look",
                            )
                            .build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.add_camera_clip(cx))),
                )
            });
        let still_length = (!self.is_video() && self.project.mode == Mode::Motion).then(|| {
            let secs = self.project.source.duration.round() as u32;
            let next = match secs {
                0..=3 => 5.0,
                4..=5 => 8.0,
                6..=8 => 10.0,
                _ => 3.0,
            };
            div()
                .id("still-length")
                .relative()
                .h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                .child(veil(R_CONTROL, Hover::Raise))
                .child(icon("clock-fill", 14.0, MUTED))
                .child(
                    div()
                        .text_size(px(T_SMALL))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(TEXT))
                        .child(motion::roll_text(
                            &self.labels.still_length,
                            "still-length-label",
                            format!("{secs}s"),
                        )),
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("Motion length").build(window, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit(cx, |p| p.set_still_length(next));
                    this.playhead = this.playhead.min(this.out_duration());
                    this.tl_fit_pending = true;
                }))
        });
        let scale = h_flex()
            .gap(px(2.))
            .items_center()
            .child(
                self.tl_tool_btn("tl-undo", "arrow-u-up-left-fill", false, "Undo")
                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
            .child(
                self.tl_tool_btn("tl-redo", "arrow-u-up-right-fill", false, "Redo")
                    .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
            )
            .child(groove())
            .children(still_length)
            .child(
                div()
                    .id("tl-zoom-slider")
                    .relative()
                    .ml(px(8.))
                    .w(px(150.))
                    .child(self.track(bkey("tl-zoom", 0)))
                    .child(slider_body(
                        self.tl_zoom_frac(),
                        matches!(self.drag, Some(Drag::TlZoom)),
                        "Scale".into(),
                        self.tl_zoom_label().into(),
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            this.drag = Some(Drag::TlZoom);
                            this.drag_tl_zoom(e.position, cx);
                        }),
                    ),
            );
        // Three zones: what the pointer does on the left, the transport dead centre, history
        // and scale on the right.
        h_flex()
            .h(px(56.))
            .w_full()
            .px(px(4.))
            .items_center()
            .child(
                h_flex()
                    .flex_1()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        self.tl_tool_btn(
                            "tl-fold",
                            if self.deck_collapsed {
                                "deck-show-fill"
                            } else {
                                "deck-hide-fill"
                            },
                            false,
                            if self.deck_collapsed {
                                "Show tracks"
                            } else {
                                "Hide tracks"
                            },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.deck_collapsed = !this.deck_collapsed;
                            cx.notify();
                        })),
                    )
                    .child(tools),
            )
            .child(
                h_flex()
                    .gap(px(14.))
                    .items_center()
                    .child(timecode)
                    .child(transport)
                    .child(length),
            )
            .child(h_flex().flex_1().justify_end().child(scale))
    }

    /// The deck sits straight on the frame: the transport row, then the tracks on an inset of
    /// their own, the same stage colour as the canvas above.
    pub fn timeline(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tray = div()
            .mb(px(2.))
            .rounded(px(R_PLATE))
            .staged()
            .overflow_hidden()
            .child(TimelineTracks(cx.weak_entity()));
        v_flex()
            .relative()
            .w_full()
            .flex_none()
            .child(self.deck_footer(cx))
            .child(reveal("deck-tray", !self.deck_collapsed, tray))
    }

    fn timeline_tracks(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let total = self.out_duration();
        let pps = self.tl_px_per_sec;
        let lookup = self.project.out_time_lookup();
        let src_to_out = |t| lookup(t).unwrap_or(t);
        // The viewport is an upper bound even on the first layout or during a resize.
        let width = f32::from(window.viewport_size().width);
        let visible = |x: f32, w: f32| x < width + 24.0 && x + w.max(10.) > -24.0;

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
        // Include half a label on either side.
        let tick_range = visible_samples(
            self.x_of(0.0) + 20.,
            step as f32 * pps,
            n_ticks,
            width + 40.,
        );
        let ticks = tick_range.map(|i| {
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
                .child(
                    div()
                        .text_size(px(T_SMALL))
                        .text_color(c(FAINT))
                        .child(label),
                )
                .child(div().w(px(1.)).h(px(3.)).bg(c(0x4a4a4a)))
        });

        // Zoom blocks.
        let blocks = self
            .project
            .zoom
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let (s, e) = (src_to_out(b.start), src_to_out(b.end));
                if e <= s || !visible(self.x_of(s), (e - s) as f32 * pps) {
                    return None;
                }
                Some(self.clip_el(
                    ("zoom", i),
                    self.x_of(s),
                    (e - s) as f32 * pps,
                    clip_sweep(SWEEP_ZOOM),
                    Some("magnifying-glass-plus-fill"),
                    Some(match b.to {
                        Some(k) => format!("{:.1}x → {:.1}x", b.scale, k.scale),
                        None => format!("{:.1}x", b.scale),
                    }),
                    matches!(self.sel, Some(Sel::Zoom(x)) if x == i),
                    cx,
                    move |this, grab, cx| {
                        this.sel = Some(Sel::Zoom(i));
                        this.panel = Panel::Zoom;
                        this.drawer_open = true;
                        this.begin_tl(TlDrag::ZoomMove { idx: i, grab }, cx);
                    },
                    move |this, left, cx| {
                        this.sel = Some(Sel::Zoom(i));
                        this.panel = Panel::Zoom;
                        this.drawer_open = true;
                        this.begin_tl(TlDrag::ZoomResize { idx: i, left }, cx);
                    },
                    Some((Sel::Zoom(i), Popup::Zoom(i))),
                    None,
                ))
            })
            .collect::<Vec<_>>();
        // Keyframe diamonds on effects that travel; click one to edit that keyframe.
        let keys = self
            .project
            .zoom
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| b.to.is_some())
            .flat_map(|(i, b)| {
                [KeyframeSide::Start, KeyframeSide::End].map(|side| {
                    let x = self.x_of(src_to_out(crate::timeline::keyframe_time(b, side)));
                    if !visible(x, 0.) {
                        return None;
                    }
                    let on = matches!(self.sel, Some(Sel::Zoom(x)) if x == i)
                        && self.keyframe_side(i) == side;
                    let size = if on { 11.0 } else { 9.0 };
                    Some(
                        div()
                            .id(("zoom-key", i * 2 + side as usize))
                            .absolute()
                            .left(px(x - 7.))
                            .bottom(px(5.))
                            .size(px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon(
                                "keyframe-fill",
                                size,
                                if on { 0xffffff } else { 0xfff3d6 },
                            ))
                            .opacity(if on { 1.0 } else { 0.75 })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    // A keyframe is not a grab handle for moving the block.
                                    cx.stop_propagation();
                                    haptic::tap();
                                    this.sel = Some(Sel::Zoom(i));
                                    this.panel = Panel::Zoom;
                                    this.drawer_open = true;
                                    this.pick_keyframe(i, side, cx);
                                }),
                            ),
                    )
                })
            })
            .flatten()
            .collect::<Vec<_>>();
        // Text clips.
        let texts = self
            .project
            .annotations
            .iter()
            .filter_map(|a| {
                let (s, e) = a.time?;
                visible(self.x_of(s), (e - s) as f32 * pps).then_some((a, s, e))
            })
            .map(|(a, s, e)| {
                let id = a.id;
                let label = match &a.kind {
                    AnnotationKind::Text { text, .. } => format!("{:.1}s  {}", e - s, text),
                    _ => String::new(),
                };
                self.clip_el(
                    ("text", id as usize),
                    self.x_of(s),
                    (e - s) as f32 * pps,
                    clip_fill(CLIP_TEXT),
                    Some("text-aa-fill"),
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
                    None,
                    None,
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
            .filter(|(_, cl)| visible(self.x_of(cl.start), (cl.end - cl.start) as f32 * pps))
            .map(|(i, cl)| {
                self.clip_el(
                    ("clip", i),
                    self.x_of(cl.start),
                    (cl.end - cl.start) as f32 * pps,
                    clip_fill(CLIP_CAMERA),
                    Some("camera-layer"),
                    Some(match cl.look {
                        Some(_) => format!("{}  ·  own look", layout_name(cl.layout)),
                        None => layout_name(cl.layout).to_string(),
                    }),
                    matches!(self.sel, Some(Sel::CamClip(x)) if x == i),
                    cx,
                    move |this, grab, cx| {
                        this.sel = Some(Sel::CamClip(i));
                        this.panel = Panel::Camera;
                        this.drawer_open = true;
                        this.begin_tl(TlDrag::ClipMove { idx: i, grab }, cx);
                    },
                    move |this, left, cx| {
                        this.sel = Some(Sel::CamClip(i));
                        this.begin_tl(TlDrag::ClipResize { idx: i, left }, cx);
                    },
                    Some((Sel::CamClip(i), Popup::CameraLayer(i))),
                    None,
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
            acc += len;
            if !visible(x, w) {
                continue;
            }
            let still = !self.is_video();
            // Recordings with sound show their waveform; silent ones stay a plain bar.
            let wave = self.audio_peaks.clone().filter(|_| !still).map(|peaks| {
                let start = s.start;
                let span = s.end - s.start;
                waveform(w, BAR_H, BAR_H - 14., ca(0xffffff40), move |k, n| {
                    let a = start + span * (k as f64 / n as f64);
                    let b = start + span * ((k + 1) as f64 / n as f64);
                    peaks.level(a, b)
                })
            });
            seg_els.push(
                div()
                    .id(("segment", i))
                    .absolute()
                    .left(px(x))
                    .top_0()
                    .w(px(w))
                    .h_full()
                    .rounded(px(CLIP_R))
                    .overflow_hidden()
                    .border_1()
                    .border_color(if sel { raw(0xffffff) } else { ca(0xffffff1f) })
                    .bg(clip_sweep(SWEEP_VIDEO))
                    .child(clip_texture(sel))
                    .children(wave)
                    .when(still, |d| {
                        d.child(
                            h_flex()
                                .absolute()
                                .size_full()
                                .px(px(12.))
                                .items_center()
                                .justify_end()
                                .gap(px(10.))
                                .text_size(px(T_SMALL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(0xffffff))
                                .child(format!("{:.1}s", len))
                                .child(format!("{}x", s.speed)),
                        )
                    })
                    .shadow(style::lift())
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(veil(CLIP_R, Hover::Wash(raw(0xffffff))))
                    .when(!still, |d| {
                        d.child(
                            h_flex()
                                .absolute()
                                .size_full()
                                .items_center()
                                .justify_center()
                                .gap(px(6.))
                                .text_size(px(T_SMALL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(0xffffff))
                                .child(icon("video-camera-fill", 14.0, 0xffffff))
                                .child(format!("{:.1}s", len))
                                .child(icon("gauge-fill", 14.0, 0xffffff))
                                .child(format!("{}x", s.speed)),
                        )
                    })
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
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    // Keep the body's seek/playhead drag from replacing the trim.
                                    cx.stop_propagation();
                                    haptic::tap();
                                    this.begin_trim(i, true, e.position.x, cx);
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
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    haptic::tap();
                                    this.begin_trim(i, false, e.position.x, cx);
                                }),
                            ),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            // Cut-tool clicks are taken by the tracks' capture handler.
                            this.sel = Some(Sel::Segment(i));
                            if let Some(t) = this.t_of_x(e.position.x) {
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
        }

        // Music clips, on their own track under the video.
        let music = self.project.audio.music.as_ref();
        let music_on = music.is_some_and(|m| m.level.on);
        let music_peaks = music.and_then(|m| {
            let (file, peaks) = self.music_peaks.as_ref()?;
            let secs = self.music_secs()?;
            (*file == m.file && secs > 0.0).then(|| (peaks.clone(), m.playback_range(secs)))
        });
        let music_els = music
            .map(|m| m.audible(total))
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .filter(|(_, mc)| visible(self.x_of(mc.start), mc.len() as f32 * pps))
            .map(|(i, mc)| {
                let w = (mc.len() as f32 * pps).max(10.0);
                // The file's envelope under the clip, wrapping where the music loops.
                let wave = music_peaks.clone().map(|(peaks, range)| {
                    waveform(w, ROW_H - 4., ROW_H - 14., ca(0xffffff38), move |k, n| {
                        let per_bar = mc.file_len() / n as f64;
                        let a = range.file_pos(mc.offset + per_bar * k as f64);
                        peaks.level(a, a + per_bar)
                    })
                });
                let label = if (mc.speed - 1.0).abs() < 0.005 {
                    format!("{:.1}s", mc.len())
                } else {
                    format!("{:.1}s  ·  {}x", mc.len(), mc.speed)
                };
                self.clip_el(
                    ("music", i),
                    self.x_of(mc.start),
                    w,
                    clip_fill(CLIP_MUSIC),
                    Some("music"),
                    Some(label),
                    matches!(self.sel, Some(Sel::Music(x)) if x == i),
                    cx,
                    move |this, grab, cx| {
                        this.sel = Some(Sel::Music(i));
                        this.begin_tl(TlDrag::MusicMove { idx: i, grab }, cx);
                    },
                    move |this, left, cx| {
                        this.sel = Some(Sel::Music(i));
                        this.begin_tl(TlDrag::MusicTrim { idx: i, left }, cx);
                    },
                    Some((Sel::Music(i), Popup::Music(i))),
                    wave,
                )
            })
            .collect::<Vec<_>>();
        let has_music = music.is_some();

        // Preview of the zoom block a click would add, shown while hovering empty effects track.
        let ghost = self
            .tl_hover
            .filter(|_| self.tl_tool == TlTool::Select && self.drag.is_none())
            .and_then(|t| {
                let src = self.out_to_src(t);
                let end = src_to_out((src + NEW_ZOOM_LEN).min(self.project.source.duration));
                let overlaps = self
                    .project
                    .zoom
                    .blocks
                    .iter()
                    .any(|b| src_to_out(b.start) < end && src_to_out(b.end) > t);
                (end - t > 0.3 && !overlaps).then(|| {
                    let w = (end - t) as f32 * pps;
                    // What a click here adds: a block that zooms, pans and tilts.
                    let glyphs = ["effect-zoom-fill", "effect-move-fill", "effect-tilt-fill"];
                    div()
                        .absolute()
                        .left(px(self.x_of(t)))
                        .top(px(2.))
                        .bottom(px(2.))
                        .w(px(w))
                        .rounded(px(10.))
                        .opacity(0.9)
                        .bg(clip_sweep(SWEEP_ZOOM))
                        .shadow(style::lift())
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(18.))
                        .when(w >= 96.0, |d| {
                            d.children(glyphs.map(|g| icon(g, 16.0, 0xffffff)))
                        })
                })
            });

        let has_texts = self.project.annotations.iter().any(|a| a.time.is_some());
        let has_clips = !self.project.camera.clips.is_empty();
        // Caption lines as chips; the one under the playhead lights up. Click one to jump to it.
        let caption_lines = self
            .project
            .captions
            .transcript
            .as_ref()
            .map(|_| self.snapshot().text.captions.as_slice())
            .unwrap_or_default();
        let has_captions = !caption_lines.is_empty();
        let playhead = self.playhead;
        let caption_chips: Vec<_> = caption_lines
            .iter()
            .enumerate()
            .filter(|(_, l)| visible(self.x_of(l.start), (l.end - l.start) as f32 * pps))
            .map(|(i, l)| {
                let x = self.x_of(l.start);
                let w = (self.x_of(l.end) - x - 3.0).max(6.0);
                let on = playhead >= l.start && playhead < l.end;
                let start = l.start;
                let text = l
                    .words
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                div()
                    .id(("caption-chip", i))
                    .absolute()
                    .left(px(x))
                    .w(px(w))
                    .top(px(3.))
                    .bottom(px(3.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if on {
                        ca((SIGNAL << 8) | 0x26)
                    } else {
                        ca(0xffffff0d)
                    })
                    .border_1()
                    .border_color(if on {
                        ca((SIGNAL << 8) | 0x90)
                    } else {
                        ca(0xffffff10)
                    })
                    .when(!on, |d| {
                        d.hover(|s| s.bg(ca(0xffffff1f)).border_color(ca(0xffffff30)))
                    })
                    .child(
                        div()
                            .text_size(px(T_SMALL))
                            .whitespace_nowrap()
                            .text_color(c(if on { TEXT } else { MUTED }))
                            .child(text),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            haptic::tap();
                            this.seek(start, cx);
                        }),
                    )
            })
            .collect();
        // Row labels only earn their space once there's more than one kind of row.
        let gutter = if has_texts || has_clips || has_music {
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
                        .text_size(px(T_MICRO))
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
        let cut_x = self
            .cut_hover
            .filter(|_| self.tl_tool == TlTool::Cut && self.drag.is_none())
            .map(|t| self.x_of(t));
        let tracks = v_flex()
            .id("tl-tracks")
            .relative()
            .w_full()
            .pr(px(10.))
            .pt(px(4.))
            .pb(px(14.))
            .gap(px(8.))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered && this.cut_hover.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let t = (this.tl_tool == TlTool::Cut && this.drag.is_none())
                    .then(|| this.cut_target(e.position))
                    .flatten();
                if this.cut_hover != t {
                    this.cut_hover = t;
                    cx.notify();
                }
            }))
            // Cut tool: a click anywhere below the ruler splits the video there, before any
            // track item underneath gets to start a move, resize or new effect.
            .capture_any_mouse_down(cx.listener(|this, e: &MouseDownEvent, _, cx| {
                if e.button != MouseButton::Left || this.tl_tool != TlTool::Cut {
                    return;
                }
                let Some(t) = this.cut_target(e.position) else {
                    return;
                };
                cx.stop_propagation();
                haptic::tap();
                // On the music track the cut splits the music; anywhere else, the video.
                let on_music = this
                    .bounds_of(bkey("tl-music", 0))
                    .is_some_and(|b| b.contains(&e.position));
                if on_music {
                    let splits = this
                        .project
                        .audio
                        .music
                        .as_ref()
                        .is_some_and(|m| m.splittable_at(t).is_some());
                    if splits {
                        this.edit(cx, |p| {
                            if let Some(m) = p.audio.music.as_mut() {
                                m.split_at(t);
                            }
                        });
                    }
                } else {
                    let src = this.out_to_src(t);
                    this.edit(cx, |p| {
                        p.split_at(src);
                    });
                }
                cx.notify();
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let d = e.delta.pixel_delta(px(16.));
                let max = this.max_scroll();
                this.tl_scroll = (this.tl_scroll - f32::from(d.x) - f32::from(d.y)).clamp(0.0, max);
                cx.notify();
            }))
            .child(row(
                "",
                div()
                    .relative()
                    .size_full()
                    .children(ticks)
                    .into_any_element(),
                RULER_H,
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
                    "Camera",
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
                    .when(
                        ghost.is_none() && self.project.zoom.blocks.is_empty(),
                        |d| {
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
                                    .text_size(px(T_SMALL))
                                    .text_color(c(FAINT))
                                    .child("Click or drag to add motion effects"),
                            )
                        },
                    )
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
                                // Resizing or moving a block passes over this surface too.
                                let t = this
                                    .drag
                                    .is_none()
                                    .then(|| this.t_of_x(e.position.x))
                                    .flatten();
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
                                        if let Some(i) = this.add_zoom_block(t, cx) {
                                            this.begin_tl(
                                                TlDrag::ZoomCreate { idx: i, origin: t },
                                                cx,
                                            );
                                        }
                                    }
                                }),
                            ),
                    )
                    .children(ghost)
                    .children(blocks)
                    .children(keys)
                    .into_any_element(),
                BAR_H,
            ))
            .when(has_captions, |d| {
                d.child(row(
                    "Captions",
                    div()
                        .relative()
                        .size_full()
                        .children(caption_chips)
                        .into_any_element(),
                    28.0,
                ))
            })
            .child(row(
                "",
                div()
                    .relative()
                    .size_full()
                    .children(seg_els)
                    .into_any_element(),
                BAR_H,
            ))
            .when(has_music, |d| {
                d.child(row(
                    "Music",
                    div()
                        .relative()
                        .size_full()
                        // A muted track stays editable but reads as off.
                        .when(!music_on, |d| d.opacity(0.45))
                        .child(self.track(bkey("tl-music", 0)))
                        .children(music_els)
                        .into_any_element(),
                    ROW_H,
                ))
            })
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
                            .h(px(RULER_H + 4.0))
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
                            .left(px(ph_x - 1.0))
                            .top(px(4.))
                            .bottom(px(14.))
                            .w(px(2.))
                            .bg(c(SIGNAL))
                            // The head: an ink tab riding the ruler, cut with a stage-coloured
                            // notch so it reads as a marker, not a dot.
                            .child(
                                div()
                                    .absolute()
                                    .top(px(0.))
                                    .left(px(-5.))
                                    .w(px(12.))
                                    .h(px(18.))
                                    .rounded(px(4.))
                                    .bg(c(SIGNAL))
                                    .flex()
                                    .justify_center()
                                    .pt(px(5.))
                                    .child(
                                        div()
                                            .w(px(2.))
                                            .h(px(7.))
                                            .rounded_full()
                                            .bg(c(STAGE)),
                                    ),
                            ),
                    )
                    .children(cut_x.map(|x| {
                        // Where a Cut click would split: red line + head like the playhead,
                        // with a scissors badge riding on the video bar.
                        div()
                            .absolute()
                            .left(px(x - 1.0))
                            .top(px(4.))
                            .bottom(px(14.))
                            .w(px(2.))
                            .bg(c(DANGER))
                            .child(
                                div()
                                    .absolute()
                                    .top(px(4.))
                                    .left(px(-6.))
                                    .w(px(14.))
                                    .h(px(18.))
                                    .rounded(px(5.))
                                    .raised_on(DANGER),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .bottom(px(BAR_H / 2.0 - 13.0))
                                    .left(px(-12.))
                                    .size(px(26.))
                                    // White scissors over a black outline layer: a sticker-style cursor.
                                    .child(div().absolute().inset_0().child(icon(
                                        "scissors-cut-outline",
                                        26.0,
                                        0x000000,
                                    )))
                                    .child(div().absolute().inset_0().child(icon(
                                        "scissors-cut",
                                        26.0,
                                        0xffffff,
                                    ))),
                            )
                    })),
            );

        tracks
    }

    #[allow(clippy::too_many_arguments)]
    fn clip_el(
        &self,
        id: (&'static str, usize),
        x: f32,
        w: f32,
        fill: gpui_kit::Background,
        glyph: Option<&'static str>,
        label: Option<String>,
        selected: bool,
        cx: &mut Context<Self>,
        on_body: impl Fn(&mut Self, f64, &mut Context<Self>) + 'static,
        on_edge: impl Fn(&mut Self, bool, &mut Context<Self>) + Clone + 'static,
        on_menu: Option<(Sel, Popup)>,
        // Drawn over the clip's colour, under its label (a waveform, say).
        backdrop: Option<AnyElement>,
    ) -> AnyElement {
        let on_edge_r = on_edge.clone();
        div()
            .id(id)
            .absolute()
            .left(px(x))
            .top(px(2.))
            .w(px(w.max(10.)))
            .bottom(px(2.))
            .rounded(px(CLIP_R))
            .overflow_hidden()
            .border_1()
            .border_color(if selected {
                raw(0xffffff)
            } else {
                ca(0xffffff1f)
            })
            .bg(fill)
            .shadow(style::lift())
            .cursor_grab()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(clip_texture(selected))
            .children(backdrop)
            .child(veil(CLIP_R, Hover::Wash(raw(0xffffff))))
            .child(
                h_flex()
                    .absolute()
                    .size_full()
                    .px(px(14.))
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(T_SMALL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(0xffffff))
                    .children(glyph.map(|g| icon(g, 14.0, 0xffffff)))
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
                        cx.listener(move |this, _, _, cx| {
                            // Keep the body's move drag from replacing the resize.
                            cx.stop_propagation();
                            haptic::tap();
                            on_edge(this, true, cx)
                        }),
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
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            haptic::tap();
                            on_edge_r(this, false, cx)
                        }),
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
            .when_some(on_menu, |d, (sel, menu)| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.sel = Some(sel);
                        this.menu = Some(menu);
                        this.menu_pos = e.position;
                        cx.notify();
                    }),
                )
            })
            .into_any_element()
    }

    /// Start time (output seconds) of the clip drawn at `x`; used to compute the grab offset.
    fn clip_start_for(&self, _mouse_x: Pixels, clip_x: f32, _w: f32) -> f64 {
        ((clip_x + self.tl_scroll) / self.tl_px_per_sec) as f64
    }

    pub fn add_zoom_block(&mut self, t: f64, cx: &mut Context<Self>) -> Option<usize> {
        self.project.ensure_still_timeline();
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
            self.drawer_open = true;
            cx.notify();
            return None;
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
                    ..ZoomBlock::default()
                });
                p.zoom.blocks.sort_by(|a, b| a.start.total_cmp(&b.start));
            }
        });
        if let Some(i) = self.project.zoom.blocks.iter().position(|b| b.start == src) {
            self.sel = Some(Sel::Zoom(i));
            self.panel = Panel::Zoom;
            self.drawer_open = true;
            return Some(i);
        }
        None
    }

    /// Copy a zoom block's look (scale and focus) for "Paste effects".
    pub fn copy_zoom(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(b) = self.project.zoom.blocks.get(i).copied() {
            self.zoom_clipboard = Some(b);
            self.toast_ok("Zoom effect copied".into(), cx);
        }
    }

    /// Apply the copied scale, focus and end keyframe to block `i`, keeping its timing.
    pub fn paste_zoom(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(src) = self.zoom_clipboard else {
            return;
        };
        self.edit(cx, |p| {
            if let Some(b) = p.zoom.blocks.get_mut(i) {
                b.scale = src.scale;
                b.focus = src.focus;
                b.to = src.to;
            }
        });
    }

    /// Rebuild the zoom blocks from the recorded clicks, replacing any hand edits.
    pub fn restore_click_zooms(&mut self, cx: &mut Context<Self>) {
        let Some(blocks) = self.click_zooms() else {
            self.toast(
                "This recording has no cursor data, so there are no click zooms to restore. Your current zooms are unchanged."
                    .into(),
                cx,
            );
            return;
        };
        self.sel = None;
        self.edit(cx, |p| {
            p.zoom.blocks = blocks;
            if p.zoom.mode == ZoomMode::None {
                p.zoom.mode = ZoomMode::Manual;
            }
        });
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
                variant: 0,
                look: None,
            })
        });
        let idx = self.project.camera.clips.len() - 1;
        self.sel = Some(Sel::CamClip(idx));
        self.panel = Panel::Camera;
        self.drawer_open = true;
    }

    /// Copy camera layer `i`, layout and look included, to start right where it ends. The
    /// copy is clipped to the video's end; there must be at least half a second of room.
    pub fn duplicate_camera_clip(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(c) = self.project.camera.clips.get(i).copied() else {
            return;
        };
        let total = self.out_duration();
        let len = c.end - c.start;
        let (start, end) = (c.end, (c.end + len).min(total));
        if end - start < 0.5 {
            self.toast(
                "No room after this layer for a copy. Shorten it or move it earlier first.".into(),
                cx,
            );
            return;
        }
        self.edit(cx, |p| {
            p.camera.clips.push(CameraClip { start, end, ..c });
        });
        self.sel = Some(Sel::CamClip(self.project.camera.clips.len() - 1));
    }
}

/// White pill shown inside a clip's trim edge.
/// Trim handle: two short ridges, like the grip on a fader.
fn trim_grip() -> Div {
    h_flex()
        .h(relative(0.42))
        .gap(px(2.))
        .child(
            div()
                .w(px(1.5))
                .h_full()
                .rounded_full()
                .bg(raw(0xffffff).opacity(0.85)),
        )
        .child(
            div()
                .w(px(1.5))
                .h_full()
                .rounded_full()
                .bg(raw(0xffffff).opacity(0.55)),
        )
}

/// Finish laid over a clip's colour: none at rest, so gels stay flat. A selected clip is
/// washed a little brighter, on top of its white outline.
fn clip_texture(selected: bool) -> Div {
    div()
        .absolute()
        .size_full()
        .when(selected, |d| d.bg(raw(0xffffff).opacity(0.10)))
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

/// A groove between groups of keys: a dark cut with a catch-light beside it.
/// A pause between groups of toolbar keys: space, not a rule.
fn groove() -> Div {
    div().w(px(14.))
}
