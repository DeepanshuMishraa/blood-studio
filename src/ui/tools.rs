//! Annotation tools, crop mode, keyboard shortcuts.

use super::editor::*;
use super::*;
use crate::project::*;
use crate::project::{Fill, Mode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropHandle {
    Move,
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

const TOOL_SIZE: f32 = 32.0;

impl Editor {
    // ------------------------------------------------------------ toolbar

    pub fn tool_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use crate::settings::EditorCommand as C;
        let tip = |label: &str, cmd: C| SharedString::from(self.tip_for(label, cmd, cx));
        let tool_btn = |id: &'static str, name: &'static str, on: bool, tip: SharedString| {
            div()
                .id(id)
                .size(px(TOOL_SIZE))
                .rounded(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if on { c(ACCENT) } else { ca(0x00000000) })
                .when(!on, |d| d.hover(|s| s.bg(c(0x3a3a40))))
                .active(|s| s.opacity(0.8))
                .child(icon(name, 16.0, if on { ON_ACCENT } else { MUTED }))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
        };
        let sep = || div().w(px(1.)).h(px(18.)).mx(px(3.)).bg(c(0x3f3f46));
        let shapes_on = matches!(self.tool, Tool::Shape(_));
        let shape_icon = match self.tool {
            Tool::Shape(ShapeKind::Ellipse) => "circle",
            Tool::Shape(ShapeKind::Line) => "minus",
            Tool::Shape(ShapeKind::Arrow) => "arrow-up-right",
            Tool::Shape(ShapeKind::Rect) => "square",
            _ => "triangle",
        };
        let (t_select, t_shapes, t_text, t_blur, t_spot, t_pen, t_hl) = (
            tip("Select", C::ToolSelect),
            tip("Shapes", C::ToolShapes),
            tip("Text", C::ToolText),
            tip("Blur", C::ToolPixelate),
            tip("Spotlight", C::ToolSpotlight),
            tip("Draw", C::ToolPen),
            tip("Highlighter", C::ToolHighlighter),
        );
        let (t_shot, t_undo, t_redo, t_zout, t_zin) = (
            tip("Copy screenshot", C::CopyToClipboard),
            tip("Undo", C::Undo),
            tip("Redo", C::Redo),
            tip("Zoom out", C::ZoomOut),
            tip("Zoom in", C::ZoomIn),
        );
        let bar = h_flex()
            .gap(px(4.))
            .p(px(6.))
            .rounded(px(16.))
            .bg(c(PANEL))
            .border_1()
            .border_color(c(0x323238))
            .shadow_lg()
            .items_center()
            .child(
                tool_btn(
                    "t-select",
                    "mouse-pointer-2",
                    self.tool == Tool::Select,
                    t_select,
                )
                .on_click(cx.listener(|this, _, _, cx| this.set_tool(Tool::Select, cx))),
            )
            .child(sep())
            .child(
                tool_btn("t-shapes", shape_icon, shapes_on, t_shapes).on_click(cx.listener(
                    |this, e: &ClickEvent, _, cx| {
                        this.menu = Some(Popup::Shapes);
                        this.menu_pos = e.position();
                        cx.notify();
                    },
                )),
            )
            .child(
                tool_btn(
                    "t-text",
                    "text-cursor-input",
                    self.tool == Tool::Text,
                    t_text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.set_tool(Tool::Text, cx))),
            )
            .child(
                tool_btn(
                    "t-pixel",
                    "text-align-justify",
                    self.tool == Tool::Pixelate,
                    t_blur,
                )
                .on_click(cx.listener(|this, _, _, cx| this.set_tool(Tool::Pixelate, cx))),
            )
            .child(
                tool_btn(
                    "t-spot",
                    "rectangle-horizontal",
                    self.tool == Tool::Spotlight,
                    t_spot,
                )
                .on_click(cx.listener(|this, _, _, cx| this.set_tool(Tool::Spotlight, cx))),
            )
            .child(
                tool_btn("t-pen", "pen-tool", self.tool == Tool::Pen, t_pen)
                    .on_click(cx.listener(|this, _, _, cx| this.set_tool(Tool::Pen, cx))),
            )
            .child(
                tool_btn("t-hl", "highlighter", self.tool == Tool::Highlighter, t_hl)
                    .on_click(cx.listener(|this, _, _, cx| this.set_tool(Tool::Highlighter, cx))),
            )
            .child(sep())
            .child(
                tool_btn("t-shot", "image-plus", false, t_shot)
                    .on_click(cx.listener(|this, _, _, cx| this.export_to_clipboard(cx))),
            )
            .child(sep())
            .child(
                tool_btn("t-undo", "undo-2", false, t_undo)
                    .when(self.undo.is_empty(), |d| d.opacity(0.4))
                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
            .child(
                tool_btn("t-redo", "redo-2", false, t_redo)
                    .when(self.redo.is_empty(), |d| d.opacity(0.4))
                    .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
            )
            .child(sep())
            .child(
                tool_btn("t-zout", "zoom-out", false, t_zout)
                    .on_click(cx.listener(|this, _, _, cx| this.step_zoom(-0.25, cx))),
            )
            .child(
                tool_btn("t-zin", "zoom-in", false, t_zin)
                    .on_click(cx.listener(|this, _, _, cx| this.step_zoom(0.25, cx))),
            );
        div()
            .w_full()
            .h(px(68.))
            .flex()
            .items_center()
            .justify_center()
            .child(bar)
    }

    pub fn step_zoom(&mut self, d: f32, cx: &mut Context<Self>) {
        self.edit(cx, |p| p.zoom.scale = (p.zoom.scale + d).clamp(0.5, 4.0));
    }

    pub fn set_tool(&mut self, t: Tool, cx: &mut Context<Self>) {
        if let Tool::Shape(k) = t {
            self.last_shape = k;
        }
        self.tool = t;
        self.menu = None;
        self.editing_text = None;
        if t != Tool::Select {
            self.selected_annotation = None;
        }
        cx.notify();
    }

    // ------------------------------------------------------------ hit testing + creation

    fn annotation_at(&self, n: (f32, f32)) -> Option<u64> {
        let pad = 0.012;
        self.project
            .annotations
            .iter()
            .rev()
            .find(|a| {
                a.time.is_none()
                    && n.0 >= a.rect.x - pad
                    && n.0 <= a.rect.x + a.rect.w + pad
                    && n.1 >= a.rect.y - pad
                    && n.1 <= a.rect.y + a.rect.h + pad
            })
            .map(|a| a.id)
    }

    pub fn preview_mouse_down(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.open_picker = None;
        self.focus.focus(window, cx);
        if self.crop_mode {
            return;
        }
        let Some(n) = self.to_canvas_norm(e.position) else {
            return;
        };
        if n.0 < 0.0 || n.1 < 0.0 || n.0 > 1.0 || n.1 > 1.0 {
            return;
        }
        match self.tool {
            Tool::Select => {
                self.editing_text = None;
                match self.annotation_at(n) {
                    Some(id) => {
                        self.selected_annotation = Some(id);
                        let grab = self
                            .project
                            .annotations
                            .iter()
                            .find(|a| a.id == id)
                            .map(|a| (n.0 - a.rect.x, n.1 - a.rect.y));
                        if let Some(grab) = grab {
                            self.snapshot_for_undo();
                            self.drag = Some(Drag::AnnotMove { id, grab });
                        }
                    }
                    None => self.selected_annotation = None,
                }
                cx.notify();
            }
            Tool::Text => {
                self.snapshot_for_undo();
                let id = self.project.fresh_id();
                let time = if self.project.mode == Mode::Motion && self.is_video() {
                    Some((
                        self.project
                            .segments
                            .first()
                            .map(|_| self.playhead)
                            .unwrap_or(0.0),
                        (self.playhead + 2.0).min(self.out_duration()),
                    ))
                } else {
                    None
                };
                self.project.annotations.push(Annotation {
                    id,
                    rect: NRect {
                        x: n.0,
                        y: n.1,
                        w: 0.3,
                        h: 0.08,
                    },
                    kind: AnnotationKind::Text {
                        text: String::new(),
                        size: 40.0,
                        color: Rgb::WHITE,
                        style: TextFace::Simple,
                    },
                    time,
                });
                self.selected_annotation = Some(id);
                self.editing_text = Some(id);
                self.text_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.text_input.update(cx, |s, cx| s.focus(window, cx));
                self.changed(cx);
            }
            Tool::Pen | Tool::Highlighter => {
                self.snapshot_for_undo();
                let id = self.project.fresh_id();
                let pt = NPoint { x: n.0, y: n.1 };
                let hl = self.tool == Tool::Highlighter;
                let color = if hl {
                    Rgb(0xff, 0xe0, 0x3a)
                } else {
                    Rgb(0xef, 0x44, 0x44)
                };
                let kind = if hl {
                    AnnotationKind::Highlighter {
                        points: vec![pt],
                        color,
                        width: 8.0,
                    }
                } else {
                    AnnotationKind::Pen {
                        points: vec![pt],
                        color,
                        width: 5.0,
                    }
                };
                self.project.annotations.push(Annotation {
                    id,
                    rect: NRect {
                        x: n.0,
                        y: n.1,
                        w: 0.0,
                        h: 0.0,
                    },
                    kind,
                    time: None,
                });
                self.drag = Some(Drag::AnnotPen { id });
                self.changed(cx);
            }
            Tool::Shape(_) | Tool::Pixelate | Tool::Spotlight => {
                self.snapshot_for_undo();
                let id = self.project.fresh_id();
                let kind = match self.tool {
                    Tool::Shape(k) => AnnotationKind::Shape {
                        kind: k,
                        color: Rgb(0xef, 0x44, 0x44),
                        filled: matches!(k, ShapeKind::Ellipse),
                        width: 5.0,
                    },
                    Tool::Pixelate => AnnotationKind::Pixelate { amount: 60.0 },
                    _ => AnnotationKind::Spotlight { dim: 55.0 },
                };
                self.project.annotations.push(Annotation {
                    id,
                    rect: NRect {
                        x: n.0,
                        y: n.1,
                        w: 0.0,
                        h: 0.0,
                    },
                    kind,
                    time: None,
                });
                self.drag = Some(Drag::AnnotCreate { start: n, id });
                self.changed(cx);
            }
        }
    }

    pub fn annotation_drag(&mut self, d: Drag, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(n) = self.to_canvas_norm(pos) else {
            return;
        };
        let n = (n.0.clamp(0.0, 1.0), n.1.clamp(0.0, 1.0));
        match d {
            Drag::AnnotMove { id, grab } => {
                if let Some(a) = self.project.annotations.iter_mut().find(|a| a.id == id) {
                    let (dx, dy) = (n.0 - grab.0 - a.rect.x, n.1 - grab.1 - a.rect.y);
                    a.rect.x += dx;
                    a.rect.y += dy;
                    if let AnnotationKind::Pen { points, .. }
                    | AnnotationKind::Highlighter { points, .. } = &mut a.kind
                    {
                        for p in points.iter_mut() {
                            p.x += dx;
                            p.y += dy;
                        }
                    }
                }
                self.changed(cx);
            }
            Drag::AnnotCreate { start, id } => {
                if let Some(a) = self.project.annotations.iter_mut().find(|a| a.id == id) {
                    let line = matches!(
                        a.kind,
                        AnnotationKind::Shape {
                            kind: ShapeKind::Line | ShapeKind::Arrow,
                            ..
                        }
                    );
                    if line {
                        // Lines keep their direction: rect holds start + signed delta.
                        a.rect = NRect {
                            x: start.0,
                            y: start.1,
                            w: n.0 - start.0,
                            h: n.1 - start.1,
                        };
                    } else {
                        a.rect = NRect {
                            x: start.0.min(n.0),
                            y: start.1.min(n.1),
                            w: (n.0 - start.0).abs(),
                            h: (n.1 - start.1).abs(),
                        };
                    }
                }
                self.changed(cx);
            }
            Drag::AnnotPen { id } => {
                if let Some(a) = self.project.annotations.iter_mut().find(|a| a.id == id) {
                    if let AnnotationKind::Pen { points, .. }
                    | AnnotationKind::Highlighter { points, .. } = &mut a.kind
                    {
                        points.push(NPoint { x: n.0, y: n.1 });
                    }
                }
                self.changed(cx);
            }
            _ => {}
        }
    }

    pub fn finish_annotation(&mut self, cx: &mut Context<Self>) {
        let id = match self.drag {
            Some(Drag::AnnotCreate { id, .. } | Drag::AnnotPen { id }) => id,
            _ => return,
        };
        if let Some(a) = self.project.annotations.iter_mut().find(|a| a.id == id) {
            match &a.kind {
                AnnotationKind::Pen { points, .. } | AnnotationKind::Highlighter { points, .. } => {
                    let (mut x0, mut y0, mut x1, mut y1) = (1.0f32, 1.0f32, 0.0f32, 0.0f32);
                    for p in points {
                        x0 = x0.min(p.x);
                        y0 = y0.min(p.y);
                        x1 = x1.max(p.x);
                        y1 = y1.max(p.y);
                    }
                    a.rect = NRect {
                        x: x0,
                        y: y0,
                        w: x1 - x0,
                        h: y1 - y0,
                    };
                    if points.len() < 2 {
                        self.project.annotations.retain(|a| a.id != id);
                    }
                }
                _ => {
                    // Discard accidental clicks that never became a shape.
                    if a.rect.w.abs() < 0.004 && a.rect.h.abs() < 0.004 {
                        self.project.annotations.retain(|a| a.id != id);
                    } else {
                        self.selected_annotation = Some(id);
                        self.tool = Tool::Select;
                    }
                }
            }
        }
        self.changed(cx);
    }

    pub fn set_selected_text(&mut self, value: String, cx: &mut Context<Self>) {
        let Some(id) = self.editing_text else { return };
        if let Some(a) = self.project.annotations.iter_mut().find(|a| a.id == id) {
            if let AnnotationKind::Text { text, .. } = &mut a.kind {
                *text = value;
            }
        }
        self.changed(cx);
    }

    pub fn delete_selected_annotation(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_annotation.take() {
            self.edit(cx, |p| p.annotations.retain(|a| a.id != id));
        }
    }

    // ------------------------------------------------------------ overlays drawn above the preview

    pub fn annotation_overlays(
        &self,
        canvas_rect: Option<Bounds<Pixels>>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (Some(cr), Some(pb)) = (canvas_rect, self.bounds_of(bkey("preview", 0))) else {
            return vec![];
        };
        let (ox, oy) = (
            f32::from(cr.origin.x - pb.origin.x),
            f32::from(cr.origin.y - pb.origin.y),
        );
        let (w, h) = (f32::from(cr.size.width), f32::from(cr.size.height));
        let mut out = vec![];
        if let Some(sel) = self.selected_annotation {
            if let Some(a) = self.project.annotations.iter().find(|a| a.id == sel) {
                let (x, y, rw, rh) = (
                    a.rect.x.min(a.rect.x + a.rect.w),
                    a.rect.y.min(a.rect.y + a.rect.h),
                    a.rect.w.abs(),
                    a.rect.h.abs(),
                );
                let handle = |l: f32, t: f32| {
                    div()
                        .absolute()
                        .left(px(l - 4.))
                        .top(px(t - 4.))
                        .size(px(8.))
                        .bg(c(0xffffff))
                        .border_1()
                        .border_color(c(ACCENT))
                };
                let (bx, by, bw, bh) = (ox + x * w, oy + y * h, rw * w, rh * h);
                out.push(
                    div()
                        .absolute()
                        .left(px(bx))
                        .top(px(by))
                        .w(px(bw.max(8.)))
                        .h(px(bh.max(8.)))
                        .border_1()
                        .border_color(c(ACCENT))
                        .child(handle(0.0, 0.0))
                        .child(handle(bw, 0.0))
                        .child(handle(0.0, bh))
                        .child(handle(bw, bh))
                        .into_any_element(),
                );
                if self.editing_text == Some(sel) {
                    out.push(self.text_style_bar(bx, by - 46.0, a, cx).into_any_element());
                    out.push(
                        div()
                            .absolute()
                            .left(px(bx))
                            .top(px(by))
                            .w(px(bw.max(160.)))
                            .h(px(bh.max(30.)))
                            .child(
                                gpui_kit::component::input::Input::new(&self.text_input)
                                    .appearance(false),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        out
    }

    fn text_style_bar(
        &self,
        x: f32,
        y: f32,
        a: &Annotation,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let AnnotationKind::Text {
            size, color, style, ..
        } = &a.kind
        else {
            return div().into_any_element();
        };
        let id = a.id;
        let pill = |idn: &'static str, label: String| {
            div()
                .id(idn)
                .h(px(28.))
                .px_2()
                .rounded(px(8.))
                .flex()
                .items_center()
                .text_size(px(11.))
                .cursor_pointer()
                .hover(|s| s.bg(c(0x3a3a40)))
                .child(label)
        };
        let style_name = match style {
            TextFace::Simple => "Simple",
            TextFace::Bold => "Bold",
            TextFace::Mono => "Mono",
            TextFace::Rounded => "Rounded",
        };
        h_flex()
            .absolute()
            .left(px(x))
            .top(px(y.max(2.0)))
            .gap_1()
            .p(px(3.))
            .rounded(px(10.))
            .bg(c(0x0c0c0e))
            .items_center()
            .child(
                pill("tx-style", style_name.to_string()).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.edit_text_kind(id, cx, |s, _, _| {
                            *s = match *s {
                                TextFace::Simple => TextFace::Bold,
                                TextFace::Bold => TextFace::Mono,
                                TextFace::Mono => TextFace::Rounded,
                                TextFace::Rounded => TextFace::Simple,
                            }
                        });
                    },
                )),
            )
            .child(
                pill("tx-minus", "-".into()).on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_text_kind(id, cx, |_, sz, _| *sz = (*sz - 4.0).max(10.0))
                })),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .w(px(24.))
                    .child(format!("{}", *size as i32)),
            )
            .child(
                pill("tx-plus", "+".into()).on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_text_kind(id, cx, |_, sz, _| *sz = (*sz + 4.0).min(220.0))
                })),
            )
            .child(
                div()
                    .id("tx-color")
                    .size(px(20.))
                    .rounded_full()
                    .bg(c(color.u32()))
                    .border_1()
                    .border_color(c(0x71717a))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_text_kind(id, cx, |_, _, col| {
                            const PALETTE: [Rgb; 6] = [
                                Rgb(255, 255, 255),
                                Rgb(0, 0, 0),
                                Rgb(239, 68, 68),
                                Rgb(250, 204, 21),
                                Rgb(34, 197, 94),
                                Rgb(59, 130, 246),
                            ];
                            let i = PALETTE.iter().position(|p| p == col).unwrap_or(0);
                            *col = PALETTE[(i + 1) % PALETTE.len()];
                        })
                    })),
            )
            .into_any_element()
    }

    fn edit_text_kind(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TextFace, &mut f32, &mut Rgb),
    ) {
        self.edit(cx, |p| {
            if let Some(a) = p.annotations.iter_mut().find(|a| a.id == id) {
                if let AnnotationKind::Text {
                    size, color, style, ..
                } = &mut a.kind
                {
                    f(style, size, color);
                }
            }
        });
    }

    // ------------------------------------------------------------ crop

    pub fn toggle_crop(&mut self, cx: &mut Context<Self>) {
        if self.crop_mode {
            self.crop_mode = false;
        } else {
            self.crop_rect = self.project.appearance.crop.unwrap_or(CropRect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            });
            self.crop_mode = true;
            self.playing = None;
        }
        self.dirty = true;
        cx.notify();
    }

    pub fn crop_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let r = self.crop_rect;
        let (sw, sh) = (
            self.project.source.width as f32,
            self.project.source.height as f32,
        );
        let (pw, ph) = ((r.w * sw).round() as i32, (r.h * sh).round() as i32);
        let handle = |h: CropHandle, l: f32, t: f32| {
            div()
                .id(("crop-h", h as usize))
                .absolute()
                .left(relative(l))
                .top(relative(t))
                .ml(px(-6.))
                .mt(px(-6.))
                .size(px(12.))
                .rounded_full()
                .bg(c(0xffffff))
                .border_1()
                .border_color(c(0x000000))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        this.begin_crop_drag(h, e.position, cx)
                    }),
                )
        };
        let dim = |l: f32, t: f32, w: f32, h: f32| {
            div()
                .absolute()
                .left(relative(l))
                .top(relative(t))
                .w(relative(w))
                .h(relative(h))
                .bg(ca(0x000000b0))
        };
        let _ = dim;
        let cr = self.canvas_rect();
        let pb = self.bounds_of(bkey("preview", 0));
        let (ox, oy, w, h) = match (cr, pb) {
            (Some(cr), Some(pb)) => (
                f32::from(cr.origin.x - pb.origin.x),
                f32::from(cr.origin.y - pb.origin.y),
                f32::from(cr.size.width),
                f32::from(cr.size.height),
            ),
            _ => (0.0, 0.0, 100.0, 100.0),
        };
        div()
            .absolute()
            .size_full()
            .child(
                div()
                    .absolute()
                    .left(px(ox))
                    .top(px(oy))
                    .w(px(w))
                    .h(px(h))
                    .child(self.track(bkey("crop-area", 0)))
                    .child(
                        div()
                            .absolute()
                            .left(relative(0.0))
                            .top(relative(0.0))
                            .w(relative(1.0))
                            .h(relative(r.y))
                            .bg(ca(0x000000b0)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(0.0))
                            .top(relative(r.y + r.h))
                            .w(relative(1.0))
                            .h(relative(1.0 - r.y - r.h))
                            .bg(ca(0x000000b0)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(0.0))
                            .top(relative(r.y))
                            .w(relative(r.x))
                            .h(relative(r.h))
                            .bg(ca(0x000000b0)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(r.x + r.w))
                            .top(relative(r.y))
                            .w(relative(1.0 - r.x - r.w))
                            .h(relative(r.h))
                            .bg(ca(0x000000b0)),
                    )
                    .child(
                        div()
                            .id("crop-box")
                            .absolute()
                            .left(relative(r.x))
                            .top(relative(r.y))
                            .w(relative(r.w))
                            .h(relative(r.h))
                            .border_2()
                            .border_color(c(0xffffff))
                            .cursor_move()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                    this.begin_crop_drag(CropHandle::Move, e.position, cx)
                                }),
                            ),
                    )
                    .child(handle(CropHandle::NW, r.x, r.y))
                    .child(handle(CropHandle::NE, r.x + r.w, r.y))
                    .child(handle(CropHandle::SW, r.x, r.y + r.h))
                    .child(handle(CropHandle::SE, r.x + r.w, r.y + r.h))
                    .child(handle(CropHandle::N, r.x + r.w / 2.0, r.y))
                    .child(handle(CropHandle::S, r.x + r.w / 2.0, r.y + r.h))
                    .child(handle(CropHandle::W, r.x, r.y + r.h / 2.0))
                    .child(handle(CropHandle::E, r.x + r.w, r.y + r.h / 2.0)),
            )
            .child(
                h_flex()
                    .absolute()
                    .bottom(px(8.))
                    .left_0()
                    .right_0()
                    .justify_center()
                    .child(
                        h_flex()
                            .gap_2()
                            .p(px(6.))
                            .rounded(px(12.))
                            .bg(c(0x0c0c0e))
                            .items_center()
                            .child(
                                div()
                                    .px_2()
                                    .text_size(px(11.))
                                    .text_color(c(MUTED))
                                    .child(format!("{pw} x {ph}")),
                            )
                            .child(self.crop_btn("crop-reset", "Reset", false, cx, |this, cx| {
                                this.crop_rect = CropRect {
                                    x: 0.0,
                                    y: 0.0,
                                    w: 1.0,
                                    h: 1.0,
                                };
                                cx.notify();
                            }))
                            .child(
                                self.crop_btn("crop-cancel", "Cancel", false, cx, |this, cx| {
                                    this.crop_mode = false;
                                    this.dirty = true;
                                    cx.notify();
                                }),
                            )
                            .child(self.crop_btn(
                                "crop-save",
                                "Save changes",
                                true,
                                cx,
                                |this, cx| {
                                    let r = this.crop_rect;
                                    let full = r.x <= 0.001
                                        && r.y <= 0.001
                                        && r.w >= 0.999
                                        && r.h >= 0.999;
                                    this.crop_mode = false;
                                    this.edit(cx, |p| {
                                        p.appearance.crop = if full { None } else { Some(r) }
                                    });
                                },
                            )),
                    ),
            )
    }

    fn crop_btn(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .h(px(26.))
            .px_3()
            .rounded(px(8.))
            .flex()
            .items_center()
            .text_size(px(11.))
            .cursor_pointer()
            .bg(c(if primary { ACCENT } else { STACK }))
            .text_color(c(if primary { 0x04141e } else { TEXT }))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| f(this, cx)))
            .into_any_element()
    }

    pub fn begin_crop_drag(&mut self, h: CropHandle, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some((fx, fy)) = self.frac_xy(bkey("crop-area", 0), pos) {
            self.drag = Some(Drag::Crop {
                handle: h,
                grab: (fx - self.crop_rect.x, fy - self.crop_rect.y),
            });
            cx.notify();
        }
    }

    pub fn crop_drag(
        &mut self,
        handle: CropHandle,
        grab: (f32, f32),
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some((fx, fy)) = self.frac_xy(bkey("crop-area", 0), pos) else {
            return;
        };
        let mut r = self.crop_rect;
        let (x1, y1) = (r.x + r.w, r.y + r.h);
        const MIN: f32 = 0.04;
        match handle {
            CropHandle::Move => {
                r.x = (fx - grab.0).clamp(0.0, 1.0 - r.w);
                r.y = (fy - grab.1).clamp(0.0, 1.0 - r.h);
            }
            CropHandle::W | CropHandle::NW | CropHandle::SW => {
                r.x = fx.min(x1 - MIN).max(0.0);
                r.w = x1 - r.x;
            }
            _ => {}
        }
        match handle {
            CropHandle::E | CropHandle::NE | CropHandle::SE => {
                r.w = (fx - r.x).clamp(MIN, 1.0 - r.x)
            }
            _ => {}
        }
        match handle {
            CropHandle::N | CropHandle::NW | CropHandle::NE => {
                r.y = fy.min(y1 - MIN).max(0.0);
                r.h = y1 - r.y;
            }
            CropHandle::S | CropHandle::SW | CropHandle::SE => {
                r.h = (fy - r.y).clamp(MIN, 1.0 - r.y)
            }
            _ => {}
        }
        self.crop_rect = r;
        cx.notify();
    }

    // ------------------------------------------------------------ keyboard

    pub fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = e.keystroke.key.as_str();
        let m = &e.keystroke.modifiers;
        if self.editing_text.is_some() {
            if k == "escape" {
                self.editing_text = None;
                self.focus.focus(window, cx);
                cx.notify();
            }
            return;
        }
        let _ = m;
        let command = cx
            .try_global::<crate::settings::AppSettings>()
            .and_then(|s| s.settings.editor_command_for(&e.keystroke));
        if let Some(cmd) = command {
            self.run_command(cmd, window, cx);
            return;
        }
        match k {
            "escape" => {
                if self.crop_mode {
                    self.crop_mode = false;
                    self.dirty = true;
                }
                self.tool = Tool::Select;
                self.selected_annotation = None;
                self.menu = None;
                cx.notify();
            }
            _ => {}
        }
    }

    /// Run an editor command from a shortcut. Commands that don't apply to this capture do nothing.
    pub fn run_command(
        &mut self,
        cmd: crate::settings::EditorCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::settings::EditorCommand as C;
        let annotating = !self.is_video() && self.project.mode == Mode::Static;
        match cmd {
            C::Undo => self.undo(cx),
            C::Redo => self.redo(cx),
            C::PlayPause => self.toggle_play(cx),
            C::SplitAtPlayhead if self.is_video() => self.split_at_playhead(cx),
            C::DeleteSelection => {
                if self.selected_annotation.is_some() {
                    self.delete_selected_annotation(cx);
                } else {
                    self.delete_selected_timeline_item(cx);
                }
            }
            C::StepBack if self.has_timeline() => self.seek(self.playhead - 1.0 / 30.0, cx),
            C::StepForward if self.has_timeline() => self.seek(self.playhead + 1.0 / 30.0, cx),
            C::ToolSelect => self.set_tool(Tool::Select, cx),
            C::ToolShapes if annotating => {
                let kind = match self.tool {
                    Tool::Shape(k) => k,
                    _ => self.last_shape,
                };
                self.set_tool(Tool::Shape(kind), cx)
            }
            C::ToolText if annotating => self.set_tool(Tool::Text, cx),
            C::ToolPixelate if annotating => self.set_tool(Tool::Pixelate, cx),
            C::ToolSpotlight if annotating => self.set_tool(Tool::Spotlight, cx),
            C::ToolPen if annotating => self.set_tool(Tool::Pen, cx),
            C::ToolHighlighter if annotating => self.set_tool(Tool::Highlighter, cx),
            C::Crop => self.toggle_crop(cx),
            C::Export => self.open_export(cx),
            C::CopyToClipboard => self.export_to_clipboard(cx),
            C::ZoomIn => self.step_zoom(0.25, cx),
            C::ZoomOut => self.step_zoom(-0.25, cx),
            _ => {}
        }
        let _ = window;
    }

    /// Shortcut label for tooltips, e.g. "Shapes  S".
    pub fn tip_for(&self, label: &str, cmd: crate::settings::EditorCommand, cx: &App) -> String {
        match cx
            .try_global::<crate::settings::AppSettings>()
            .and_then(|s| s.settings.editor_shortcut(cmd).cloned())
        {
            Some(sc) => format!("{label}   {}", sc.display()),
            None => label.to_string(),
        }
    }

    pub fn delete_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_delete = true;
        let _ = window;
        cx.notify();
    }

    pub fn confirm_delete_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match crate::store::delete(&self.dir) {
            Ok(()) => window.remove_window(),
            Err(e) => {
                self.confirm_delete = false;
                self.toast(
                    format!(
                        "Could not delete {}: {e}. Nothing was removed.",
                        self.dir.display()
                    ),
                    cx,
                );
            }
        }
    }

    pub fn flatten_and_switch(&mut self, cx: &mut Context<Self>) {
        self.confirm_flatten = false;
        self.edit(cx, |p| {
            p.mode = Mode::Motion;
            p.ensure_still_timeline();
        });
        self.panel = Panel::Zoom;
        self.tl_fit_pending = true;
    }

    #[allow(dead_code)]
    fn unused_v(&self) -> impl IntoElement {
        v_flex()
    }
}
