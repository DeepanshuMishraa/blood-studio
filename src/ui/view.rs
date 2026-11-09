//! Editor rendering: top bar, preview, rail and shared widgets.

use super::editor::*;
use super::params::Param;
use super::*;
use crate::project::Mode;
use crate::project::*;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;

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
        h_flex()
            .h(px(30.))
            .items_center()
            .justify_between()
            .child(div().text_size(px(T_BODY)).text_color(c(TEXT)).child(label))
            .child(
                Switch::new(id)
                    .checked(on)
                    .color(c(TEXT))
                    .on_change(cx.listener(move |this, v: &bool, _, cx| {
                        let v = *v;
                        haptic::tap();
                        this.edit(cx, |p| f(p, v));
                    })),
            )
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
        v_flex()
            .pb(px(6.))
            .child(
                h_flex()
                    .id(SharedString::from(format!("section-{id}")))
                    .h(px(24.))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .group("section-head")
                    .child(
                        div()
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(TEXT))
                            .child(title),
                    )
                    .child(
                        h_flex().gap(px(6.)).items_center().children(action).child(
                            div()
                                .size(px(20.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(if open { 0.0 } else { 1.0 })
                                .group_hover("section-head", |s| s.opacity(1.0).bg(ca(0xffffff0f)))
                                .child(icon(
                                    if open { "chevron-up" } else { "chevron-down" },
                                    12.0,
                                    FAINT,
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
            .p(px(2.))
            .w_full()
            .rounded(px(10.))
            .sunken()
            .children(
                items
                    .iter()
                    .position(|(_, sel)| *sel)
                    .map(|i| segment_pill(i, N, 2., 2., 8.)),
            )
            .children(items.into_iter().zip(disabled).enumerate().map(
                |(i, ((label, sel), off))| {
                    let on = on.clone();
                    if off {
                        return div()
                            .id((id, i))
                            .flex_1()
                            .h(px(26.))
                            .rounded(px(8.))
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
                        .rounded(px(8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(T_SMALL))
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .when(sel, |d| d.text_color(c(TEXT)))
                        .when(!sel, |d| {
                            d.text_color(c(MUTED)).hover(|s| s.text_color(c(TEXT)))
                        })
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !sel {
                                haptic::tap();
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
        div()
            .id(id)
            .w(px(w))
            .h(px(h))
            .rounded(px(8.))
            .overflow_hidden()
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .bg(c(0x3f3f46))
            .border_2()
            .border_color(c(if selected { ACCENT } else { 0x3f3f46 }))
            .shadow(style::lift())
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(content)
            .child(veil(
                6.,
                if selected {
                    Hover::None
                } else {
                    Hover::Ring(c(0x71717a), 2.)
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
                .size(px(2.))
                .rounded_full()
                .bg(c(0x6b6b74))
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
            .rounded(px(8.))
            .bg(c(0x36363c))
            .cursor_pointer()
            .child(self.track(key))
            .children(dots)
            .child(
                div()
                    .absolute()
                    .left(relative(fx))
                    .top(relative(fy))
                    .ml(px(-8.))
                    .mt(px(-8.))
                    .size(px(16.))
                    .rounded_full()
                    .bg(c(ACCENT))
                    .border_2()
                    .border_color(c(0xe4e4e7)),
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
            .rounded(px(5.))
            .bg(raw(color.u32()))
            .border_1()
            .border_color(c(0x52525b))
    }

    pub fn thumb_img(&self, path: std::path::PathBuf) -> impl IntoElement {
        img(path).size_full().object_fit(ObjectFit::Cover)
    }

    // ------------------------------------------------------------ top bar

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let is_shot = self.project.source.kind == SourceKind::Screenshot;
        let static_sel = self.project.mode == Mode::Static;
        let name = self.project.name.clone();
        let ghost_btn = |id: &'static str| {
            h_flex()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .gap(px(6.))
                .items_center()
                .rounded(px(7.))
                .cursor_pointer()
                .text_size(px(T_LABEL))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(TEXT))
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                .child(veil(7., Hover::Ink))
        };
        h_flex()
            .h(px(52.))
            .w_full()
            .pl(px(88.))
            .pr(px(12.))
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::MEDIUM)
                            .max_w(px(280.))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(c(TEXT))
                            .child(name),
                    )
                    .child(
                        div()
                            .id("delete")
                            .size(px(26.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .group("del")
                            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                            .child(veil(7., Hover::Ink))
                            .child(
                                icon("trash-fill", 16.0, FAINT)
                                    .group_hover("del", |s| s.text_color(c(DANGER))),
                            )
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new("Delete capture")
                                    .build(window, cx)
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.delete_capture(window, cx)),
                            ),
                    ),
            )
            .child(div().when(is_shot, |d| {
                d.child(
                    h_flex()
                        .p(px(2.))
                        .gap(px(2.))
                        .rounded(px(9.))
                        .sunken()
                        .child(segment_pill(if static_sel { 0 } else { 1 }, 2, 2., 2., 8.))
                        .child(self.mode_pill("static", "Static", static_sel, Mode::Static, cx))
                        .child(self.mode_pill("motion", "Motion", !static_sel, Mode::Motion, cx)),
                )
            }))
            .child(
                h_flex()
                    .flex_1()
                    .justify_end()
                    .gap(px(6.))
                    .items_center()
                    .child(
                        ghost_btn("crop")
                            .when(self.crop_mode, |d| d.bg(ca(0xffffff14)))
                            .child(icon("crop-fill", 16.0, MUTED))
                            .child("Crop")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_crop(cx))),
                    )
                    .child(
                        h_flex()
                            .h(px(28.))
                            .rounded(px(7.))
                            .raised()
                            .child(
                                div()
                                    .id("export")
                                    .h_full()
                                    .pl(px(12.))
                                    .pr(px(10.))
                                    .flex()
                                    .items_center()
                                    .text_size(px(T_LABEL))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(c(TEXT))
                                    .rounded_l(px(7.))
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                    .child(veil(7., Hover::Ink).corners(6., 0., 0., 6.))
                                    .child("Export")
                                    .on_click(cx.listener(|this, _, _, cx| this.open_export(cx))),
                            )
                            .child(div().w(px(1.)).h(px(14.)).bg(ca(HAIRLINE)))
                            .child(
                                div()
                                    .id("export-menu")
                                    .h_full()
                                    .w(px(24.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_r(px(7.))
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                    .child(veil(7., Hover::Ink).corners(0., 6., 6., 0.))
                                    .child(icon("chevron-down", 13.0, MUTED))
                                    .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                                        this.menu = if this.menu == Some(Popup::Export) {
                                            None
                                        } else {
                                            Some(Popup::Export)
                                        };
                                        this.menu_pos = e.position();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .id("done")
                            .h(px(28.))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .raised_on(BLUE)
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(0xffffff))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                            .child(veil(7., Hover::Wash(c(0xffffff))))
                            .child("Done")
                            .on_click(cx.listener(|_, _, window, _| window.remove_window())),
                    ),
            )
    }

    fn mode_pill(
        &self,
        id: &'static str,
        label: &'static str,
        sel: bool,
        mode: Mode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .id(id)
            .h(px(24.))
            .w(px(64.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(T_SMALL))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .text_color(c(if sel { TEXT } else { FAINT }))
            .hover(|s| s.text_color(c(TEXT)))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !sel {
                    haptic::tap();
                }
                this.set_mode(mode, cx)
            }))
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
            let half = |from: u32, to: u32| {
                div().w(px(band / 2.0)).h_full().bg(linear_gradient(
                    90.,
                    linear_color_stop(ca(from), 0.0),
                    linear_color_stop(ca(to), 1.0),
                ))
            };
            div()
                .absolute()
                .top(px(i as f32 * row_h))
                .left(px(shift))
                .h(px(row_h + 1.0))
                .flex()
                .child(half(0xffffff00, 0xffffff8c))
                .child(half(0xffffff8c, 0xffffff00))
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

    fn preview(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
            .pt(px(8.))
            .pb(px(16.))
            .px(px(28.))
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
                                    div()
                                        .max_w(px(420.))
                                        .p_4()
                                        .rounded(px(10.))
                                        .bg(c(PANEL))
                                        .text_size(px(T_BODY))
                                        .text_color(c(TEXT))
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

    // ------------------------------------------------------------ rail

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let motion = self.project.mode == Mode::Motion;
        let is_video = self.is_video();
        // Recordings zoom from the timeline, so only stills get the Zoom panel.
        let mut items: Vec<(Panel, &'static str, bool)> = if is_video {
            vec![]
        } else {
            vec![(Panel::Zoom, "magnifying-glass-plus-fill", true)]
        };
        items.push((Panel::Background, "image-fill", true));
        items.push((Panel::Window, "app-window-fill", true));
        let motion_items: Vec<(Panel, &'static str, bool)> = if is_video {
            let mut v = vec![(Panel::Cursor, "cursor-fill", true)];
            // No camera track, no camera panel: a greyed-out button would just be dead weight.
            if self.project.source.has_camera {
                v.push((Panel::Camera, "webcam-fill", true));
            }
            v
        } else if motion {
            vec![(Panel::Cursor, "cursor-fill", true)]
        } else {
            vec![]
        };
        let tip = |p: Panel| match p {
            Panel::Zoom => "Zoom",
            Panel::Background => "Background",
            Panel::Window => "Window style",
            Panel::Cursor => "Cursor",
            Panel::Camera => "Camera",
            Panel::Layout => "Canvas size",
        };
        let rail_btn =
            |cx: &mut Context<Self>, (panel, name, enabled): (Panel, &'static str, bool)| {
                let sel = self.panel == panel;
                let label = tip(panel);
                div()
                    .id(("rail", panel as usize))
                    .size(px(42.))
                    .rounded(px(11.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(enabled && !sel, |d| {
                        d.cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    })
                    .when(enabled, |d| {
                        d.child(veil(11., Hover::Ink).selected(sel, BLUE).disabled(sel))
                    })
                    .when(!enabled, |d| d.opacity(0.35))
                    .child(icon(name, 20.0, if sel { 0xffffff } else { FAINT }))
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
                    })
                    .when(enabled, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.panel = panel;
                            cx.notify();
                        }))
                    })
            };
        let divider = || {
            div()
                .w(px(20.))
                .h(px(2.))
                .rounded_full()
                .bg(ca(HAIRLINE))
                .my(px(4.))
        };
        let mut col = v_flex()
            .gap(px(6.))
            .items_center()
            .p(px(5.))
            .rounded(px(16.))
            .bg(c(PANEL))
            .border_1()
            .border_color(ca(0xffffff0a))
            .h_auto();
        for it in items.drain(..) {
            col = col.child(rail_btn(cx, it));
        }
        if !motion_items.is_empty() {
            col = col.child(divider());
            for it in motion_items {
                col = col.child(rail_btn(cx, it));
            }
        }
        col = col
            .child(divider())
            .child(rail_btn(cx, (Panel::Layout, "layout-fill", true)));
        div().h_full().pt(px(8.)).pr(px(8.)).child(col)
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(self.preview(cx))
            .child(self.rail(cx))
            .child(
                div()
                    .w(px(280.))
                    .h_full()
                    .pt(px(8.))
                    .pr(px(12.))
                    .pb(px(12.))
                    .child(
                        div()
                            .id("inspector")
                            .size_full()
                            .rounded(px(13.))
                            .bg(c(PANEL))
                            .border_1()
                            .border_color(ca(0xffffff0a))
                            .px(px(14.))
                            .pt(px(12.))
                            .pb(px(12.))
                            .overflow_y_scroll()
                            .child(
                                // A new panel settles in: a short fade with a slight rise.
                                div().child(self.inspector(cx)).with_animation(
                                    ("panel-in", self.panel as usize),
                                    Animation::new(std::time::Duration::from_millis(220))
                                        .with_easing(ease_out_quint()),
                                    |d, t| d.opacity(t).mt(px(6. * (1. - t))),
                                ),
                            ),
                    ),
            );
        let bottom = if self.has_timeline() {
            self.timeline(window, cx).into_any_element()
        } else {
            self.tool_bar(cx).into_any_element()
        };
        v_flex()
            .id("editor-root")
            .font_family(SANS)
            .relative()
            .key_context("Editor")
            .track_focus(&self.focus)
            .size_full()
            .bg(c(BASE))
            .text_color(c(TEXT))
            .text_size(px(T_BODY))
            .on_key_down(
                cx.listener(|this, e: &KeyDownEvent, window, cx| this.key_down(e, window, cx)),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.drag.is_some() {
                    this.on_mouse_move(e.position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.on_mouse_up(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.on_mouse_up(cx)),
            )
            .child(self.top_bar(cx))
            .child(body)
            .child(bottom)
            .children(self.overlays(cx))
    }
}
