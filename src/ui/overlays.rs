//! Floating UI: menus, dialogs, progress, toasts and the colour picker.

use super::editor::*;
use super::inspector::ColorTarget;
use super::*;
use crate::export::{ImageFormat, VideoFormat};
use crate::project::*;
use crate::project::{Fill, Mode};
use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Rgb {
    let h = (h.rem_euclid(1.0)) * 6.0;
    let (i, f) = (h.floor() as i32, h - h.floor());
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Rgb(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    )
}

pub fn rgb_to_hsv(c: Rgb) -> (f32, f32, f32) {
    let (r, g, b) = (c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let d = mx - mn;
    let h = if d == 0.0 {
        0.0
    } else if mx == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if mx == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h, if mx == 0.0 { 0.0 } else { d / mx }, mx)
}

const SPEEDS: [f32; 8] = [1.0, 1.2, 1.4, 1.6, 1.8, 2.0, 3.0, 4.0];

impl Editor {
    // ------------------------------------------------------------ colour targets

    pub fn color_get(&self, t: ColorTarget) -> Rgb {
        let a = &self.project.appearance;
        match t {
            ColorTarget::Fill => {
                if let Fill::Color(c) = a.background.fill {
                    c
                } else {
                    Rgb::WHITE
                }
            }
            ColorTarget::GradFrom => {
                if let Fill::Gradient { from, .. } = a.background.fill {
                    from
                } else {
                    Rgb::BLACK
                }
            }
            ColorTarget::GradTo => {
                if let Fill::Gradient { to, .. } = a.background.fill {
                    to
                } else {
                    Rgb::WHITE
                }
            }
            ColorTarget::Border => a.border.color,
            ColorTarget::CamBorder => self
                .project
                .camera
                .border
                .as_ref()
                .map(|b| b.color)
                .unwrap_or(Rgb::WHITE),
            ColorTarget::CamFill => {
                if let Fill::Color(c) = self.project.camera.removal.replacement {
                    c
                } else {
                    Rgb::WHITE
                }
            }
            ColorTarget::CamGradFrom => {
                if let Fill::Gradient { from, .. } = self.project.camera.removal.replacement {
                    from
                } else {
                    Rgb::BLACK
                }
            }
            ColorTarget::CamGradTo => {
                if let Fill::Gradient { to, .. } = self.project.camera.removal.replacement {
                    to
                } else {
                    Rgb::WHITE
                }
            }
            ColorTarget::Annotation => Rgb::WHITE,
        }
    }

    fn color_apply(&mut self, t: ColorTarget, col: Rgb, continuing: bool, cx: &mut Context<Self>) {
        let f = move |p: &mut Project| match t {
            ColorTarget::Fill => p.appearance.background.fill = Fill::Color(col),
            ColorTarget::GradFrom => {
                if let Fill::Gradient { from, .. } = &mut p.appearance.background.fill {
                    *from = col;
                }
            }
            ColorTarget::GradTo => {
                if let Fill::Gradient { to, .. } = &mut p.appearance.background.fill {
                    *to = col;
                }
            }
            ColorTarget::Border => p.appearance.border.color = col,
            ColorTarget::CamBorder => {
                if let Some(b) = p.camera.border.as_mut() {
                    b.color = col;
                }
            }
            ColorTarget::CamFill => p.camera.removal.replacement = Fill::Color(col),
            ColorTarget::CamGradFrom => {
                if let Fill::Gradient { from, .. } = &mut p.camera.removal.replacement {
                    *from = col;
                }
            }
            ColorTarget::CamGradTo => {
                if let Fill::Gradient { to, .. } = &mut p.camera.removal.replacement {
                    *to = col;
                }
            }
            ColorTarget::Annotation => {}
        };
        if continuing {
            self.edit_continuing(cx, f);
        } else {
            self.edit(cx, f);
        }
        if matches!(
            t,
            ColorTarget::CamFill | ColorTarget::CamGradFrom | ColorTarget::CamGradTo
        ) {
            self.ensure_mask(cx);
        }
    }

    pub fn open_color_picker(&mut self, t: ColorTarget, id: &'static str, cx: &mut Context<Self>) {
        if self.open_picker.map(|(x, _)| x) == Some(t) {
            self.open_picker = None;
        } else {
            let col = self.color_get(t);
            self.picker_hsv = rgb_to_hsv(col);
            self.open_picker = Some((t, id));
            self.pending_hex = Some(col.hex());
        }
        cx.notify();
    }

    pub fn color_drag(
        &mut self,
        t: ColorTarget,
        hue: bool,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let (mut h, mut s, mut v) = self.picker_hsv;
        if hue {
            if let Some(f) = self.frac_x(bkey("picker-hue", 0), pos.x) {
                h = f.min(0.9999);
            }
        } else if let Some((fx, fy)) = self.frac_xy(bkey("picker-sv", 0), pos) {
            s = fx;
            v = 1.0 - fy;
        }
        self.picker_hsv = (h, s, v);
        let col = hsv_to_rgb(h, s, v);
        self.pending_hex = Some(col.hex());
        self.color_apply(t, col, true, cx);
    }

    pub fn apply_hex(&mut self, text: &str, cx: &mut Context<Self>) {
        if let (Some((t, _)), Some(col)) = (self.open_picker, Rgb::parse(text)) {
            self.picker_hsv = rgb_to_hsv(col);
            self.color_apply(t, col, true, cx);
        }
    }

    fn color_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (target, _) = self.open_picker?;
        let (h, s, v) = self.picker_hsv;
        let hue_col = hsv_to_rgb(h, 1.0, 1.0);
        let hue_stops: Vec<u32> = (0..7)
            .map(|i| hsv_to_rgb(i as f32 / 6.0, 1.0, 1.0).u32())
            .collect();
        let hue_bar = h_flex()
            .absolute()
            .size_full()
            .rounded(px(6.))
            .overflow_hidden()
            .children((0..6).map(|i| {
                div().flex_1().h_full().bg(linear_gradient(
                    90.,
                    linear_color_stop(c(hue_stops[i]), 0.),
                    linear_color_stop(c(hue_stops[i + 1]), 1.),
                ))
            }));
        Some(
            v_flex()
                .id("picker")
                .absolute()
                .right(px(340.))
                .top(px(110.))
                .w(px(220.))
                .gap_2()
                .p_3()
                .rounded(px(12.))
                .bg(c(0x0c0c0e))
                .border_1()
                .border_color(c(0x2f2f33))
                .shadow_lg()
                .child(
                    div()
                        .id("picker-sv")
                        .relative()
                        .w_full()
                        .h(px(140.))
                        .rounded(px(8.))
                        .overflow_hidden()
                        .cursor_crosshair()
                        .bg(c(hue_col.u32()))
                        .child(self.track(bkey("picker-sv", 0)))
                        .child(div().absolute().size_full().bg(linear_gradient(
                            90.,
                            linear_color_stop(ca(0xffffffff), 0.),
                            linear_color_stop(ca(0xffffff00), 1.),
                        )))
                        .child(div().absolute().size_full().bg(linear_gradient(
                            180.,
                            linear_color_stop(ca(0x00000000), 0.),
                            linear_color_stop(ca(0x000000ff), 1.),
                        )))
                        .child(
                            div()
                                .absolute()
                                .left(relative(s))
                                .top(relative(1.0 - v))
                                .ml(px(-6.))
                                .mt(px(-6.))
                                .size(px(12.))
                                .rounded_full()
                                .border_2()
                                .border_color(c(0xffffff)),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                this.snapshot_for_undo();
                                this.drag = Some(Drag::ColorSv(target));
                                this.color_drag(target, false, e.position, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .id("picker-hue")
                        .relative()
                        .w_full()
                        .h(px(14.))
                        .cursor_pointer()
                        .child(self.track(bkey("picker-hue", 0)))
                        .child(hue_bar)
                        .child(
                            div()
                                .absolute()
                                .left(relative(h))
                                .top(px(-1.))
                                .ml(px(-6.))
                                .size(px(16.))
                                .rounded_full()
                                .border_2()
                                .border_color(c(0xffffff))
                                .bg(c(hue_col.u32())),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                this.snapshot_for_undo();
                                this.drag = Some(Drag::ColorHue(target));
                                this.color_drag(target, true, e.position, cx);
                            }),
                        ),
                )
                .child(Input::new(&self.hex_input))
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------ menus

    fn menu_item(
        &self,
        id: impl Into<ElementId>,
        label: &str,
        enabled: bool,
        checked: bool,
        shortcut: Option<&'static str>,
        danger: bool,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(28.))
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .rounded(px(6.))
            .text_size(px(12.))
            .text_color(c(if !enabled {
                0x52525b
            } else if danger {
                DANGER
            } else {
                TEXT
            }))
            .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(c(0x2a2a2e))))
            .child(h_flex().gap_2().items_center().child(label.to_string()))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .children(
                        shortcut.map(|s| div().text_color(c(FAINT)).text_size(px(10.)).child(s)),
                    )
                    .when(checked, |d| d.child(icon("check", 12.0, MUTED))),
            )
    }

    fn popup(&self, x: f32, y: f32, w: f32) -> Div {
        v_flex()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .p(px(5.))
            .rounded(px(12.))
            .bg(c(0x09090b))
            .border_1()
            .border_color(c(0x27272a))
            .shadow_lg()
    }

    fn menus(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(menu) = self.menu else { return vec![] };
        let (mx, my) = (f32::from(self.menu_pos.x), f32::from(self.menu_pos.y));
        let mut out = vec![];
        // Click-away catcher.
        out.push(
            div()
                .id("menu-catcher")
                .absolute()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        cx.notify();
                    }),
                )
                .into_any_element(),
        );
        match menu {
            Popup::Export => {
                out.push(
                    self.popup((mx - 150.0).max(8.0), my + 14.0, 190.0)
                        .child(
                            self.menu_item("m-clip", "Clipboard", true, false, None, false)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.export_to_clipboard(cx)),
                                ),
                        )
                        .child(self.menu_item(
                            "m-link",
                            "Create share link",
                            false,
                            false,
                            None,
                            false,
                        ))
                        .child(
                            self.menu_item("m-share", "Share", true, false, None, false)
                                .on_click(cx.listener(|this, _, _, cx| this.share_sheet(cx))),
                        )
                        .into_any_element(),
                );
            }
            Popup::Preview => {
                let q = self.preview_quality;
                let mode = |id: &'static str,
                            label: &'static str,
                            v: f32,
                            on: bool,
                            cx: &mut Context<Self>| {
                    div()
                        .id(id)
                        .flex_1()
                        .h(px(26.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .bg(c(if on { 0x3f3f46 } else { 0x0c0c0e }))
                        .text_color(c(if on { TEXT } else { MUTED }))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.preview_quality = v;
                            this.dirty = true;
                            cx.notify();
                        }))
                };
                out.push(
                    self.popup((mx - 260.0).max(8.0), my + 14.0, 300.0)
                        .p_3()
                        .gap_2()
                        .child(div().text_size(px(11.)).child("Preview mode"))
                        .child(h_flex().p(px(3.)).rounded(px(9.)).bg(c(0x18181b)).child(mode("pq-sharp", "Sharp", 1.5, q > 1.2, cx)).child(mode("pq-bal", "Balanced", 1.0, (0.8..=1.2).contains(&q), cx)).child(mode("pq-fast", "Fast", 0.6, q < 0.8, cx)))
                        .child(div().text_size(px(10.)).text_color(c(FAINT)).child("Renders the editor preview with extra detail for sharper motion edits."))
                        .child(h_flex().justify_between().items_center().child(div().text_size(px(11.)).child("Low power mode")).child(gpui_kit::component::switch::Switch::new("low-power").checked(self.low_power).on_change(cx.listener(|this, v: &bool, _, cx| {
                            this.low_power = *v;
                            this.dirty = true;
                            cx.notify();
                        }))))
                        .child(div().text_size(px(10.)).text_color(c(FAINT)).child("Caps live playback at 30 FPS and lowers preview resolution. Exports are unaffected."))
                        .into_any_element(),
                );
            }
            Popup::Shapes => {
                let items = [
                    ("sh-rect", "Rectangle", "square", ShapeKind::Rect),
                    ("sh-ell", "Ellipse", "circle", ShapeKind::Ellipse),
                    ("sh-line", "Line", "minus", ShapeKind::Line),
                    ("sh-arrow", "Arrow", "arrow-up-right", ShapeKind::Arrow),
                ];
                let mut p = self.popup((mx - 40.0).max(8.0), (my - 150.0).max(8.0), 150.0);
                for (id, label, ic, kind) in items {
                    p = p.child(
                        h_flex()
                            .id(id)
                            .h(px(28.))
                            .px_3()
                            .gap_2()
                            .items_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(c(0x2a2a2e)))
                            .child(icon(ic, 13.0, MUTED))
                            .child(div().text_size(px(12.)).child(label))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_tool(Tool::Shape(kind), cx)
                            })),
                    );
                }
                out.push(p.into_any_element());
            }
            Popup::Segment(i) => {
                let seg = self.project.segments.get(i).copied();
                let n = self.project.segments.len();
                let hidden = seg.map(|s| s.hide_cursor).unwrap_or(false);
                let trimmed = seg
                    .map(|s| s.start > 0.001 || s.end < self.project.source.duration - 0.001)
                    .unwrap_or(false);
                let mut p = self
                    .popup(mx, my, 210.0)
                    .child(
                        self.menu_item("sg-speed", "Speed", true, false, None, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = Some(Popup::Speed(i));
                                cx.notify();
                            })),
                    )
                    .child(div().h(px(1.)).my_1().bg(c(0x2a2a2e)))
                    .child(
                        self.menu_item("sg-hide", "Hide cursor", true, hidden, None, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.edit(cx, |p| {
                                    if let Some(s) = p.segments.get_mut(i) {
                                        s.hide_cursor = !s.hide_cursor;
                                    }
                                });
                            })),
                    )
                    .child(
                        self.menu_item(
                            "sg-split",
                            "Split at current time",
                            true,
                            false,
                            Some("C"),
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.menu = None;
                            this.split_at_playhead(cx);
                        })),
                    )
                    .child(div().h(px(1.)).my_1().bg(c(0x2a2a2e)))
                    .child(
                        self.menu_item("sg-clear", "Clear trims", trimmed, false, None, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.edit(cx, |p| p.clear_trims(i));
                            })),
                    )
                    .child(
                        self.menu_item("sg-next", "Merge with next", i + 1 < n, false, None, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.edit(cx, |p| {
                                    p.merge_with_next(i);
                                });
                            })),
                    )
                    .child(
                        self.menu_item("sg-prev", "Merge with previous", i > 0, false, None, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.edit(cx, |p| {
                                    p.merge_with_next(i - 1);
                                });
                            })),
                    )
                    .child(div().h(px(1.)).my_1().bg(c(0x2a2a2e)))
                    .child(
                        self.menu_item("sg-remove", "Remove", n > 1, false, None, true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.edit(cx, |p| {
                                    p.remove_segment(i);
                                });
                            })),
                    );
                out.push(p.into_any_element());
            }
            Popup::Speed(i) => {
                let cur = self.project.segments.get(i).map(|s| s.speed).unwrap_or(1.0);
                let mut p = self.popup(mx + 214.0, my, 120.0);
                for (k, sp) in SPEEDS.iter().enumerate() {
                    let sp = *sp;
                    if k == 6 {
                        p = p.child(div().h(px(1.)).my_1().bg(c(0x2a2a2e)));
                    }
                    p = p.child(
                        self.menu_item(
                            ("speed", k),
                            &format!("{sp}x"),
                            true,
                            (cur - sp).abs() < 0.01,
                            None,
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.edit(cx, |pr| {
                                if let Some(s) = pr.segments.get_mut(i) {
                                    s.speed = sp;
                                }
                            });
                        })),
                    );
                }
                // Keep the parent menu visible beside the submenu.
                out.push(
                    self.popup(mx, my, 210.0)
                        .child(self.menu_item("sg-speed2", "Speed", true, false, None, false))
                        .into_any_element(),
                );
                out.push(p.into_any_element());
            }
        }
        out
    }

    pub fn share_sheet(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        if self.is_video() {
            self.toast(
                "Export the video first, then share the saved file from Finder.".into(),
                cx,
            );
            return;
        }
        let tmp = std::env::temp_dir().join(format!("{}.png", self.export_name.replace('/', "-")));
        match crate::export::export_image(
            &self.app.renderer,
            &self.dir,
            &self.project,
            1.0,
            ImageFormat::Png,
            &tmp,
        ) {
            Ok(()) => {
                let _ = std::process::Command::new("open")
                    .arg("-R")
                    .arg(&tmp)
                    .spawn();
            }
            Err(e) => self.toast(e.to_string(), cx),
        }
    }

    // ------------------------------------------------------------ dialogs

    fn modal(&self, body: impl IntoElement) -> Div {
        div()
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(ca(0x000000a0))
            .child(body)
    }

    fn dialog_btn(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        danger: bool,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(32.))
            .px_5()
            .rounded(px(9.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.))
            .cursor_pointer()
            .bg(c(if danger {
                DANGER
            } else if primary {
                ACCENT
            } else {
                STACK
            }))
            .text_color(c(if primary || danger { ON_ACCENT } else { TEXT }))
            .font_weight(FontWeight::MEDIUM)
            .hover(|s| s.opacity(0.9))
            .active(|s| s.opacity(0.75))
            .child(label)
    }

    fn export_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        match &self.export_ui {
            ExportUi::Closed => None,
            ExportUi::Settings => {
                let video = self.is_video();
                let folders: [(&str, Option<std::path::PathBuf>); 3] = [
                    ("Documents", dirs::document_dir()),
                    ("Desktop", dirs::desktop_dir()),
                    ("Downloads", dirs::download_dir()),
                ];
                let folder_row = h_flex()
                    .gap_1()
                    .children(folders.into_iter().enumerate().map(|(i, (name, dir))| {
                        let on = dir.as_ref() == Some(&self.export_dir);
                        div()
                            .id(("folder", i))
                            .flex_1()
                            .h(px(26.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_size(px(11.))
                            .bg(c(if on { ACCENT_DIM } else { STACK }))
                            .border_1()
                            .border_color(c(if on { ACCENT } else { STACK }))
                            .text_color(c(if on { ACCENT } else { MUTED }))
                            .child(name)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(d) = dir.clone() {
                                    this.export_dir = d;
                                }
                                cx.notify();
                            }))
                    }));
                let fmt_row: AnyElement = if video {
                    let f = self.export_settings.format;
                    self.segmented(
                        "vfmt",
                        [
                            ("MP4", f == VideoFormat::Mp4),
                            ("GIF", f == VideoFormat::Gif),
                        ],
                        cx,
                        |this, i, cx| {
                            this.export_settings.format = if i == 0 {
                                VideoFormat::Mp4
                            } else {
                                VideoFormat::Gif
                            };
                            cx.notify();
                        },
                    )
                    .into_any_element()
                } else {
                    let f = self.image_format;
                    self.segmented(
                        "ifmt",
                        [
                            ("PNG", f == ImageFormat::Png),
                            ("JPEG", f == ImageFormat::Jpeg),
                        ],
                        cx,
                        |this, i, cx| {
                            this.image_format = if i == 0 {
                                ImageFormat::Png
                            } else {
                                ImageFormat::Jpeg
                            };
                            cx.notify();
                        },
                    )
                    .into_any_element()
                };
                let a = self.project.appearance.aspect;
                let sc = self.export_settings.scale;
                Some(
                    self.modal(
                        v_flex()
                            .id("export-dialog")
                            .w(px(420.))
                            .p_5()
                            .gap_3()
                            .rounded(px(14.))
                            .bg(c(0x1d1d20))
                            .border_1()
                            .border_color(c(0x303034))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(if video {
                                        "Export Video"
                                    } else {
                                        "Export Capture"
                                    }),
                            )
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(c(MUTED))
                                            .child("Save as"),
                                    )
                                    .child(Input::new(&self.name_input)),
                            )
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(c(MUTED))
                                            .child("Where"),
                                    )
                                    .child(folder_row),
                            )
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(c(MUTED))
                                            .child("Format"),
                                    )
                                    .child(fmt_row),
                            )
                            .when(video, |d| {
                                d.child(
                                    v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(c(MUTED))
                                                .child(format!("Size ({} x {} at 1x)", a.w, a.h)),
                                        )
                                        .child(self.segmented(
                                            "vscale",
                                            [("1x", sc >= 0.99), ("0.5x", sc < 0.99)],
                                            cx,
                                            |this, i, cx| {
                                                this.export_settings.scale =
                                                    if i == 0 { 1.0 } else { 0.5 };
                                                cx.notify();
                                            },
                                        )),
                                )
                                .child(
                                    v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(c(MUTED))
                                                .child("Frame rate"),
                                        )
                                        .child(self.segmented(
                                            "vfps",
                                            [
                                                ("30 fps", self.export_settings.fps == 30),
                                                ("60 fps", self.export_settings.fps == 60),
                                            ],
                                            cx,
                                            |this, i, cx| {
                                                this.export_settings.fps =
                                                    if i == 0 { 30 } else { 60 };
                                                cx.notify();
                                            },
                                        )),
                                )
                            })
                            .child(
                                h_flex()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        self.dialog_btn("exp-cancel", "Cancel", false, false)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.export_ui = ExportUi::Closed;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        self.dialog_btn("exp-save", "Save", true, false).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                let name =
                                                    this.name_input.read(cx).value().to_string();
                                                if !name.trim().is_empty() {
                                                    this.export_name = name;
                                                }
                                                this.start_export(cx)
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .into_any_element(),
                )
            }
            ExportUi::Running {
                done,
                total,
                bytes,
                remaining,
            } => {
                let frac = (*done as f32 / (*total).max(1) as f32).clamp(0.0, 1.0);
                let mb = *bytes as f64 / 1_048_576.0;
                let rem = *remaining as u64;
                Some(
                    self.modal(
                        v_flex()
                            .w(px(560.))
                            .p(px(40.))
                            .gap_5()
                            .items_center()
                            .rounded(px(24.))
                            .bg(c(0x1b1b1e))
                            .border_1()
                            .border_color(c(0x303034))
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(if self.is_video() {
                                        "Exporting Video"
                                    } else {
                                        "Exporting"
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(8.))
                                    .rounded_full()
                                    .bg(c(0x2a2a2e))
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(frac.max(0.02)))
                                            .rounded_full()
                                            .bg(c(0x0ea5e9)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_8()
                                    .text_size(px(15.))
                                    .text_color(c(MUTED))
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(icon("download", 16.0, MUTED))
                                            .child(format!("{mb:.1} MB")),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(icon("timer", 16.0, MUTED))
                                            .child(format!(
                                                "Remaining: {:02}:{:02}",
                                                rem / 60,
                                                rem % 60
                                            )),
                                    ),
                            )
                            .child(
                                self.dialog_btn("exp-stop", "Stop export", false, false)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_cancel
                                            .store(true, std::sync::atomic::Ordering::Relaxed);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element(),
                )
            }
            ExportUi::Failed(msg) => Some(
                self.modal(
                    v_flex()
                        .w(px(460.))
                        .p_5()
                        .gap_3()
                        .rounded(px(14.))
                        .bg(c(0x1d1d20))
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Export failed"),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(c(MUTED))
                                .child(msg.clone()),
                        )
                        .child(h_flex().justify_end().child(
                            self.dialog_btn("exp-close", "Close", true, false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.export_ui = ExportUi::Closed;
                                    cx.notify();
                                }),
                            ),
                        )),
                )
                .into_any_element(),
            ),
        }
    }

    fn confirm_dialogs(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        if self.confirm_delete {
            out.push(
                self.modal(
                    v_flex()
                        .w(px(380.))
                        .p_5()
                        .gap_3()
                        .rounded(px(14.))
                        .bg(c(0x1d1d20))
                        .border_1()
                        .border_color(c(0x303034))
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(format!("Delete \"{}\"?", self.project.name)))
                        .child(div().text_size(px(12.)).text_color(c(MUTED)).child("The capture and all of its edits are removed from your library. This can't be undone."))
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(self.dialog_btn("del-cancel", "Cancel", false, false).on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_delete = false;
                                    cx.notify();
                                })))
                                .child(self.dialog_btn("del-ok", "Delete capture", false, true).on_click(cx.listener(|this, _, window, cx| this.confirm_delete_now(window, cx)))),
                        ),
                )
                .into_any_element(),
            );
        }
        if self.confirm_flatten {
            out.push(
                self.modal(
                    v_flex()
                        .w(px(340.))
                        .p_5()
                        .gap_3()
                        .rounded(px(16.))
                        .bg(c(0x2a2a2e))
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Annotations Will Be Applied"))
                        .child(div().text_size(px(12.)).text_color(c(MUTED)).child("Drawings and other annotations will be permanently flattened into this capture and can no longer be edited after switching to Motion. Existing Motion text layers are not affected."))
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(self.dialog_btn("fl-cancel", "Cancel", false, false).on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_flatten = false;
                                    cx.notify();
                                })))
                                .child(self.dialog_btn("fl-ok", "Continue", true, false).on_click(cx.listener(|this, _, _, cx| this.flatten_and_switch(cx)))),
                        ),
                )
                .into_any_element(),
            );
        }
        out
    }

    pub fn overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use std::time::Duration;
        // Fade/settle each floating layer in; the wrapper has no listeners so clicks pass through.
        let animate = |el: AnyElement, key: String, ms: u64, rise: f32| {
            div()
                .absolute()
                .size_full()
                .child(el)
                .with_animation(
                    SharedString::from(key),
                    Animation::new(Duration::from_millis(ms)).with_easing(ease_out_quint()),
                    move |d, t| d.opacity(t).top(px(rise * (1.0 - t))),
                )
                .into_any_element()
        };
        let menu_key = format!("{:?}", self.menu);
        let mut out = vec![];
        for (i, el) in self.menus(cx).into_iter().enumerate() {
            // Index 0 is the full-window click-away catcher; it shouldn't move.
            out.push(if i == 0 {
                el
            } else {
                animate(el, format!("menu-{menu_key}-{i}"), 150, 4.0)
            });
        }
        if let Some(p) = self.color_picker(cx) {
            out.push(animate(p, "picker".into(), 150, 4.0));
        }
        let export_key = match &self.export_ui {
            ExportUi::Closed => "closed",
            ExportUi::Settings => "settings",
            ExportUi::Running { .. } => "running",
            ExportUi::Failed(_) => "failed",
        };
        for (i, d) in self.export_dialog(cx).into_iter().enumerate() {
            out.push(animate(d, format!("export-{export_key}-{i}"), 200, 8.0));
        }
        for (i, d) in self.confirm_dialogs(cx).into_iter().enumerate() {
            out.push(animate(d, format!("confirm-{i}"), 200, 8.0));
        }
        if let Some((msg, at)) = &self.toast {
            let toast = div()
                .absolute()
                .bottom(px(84.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    h_flex()
                        .max_w(px(560.))
                        .px_4()
                        .py_2()
                        .gap_2()
                        .items_center()
                        .rounded(px(10.))
                        .bg(c(0x09090b))
                        .border_1()
                        .border_color(c(0x27272a))
                        .shadow_lg()
                        .text_size(px(12.))
                        .child(msg.clone()),
                )
                .into_any_element();
            out.push(animate(toast, format!("toast-{at:?}"), 220, 10.0));
        }
        out
    }
}
