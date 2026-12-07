//! Right-hand inspector panels.

use super::editor::*;
use super::params::Param;
use super::*;
use crate::app;
use crate::project::*;
use crate::project::{Fill, Mode};
use crate::render::wallpaper::GRADIENTS;
use crate::resources::{SHADOW_COUNT, WALLPAPER_COUNT};
use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorTarget {
    Fill,
    GradFrom,
    GradTo,
    Border,
    CamBorder,
    CamFill,
    CamGradFrom,
    CamGradTo,
    Annotation,
    CaptionFill,
    CaptionStroke,
    CaptionBg,
    CaptionActive,
}

impl Editor {
    pub fn inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let body: AnyElement = match self.panel {
            Panel::Zoom => self.zoom_panel(cx).into_any_element(),
            Panel::Background => self.background_panel(cx).into_any_element(),
            Panel::Window => self.window_panel(cx).into_any_element(),
            Panel::Cursor => self.cursor_panel(cx).into_any_element(),
            Panel::Camera => self.camera_panel(cx).into_any_element(),
            Panel::Sound => self.sound_panel(cx).into_any_element(),
            Panel::Captions => self.captions_panel(cx).into_any_element(),
            Panel::Keys => self.keys_panel(cx).into_any_element(),
            Panel::Pair => self.pair_panel(cx).into_any_element(),
            Panel::Layout => self.layout_panel(cx).into_any_element(),
        };
        v_flex().gap(px(18.)).child(body).into_any_element()
    }

    // ------------------------------------------------------------ zoom

    fn zoom_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Auto zoom follows the recorded pointer: screenshots and uploaded videos have none.
        let can_auto =
            self.has_pointer && self.project.source.kind == crate::project::SourceKind::Recording;
        // Older screenshot projects were saved with Auto; they behave as Manual.
        let mode = match self.project.zoom.mode {
            ZoomMode::Auto if !can_auto => ZoomMode::Manual,
            m => m,
        };
        let motion = self.project.mode == Mode::Motion;
        let effect = self.effect_sel();
        let (px_, py_) = {
            let (cw, ch) = (
                self.project.source.width.min(1920) as f32 * 1.2,
                self.project.source.height.min(1080) as f32 * 1.2,
            );
            // The dot marks the part of the frame in view, so it runs opposite to the pan
            // offset: shifting the frame left brings its right side into view.
            (
                (0.5 - self.param_value(Param::PosX) / cw).clamp(0.0, 1.0),
                (0.5 - self.param_value(Param::PosY) / ch).clamp(0.0, 1.0),
            )
        };
        // A selected zoom effect: its zoom point picker is the preview at the top of the panel.
        let picked = match self.sel {
            Some(Sel::Zoom(i)) if mode != ZoomMode::None && motion => {
                self.project.zoom.blocks.get(i).copied().map(|b| (i, b))
            }
            _ => None,
        };
        let thumb = match &self.frame {
            Some(f) => img(f.clone())
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div().into_any_element(),
        };
        // With an effect selected, Auto/Manual belongs to the keyframe being edited.
        let effect_mode = effect.and_then(|i| {
            let side = self.keyframe_side(i);
            let k = self.project.zoom.blocks.get(i)?.keyframe(side);
            Some((i, k.focus.is_none()))
        });
        let body = v_flex()
            .gap_3()
            .when_some(effect_mode, |d, (i, auto)| {
                d.child(self.segmented_gated(
                    "zoom-keyframe-mode",
                    [("Auto", auto), ("Manual", !auto)],
                    [!can_auto, false],
                    cx,
                    move |this, k, cx| this.set_keyframe_auto(i, k == 0, cx),
                ))
            })
            .when(motion && effect_mode.is_none(), |d| {
                d.child(self.segmented_gated(
                    "zoom-mode",
                    [
                        ("Auto", mode == ZoomMode::Auto),
                        ("Manual", mode == ZoomMode::Manual),
                        ("None", mode == ZoomMode::None),
                    ],
                    [!can_auto, false, false],
                    cx,
                    |this, i, cx| {
                        let m = [ZoomMode::Auto, ZoomMode::Manual, ZoomMode::None][i];
                        this.set_zoom_mode(m, cx);
                    },
                ))
            })
            .map(|d| match picked {
                Some((i, b)) => d.child(self.zoom_focus_picker(i, b, cx).into_any_element()),
                None => d.child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(110.))
                        .rounded(px(10.))
                        .overflow_hidden()
                        .sunken()
                        .child(thumb)
                        .child(
                            div()
                                .absolute()
                                .left(relative(px_))
                                .top(relative(py_))
                                .ml(px(-9.))
                                .mt(px(-9.))
                                .size(px(18.))
                                .rounded_full()
                                .raised()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(div().size(px(6.)).rounded_full().bg(c(SIGNAL))),
                        ),
                ),
            })
            .child(self.slider(
                if mode == ZoomMode::Auto && motion && effect.is_none() {
                    Param::AutoZoomScale
                } else {
                    Param::ZoomScale
                },
                cx,
            ));
        let position = v_flex()
            .gap_2()
            .child(self.pos_grid(PosTarget::ZoomPosition, (px_, py_), false, cx))
            .child(self.slider(Param::PosX, cx))
            .child(self.slider(Param::PosY, cx));
        let rotation = v_flex()
            .gap_2()
            .child(self.slider(Param::RotX, cx))
            .child(self.slider(Param::RotY, cx))
            .child(self.slider(Param::RotZ, cx));
        let selected = match self.sel {
            Some(Sel::Zoom(i)) if mode != ZoomMode::None && motion => {
                self.project.zoom.blocks.get(i).copied().map(|b| (i, b))
            }
            _ => None,
        };
        let keyframes = selected.map(|(i, b)| self.keyframes(i, b, cx));
        let macbook = matches!(
            self.project.appearance.device,
            Some(Device::MacBookPro14M4(_))
        );
        let fold = selected
            .filter(|_| {
                matches!(self.project.appearance.device, Some(Device::IPhoneDuo(_))) || macbook
            })
            .map(|(i, b)| {
                let side = self.keyframe_side(i);
                let (title, id, pick, note) = if macbook {
                    let f = b.keyframe(side).lid;
                    let pick = self.segmented_gated(
                        "kf-lid",
                        [
                            ("Resting", f.is_none()),
                            ("Open", f == Some(Lid::Open)),
                            ("Closed", f == Some(Lid::Closed)),
                        ],
                        [false; 3],
                        cx,
                        move |this, k, cx| {
                            let v = [None, Some(Lid::Open), Some(Lid::Closed)][k];
                            this.edit(cx, |p| {
                                if let Some(b) = p.zoom.blocks.get_mut(i) {
                                    b.edit_keyframe(side, |kf| kf.lid = v);
                                }
                            })
                        },
                    );
                    (
                        "Lid",
                        "lid",
                        pick,
                        "Where the lid is at this keyframe. The start is reached as the effect begins, the end as it finishes.",
                    )
                } else {
                    let f = b.keyframe(side).fold;
                    let pick = self.segmented_gated(
                        "kf-fold",
                        [
                            ("Resting", f.is_none()),
                            ("Open", f == Some(DuoFold::Open)),
                            ("Folded", f == Some(DuoFold::Folded)),
                        ],
                        [false; 3],
                        cx,
                        move |this, k, cx| {
                            let v = [None, Some(DuoFold::Open), Some(DuoFold::Folded)][k];
                            this.edit(cx, |p| {
                                if let Some(b) = p.zoom.blocks.get_mut(i) {
                                    b.edit_keyframe(side, |kf| kf.fold = v);
                                }
                            })
                        },
                    );
                    (
                        "Fold",
                        "fold",
                        pick,
                        "Where the Duo's hinge is at this keyframe. The start is reached as the effect begins, the end as it finishes.",
                    )
                };
                let note = div()
                    .text_size(px(T_MICRO))
                    .text_color(c(FAINT))
                    .child(note);
                self.section(id, title, v_flex().gap_2().child(pick).child(note), cx)
            });
        let easing = selected.map(|(i, b)| {
            let [a0, a1, a2, a3, a4, a5, a6] = Easing::ALL;
            let on = |e: Easing| b.easing == e;
            let presets = v_flex()
                .gap_2()
                .child(self.segmented_gated(
                    "easing-a",
                    [
                        (a0.label(), on(a0)),
                        (a1.label(), on(a1)),
                        (a2.label(), on(a2)),
                        (a3.label(), on(a3)),
                    ],
                    [false; 4],
                    cx,
                    move |this, k, cx| this.set_easing(i, [a0, a1, a2, a3][k], cx),
                ))
                .child(self.segmented_gated(
                    "easing-b",
                    [
                        ("In-out", on(a4)),
                        (a5.label(), on(a5)),
                        (a6.label(), on(a6)),
                    ],
                    [false; 3],
                    cx,
                    move |this, k, cx| this.set_easing(i, [a4, a5, a6][k], cx),
                ));
            self.section("easing", "Easing", presets, cx)
        });
        v_flex()
            .gap_4()
            .children(keyframes)
            .children(fold)
            .child(self.section("zoom", "Zoom", body, cx))
            .children(easing)
            .child(self.section("position", "Position", position, cx))
            .child(self.section("rotation", "Rotation", rotation, cx))
    }

    /// Start and end keyframes of the selected effect. Picking one points every control below
    /// at it and parks the playhead where it shows; the curve between them is the easing.
    fn keyframes(&self, i: usize, b: ZoomBlock, cx: &mut Context<Self>) -> AnyElement {
        let side = self.keyframe_side(i);
        let animated = b.to.is_some();
        let switch = self.segmented_gated(
            "effect-animation",
            [("Global", !animated), ("Keyframes", animated)],
            [false; 2],
            cx,
            move |this, k, cx| this.set_keyframed(i, k == 1, cx),
        );
        let card = |s: KeyframeSide, cx: &mut Context<Self>| {
            let on = side == s;
            let (label, n) = match s {
                KeyframeSide::Start => ("Start", 0usize),
                KeyframeSide::End => ("End", 1),
            };
            let at = self
                .project
                .out_time(crate::timeline::keyframe_time(&b, s))
                .unwrap_or(0.0);
            let detail = format!("{at:.1}s · {:.2}x", b.keyframe(s).scale);
            let mark = icon("keyframe-fill", 10.0, if on { KEYFRAME } else { MUTED });
            let end = s == KeyframeSide::End;
            div()
                .id(("keyframe", n))
                .flex_1()
                .h(px(48.))
                .px(px(10.))
                .rounded(px(9.))
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(4.))
                .when(end, |d| d.items_end())
                .cursor_pointer()
                .child(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .when(end, |d| d.flex_row_reverse())
                        .child(mark)
                        .child(
                            div()
                                .text_size(px(T_SMALL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(if on { TEXT } else { MUTED }))
                                .child(label),
                        ),
                )
                .child(
                    div()
                        .font_family(MONO)
                        .text_size(px(T_MICRO))
                        .text_color(c(if on { MUTED } else { FAINT }))
                        .child(detail),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !on {
                        haptic::tap();
                    }
                    this.pick_keyframe(i, s, cx)
                }))
        };
        let curve = curve_glyph(b.easing);
        let strip = h_flex()
            .relative()
            .gap(px(2.))
            .p(px(2.))
            .w_full()
            .rounded(px(R_CONTROL + 2.))
            .sunken()
            .child(segment_pill(
                (side == KeyframeSide::End) as usize,
                2,
                2.,
                2.,
                9.,
            ))
            .child(card(KeyframeSide::Start, cx))
            .child(card(KeyframeSide::End, cx))
            .child(
                div()
                    .absolute()
                    .left(relative(0.5))
                    .top(relative(0.5))
                    .ml(px(-17.))
                    .mt(px(-10.))
                    .child(
                        svg()
                            .path(format!("icons/{curve}.svg"))
                            .w(px(34.))
                            .h(px(20.))
                            .text_color(c(KEYFRAME)),
                    ),
            );
        let caption = match (animated, side) {
            (false, _) => {
                "One framing for the whole effect. Every setting below applies from start to end."
            }
            (true, KeyframeSide::Start) => {
                "Editing the start: where the effect lands as it eases in."
            }
            (true, KeyframeSide::End) => "Editing the end: where it glides to before easing out.",
        };
        let body = v_flex()
            .gap(px(10.))
            .child(switch)
            .child(reveal(
                SharedString::from("reveal-keyframe-strip"),
                animated,
                strip,
            ))
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .text_color(c(FAINT))
                    .child(caption),
            );
        let action = animated.then(|| {
            self.keyframe_action(
                "keyframe-swap",
                "keyframe-swap",
                "Swap start and end",
                cx,
                move |this, cx| this.swap_keyframes(i, cx),
            )
        });
        self.section_with("keyframes", "Animation", action, body, cx)
    }

    /// Ghost icon button in the Keyframes header.
    fn keyframe_action(
        &self,
        id: &'static str,
        glyph: &'static str,
        tip: &'static str,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .size(px(22.))
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(R_CONTROL, Hover::Ink))
            .child(icon(glyph, 13.0, MUTED))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                f(this, cx)
            }))
            .into_any_element()
    }

    /// Where the selected zoom block looks: drag on the frame to pin it, or follow the cursor.
    fn zoom_focus_picker(
        &self,
        i: usize,
        b: ZoomBlock,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let key = bkey("posgrid", PosTarget::ZoomFocus as u32);
        let (sw, sh) = (
            self.project.source.width.max(1) as f32,
            self.project.source.height.max(1) as f32,
        );
        // Match the source shape so pad fractions are source fractions.
        let w = self
            .bounds_of(key)
            .map(|r| f32::from(r.size.width))
            .unwrap_or(260.0);
        let h = (w * sh / sw).clamp(80.0, 240.0);
        let thumb = self.dir.join("thumb.png");
        let side = self.keyframe_side(i);
        let k = b.keyframe(side);
        let following = k.focus.is_none();
        let (fx, fy) = k.focus.unwrap_or((0.5, 0.5));
        // Visible area at this keyframe's zoom. A placed point is framed in place (see
        // `render::Aim::Place`): the window slides with the dot, flush at the edges.
        let vw = (1.0 / k.scale.max(1.0)).min(1.0);
        let (vx, vy) = (fx * (1.0 - vw), fy * (1.0 - vw));
        let pad = div()
            .id("zoom-focus")
            .relative()
            .w_full()
            .h(px(h))
            .rounded(px(R_CONTROL))
            .sunken()
            .cursor_crosshair()
            .child(self.track(key))
            .when(thumb.exists(), |d| {
                d.child(
                    img(thumb)
                        .absolute()
                        .size_full()
                        .rounded(px(R_CONTROL))
                        .object_fit(ObjectFit::Fill),
                )
            })
            .when(!following, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(relative(vx))
                        .top(relative(vy))
                        .w(relative(vw))
                        .h(relative(vw))
                        .rounded(px(4.))
                        .border_2()
                        .border_color(c(0xffffff))
                        .bg(ca(0xffffff14)),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(fx))
                        .top(relative(fy))
                        .ml(px(-9.))
                        .mt(px(-9.))
                        .size(px(18.))
                        .rounded_full()
                        .raised()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().size(px(6.)).rounded_full().bg(c(SIGNAL))),
                )
            })
            .when(following, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded(px(R_CONTROL))
                                .bg(ca(0x000000a0))
                                .text_size(px(T_MICRO))
                                .text_color(c(TEXT))
                                .child("Following cursor · click to pin"),
                        ),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.sel = Some(Sel::Zoom(i));
                    this.show_zoom_block(i, cx);
                    this.begin_position(PosTarget::ZoomFocus, e.position, cx)
                }),
            );
        pad
    }

    pub fn set_zoom_mode(&mut self, m: ZoomMode, cx: &mut Context<Self>) {
        let dir = self.dir.clone();
        self.edit(cx, |p| {
            p.zoom.mode = m;
            if m == ZoomMode::Auto {
                if let Some(t) =
                    crate::cursor::CursorTrack::load(&crate::store::cursor_file(&dir), &p.source)
                {
                    p.zoom.blocks = t.auto_blocks(p.source.duration, p.zoom.auto_scale);
                }
            }
        });
    }

    // ------------------------------------------------------------ background

    pub fn color_field(
        &self,
        id: &'static str,
        target: ColorTarget,
        color: Rgb,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        h_flex()
            .gap_2()
            .items_center()
            .h(px(30.))
            .px_2()
            .rounded(px(R_CONTROL))
            .sunken()
            .child(
                div()
                    .id(id)
                    .size(px(20.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .bg(raw(color.u32()))
                    .border_1()
                    .border_color(c(FAINT))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_color_picker(target, id, cx)),
                    ),
            )
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .text_color(c(MUTED))
                    .child(color.hex()),
            )
    }

    fn fill_rows(
        &self,
        current: &Fill,
        kind: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let sel = match current {
            Fill::None => "None",
            Fill::Color(_) => "Color",
            Fill::Gradient { .. } => "Gradient",
            Fill::Wallpaper(_) => "Wallpapers",
            Fill::Image(_) => "Image",
        };
        let is_cam = kind == "cam";
        let rows = ["None", "Color", "Gradient", "Wallpapers", "Image"];
        v_flex()
            .rounded(px(R_CONTROL))
            .p(px(2.))
            .gap(px(2.))
            .sunken()
            .children(rows.into_iter().map(|row| {
                let on = sel == row;
                let body: Option<AnyElement> = if on {
                    Some(self.fill_body(row, current, is_cam, cx).into_any_element())
                } else {
                    None
                };
                v_flex()
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "{}-{row}",
                                if is_cam { "camfill" } else { "bgfill" }
                            )))
                            .h(px(26.))
                            .px_3()
                            .flex()
                            .items_center()
                            .text_size(px(T_SMALL))
                            .cursor_pointer()
                            .rounded(px(R_CONTROL))
                            .text_color(c(if on { TEXT } else { MUTED }))
                            .hover(|s| s.text_color(c(TEXT)))
                            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                            .child(veil(R_CONTROL, Hover::Ink).selected(on, STACK))
                            .child(row)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick_fill_kind(is_cam, row, cx)
                            })),
                    )
                    .children(body.map(|b| div().p_2().child(b)))
            }))
    }

    fn fill_body(
        &self,
        row: &str,
        current: &Fill,
        is_cam: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        match row {
            "Color" => {
                let col = if let Fill::Color(c) = current {
                    *c
                } else {
                    Rgb::WHITE
                };
                let t = if is_cam {
                    ColorTarget::CamFill
                } else {
                    ColorTarget::Fill
                };
                div()
                    .child(self.color_field(
                        if is_cam { "cam-color" } else { "bg-color" },
                        t,
                        col,
                        cx,
                    ))
                    .into_any_element()
            }
            "Gradient" => {
                let (from, to) = if let Fill::Gradient { from, to } = current {
                    (*from, *to)
                } else {
                    (Rgb(0x0c, 0x07, 0x1d), Rgb(0xfd, 0xb3, 0x07))
                };
                let (tf, tt) = if is_cam {
                    (ColorTarget::CamGradFrom, ColorTarget::CamGradTo)
                } else {
                    (ColorTarget::GradFrom, ColorTarget::GradTo)
                };
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .child(self.color_field("g-from", tf, from, cx)),
                            )
                            .child(div().flex_1().child(self.color_field("g-to", tt, to, cx))),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_1()
                            .children(GRADIENTS.iter().enumerate().map(|(i, (a, b))| {
                                let (a, b) = (*a, *b);
                                div()
                                    .id(("grad", i))
                                    .size(px(34.))
                                    .rounded(px(9.))
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(c(0x4a4a4a))
                                    .bg(linear_gradient(
                                        135.,
                                        linear_color_stop(raw(a.u32()), 0.),
                                        linear_color_stop(raw(b.u32()), 1.),
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_fill(is_cam, Fill::Gradient { from: a, to: b }, cx)
                                    }))
                            })),
                    )
                    .into_any_element()
            }
            "Wallpapers" => {
                let cur = if let Fill::Wallpaper(i) = current {
                    Some(*i)
                } else {
                    None
                };
                // Collapsed: one row (selected wallpaper first if it's further down) + expand tile.
                let key: &'static str = if is_cam { "wp-more-cam" } else { "wp-more" };
                let expanded = self.collapsed.contains(key);
                let shown: Vec<usize> = if expanded {
                    (0..WALLPAPER_COUNT).collect()
                } else {
                    let mut v: Vec<usize> = (0..3).collect();
                    if let Some(c_) = cur.filter(|c_| *c_ >= 3) {
                        v[2] = c_;
                    }
                    v
                };
                // Collapsed, the expand tile is a little deck of the hidden wallpapers: the
                // next one in front with a chevron, two more peeking out behind it.
                let hidden: Vec<usize> = (3..WALLPAPER_COUNT)
                    .filter(|i| Some(*i) != cur)
                    .take(3)
                    .collect();
                let card = |i: usize, dx: f32, dy: f32, inset: f32| {
                    div()
                        .absolute()
                        .top(px(dy))
                        .left(px(dx + inset))
                        .w(px(50. - inset * 2.0))
                        .h(px(34.))
                        .rounded(px(9.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(ca(0xffffff1f))
                        .shadow(style::lift())
                        // Clipping is rectangular: the image rounds itself inside the border.
                        .child(
                            img(app::wallpaper_thumb_path(i))
                                .size_full()
                                .rounded(px(R_CONTROL))
                                .object_fit(ObjectFit::Cover),
                        )
                };
                let deck = div()
                    .relative()
                    .size_full()
                    .children(
                        hidden
                            .get(2)
                            .map(|&i| card(i, 5.0, -5.0, 4.0).opacity(0.55)),
                    )
                    .children(hidden.get(1).map(|&i| card(i, 2.5, -2.5, 2.0).opacity(0.8)))
                    .children(hidden.first().map(|&i| {
                        card(i, 0.0, 0.0, 0.0).child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(R_CONTROL))
                                .bg(ca(0x00000059))
                                .child(icon("chevron-down", 14.0, 0xffffff)),
                        )
                    }));
                let toggle = div()
                    .id(SharedString::from(key))
                    .w(px(50.))
                    .h(px(34.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .map(|d| {
                        if expanded || hidden.is_empty() {
                            d.flex()
                                .items_center()
                                .justify_center()
                                .raised()
                                .child(veil(9., Hover::Ink))
                                .child(icon(
                                    if expanded {
                                        "chevron-up"
                                    } else {
                                        "chevron-down"
                                    },
                                    14.0,
                                    TEXT,
                                ))
                        } else {
                            d.child(deck).child(veil(9., Hover::None))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed.remove(key) {
                            this.collapsed.insert(key);
                        }
                        cx.notify();
                    }));
                let tiles = shown.into_iter().map(|i| {
                    let path = app::wallpaper_thumb_path(i);
                    let on = cur == Some(i);
                    div()
                        .id(("wp", i))
                        .w(px(50.))
                        .h(px(34.))
                        .rounded(px(9.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .border_2()
                        .border_color(c(if on { ACCENT } else { STACK }))
                        .bg(c(PANEL))
                        .shadow(style::lift())
                        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                        .child(img(path).size_full().object_fit(ObjectFit::Cover))
                        .child(veil(
                            7.,
                            if on {
                                Hover::None
                            } else {
                                Hover::Ring(c(ACCENT).opacity(0.55), 2.)
                            },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_fill(is_cam, Fill::Wallpaper(i), cx)
                        }))
                        .into_any_element()
                });
                let mut all: Vec<AnyElement> = tiles.collect();
                // The toggle sits 4th in the first row, like the reference.
                all.insert(3.min(all.len()), toggle.into_any_element());
                h_flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(all)
                    .into_any_element()
            }
            "Image" => {
                let name = if let Fill::Image(p) = current {
                    p.file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default()
                } else {
                    "No image chosen".into()
                };
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(T_SMALL))
                            .text_color(c(MUTED))
                            .child(name),
                    )
                    .child(
                        div()
                            .id(if is_cam {
                                "cam-choose-image"
                            } else {
                                "choose-image"
                            })
                            .h(px(28.))
                            .rounded(px(R_CONTROL))
                            .raised()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                            .text_size(px(T_SMALL))
                            .child(veil(R_CONTROL, Hover::Ink))
                            .child("Choose image…")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_fill_image(is_cam, cx)
                            })),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    pub fn pick_fill_kind(&mut self, is_cam: bool, kind: &str, cx: &mut Context<Self>) {
        let fill = match kind {
            "None" => Fill::None,
            "Color" => Fill::Color(Rgb::WHITE),
            "Gradient" => Fill::Gradient {
                from: Rgb(0x0c, 0x07, 0x1d),
                to: Rgb(0xfd, 0xb3, 0x07),
            },
            "Wallpapers" => Fill::Wallpaper(0),
            _ => {
                self.choose_fill_image(is_cam, cx);
                return;
            }
        };
        self.set_fill(is_cam, fill, cx);
    }

    pub fn set_fill(&mut self, is_cam: bool, fill: Fill, cx: &mut Context<Self>) {
        if is_cam {
            self.edit(cx, |p| p.camera.removal.replacement = fill);
            self.ensure_mask(cx);
        } else {
            self.edit(cx, |p| p.appearance.background.fill = fill);
        }
    }

    pub fn choose_fill_image(&mut self, is_cam: bool, cx: &mut Context<Self>) {
        if let Some(path) = pick_file(&["png", "jpg", "jpeg", "heic"]) {
            self.set_fill(is_cam, Fill::Image(path), cx);
        }
    }

    fn background_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let a = &self.project.appearance;
        let bg = v_flex()
            .gap_2()
            .child(self.slider(Param::Padding, cx))
            .child(self.fill_rows(&a.background.fill, "bg", cx))
            .child(self.slider(Param::BgBlur, cx))
            .child(self.slider(Param::BgNoise, cx));
        let radius_presets = [0.0f32, 12.0, 30.0, 60.0];
        let border = v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_1()
                    .children(radius_presets.into_iter().enumerate().map(|(i, r)| {
                        let on = (a.border.radius - r).abs() < 0.5;
                        div()
                            .id(("radius-preset", i))
                            .flex_1()
                            .h(px(30.))
                            .rounded(px(R_CONTROL))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .raised_on(if on { ACCENT_DIM } else { STACK })
                            .when(on, |d| d.border_color(c(ACCENT)))
                            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                            .child(
                                div()
                                    .size(px(16.))
                                    .border_t_2()
                                    .border_l_2()
                                    .border_color(c(if on { ACCENT } else { MUTED }))
                                    .rounded_tl(px((r / 6.0).min(12.0))),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit(cx, |p| p.appearance.border.radius = r)
                            }))
                    })),
            )
            .child(self.slider(Param::Radius, cx))
            .child(self.color_field("border-color", ColorTarget::Border, a.border.color, cx))
            .child(self.slider(Param::BorderThickness, cx));
        v_flex()
            .gap_4()
            .child(self.section("background", "Background", bg, cx))
            .child(self.section("border", "Border", border, cx))
    }

    // ------------------------------------------------------------ window (shadow, browser, scene shadows)

    /// Device mockup picker, plus the Duo's hinge when it is picked.
    fn device_section(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::device::Kind;
        let cur = self.project.appearance.device;
        let none_on = cur.is_none();
        let none = self
            .tile(
                "device-none",
                none_on,
                74.,
                74.,
                icon("ban", 16.0, if none_on { ACCENT } else { MUTED }),
            )
            .on_click(cx.listener(|this, _, _, cx| this.edit(cx, |p| p.appearance.device = None)));
        let tiles = Kind::ALL
            .into_iter()
            .enumerate()
            .map(|(i, k)| {
                let on = cur.map(Kind::of) == Some(k);
                self.tile(
                    ("device", i),
                    on,
                    74.,
                    74.,
                    img(self.app.res.path(crate::device::thumb_rel(k)))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if on {
                        return;
                    }
                    let d = match k {
                        Kind::IPhone18ProMax => Device::IPhone18ProMax,
                        Kind::GalaxyS26Ultra => Device::GalaxyS26Ultra,
                        Kind::IPhoneDuo => Device::IPhoneDuo(DuoFold::Open),
                        Kind::MacBookPro14M4 => Device::MacBookPro14M4(Lid::Open),
                    };
                    this.edit(cx, |p| p.appearance.device = Some(d))
                }))
            })
            .collect::<Vec<_>>();
        let caption = match cur {
            Some(d) => format!(
                "{}. Border and browser frame don't apply on a device.",
                Kind::of(d).name()
            ),
            None => "The recording plays inside a 3D device. Zoom and tilt move the device.".into(),
        };
        let fold = match cur {
            Some(Device::IPhoneDuo(f)) => Some(
                v_flex()
                    .gap_2()
                    .child(self.segmented_gated(
                        "duo-rest",
                        [("Open", f == DuoFold::Open), ("Folded", f == DuoFold::Folded)],
                        [false; 2],
                        cx,
                        |this, i, cx| {
                            let f = if i == 0 { DuoFold::Open } else { DuoFold::Folded };
                            this.edit(cx, |p| p.appearance.device = Some(Device::IPhoneDuo(f)))
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(T_MICRO))
                            .text_color(c(FAINT))
                            .child("Resting state. Set Fold on an effect's keyframes to fold or unfold over time."),
                    ),
            ),
            Some(Device::MacBookPro14M4(lid)) => Some(
                v_flex()
                    .gap_2()
                    .child(self.segmented_gated(
                        "lid-rest",
                        [("Open", lid == Lid::Open), ("Closed", lid == Lid::Closed)],
                        [false; 2],
                        cx,
                        |this, i, cx| {
                            let lid = if i == 0 { Lid::Open } else { Lid::Closed };
                            this.edit(cx, |p| {
                                p.appearance.device = Some(Device::MacBookPro14M4(lid))
                            })
                        },
                    ))
                    .child(
                        div()
                            .text_size(px(T_MICRO))
                            .text_color(c(FAINT))
                            .child("Resting state. Set Lid on an effect's keyframes to close or open over time."),
                    ),
            ),
            _ => None,
        };
        v_flex()
            .gap_2()
            .child(h_flex().flex_wrap().gap_2().child(none).children(tiles))
            .child(
                div()
                    .text_size(px(T_MICRO))
                    .text_color(c(FAINT))
                    .child(caption),
            )
            .children(fold)
            .into_any_element()
    }

    fn window_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let a = &self.project.appearance;
        let show_browser = a.device.is_none();
        let off = (a.shadow.offset.0 / 2.0 + 0.5, a.shadow.offset.1 / 2.0 + 0.5);
        let shadow = v_flex()
            .gap_2()
            .child(self.slider(Param::ShadowOpacity, cx))
            .child(self.slider(Param::ShadowBlur, cx))
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .text_color(c(MUTED))
                    .child("Position"),
            )
            .child(self.pos_grid(PosTarget::ShadowOffset, off, false, cx));

        let browser = v_flex()
            .gap_2()
            .child(
                div()
                    .text_size(px(T_MICRO))
                    .text_color(c(FAINT))
                    .child("Border radius settings will be disabled if a browser effect is used."),
            )
            .child(h_flex().flex_wrap().gap_2().children(
                BrowserChrome::ALL.iter().enumerate().map(|(i, b)| {
                    let b = *b;
                    let on = a.browser.chrome == b;
                    let inner: AnyElement = if b == BrowserChrome::None {
                        icon("eye", 16.0, if on { ACCENT } else { MUTED }).into_any_element()
                    } else {
                        browser_glyph(b).into_any_element()
                    };
                    self.tile(("browser", i), on, 74., 50., inner)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(cx, |p| p.appearance.browser.chrome = b)
                        }))
                }),
            ))
            .child(self.slider(Param::BrowserSize, cx))
            .child(Input::new(&self.url_input))
            .child(Input::new(&self.tab_input));

        let ss = a.scene_shadow;
        let shadow_cell =
            |id: ElementId,
             on: bool,
             body: AnyElement,
             cx: &mut Context<Self>,
             click: Box<dyn Fn(&mut Self, &mut Context<Self>) + 'static>| {
                div()
                    .id(id)
                    .flex_1()
                    .h(px(58.))
                    .rounded(px(R_CONTROL))
                    .overflow_hidden()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(c(STACK))
                    .border_2()
                    .border_color(c(if on { ACCENT } else { STACK }))
                    .shadow(style::lift())
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(body)
                    .child(veil(
                        R_CONTROL - 2.,
                        if on {
                            Hover::None
                        } else {
                            Hover::Ring(c(ACCENT).opacity(0.55), 2.)
                        },
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| click(this, cx)))
            };
        let mut cells: Vec<AnyElement> = vec![
            shadow_cell(
                "ss-none".into(),
                ss.is_none(),
                icon("ban", 16.0, if ss.is_none() { ACCENT } else { MUTED }).into_any_element(),
                cx,
                Box::new(|this, cx| this.edit(cx, |p| p.appearance.scene_shadow = None)),
            )
            .into_any_element(),
        ];
        for i in 0..SHADOW_COUNT {
            let on = ss.map(|s| s.pattern as usize == i).unwrap_or(false);
            let path = app::shadow_preview_path(&self.app.res, i);
            cells.push(
                shadow_cell(
                    ("ss", i).into(),
                    on,
                    img(path)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .into_any_element(),
                    cx,
                    Box::new(move |this, cx| {
                        this.edit(cx, |p| {
                            let cur = p.appearance.scene_shadow;
                            p.appearance.scene_shadow = Some(SceneShadow {
                                pattern: i as u8,
                                opacity: cur.map(|c| c.opacity).unwrap_or(56.0),
                                overlay: cur.map(|c| c.overlay).unwrap_or(true),
                            });
                        })
                    }),
                )
                .into_any_element(),
            );
        }
        let mut rows = Vec::new();
        let mut rest = cells;
        while !rest.is_empty() {
            let n = rest.len().min(3);
            let chunk: Vec<_> = rest.drain(0..n).collect();
            let mut line = h_flex().gap(px(8.)).w_full();
            for cell in chunk {
                line = line.child(cell);
            }
            rows.push(line);
        }
        let place_card =
            |label: &'static str, file: &'static str, overlay: bool, cx: &mut Context<Self>| {
                let on = ss.map(|s| s.overlay == overlay).unwrap_or(false);
                let path = self.app.res.path(file);
                v_flex()
                    .id(label)
                    .flex_1()
                    .gap(px(4.))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(
                        div()
                            .h(px(78.))
                            .w_full()
                            .rounded(px(R_CONTROL))
                            .overflow_hidden()
                            .border_2()
                            .border_color(c(if on { ACCENT } else { STACK }))
                            .child(img(path).size_full().object_fit(ObjectFit::Cover)),
                    )
                    .child(
                        div()
                            .text_size(px(T_MICRO))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(if on { TEXT } else { MUTED }))
                            .child(label),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |p| {
                            if let Some(s) = p.appearance.scene_shadow.as_mut() {
                                s.overlay = overlay;
                            }
                        })
                    }))
            };
        let scene = v_flex().gap(px(8.)).children(rows).when(ss.is_some(), |d| {
            d.child(self.slider(Param::SceneShadowOpacity, cx)).child(
                h_flex()
                    .gap(px(8.))
                    .child(place_card("Overlay", "ui/Shadow-Overlay.png", true, cx))
                    .child(place_card("Underlay", "ui/Shadow-Underlay.png", false, cx)),
            )
        });
        v_flex()
            .gap_4()
            .child(self.section("device", "Device", self.device_section(cx), cx))
            .child(self.section("shadow", "Shadow", shadow, cx))
            .when(show_browser, |panel| {
                panel.child(self.section("browser", "Browser", browser, cx))
            })
            .child(self.section("scene-shadows", "Scene shadows", scene, cx))
    }

    // ------------------------------------------------------------ cursor

    fn cursor_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let cur = &self.project.cursor;
        // The preview animates on its own; it only needs the latest settings.
        self.movement.update(cx, |m, _| m.sync(cur));
        let style_tile = |i: usize, s: CursorShape, file: &'static str, cx: &mut Context<Self>| {
            let on = cur.style == s;
            let path = self.app.res.path(file);
            self.tile(
                ("cursor-style", i),
                on,
                74.,
                58.,
                img(path)
                    .w(px(36.))
                    .h(px(36.))
                    .object_fit(ObjectFit::Contain),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |p| p.cursor.style = s)))
        };
        let show = v_flex()
            .gap_2()
            .child(
                self.toggle_row("show-cursor", "Show cursor", cur.visible, cx, |p, v| {
                    p.cursor.visible = v
                }),
            )
            .child(self.toggle_row(
                "hide-idle",
                "Hide if not moving",
                cur.hide_idle,
                cx,
                |p, v| p.cursor.hide_idle = v,
            ))
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .text_color(c(MUTED))
                    .child("Style"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(style_tile(0, CursorShape::Pointer, "ui/Arrow.png", cx))
                    .child(style_tile(
                        1,
                        CursorShape::Circle,
                        "ui/CircleCursor.png",
                        cx,
                    ))
                    .child(style_tile(2, CursorShape::Wedge, "ui/WedgeCursor.png", cx)),
            )
            .child(self.slider(Param::CursorSize, cx))
            .child(self.slider(Param::CursorRotate, cx))
            .child(self.toggle_row(
                "always-pointer",
                "Always use pointer cursor",
                cur.always_pointer,
                cx,
                |p, v| p.cursor.always_pointer = v,
            ))
            .child(
                div()
                    .text_size(px(T_MICRO))
                    .text_color(c(FAINT))
                    .child("Don't change cursor, even if selecting text, etc."),
            )
            .child(self.toggle_row(
                "click-ripple",
                "Click ripple",
                cur.click_ripple,
                cx,
                |p, v| p.cursor.click_ripple = v,
            ))
            .child(
                self.toggle_row("motion-blur", "Motion blur", cur.motion_blur, cx, |p, v| {
                    p.cursor.motion_blur = v
                }),
            )
            .when(cur.motion_blur, |d| {
                d.child(self.slider(Param::MotionBlur, cx))
            })
            .child(
                div()
                    .text_size(px(T_MICRO))
                    .text_color(c(FAINT))
                    .child("Streaks the cursor along its path when it moves fast."),
            );

        let click_on = cur.click_sound.is_some();
        let sound_tile = |i: usize,
                          s: ClickSound,
                          file: &'static str,
                          name: &'static str,
                          cx: &mut Context<Self>| {
            let on = cur.click_sound.map(|c| c.0 == s).unwrap_or(false);
            self.tile(
                ("click-sound", i),
                on,
                74.,
                58.,
                img(self.app.res.path(file))
                    .w(px(50.))
                    .h(px(50.))
                    .object_fit(ObjectFit::Contain),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.preview_click_sound(s);
                this.edit(cx, |p| {
                    let vol = p.cursor.click_sound.map(|c| c.1).unwrap_or(25.0);
                    p.cursor.click_sound = Some((s, vol));
                })
            }))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(name).build(window, cx)
            })
        };
        let sound = v_flex()
            .gap_2()
            .child(
                self.toggle_row("click-sound", "Click sound", click_on, cx, |p, v| {
                    p.cursor.click_sound = if v {
                        Some((
                            p.cursor.click_sound.map(|c| c.0).unwrap_or(ClickSound::Mx),
                            25.0,
                        ))
                    } else {
                        None
                    }
                }),
            )
            .when(click_on, |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .child(sound_tile(
                            0,
                            ClickSound::Mx,
                            "ui/Click-sound-image-MX-Dark.png",
                            "MX Master 4",
                            cx,
                        ))
                        .child(sound_tile(
                            1,
                            ClickSound::Magic,
                            "ui/Click-sound-image-Magic-Mouse-Dark.png",
                            "Magic Mouse",
                            cx,
                        ))
                        .child(sound_tile(
                            2,
                            ClickSound::Plain,
                            "ui/Click-sound-image-Trackpad-Dark.png",
                            "Trackpad",
                            cx,
                        )),
                )
                .child(self.slider(Param::ClickVolume, cx))
            });

        let reset = div()
            .id("movement-reset")
            .h(px(26.))
            .px(px(10.))
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .raised()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .text_size(px(T_SMALL))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c(TEXT))
            .child(veil(R_CONTROL, Hover::Ink))
            .child("Reset")
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.edit(cx, |p| p.cursor.motion = CursorMotion::DEFAULT)
            }))
            .into_any_element();
        let movement = v_flex()
            .gap_2()
            .child(self.movement.clone())
            .child(self.slider(Param::Tilt, cx))
            .child(self.slider(Param::Snappiness, cx))
            .child(self.slider(Param::Drag, cx))
            .child(self.slider(Param::Weight, cx));
        v_flex()
            .gap_4()
            .child(self.section("cursor", "Cursor", show, cx))
            .child(self.section("click", "Click", sound, cx))
            .child(self.section_with("movement", "Movement", Some(reset), movement, cx))
    }

    pub fn preview_click_sound(&self, s: ClickSound) {
        let (press, _) = crate::export::click_sound_files(s);
        let vol = self.project.cursor.click_sound.map(|c| c.1).unwrap_or(25.0);
        crate::sound::play_file(press, (vol / 100.0).clamp(0.2, 1.0));
    }

    // ------------------------------------------------------------ sound

    fn sound_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let au = &self.project.audio;
        let src = &self.project.source;
        let recording = self.is_video();
        let has_mic = recording && src.has_mic;
        let has_system = recording && src.has_system_audio;
        let missing = |what: &'static str| {
            if recording {
                format!("This recording has no {what} track.")
            } else {
                "A still has no recorded sound. Add music below.".into()
            }
        };

        let master = v_flex()
            .gap_2()
            .child(
                self.toggle_row("audio-master", "Master audio", au.master.on, cx, |p, v| {
                    p.audio.master.on = v
                }),
            )
            .child(self.level_slider(Param::MasterVolume, au.master.on, cx))
            .child(note(
                "Sets the level of the whole soundtrack. Off exports a silent video.",
            ));

        let modes: Vec<_> = VoiceMode::ALL
            .chunks(2)
            .enumerate()
            .map(|(row, pair)| {
                h_flex().gap_2().children(
                    pair.iter().enumerate().map(|(col, &m)| {
                        self.voice_tile(row * 2 + col, m, au.voice == m, has_mic, cx)
                    }),
                )
            })
            .collect();
        let mic = v_flex()
            .gap_2()
            .child(
                self.gated_toggle("audio-mic", "Microphone", au.mic.on, has_mic, cx, |p, v| {
                    p.audio.mic.on = v
                }),
            )
            .child(self.level_slider(Param::MicVolume, has_mic && au.mic.on, cx))
            .child(
                div()
                    .pt(px(6.))
                    .text_size(px(T_SMALL))
                    .text_color(c(MUTED))
                    .child("Voice"),
            )
            .child(
                v_flex()
                    .gap_2()
                    .children(modes)
                    .when(!has_mic || !au.mic.on, |d| d.opacity(0.4)),
            )
            .child(note(if has_mic {
                au.voice.hint().into()
            } else {
                missing("microphone")
            }));

        let system = v_flex()
            .gap_2()
            .child(self.gated_toggle(
                "audio-system",
                "System audio",
                au.system.on,
                has_system,
                cx,
                |p, v| p.audio.system.on = v,
            ))
            .child(self.level_slider(Param::SystemVolume, has_system && au.system.on, cx))
            .when(!has_system, |d| d.child(note(missing("system audio"))));

        let music_on = au.music.as_ref().is_some_and(|m| m.level.on);
        let view = cx.entity().downgrade();
        let music = v_flex()
            .gap_2()
            .child(switch_row(
                "audio-music",
                "Background music",
                music_on,
                move |v, _, cx| {
                    view.update(cx, |this, cx| this.set_music_on(v, cx)).ok();
                },
            ))
            .child(match &au.music {
                Some(m) => v_flex()
                    .gap_2()
                    .child(self.music_player(m, cx))
                    .child(self.level_slider(Param::MusicVolume, m.level.on, cx))
                    .into_any_element(),
                None => self.music_drop(cx),
            })
            .child(note(
                "Drag across the waveform to pick the part that plays. It loops under the video and fades out at the end.",
            ));

        v_flex()
            .gap_4()
            .child(self.section("audio-master", "Master", master, cx))
            .child(self.section("audio-mic", "Microphone", mic, cx))
            .child(self.section("audio-system", "System audio", system, cx))
            .child(self.section("audio-music", "Background music", music, cx))
    }

    /// A volume slider, or an inert dimmed one when its track is off or missing.
    fn level_slider(&self, param: Param, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        if enabled {
            return self.slider(param, cx).into_any_element();
        }
        let (lo, hi) = param.range();
        let v = self.param_value(param);
        slider_body(
            ((v - lo) / (hi - lo)).clamp(0.0, 1.0),
            false,
            param.label().into(),
            param.fmt(v).into(),
        )
        .opacity(0.4)
        .cursor_not_allowed()
        .into_any_element()
    }

    /// `toggle_row`, or an inert dimmed switch when the recording lacks the track.
    fn gated_toggle(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        available: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Project, bool) + 'static,
    ) -> AnyElement {
        if available {
            return self.toggle_row(id, label, on, cx, f);
        }
        div()
            .h(px(32.))
            .px(px(2.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .opacity(0.4)
            .cursor_not_allowed()
            .child(
                div()
                    .text_size(px(T_BODY))
                    .text_color(c(MUTED))
                    .child(label),
            )
            .child(switch(id, false))
            .into_any_element()
    }

    /// A voice mode: its response shape as a small bar graph, with the name under it.
    fn voice_tile(
        &self,
        i: usize,
        m: VoiceMode,
        selected: bool,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        const BARS: usize = 19;
        let curve = m.curve();
        let ink = if selected { SIGNAL } else { MUTED };
        let bars = (0..BARS).map(move |b| {
            // Sample the 7-point shape smoothly across the bars.
            let x = b as f32 / (BARS - 1) as f32 * (curve.len() - 1) as f32;
            let k = (x.floor() as usize).min(curve.len() - 2);
            let t = x - k as f32;
            let t = t * t * (3.0 - 2.0 * t);
            let h = curve[k] + (curve[k + 1] - curve[k]) * t;
            div()
                .flex_1()
                .h(relative(h.clamp(0.06, 1.0)))
                .rounded_t(px(1.))
                .bg(c(ink))
                .opacity(if selected { 0.9 } else { 0.35 })
        });
        let graph = h_flex()
            .size_full()
            .px(px(8.))
            .pt(px(8.))
            .gap(px(2.))
            .items_end()
            .children(bars);
        let tile = self
            .tile(("voice-mode", i), selected, 0., 50., graph)
            .w_full();
        let tile = if enabled {
            tile.on_click(cx.listener(move |this, _, _, cx| this.edit(cx, |p| p.audio.voice = m)))
        } else {
            tile.cursor_not_allowed()
        };
        v_flex().flex_1().gap(px(5.)).child(tile).child(
            div()
                .text_size(px(T_SMALL))
                .text_color(c(if selected { TEXT } else { MUTED }))
                .text_center()
                .child(m.label()),
        )
    }

    /// Empty music well: click to choose a file.
    fn music_drop(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("music-add")
            .relative()
            .h(px(56.))
            .w_full()
            .rounded(px(R_CONTROL))
            .sunken()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(R_CONTROL, Hover::Ink))
            .child(icon("music", 15.0, MUTED))
            .child(
                div()
                    .text_size(px(T_BODY))
                    .text_color(c(MUTED))
                    .child("Choose music…"),
            )
            .on_click(cx.listener(|this, _, _, cx| this.choose_music(cx)))
            .into_any_element()
    }

    /// The chosen music: play/pause, its waveform with the part that plays picked out, and
    /// remove. Drag across the waveform to choose the part; drag its edges or body to adjust.
    fn music_player(&self, m: &Music, cx: &mut Context<Self>) -> AnyElement {
        const BARS: usize = 64;
        let playing = self.music_preview.is_some();
        let secs = self.music_secs();
        let range = m.range;
        // The selection as 0..1 of the file; the whole file when none is chosen or still loading.
        let (sa, sz) = match (range, secs) {
            (Some(r), Some(s)) if s > 0.0 => (
                (r.start / s).clamp(0.0, 1.0) as f32,
                (r.end / s).clamp(0.0, 1.0) as f32,
            ),
            _ => (0.0, 1.0),
        };
        let progress = match (&self.music_preview, secs) {
            (Some(mp), Some(s)) if s > 0.0 => {
                let len = range.map_or(s, |r| r.len());
                (mp.started.elapsed().as_secs_f64() / len).clamp(0.0, 1.0) as f32
            }
            _ => 0.0,
        };
        let played_to = sa + (sz - sa) * progress;
        let peaks = self
            .music_peaks
            .as_ref()
            .filter(|(f, _)| *f == m.file)
            .map(|(_, p)| p.clone());
        let bars = (0..BARS).map(move |b| {
            let level = match (&peaks, secs) {
                (Some(p), Some(s)) => {
                    let a = s * b as f64 / BARS as f64;
                    p.level(a, a + s / BARS as f64)
                }
                // Still decoding: a flat line.
                _ => 0.0,
            };
            let at = (b as f32 + 0.5) / BARS as f32;
            let inside = at >= sa && at <= sz;
            let played = playing && inside && at <= played_to;
            div()
                .flex_1()
                .h(relative((level * 0.9).max(0.08)))
                .rounded(px(1.))
                .bg(c(if played || (inside && range.is_some()) {
                    SIGNAL
                } else {
                    MUTED
                }))
                .opacity(match (inside, played) {
                    (_, true) => 0.95,
                    (true, false) if range.is_some() => 0.6,
                    (true, false) => 0.45,
                    (false, _) => 0.18,
                })
        });
        let button = |id: &'static str, glyph: &'static str| {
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
        };
        let dragging = matches!(self.drag, Some(Drag::SongRange(_)));
        let ready = secs.is_some();
        // A grip at each end of the selection: a short rounded bar, ember once a part is chosen.
        let grip = |left: f32| {
            div()
                .absolute()
                .top(px(2.))
                .bottom(px(2.))
                .left(relative(left))
                .ml(px(-1.5))
                .w(px(3.))
                .rounded(px(1.5))
                .bg(c(if range.is_some() { SIGNAL } else { FAINT }))
        };
        let wave = div()
            .id("music-wave")
            .relative()
            .flex_1()
            .h(px(30.))
            .when(ready, |d| d.cursor_ew_resize())
            // The chosen part, tinted behind its bars.
            .when(range.is_some(), |d| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(sa))
                        .w(relative(sz - sa))
                        .rounded(px(4.))
                        .bg(c(SIGNAL))
                        .opacity(if dragging { 0.16 } else { 0.1 }),
                )
            })
            .child(
                h_flex()
                    .absolute()
                    .inset_0()
                    .px(px(2.))
                    .gap(px(1.5))
                    .items_center()
                    .children(bars),
            )
            .when(ready, |d| d.child(grip(sa)).child(grip(sz)))
            .child(self.track(bkey("song-range", 0)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.begin_song_range(e.position, cx)
                }),
            );
        let card = h_flex()
            .h(px(48.))
            .w_full()
            .px(px(8.))
            .gap(px(8.))
            .items_center()
            .rounded(px(R_CONTROL))
            .sunken()
            .when(!m.level.on, |d| d.opacity(0.5))
            .child(
                button(
                    "music-play",
                    if playing { "pause-fill" } else { "play-fill" },
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_music_preview(cx))),
            )
            .child(wave)
            .child(
                button("music-remove", "x").on_click(cx.listener(|this, _, _, cx| {
                    this.music_preview = None;
                    this.edit(cx, |p| p.audio.music = None)
                })),
            );
        // The part that plays, in numbers, and the way back to the whole song.
        let span = match (range, secs) {
            (Some(r), _) => format!(
                "{} – {}  ·  {}",
                super::timeline::fmt_time(r.start),
                super::timeline::fmt_time(r.end),
                fmt_len(r.len()),
            ),
            (None, Some(s)) => format!("Whole song  ·  {}", fmt_len(s)),
            (None, None) => "Reading song…".into(),
        };
        let meta = h_flex()
            .h(px(20.))
            .px(px(2.))
            .items_center()
            .justify_between()
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(T_SMALL))
                    .text_color(c(MUTED))
                    .child(span),
            )
            .when(range.is_some(), |d| {
                d.child(
                    div()
                        .id("music-range-reset")
                        .relative()
                        .px(px(6.))
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .rounded(px(5.))
                        .cursor_pointer()
                        .text_size(px(T_SMALL))
                        .text_color(c(MUTED))
                        .child(veil(5., Hover::Ink))
                        .child("Use whole song")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.music_preview = None;
                            this.edit(cx, |p| {
                                if let Some(m) = p.audio.music.as_mut() {
                                    m.range = None;
                                }
                            })
                        })),
                )
            });
        v_flex()
            .gap(px(6.))
            .child(card)
            .child(meta)
            .into_any_element()
    }

    /// Background music switch: on with nothing chosen asks for a file first.
    fn set_music_on(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.project.audio.music.is_none() {
            if on {
                self.choose_music(cx);
            }
            return;
        }
        if !on {
            self.music_preview = None;
        }
        self.edit(cx, |p| {
            if let Some(m) = p.audio.music.as_mut() {
                m.level.on = on;
            }
        });
    }

    /// Ask for a music file, copy it into the project, and switch it on. Replacing a file
    /// keeps the clips already laid out on the timeline.
    pub fn choose_music(&mut self, cx: &mut Context<Self>) {
        let Some(path) = pick_file(&crate::export::MUSIC_EXTENSIONS) else {
            return;
        };
        match crate::export::import_music(&self.dir, &path) {
            Ok(file) => {
                self.music_preview = None;
                self.edit(cx, |p| {
                    let total = p.out_duration();
                    p.audio.music = Some(match p.audio.music.take() {
                        // A new file has its own length: the old song's range means nothing.
                        Some(m) => Music {
                            file,
                            range: None,
                            level: Level {
                                on: true,
                                ..m.level
                            },
                            ..m
                        },
                        None => Music::new(
                            file,
                            Level {
                                on: true,
                                volume: Music::DEFAULT_VOLUME,
                            },
                            total,
                        ),
                    });
                });
                self.load_music_peaks(cx);
            }
            Err(e) => self.toast(e, cx),
        }
    }

    // ------------------------------------------------------------ camera

    fn camera_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let cam = &self.project.camera;
        // A selected camera layer edits its own look for its span; otherwise the whole video.
        let layer = self.camera_layer_sel();
        let look = layer
            .and_then(|i| cam.clips.get(i))
            .and_then(|c| c.look)
            .unwrap_or_else(|| cam.look());
        let basics = v_flex()
            .gap_1()
            .child(self.toggle_row(
                "show-camera",
                "Show camera",
                look.visible,
                cx,
                move |p, v| p.camera.edit_look(layer, |l| l.visible = v),
            ))
            .child(
                self.toggle_row("mirror", "Mirror", look.mirror, cx, move |p, v| {
                    p.camera.edit_look(layer, |l| l.mirror = v)
                }),
            )
            .when(layer.is_none(), |d| {
                d.child(self.toggle_row(
                    "hide-silence",
                    "Hide during silence",
                    cam.hide_during_silence,
                    cx,
                    |p, v| p.camera.hide_during_silence = v,
                ))
            });

        let layout_files = [
            (CameraLayout::Default, "Layout-Default-Dark"),
            (CameraLayout::Fullscreen, "Layout-Fullscreen-Dark"),
            (CameraLayout::Presenter, "Layout-Presenter-Dark"),
            (CameraLayout::ShortForm, "Layout-Short-form_-Dark"),
            (CameraLayout::SplitScreen, "Layout-Split_Screen-Dark"),
        ];
        // A selected timeline clip edits only its own span; otherwise the whole video.
        let clip = match self.sel {
            Some(Sel::CamClip(i)) => cam.clips.get(i).map(|c| (i, *c)),
            _ => None,
        };
        let (cur_layout, cur_variant) = match clip {
            Some((_, c)) => (c.layout, c.variant),
            None => (cam.layout, cam.layout_variant),
        };
        let clip_idx = clip.map(|(i, _)| i);
        let layouts = h_flex()
            .flex_wrap()
            .gap_2()
            .children(layout_files.iter().enumerate().map(|(i, (l, f))| {
                let l = *l;
                let on = cur_layout == l;
                self.tile(
                    ("layout", i),
                    on,
                    74.,
                    74.,
                    img(self.app.res.path(&format!("ui/{f}.png")))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit(cx, |p| {
                        match clip_idx.and_then(|i| p.camera.clips.get_mut(i)) {
                            Some(c) => {
                                c.layout = l;
                                c.variant = 0;
                            }
                            None => {
                                p.camera.layout = l;
                                p.camera.layout_variant = 0;
                            }
                        }
                    })
                }))
            }));
        let variants = cur_layout.variants();
        let variant_prefix = match cur_layout {
            CameraLayout::Default => "default",
            CameraLayout::SplitScreen => "split_screen",
            CameraLayout::ShortForm => "short_form",
            _ => "",
        };
        let layout_settings = v_flex().gap_2().when(!variants.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(T_SMALL))
                    .text_color(c(MUTED))
                    .child("Layout settings"),
            )
            .child(h_flex().flex_wrap().gap_2().children(
                variants.iter().enumerate().map(|(i, v)| {
                    let on = cur_variant as usize == i;
                    let file = format!(
                        "ui/layout_settings-{variant_prefix}-{}-dark.png",
                        v.replace(' ', "_")
                    );
                    self.tile(
                        ("variant", i),
                        on,
                        116.,
                        58.,
                        img(self.app.res.path(&file))
                            .size_full()
                            .object_fit(ObjectFit::Cover),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(cx, |p| {
                            match clip_idx.and_then(|c| p.camera.clips.get_mut(c)) {
                                Some(c) => c.variant = i as u8,
                                None => p.camera.layout_variant = i as u8,
                            }
                        })
                    }))
                }),
            ))
        });
        let shrink_on = cam.shrink_during_zoom.is_some();
        let shrink = v_flex()
            .gap_1()
            .child(
                self.toggle_row("shrink", "Shrink during zoom", shrink_on, cx, |p, v| {
                    p.camera.shrink_during_zoom = if v { Some(70.0) } else { None }
                }),
            )
            .when(shrink_on, |d| d.child(self.slider(Param::ShrinkSize, cx)));
        // What these controls change: a well that names the scope, lit when a layer is chosen.
        let scope = match clip {
            Some((i, layer_clip)) => {
                let own = layer_clip.look.is_some();
                h_flex()
                    .relative()
                    .p(px(10.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(R_CONTROL + 2.))
                    .sunken()
                    .overflow_hidden()
                    .child(
                        div().absolute().size_full().child(
                            dither::ramp(
                                dither_core::Direction::Right,
                                0.35,
                                0.0,
                                c(CLIP_CAMERA).opacity(0.5),
                            )
                            .cell(2.),
                        ),
                    )
                    .child(icon("camera-layer", 18.0, TEXT))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(T_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c(TEXT))
                                    .child("This layer only"),
                            )
                            .child(
                                div()
                                    .font_family(MONO)
                                    .text_size(px(T_MICRO))
                                    .text_color(c(MUTED))
                                    .child(format!(
                                        "{} – {}{}",
                                        crate::ui::timeline::fmt_time(layer_clip.start),
                                        crate::ui::timeline::fmt_time(layer_clip.end),
                                        if own {
                                            "  ·  own look"
                                        } else {
                                            "  ·  video look"
                                        }
                                    )),
                            ),
                    )
                    .when(own, |d| {
                        d.child(
                            div()
                                .id("look-reset")
                                .h(px(26.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .rounded_full()
                                .raised()
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                .child(veil(13., Hover::Ink))
                                .text_size(px(T_SMALL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Match video")
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(
                                        "Drop this layer's own look and use the video's",
                                    )
                                    .build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.edit(cx, |p| {
                                        if let Some(c) = p.camera.clips.get_mut(i) {
                                            c.look = None;
                                        }
                                    })
                                })),
                        )
                    })
                    .into_any_element()
            }
            None => div()
                .text_size(px(T_SMALL))
                .text_color(c(MUTED))
                .child("Whole video. Add a camera layer on the timeline to change one span.")
                .into_any_element(),
        };
        let layouts_section = v_flex()
            .gap_2()
            .child(layouts)
            .child(layout_settings)
            .child(shrink);

        let shape_tile = |i: usize, s: CameraShape, name: &'static str, cx: &mut Context<Self>| {
            let on = look.shape == s;
            self.tile(
                ("shape", i),
                on,
                74.,
                40.,
                img(self.app.res.path(&format!(
                    "ui/{name}-{}.png",
                    if on { "dark-active" } else { "dark-inactive" }
                )))
                .w(px(30.))
                .h(px(30.))
                .object_fit(ObjectFit::Contain),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.edit(cx, |p| p.camera.edit_look(layer, |l| l.shape = s))
            }))
        };
        let shape = v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(shape_tile(0, CameraShape::Square, "square", cx))
                    .child(shape_tile(1, CameraShape::Wide, "wide", cx))
                    .child(shape_tile(2, CameraShape::Tall, "tall", cx)),
            )
            .child(self.slider(Param::Roundness, cx))
            .child(self.slider(Param::CamSize, cx))
            .child(self.slider(Param::CamPadding, cx))
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .text_color(c(MUTED))
                    .child("Position"),
            )
            .child(self.pos_grid(PosTarget::CameraAnchor, look.anchor, false, cx));

        let style_tile = |i: usize, s: CameraStyle, file: &'static str, cx: &mut Context<Self>| {
            let on = cam.style == s;
            self.tile(
                ("cam-style", i),
                on,
                74.,
                62.,
                img(self.app.res.path(&format!("ui/{file}.png")))
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.edit(cx, |p| p.camera.style = s);
                if s == CameraStyle::Cutout {
                    this.ensure_mask(cx);
                }
            }))
        };
        let style = v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(style_tile(
                        0,
                        CameraStyle::Background,
                        "style-dark-background",
                        cx,
                    ))
                    .child(style_tile(1, CameraStyle::Cutout, "style-dark-cutout", cx)),
            )
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .text_color(c(MUTED))
                    .child("Style settings"),
            )
            .map(|d| {
                if cam.style == CameraStyle::Background {
                    d.child(self.slider(Param::PopOut, cx))
                        .child(
                            div()
                                .text_size(px(T_SMALL))
                                .text_color(c(MUTED))
                                .child("Background"),
                        )
                        .child(self.slider(Param::CamBgBlur, cx))
                        .child(self.fill_rows(&cam.removal.replacement, "cam", cx))
                } else {
                    d.child(self.slider(Param::EdgeSoftness, cx))
                        .child(self.slider(Param::EdgeInset, cx))
                }
            });

        let border_presets = [("none", 0u8), ("solid", 1), ("retro", 2), ("shimmer", 3)];
        let cb = cam.border.clone();
        let border = v_flex()
            .gap_2()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(border_presets.iter().map(|(name, preset)| {
                        let preset = *preset;
                        let on = cb
                            .as_ref()
                            .map(|b| b.preset == preset)
                            .unwrap_or(preset == 0);
                        let inner: AnyElement = if preset == 0 {
                            icon("eye", 16.0, if on { ACCENT } else { MUTED }).into_any_element()
                        } else {
                            img(self.app.res.path(&format!("ui/border-{name}-dark.png")))
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .into_any_element()
                        };
                        self.tile(("cam-border", preset as usize), on, 74., 58., inner)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit(cx, |p| {
                                    p.camera.border = if preset == 0 {
                                        None
                                    } else {
                                        Some(CameraBorder {
                                            preset,
                                            thickness: p
                                                .camera
                                                .border
                                                .as_ref()
                                                .map(|b| b.thickness)
                                                .unwrap_or(6.0),
                                            color: p
                                                .camera
                                                .border
                                                .as_ref()
                                                .map(|b| b.color)
                                                .unwrap_or(Rgb::WHITE),
                                        })
                                    };
                                })
                            }))
                    })),
            )
            .when(cb.is_some(), |d| {
                d.child(self.slider(Param::CamBorderThickness, cx))
                    .child(self.color_field(
                        "cam-border-color",
                        ColorTarget::CamBorder,
                        cb.as_ref().map(|b| b.color).unwrap_or(Rgb::WHITE),
                        cx,
                    ))
            });

        // Style and border are one per video; with a layer chosen they say so.
        let video_wide = |body: AnyElement| {
            v_flex()
                .gap_2()
                .when(layer.is_some(), |d| {
                    d.child(
                        div()
                            .text_size(px(T_MICRO))
                            .text_color(c(FAINT))
                            .child("Applies to the whole video"),
                    )
                })
                .child(body)
        };
        v_flex()
            .gap_4()
            .child(scope)
            .child(basics)
            .child(self.section("layouts", "Layouts", layouts_section, cx))
            .child(self.section("shape", "Shape", shape, cx))
            .child(self.section("style", "Style", video_wide(style.into_any_element()), cx))
            .child(self.section(
                "cam-border",
                "Border",
                video_wide(border.into_any_element()),
                cx,
            ))
    }

    // ------------------------------------------------------------ layout (aspect ratios)

    fn layout_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let cur = self.project.appearance.aspect;
        let mut groups: Vec<(&'static str, Vec<(usize, &AspectPreset)>)> = vec![];
        for (i, p) in ASPECT_PRESETS.iter().enumerate() {
            match groups.last_mut() {
                Some((g, v)) if *g == p.group => v.push((i, p)),
                _ => groups.push((p.group, vec![(i, p)])),
            }
        }
        v_flex()
            .gap_4()
            .children(groups.into_iter().map(|(g, items)| {
                let grid =
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .children(items.into_iter().map(|(i, p)| {
                            let on = p.ratio == cur;
                            let r = p.ratio;
                            let (bw, bh) = {
                                let k = 26.0 / (r.w.max(r.h) as f32);
                                (r.w as f32 * k, r.h as f32 * k)
                            };
                            v_flex()
                                .id(("aspect", i))
                                .w(px(74.))
                                .items_center()
                                .gap_1()
                                .cursor_pointer()
                                .child(
                                    div()
                                        .w(px(56.))
                                        .h(px(44.))
                                        .rounded(px(R_CONTROL))
                                        .raised_on(if on { ACCENT_DIM } else { STACK })
                                        .when(on, |d| d.border_color(c(ACCENT)))
                                        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            div()
                                                .w(px(bw))
                                                .h(px(bh))
                                                .rounded(px(3.))
                                                .bg(c(if on { ACCENT } else { FAINT }))
                                                .text_size(px(7.))
                                                .text_color(c(BASE))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(format!(
                                                    "{}:{}",
                                                    gcd_w(r.w, r.h),
                                                    gcd_h(r.w, r.h)
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(T_MICRO))
                                        .text_color(c(TEXT))
                                        .child(p.label),
                                )
                                .child(
                                    div()
                                        .text_size(px(T_MICRO))
                                        .text_color(c(FAINT))
                                        .child(format!("{} x {}", r.w, r.h)),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.edit(cx, |pr| pr.appearance.aspect = r)
                                }))
                        }));
                let title: &'static str = if g.is_empty() { "Aspect ratio" } else { g };
                let key: &'static str = if g.is_empty() { "layout-main" } else { g };
                self.section(key, title, grid, cx)
            }))
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}
fn gcd_w(w: u32, h: u32) -> u32 {
    w / gcd(w, h)
}
fn gcd_h(w: u32, h: u32) -> u32 {
    h / gcd(w, h)
}

fn browser_glyph(b: BrowserChrome) -> Div {
    let (bar, body) = match b {
        BrowserChrome::Dark | BrowserChrome::Slate => (0x3b3b40, 0x1f1f23),
        _ => (0xe5e5e7, 0xf4f4f5),
    };
    div().size_full().p(px(5.)).child(
        v_flex()
            .size_full()
            .rounded(px(4.))
            .overflow_hidden()
            .child(div().h(px(11.)).w_full().bg(raw(bar)))
            .child(div().flex_1().bg(raw(body))),
    )
}

/// A faint explanatory line under a control.
fn note(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(T_MICRO))
        .text_color(c(FAINT))
        .child(text.into())
}

/// Native open panel via osascript (blocks until the user answers).
pub fn pick_file(exts: &[&str]) -> Option<std::path::PathBuf> {
    let types = exts
        .iter()
        .map(|e| format!("\"{e}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let script = format!("POSIX path of (choose file of type {{{types}}})");
    let out = std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then(|| std::path::PathBuf::from(s))
}

/// Warm keyframe tint, from the zoom blocks' sweep on the timeline.
const KEYFRAME: u32 = SWEEP_ZOOM.1;

/// The curve glyph drawn between an effect's keyframes.
fn curve_glyph(e: Easing) -> &'static str {
    match e {
        Easing::Smooth => "curve-smooth",
        Easing::Linear => "curve-linear",
        Easing::EaseIn => "curve-ease-in",
        Easing::EaseOut => "curve-ease-out",
        Easing::EaseInOut => "curve-ease-in-out",
        Easing::Spring => "curve-spring",
        Easing::Bouncy => "curve-bouncy",
    }
}

/// A length in seconds as "12.5s", or "2m 05s" from a minute up.
fn fmt_len(s: f64) -> String {
    let s = s.max(0.0);
    if s < 60.0 {
        format!("{s:.1}s")
    } else {
        format!("{}m {:02}s", (s / 60.0) as u32, (s % 60.0) as u32)
    }
}
