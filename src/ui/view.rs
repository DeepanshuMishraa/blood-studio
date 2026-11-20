//! Editor widgets shared by the panels, the preview, and the panel list.

use super::editor::*;
use super::params::Param;
use super::*;
use crate::project::Mode;
use crate::project::*;
use gpui_kit::component::{h_flex, v_flex};

impl Editor {
    // ------------------------------------------------------------ small widgets

    pub fn slider(&self, param: Param, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (lo, hi) = param.range();
        let v = self.param_value(param);
        let frac = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        let key = bkey("slider", param as u32);
        let active = matches!(self.drag, Some(Drag::Slider(p)) if p == param);
        slider_body(frac, active, param.label().into(), param.fmt(v).into())
            .id(("slider", param as usize))
            .child(self.track(key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.begin_slider(param, e.position, cx)
                }),
            )
    }

    pub fn toggle_row(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Project, bool) + 'static,
    ) -> AnyElement {
        let view = cx.entity().downgrade();
        let f = std::rc::Rc::new(f);
        switch_row(id, label, on, move |v, _, cx| {
            let f = f.clone();
            view.update(cx, |this, cx| this.edit(cx, |p| f(p, v))).ok();
        })
        .into_any_element()
    }

    pub fn section(
        &self,
        id: &'static str,
        title: &'static str,
        body: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.section_with(id, title, None, body, cx)
    }

    /// A section whose header also carries an action (e.g. Reset) beside the collapse chevron.
    /// The action should stop propagation so clicking it doesn't collapse the section.
    pub fn section_with(
        &self,
        id: &'static str,
        title: &'static str,
        action: Option<AnyElement>,
        body: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = !self.collapsed.contains(id);
        // Heading is quiet type followed by a rule; the disclosure glyph turns rather than swaps.
        v_flex()
            .pb(px(8.))
            .child(
                h_flex()
                    .id(SharedString::from(format!("section-{id}")))
                    .h(px(24.))
                    .gap(px(8.))
                    .items_center()
                    .cursor_pointer()
                    .group("section-head")
                    .child(
                        div()
                            .text_size(px(T_SMALL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(if open { MUTED } else { FAINT }))
                            .group_hover("section-head", |s| s.text_color(c(TEXT)))
                            .child(title),
                    )
                    .child(div().flex_1().h(px(1.)).bg(ca(HAIRLINE)))
                    .child(
                        h_flex().gap(px(6.)).items_center().children(action).child(
                            div()
                                .size(px(18.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .group_hover("section-head", |s| s.bg(ca(0xffffff0f)))
                                .child(motion::swap_in(
                                    SharedString::from(format!("chev-{id}-{open}")),
                                    icon(if open { "minus" } else { "plus" }, 11.0, FAINT),
                                )),
                        ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        haptic::tap();
                        if !this.collapsed.remove(id) {
                            this.collapsed.insert(id);
                        }
                        cx.notify();
                    })),
            )
            .child(reveal(
                SharedString::from(format!("reveal-{id}")),
                open,
                div().pt(px(10.)).child(body),
            ))
            .into_any_element()
    }

    /// `segmented` where some options can't be picked; those are greyed out and ignore clicks.
    pub fn segmented_gated<const N: usize>(
        &self,
        id: &'static str,
        items: [(&'static str, bool); N],
        disabled: [bool; N],
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, usize, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        h_flex()
            .id(id)
            .gap(px(2.))
            .p(px(3.))
            .w_full()
            .rounded(px(R_CONTROL + 1.))
            .sunken()
            .children(
                items
                    .iter()
                    .position(|(_, sel)| *sel)
                    .map(|i| segment_pill(i, N, 3., 2., R_CONTROL - 2.)),
            )
            .children(items.into_iter().zip(disabled).enumerate().map(
                |(i, ((label, sel), off))| {
                    let on = on.clone();
                    if off {
                        return div()
                            .id((id, i))
                            .flex_1()
                            .h(px(26.))
                            .rounded(px(R_CONTROL - 2.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(T_SMALL))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_not_allowed()
                            .opacity(0.35)
                            .text_color(c(FAINT))
                            .child(label);
                    }
                    div()
                        .id((id, i))
                        .flex_1()
                        .h(px(26.))
                        .rounded(px(R_CONTROL - 2.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(T_SMALL))
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .when(sel, |d| d.text_color(c(TEXT)))
                        .when(!sel, |d| {
                            d.text_color(c(FAINT)).hover(|s| s.text_color(c(TEXT)))
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !sel {
                                haptic::play(haptic::Haptic::Tick);
                            }
                            on(this, i, cx)
                        }))
                },
            ))
            .into_any_element()
    }

    /// Square image/icon tile with a selection ring.
    pub fn tile(
        &self,
        id: impl Into<ElementId>,
        selected: bool,
        w: f32,
        h: f32,
        content: impl IntoElement,
    ) -> Stateful<Div> {
        // A mounted print: the picture sits inside a thin mat; the selected one is ringed in
        // ember with a gap, like a frame lifted off the wall.
        div()
            .id(id)
            .relative()
            .w(px(w))
            .h(px(h))
            .rounded(px(R_CONTROL))
            .p(px(2.))
            .cursor_pointer()
            .bg(c(STACK))
            .shadow(style::lift())
            .border_1()
            .border_color(if selected { c(SIGNAL) } else { ca(0xffffff10) })
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(
                div()
                    .size_full()
                    .rounded(px(R_CONTROL - 3.))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(content),
            )
            .child(veil(
                R_CONTROL - 1.,
                if selected {
                    Hover::None
                } else {
                    Hover::Ring(ca(0xffffff40), 1.)
                },
            ))
    }

    pub fn pos_grid(
        &self,
        target: PosTarget,
        at: (f32, f32),
        snap3: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let key = bkey("posgrid", target as u32);
        let (rows, cols) = (3usize, 5usize);
        let dots = (0..rows * cols).map(move |i| {
            let (r, c_) = (i / cols, i % cols);
            div()
                .absolute()
                .left(relative((c_ as f32 + 0.5) / cols as f32))
                .top(relative((r as f32 + 0.5) / rows as f32))
                .ml(px(-1.))
                .mt(px(-1.))
                .size(px(2.))
                .rounded_full()
                .bg(c(FAINT))
        });
        let (fx, fy) = if snap3 {
            ((at.0 + 0.5) / 3.0, (at.1 + 0.5) / 3.0)
        } else {
            at
        };
        div()
            .id(("posgrid", target as usize))
            .relative()
            .w_full()
            .h(px(84.))
            .rounded(px(R_CONTROL))
            .sunken()
            .cursor_pointer()
            .child(self.track(key))
            .children(dots)
            // The puck: a raised key with an ember core, gliding between spots.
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.begin_position(target, e.position, cx)
                }),
            )
    }

    pub fn swatch(&self, color: Rgb, size: f32) -> Div {
        div()
            .size(px(size))
            .rounded_full()
            .bg(raw(color.u32()))
            .border_1()
            .border_color(ca(0xffffff26))
            .shadow(style::lift())
    }

    pub fn thumb_img(&self, path: std::path::PathBuf) -> impl IntoElement {
        img(path).size_full().object_fit(ObjectFit::Cover)
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.project.mode == mode {
            return;
        }
        if mode == Mode::Motion
            && !self.project.annotations.is_empty()
            && self.project.annotations.iter().any(|a| a.time.is_none())
        {
            // Static annotations are flattened when switching to Motion; the reference warns first.
            self.confirm_flatten = true;
            cx.notify();
            return;
        }
        self.edit(cx, |p| {
            p.mode = mode;
            p.ensure_still_timeline();
        });
        self.panel = Panel::Zoom;
        self.tl_fit_pending = true;
        if mode == Mode::Motion {
            self.start_glaze();
        }
    }

    /// Replay the light sweep over the canvas (a new generation restarts the animation).
    pub fn start_glaze(&mut self) {
        self.glaze = Some(self.glaze.map_or(0, |g| g.wrapping_add(1)));
    }

    /// A bright diagonal band that sweeps once across the canvas, like light glancing off glass.
    /// Built from horizontal strips, each shifted a little, since GPUI can't rotate elements.
    fn glaze_overlay(&self) -> Option<AnyElement> {
        const ROWS: usize = 28;
        const SHEAR: f32 = 0.55; // band x-shift from top to bottom, as a fraction of height
        let generation = self.glaze?;
        let canvas = self.canvas_rect()?;
        let area = self.bounds_of(bkey("preview", 0))?;
        let (w, h) = (f32::from(canvas.size.width), f32::from(canvas.size.height));
        if w < 1.0 || h < 1.0 {
            return None;
        }
        let band = (w * 0.22).max(60.0);
        let shear = h * SHEAR;
        let row_h = h / ROWS as f32;
        let travel = w + band + shear;
        let rows = (0..ROWS).map(|i| {
            let shift = shear * (1.0 - i as f32 / (ROWS - 1) as f32);
            // Dithered light: the band is a printed sheen, densest along its spine.
            let half = |dir: dither_core::Direction| {
                div()
                    .relative()
                    .w(px(band / 2.0))
                    .h_full()
                    .child(dither::ramp(dir, 0.0, 0.7, raw(0xffffff).opacity(0.75)).cell(3.))
            };
            div()
                .absolute()
                .top(px(i as f32 * row_h))
                .left(px(shift))
                .h(px(row_h + 1.0))
                .flex()
                .child(half(dither_core::Direction::Right))
                .child(half(dither_core::Direction::Left))
        });
        let sweep = div()
            .absolute()
            .top_0()
            .h_full()
            .w(px(band + shear))
            .children(rows)
            .with_animation(
                ("glaze", generation as usize),
                Animation::new(std::time::Duration::from_millis(750)).with_easing(ease_in_out),
                move |d, t| {
                    // Fade in and out at the ends so the band never pops at the edges.
                    let fade = (t * 5.0).min((1.0 - t) * 5.0).clamp(0.0, 1.0);
                    d.left(px(-band - shear + travel * t)).opacity(fade)
                },
            );
        Some(
            div()
                .absolute()
                .left(canvas.origin.x - area.origin.x)
                .top(canvas.origin.y - area.origin.y)
                .w(px(w))
                .h(px(h))
                .overflow_hidden()
                .child(sweep)
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------ preview

    pub(super) fn preview(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let canvas_rect = self.canvas_rect();
        let a = self.project.canvas_aspect();
        let img_el = match &self.frame {
            Some(f) => img(f.clone())
                .w_full()
                .h_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div().into_any_element(),
        };
        let err = self.frame_error.clone();
        div()
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            // The stage light and vignette live on the editor root (see `stage`); the preview
            // only keeps the canvas clear of the islands around it.
            .py(px(10.))
            .px(px(24.))
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(self.track(bkey("preview", 0)))
                    // Out of flow, so the frame never sizes the area it is fitted into. In
                    // flow, a canvas taller than the area (padding 0 takes the window's aspect)
                    // grew the area past its bottom edge and the window was cut off.
                    .child(div().absolute().inset_0().child(img_el))
                    .children(self.glaze_overlay())
                    .when_some(err, |d, e| {
                        d.child(
                            div()
                                .absolute()
                                .size_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    h_flex()
                                        .max_w(px(420.))
                                        .p_4()
                                        .gap(px(10.))
                                        .items_start()
                                        .rounded(px(R_PLATE))
                                        .floating(PANEL)
                                        .text_size(px(T_BODY))
                                        .text_color(c(TEXT))
                                        .child(icon("triangle-alert", 15.0, DANGER))
                                        .child(e),
                                ),
                        )
                    })
                    .children(self.annotation_overlays(canvas_rect, cx))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, window, cx| {
                            this.preview_mouse_down(e, window, cx)
                        }),
                    ),
            )
            .child(div().hidden().child(format!("{}x{}", a.w, a.h)))
    }

    // ------------------------------------------------------------ inspector

    /// The panels this capture offers, in order.
    pub(super) fn panels(&self) -> Vec<(Panel, &'static str)> {
        let motion = self.project.mode == Mode::Motion;
        let is_video = self.is_video();
        let mut v = Vec::new();
        // Recordings zoom from the timeline, so only stills get the Zoom panel.
        if !is_video {
            v.push((Panel::Zoom, "magnifying-glass-plus-fill"));
        }
        v.push((Panel::Background, "image-fill"));
        v.push((Panel::Window, "app-window-fill"));
        if is_video || motion {
            v.push((Panel::Cursor, "cursor-fill"));
        }
        // No camera track, no camera panel: a greyed-out button would just be dead weight.
        if is_video && self.project.source.has_camera {
            v.push((Panel::Camera, "webcam-fill"));
        }
        v.push((Panel::Layout, "layout-fill"));
        v
    }

    pub fn panel_title(p: Panel) -> &'static str {
        match p {
            Panel::Zoom => "Zoom",
            Panel::Background => "Background",
            Panel::Window => "Window",
            Panel::Cursor => "Cursor",
            Panel::Camera => "Camera",
            Panel::Layout => "Canvas",
        }
    }
}
