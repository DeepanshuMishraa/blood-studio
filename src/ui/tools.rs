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
const TEXT_PLACEHOLDER: &str = "Add text";
const TEXT_SIZES: [f32; 9] = [16.0, 24.0, 32.0, 40.0, 56.0, 72.0, 96.0, 128.0, 160.0];
const TEXT_COLORS: [Rgb; 8] = [
    Rgb(255, 255, 255),
    Rgb(24, 24, 27),
    Rgb(239, 68, 68),
    Rgb(249, 115, 22),
    Rgb(250, 204, 21),
    Rgb(34, 197, 94),
    Rgb(59, 130, 246),
    Rgb(168, 85, 247),
];

/// Dropdowns of the floating text toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMenu {
    Style,
    Size,
    Color,
}

fn face_name(f: TextFace) -> &'static str {
    match f {
        TextFace::Simple => "Simple",
        TextFace::Bold => "Bold",
        TextFace::Mono => "Mono",
        TextFace::Rounded => "Rounded",
    }
}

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
        self.end_text_edit(cx);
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
                a.time
                    .is_none_or(|(t0, t1)| self.playhead >= t0 && self.playhead <= t1)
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
                let hit = self.annotation_at(n);
                if self.editing_text.is_some() && self.editing_text == hit {
                    return;
                }
                self.end_text_edit(cx);
                let is_text = |id: u64| {
                    self.project
                        .annotations
                        .iter()
                        .any(|a| a.id == id && matches!(a.kind, AnnotationKind::Text { .. }))
                };
                if let Some(id) = hit.filter(|id| e.click_count >= 2 && is_text(*id)) {
                    self.begin_text_edit(id, window, cx);
                    return;
                }
                match hit {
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
                if self.editing_text.is_some() {
                    // First click outside an open text box just closes it.
                    self.end_text_edit(cx);
                    return;
                }
                self.snapshot_for_undo();
                let time = if self.project.mode == Mode::Motion && self.is_video() {
                    Some((
                        self.playhead,
                        (self.playhead + 2.0).min(self.out_duration()),
                    ))
                } else {
                    None
                };
                // The click marks the left edge of the text, vertically centred on the line.
                let id = self.insert_text(n.0, n.1, false, time);
                self.tool = Tool::Select;
                self.begin_text_edit(id, window, cx);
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
        self.fit_text_rect(id);
        self.changed(cx);
    }

    // ------------------------------------------------------------ text

    fn canvas_aspect(&self) -> f32 {
        let a = self.project.appearance.aspect;
        a.w as f32 / a.h.max(1) as f32
    }

    /// Box size for a text annotation (normalised). Empty text is sized like its placeholder.
    fn text_box(&self, kind: &AnnotationKind) -> Option<(f32, f32)> {
        let AnnotationKind::Text {
            text, size, style, ..
        } = kind
        else {
            return None;
        };
        let shown = if text.is_empty() { TEXT_PLACEHOLDER } else { text };
        self.app
            .renderer
            .text_box_norm(*style, shown, *size, self.canvas_aspect())
    }

    /// Resize a text annotation's rect to hug its text. The left edge and vertical centre stay put.
    fn fit_text_rect(&mut self, id: u64) {
        let Some(i) = self.project.annotations.iter().position(|a| a.id == id) else {
            return;
        };
        let Some((w, h)) = self.text_box(&self.project.annotations[i].kind) else {
            return;
        };
        let r = &mut self.project.annotations[i].rect;
        let cy = r.y + r.h / 2.0;
        *r = NRect {
            x: r.x,
            y: cy - h / 2.0,
            w,
            h,
        };
    }

    /// Add an empty text annotation. `(x, y)` is its left edge and vertical centre, or its
    /// centre when `centred`. Returns the new id; the caller records undo first.
    pub fn insert_text(&mut self, x: f32, y: f32, centred: bool, time: Option<(f64, f64)>) -> u64 {
        let id = self.project.fresh_id();
        let kind = AnnotationKind::Text {
            text: String::new(),
            size: 40.0,
            color: Rgb::WHITE,
            style: TextFace::Simple,
        };
        let (w, h) = self.text_box(&kind).unwrap_or((0.2, 0.06));
        let x = if centred { x - w / 2.0 } else { x };
        self.project.annotations.push(Annotation {
            id,
            rect: NRect {
                x: x.clamp(0.0, (1.0 - w).max(0.0)),
                y: (y - h / 2.0).clamp(0.0, (1.0 - h).max(0.0)),
                w,
                h,
            },
            kind,
            time,
        });
        id
    }

    pub fn begin_text_edit(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.project.annotations.iter().find(|a| a.id == id).and_then(|a| match &a.kind {
            AnnotationKind::Text { text, .. } => Some(text.clone()),
            _ => None,
        });
        let Some(current) = current else { return };
        self.selected_annotation = Some(id);
        self.text_menu = None;
        // Set before the value so the Change event it fires edits this annotation.
        self.editing_text = Some(id);
        self.text_input
            .update(cx, |s, cx| s.set_value(current, window, cx));
        self.text_input.update(cx, |s, cx| s.focus(window, cx));
        self.changed(cx);
    }

    /// Close the text box. A box left empty is removed rather than kept as an invisible layer.
    pub fn end_text_edit(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.editing_text.take() else { return };
        self.text_menu = None;
        let empty = self.project.annotations.iter().any(|a| {
            a.id == id && matches!(&a.kind, AnnotationKind::Text { text, .. } if text.trim().is_empty())
        });
        if empty {
            self.project.annotations.retain(|a| a.id != id);
            if self.selected_annotation == Some(id) {
                self.selected_annotation = None;
            }
            if self.sel == Some(Sel::Text(id)) {
                self.sel = None;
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
                let (bx, by, bw, bh) = (ox + x * w, oy + y * h, rw * w, rh * h);
                if let AnnotationKind::Text { .. } = &a.kind {
                    out.extend(self.text_overlay(a, (bx, by, bw, bh), w.min(h) / 1080.0, cx));
                    return out;
                }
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
            }
        }
        out
    }

    /// Selection / editing chrome for a text layer: a rounded outline that hugs the text with
    /// side grips, and while editing a caret plus the floating style toolbar.
    /// `s` is screen pixels per 1080p reference pixel.
    fn text_overlay(
        &self,
        a: &Annotation,
        (bx, by, bw, bh): (f32, f32, f32, f32),
        s: f32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let AnnotationKind::Text {
            text, size, style, ..
        } = &a.kind
        else {
            return vec![];
        };
        let editing = self.editing_text == Some(a.id);
        let font_px = size * s;
        let pad = (font_px * 0.16).max(2.0);
        let grip = |left: bool| {
            div()
                .absolute()
                .when(left, |d| d.left(px(-4.)))
                .when(!left, |d| d.right(px(-4.)))
                .top(px(bh / 2.0 - 9.0))
                .w(px(6.))
                .h(px(18.))
                .rounded_full()
                .bg(c(0xffffff))
                .border_1()
                .border_color(c(ACCENT))
        };
        let mut boxed = div()
            .id(("text-box", a.id as usize))
            .absolute()
            .left(px(bx - 2.0))
            .top(px(by - 2.0))
            .w(px(bw + 4.0))
            .h(px(bh + 4.0))
            .rounded(px(7.))
            .border_2()
            .border_color(c(ACCENT))
            .child(grip(true))
            .child(grip(false));
        if editing {
            let font = match style {
                TextFace::Mono => Some("Menlo"),
                _ => None,
            };
            let weight = match style {
                TextFace::Bold => FontWeight::BOLD,
                _ => FontWeight::NORMAL,
            };
            let caret_x = if text.is_empty() { pad } else { bw - pad };
            boxed = boxed
                // Keep clicks inside the box from reaching the canvas (which would end editing).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(text.is_empty(), |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(pad + 2.0))
                            .top(px(2.0))
                            .h(px(bh))
                            .flex()
                            .items_center()
                            .text_size(px(font_px))
                            .font_weight(weight)
                            .when_some(font, |d, f| d.font_family(f))
                            .text_color(ca(0xffffff73))
                            .child(TEXT_PLACEHOLDER),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .left(px(caret_x + 1.0))
                        .top(px(pad + 2.0))
                        .w(px(2.))
                        .h(px((bh - pad * 2.0).max(8.0)))
                        .rounded_full()
                        .bg(c(ACCENT))
                        .with_animation(
                            ("caret", a.id as usize),
                            Animation::new(std::time::Duration::from_millis(1060)).repeat(),
                            |d, t| d.opacity(if t < 0.5 { 1.0 } else { 0.0 }),
                        ),
                )
                // The real input stays focused for typing and IME but is not drawn: the
                // canvas shows the text exactly as it will export.
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .opacity(0.)
                        .child(
                            gpui_kit::component::input::Input::new(&self.text_input)
                                .appearance(false),
                        ),
                );
        }
        let mut out = vec![boxed.into_any_element()];
        if editing {
            // Above the box, or below it when there's no room on top.
            let bar_y = if by - 48.0 >= 0.0 { by - 48.0 } else { by + bh + 10.0 };
            out.push(self.text_style_bar(bx, bar_y, a, cx));
        }
        out
    }

    fn text_style_bar(
        &self,
        x: f32,
        y: f32,
        a: &Annotation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let AnnotationKind::Text {
            size, color, style, ..
        } = &a.kind
        else {
            return div().into_any_element();
        };
        let (id, size, color, style) = (a.id, *size, *color, *style);
        let open = self.text_menu;
        let trigger = |idn: &'static str, menu: TextMenu, body: AnyElement| {
            div()
                .id(idn)
                .h(px(28.))
                .px(px(8.))
                .gap(px(6.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(TEXT))
                .when(open == Some(menu), |d| d.bg(c(0x2e2e33)))
                .hover(|s| s.bg(c(0x2e2e33)))
                .child(body)
                .child(icon("chevron-down", 12.0, MUTED))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.text_menu = if this.text_menu == Some(menu) { None } else { Some(menu) };
                    cx.notify();
                }))
        };
        let sep = || div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(c(0x3a3a40));
        let dot = |col: Rgb, d: f32| {
            div()
                .size(px(d))
                .rounded_full()
                .bg(c(col.u32()))
                .border_1()
                .border_color(ca(0xffffff40))
        };
        let row = |idn: (&'static str, usize), selected: bool, body: AnyElement| {
            div()
                .id(idn)
                .h(px(28.))
                .px(px(8.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(c(TEXT))
                .hover(|s| s.bg(c(0x2e2e33)))
                .child(body)
                .when(selected, |d| d.child(icon("check", 12.0, ACCENT)))
        };
        let dropdown: Option<AnyElement> = open.map(|m| {
            let (left, body): (f32, AnyElement) = match m {
                TextMenu::Style => (
                    0.0,
                    v_flex()
                        .children(
                            [TextFace::Simple, TextFace::Bold, TextFace::Mono, TextFace::Rounded]
                                .into_iter()
                                .enumerate()
                                .map(|(i, f)| {
                                    let label = div()
                                        .when(f == TextFace::Bold, |d| d.font_weight(FontWeight::BOLD))
                                        .when(f == TextFace::Mono, |d| d.font_family("Menlo"))
                                        .child(face_name(f));
                                    row(("tx-face", i), f == style, label.into_any_element())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.edit_text_kind(id, cx, |s, _, _| *s = f)
                                        }))
                                }),
                        )
                        .into_any_element(),
                ),
                TextMenu::Size => (
                    86.0,
                    v_flex()
                        .children(TEXT_SIZES.into_iter().enumerate().map(|(i, sz)| {
                            row(
                                ("tx-size", i),
                                (sz - size).abs() < 0.5,
                                div().child(format!("{}", sz as i32)).into_any_element(),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit_text_kind(id, cx, |_, s, _| *s = sz)
                            }))
                        }))
                        .into_any_element(),
                ),
                TextMenu::Color => (
                    150.0,
                    div()
                        .p(px(4.))
                        .grid()
                        .grid_cols(4)
                        .gap(px(6.))
                        .children(TEXT_COLORS.into_iter().enumerate().map(|(i, col)| {
                            div()
                                .id(("tx-col", i))
                                .size(px(24.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .border_2()
                                .border_color(if col == color { c(ACCENT) } else { ca(0x00000000) })
                                .child(dot(col, 18.0))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.edit_text_kind(id, cx, |_, _, cl| *cl = col)
                                }))
                        }))
                        .into_any_element(),
                ),
            };
            div()
                .id("tx-dropdown")
                .absolute()
                .left(px(left))
                .top(px(42.))
                .min_w(px(120.))
                .p(px(4.))
                .rounded(px(10.))
                .bg(c(0x1c1c1f))
                .border_1()
                .border_color(c(0x2f2f33))
                .shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(body)
                .into_any_element()
        });
        div()
            .absolute()
            .left(px(x))
            .top(px(y.max(2.0)))
            .child(
                h_flex()
                    .id("tx-bar")
                    .h(px(38.))
                    .px(px(4.))
                    .gap(px(2.))
                    .items_center()
                    .rounded(px(11.))
                    .bg(c(0x1c1c1f))
                    .border_1()
                    .border_color(c(0x2f2f33))
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(trigger(
                        "tx-style",
                        TextMenu::Style,
                        div().w(px(52.)).child(face_name(style)).into_any_element(),
                    ))
                    .child(sep())
                    .child(trigger(
                        "tx-size",
                        TextMenu::Size,
                        div().w(px(24.)).child(format!("{}", size as i32)).into_any_element(),
                    ))
                    .child(sep())
                    .child(trigger("tx-color", TextMenu::Color, dot(color, 16.0).into_any_element())),
            )
            .children(dropdown)
            .into_any_element()
    }

    fn edit_text_kind(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TextFace, &mut f32, &mut Rgb),
    ) {
        self.snapshot_for_undo();
        if let Some(a) = self.project.annotations.iter_mut().find(|a| a.id == id) {
            if let AnnotationKind::Text {
                size, color, style, ..
            } = &mut a.kind
            {
                f(style, size, color);
            }
        }
        self.fit_text_rect(id);
        self.text_menu = None;
        self.changed(cx);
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
            if k == "escape" || k == "enter" {
                self.end_text_edit(cx);
                self.focus.focus(window, cx);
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
