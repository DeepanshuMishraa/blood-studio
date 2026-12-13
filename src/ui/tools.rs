//! Annotation tools, crop mode, keyboard shortcuts.

use super::editor::*;
use super::*;
use crate::project::Mode;
use crate::project::*;
use gpui_kit::component::{h_flex, v_flex};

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

pub const FULL_CROP: CropRect = CropRect {
    x: 0.0,
    y: 0.0,
    w: 1.0,
    h: 1.0,
};

/// Shape lock for the crop dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CropAspect {
    #[default]
    Any,
    Original,
    Wide,
    Standard,
    Square,
    Portrait,
}

impl CropAspect {
    pub const ALL: [CropAspect; 6] = [
        CropAspect::Any,
        CropAspect::Original,
        CropAspect::Wide,
        CropAspect::Standard,
        CropAspect::Square,
        CropAspect::Portrait,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CropAspect::Any => "Any",
            CropAspect::Original => "Original",
            CropAspect::Wide => "16:9",
            CropAspect::Standard => "4:3",
            CropAspect::Square => "1:1",
            CropAspect::Portrait => "9:16",
        }
    }

    /// Width over height in pixels; None when free.
    pub fn ratio(self, source: f32) -> Option<f32> {
        match self {
            CropAspect::Any => None,
            CropAspect::Original => Some(source),
            CropAspect::Wide => Some(16.0 / 9.0),
            CropAspect::Standard => Some(4.0 / 3.0),
            CropAspect::Square => Some(1.0),
            CropAspect::Portrait => Some(9.0 / 16.0),
        }
    }
}

/// Bend a freely dragged crop rect back to width/height `k` (fraction units), anchored on the
/// side or corner opposite the dragged handle of `old`.
pub fn lock_aspect(r: CropRect, handle: CropHandle, k: f32, old: CropRect) -> CropRect {
    use CropHandle as H;
    let mut r = r;
    match handle {
        H::Move => {}
        H::N | H::S => {
            let mut h = r.h.min(1.0 / k);
            let w = (h * k).min(1.0);
            h = w / k;
            let cx0 = old.x + old.w / 2.0;
            r.w = w;
            r.x = (cx0 - w / 2.0).clamp(0.0, 1.0 - w);
            if handle == H::N {
                r.y = (old.y + old.h - h).max(0.0);
            }
            r.h = h;
        }
        H::E | H::W => {
            let mut w = r.w.min(k);
            let h = (w / k).min(1.0);
            w = h * k;
            let cy0 = old.y + old.h / 2.0;
            r.h = h;
            r.y = (cy0 - h / 2.0).clamp(0.0, 1.0 - h);
            if handle == H::W {
                r.x = (old.x + old.w - w).max(0.0);
            }
            r.w = w;
        }
        H::NW | H::NE | H::SW | H::SE => {
            let west = matches!(handle, H::NW | H::SW);
            let north = matches!(handle, H::NW | H::NE);
            let ax = if west { old.x + old.w } else { old.x };
            let ay = if north { old.y + old.h } else { old.y };
            let max_w = if west { ax } else { 1.0 - ax };
            let max_h = if north { ay } else { 1.0 - ay };
            let mut w = r.w.min(max_w);
            let mut h = w / k;
            if h > max_h {
                h = max_h;
                w = h * k;
            }
            r.w = w;
            r.h = h;
            r.x = if west { ax - w } else { ax };
            r.y = if north { ay - h } else { ay };
        }
    }
    r
}

const TOOL_SIZE: f32 = 32.0;

/// The still-mode tray: an island at the foot of the stage.
fn island_bar() -> gpui_kit::Div {
    gpui_kit::component::h_flex()
        .relative()
        .gap(px(4.))
        .p(px(6.))
        .items_center()
        .rounded(px(R_PLATE))
        .floating(PANEL)
}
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
    Backdrop,
    Align,
}

fn backdrop_name(b: TextBackdrop) -> &'static str {
    match b {
        TextBackdrop::Standard => "Standard",
        TextBackdrop::Box => "Box",
        TextBackdrop::Pill => "Pill",
    }
}

fn align_icon(a: TextAlignment) -> &'static str {
    match a {
        TextAlignment::Left => "text-align-start",
        TextAlignment::Center => "text-align-center",
        TextAlignment::Right => "text-align-end",
    }
}

fn align_name(a: TextAlignment) -> &'static str {
    match a {
        TextAlignment::Left => "Left",
        TextAlignment::Center => "Center",
        TextAlignment::Right => "Right",
    }
}

/// The text style fields the toolbar edits, borrowed out of an `AnnotationKind::Text`.
pub struct TextStyleMut<'a> {
    pub face: &'a mut TextFace,
    pub size: &'a mut f32,
    pub color: &'a mut Rgb,
    pub backdrop: &'a mut TextBackdrop,
    pub align: &'a mut TextAlignment,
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
                .rounded(px(R_CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                // The selected tool's keycap is the well's sliding pill, not its own fill.
                .when(!on, |d| d.child(veil(R_CONTROL, Hover::Ink)))
                .child(icon(name, 16.0, if on { TEXT } else { MUTED }))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
        };
        let tool_index = match self.tool {
            Tool::Select => 0,
            Tool::Shape(_) => 1,
            Tool::Text => 2,
            Tool::Pixelate => 3,
            Tool::Spotlight => 4,
            Tool::Pen => 5,
            Tool::Highlighter => 6,
        };
        let tool_name = match self.tool {
            Tool::Select => "Select",
            Tool::Shape(ShapeKind::Rect) => "Box",
            Tool::Shape(ShapeKind::Ellipse) => "Ellipse",
            Tool::Shape(ShapeKind::Line) => "Line",
            Tool::Shape(ShapeKind::Arrow) => "Arrow",
            Tool::Text => "Text",
            Tool::Pixelate => "Blur",
            Tool::Spotlight => "Spotlight",
            Tool::Pen => "Pen",
            Tool::Highlighter => "Marker",
        };
        // Groups part by space, not rules.
        let sep = || div().w(px(10.));
        let shapes_on = matches!(self.tool, Tool::Shape(_));
        // Always the shape the button will draw: the active one, else the last used.
        let shape_icon = match self.tool {
            Tool::Shape(k) => k,
            _ => self.last_shape,
        };
        let shape_icon = match shape_icon {
            ShapeKind::Ellipse => "circle",
            ShapeKind::Line => "minus",
            ShapeKind::Arrow => "arrow-up-right",
            ShapeKind::Rect => "square",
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
        let well = h_flex()
            .relative()
            .gap(px(2.))
            .p(px(3.))
            .rounded(px(R_CONTROL + 2.))
            .sunken()
            .child(segment_pill(tool_index, 7, 3., 2., R_CONTROL - 1.))
            .child(
                tool_btn(
                    "t-select",
                    "mouse-pointer-2",
                    self.tool == Tool::Select,
                    t_select,
                )
                .on_click(cx.listener(|this, _, _, cx| this.set_tool(Tool::Select, cx))),
            )
            .child(
                tool_btn("t-shapes", shape_icon, shapes_on, t_shapes).on_click(cx.listener(
                    |this, e: &ClickEvent, _, cx| {
                        // First click picks the shape tool; clicking it again offers the others.
                        if matches!(this.tool, Tool::Shape(_)) {
                            this.menu = Some(Popup::Shapes);
                            this.menu_pos = e.position();
                            cx.notify();
                        } else {
                            this.set_tool(Tool::Shape(this.last_shape), cx);
                        }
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
            );
        // The tray: the tool well, the active tool's name (its letters morph as you switch),
        // then the one-shot actions.
        let bar = island_bar()
            .child(well)
            .child(
                div()
                    .w(px(64.))
                    .pl(px(10.))
                    .text_size(px(T_SMALL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(MUTED))
                    .child(motion::morph_text(
                        &self.labels.tool_name,
                        "tool-name",
                        tool_name,
                    )),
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
            .flex_none()
            .pb(px(14.))
            .pt(px(2.))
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
                    None => {
                        self.selected_annotation = None;
                        if self.project.appearance.device.is_some() {
                            self.begin_orbit(n);
                        }
                    }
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
                        // Stay on the tool that drew this so the next stroke doesn't
                        // require picking it again.
                        self.selected_annotation = Some(id);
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
        let a = self.project.canvas_aspect();
        a.w as f32 / a.h.max(1) as f32
    }

    /// Box size for a text annotation (normalised). Empty text is sized like its placeholder.
    fn text_box(&self, kind: &AnnotationKind) -> Option<(f32, f32)> {
        let AnnotationKind::Text {
            text,
            size,
            style,
            backdrop,
            ..
        } = kind
        else {
            return None;
        };
        let shown = if text.is_empty() {
            TEXT_PLACEHOLDER
        } else {
            text
        };
        self.app
            .renderer
            .text_box_norm(*style, *backdrop, shown, *size, self.canvas_aspect())
    }

    /// Resize a text annotation's rect to hug its text. The left edge and vertical centre stay put.
    fn fit_text_rect(&mut self, id: u64) {
        let Some(i) = self.project.annotations.iter().position(|a| a.id == id) else {
            return;
        };
        let Some((w, h)) = self.text_box(&self.project.annotations[i].kind) else {
            return;
        };
        let align = match &self.project.annotations[i].kind {
            AnnotationKind::Text { align, .. } => *align,
            _ => TextAlignment::Left,
        };
        let r = &mut self.project.annotations[i].rect;
        let cy = r.y + r.h / 2.0;
        // The aligned edge stays put while the text grows or shrinks.
        let x = match align {
            TextAlignment::Left => r.x,
            TextAlignment::Center => r.x + r.w / 2.0 - w / 2.0,
            TextAlignment::Right => r.x + r.w - w,
        };
        *r = NRect {
            x,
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
            backdrop: TextBackdrop::Standard,
            align: TextAlignment::Left,
        };
        let (w, h) = self.text_box(&kind).unwrap_or((0.2, 0.06));
        let x = if centred { x - w / 2.0 } else { x };
        // Keep the clip inside the video: at the very end it backs up instead of overhanging.
        let total = self.out_duration();
        let time = time.map(|(s, e)| {
            let len = (e - s).max(0.5).min(total);
            let s = s.min(total - len).max(0.0);
            (s, s + len)
        });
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
        let current = self
            .project
            .annotations
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| match &a.kind {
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
        let Some(id) = self.editing_text.take() else {
            return;
        };
        self.text_menu = None;
        let empty = self.project.annotations.iter().any(|a| {
            a.id == id
                && matches!(&a.kind, AnnotationKind::Text { text, .. } if text.trim().is_empty())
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
            text,
            size,
            style,
            backdrop,
            ..
        } = &a.kind
        else {
            return vec![];
        };
        let editing = self.editing_text == Some(a.id);
        let font_px = size * s;
        // Same side padding the renderer uses for this backdrop.
        let pad = match backdrop {
            TextBackdrop::Standard => font_px * 0.16,
            TextBackdrop::Box => font_px * 0.32,
            TextBackdrop::Pill => font_px * 0.5,
        }
        .max(2.0);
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
            .rounded(px(9.))
            .border_2()
            .border_color(c(ACCENT))
            .child(grip(true))
            .child(grip(false));
        if editing {
            // Match the faces the renderer paints with (bundled Geist).
            let font = match style {
                TextFace::Mono => Some(MONO),
                TextFace::Simple | TextFace::Bold => Some(SANS),
                TextFace::Rounded => None,
            };
            let weight = match style {
                TextFace::Bold => FontWeight::BOLD,
                _ => FontWeight::MEDIUM,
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
                .child(div().absolute().size_full().opacity(0.).child(
                    gpui_kit::component::input::Input::new(&self.text_input).appearance(false),
                ));
        }
        let mut out = vec![boxed.into_any_element()];
        if editing {
            // Above the box, or below it when there's no room on top.
            let bar_y = if by - 48.0 >= 0.0 {
                by - 48.0
            } else {
                by + bh + 10.0
            };
            out.push(self.text_style_bar(bx, bar_y, a, cx));
        }
        out
    }

    fn text_style_bar(&self, x: f32, y: f32, a: &Annotation, cx: &mut Context<Self>) -> AnyElement {
        let AnnotationKind::Text {
            size,
            color,
            style,
            backdrop,
            align,
            ..
        } = &a.kind
        else {
            return div().into_any_element();
        };
        let (id, size, color, style, backdrop, align) =
            (a.id, *size, *color, *style, *backdrop, *align);
        let open = self.text_menu;
        let trigger = |idn: &'static str, menu: TextMenu, body: AnyElement| {
            div()
                .id(idn)
                .h(px(28.))
                .px(px(8.))
                .gap(px(6.))
                .rounded(px(9.))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(T_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(TEXT))
                .when(open == Some(menu), |d| d.bg(c(0x2e2e33)))
                .child(veil(9., Hover::Ink))
                .child(body)
                .child(icon("chevron-down", 12.0, MUTED))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.text_menu = if this.text_menu == Some(menu) {
                        None
                    } else {
                        Some(menu)
                    };
                    cx.notify();
                }))
        };
        let sep = || div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(ca(HAIRLINE));
        let dot = |col: Rgb, d: f32| {
            div()
                .size(px(d))
                .rounded_full()
                .bg(raw(col.u32()))
                .border_1()
                .border_color(ca(0xffffff40))
        };
        let row = |idn: (&'static str, usize), selected: bool, body: AnyElement| {
            div()
                .id(idn)
                .h(px(28.))
                .px(px(8.))
                .rounded(px(R_CONTROL))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .cursor_pointer()
                .text_size(px(T_BODY))
                .text_color(c(TEXT))
                .child(veil(R_CONTROL, Hover::Ink))
                .child(body)
                .when(selected, |d| d.child(icon("check", 12.0, ACCENT)))
        };
        let dropdown: Option<AnyElement> = open.map(|m| {
            let (left, body): (f32, AnyElement) = match m {
                TextMenu::Style => (
                    0.0,
                    v_flex()
                        .children(
                            [
                                TextFace::Simple,
                                TextFace::Bold,
                                TextFace::Mono,
                                TextFace::Rounded,
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, f)| {
                                let label = div()
                                    .when(f == TextFace::Bold, |d| d.font_weight(FontWeight::BOLD))
                                    .when(f == TextFace::Mono, |d| d.font_family(MONO))
                                    .child(face_name(f));
                                row(("tx-face", i), f == style, label.into_any_element()).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.edit_text_kind(id, cx, |t| *t.face = f)
                                    }),
                                )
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
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.edit_text_kind(id, cx, |t| *t.size = sz),
                            ))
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
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .border_2()
                                .border_color(if col == color {
                                    c(ACCENT)
                                } else {
                                    ca(0x00000000)
                                })
                                .child(dot(col, 18.0))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.edit_text_kind(id, cx, |t| *t.color = col)
                                }))
                        }))
                        .into_any_element(),
                ),
                TextMenu::Backdrop => (
                    209.0,
                    v_flex()
                        .children(
                            [
                                TextBackdrop::Standard,
                                TextBackdrop::Box,
                                TextBackdrop::Pill,
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, b)| {
                                // Each option previews itself.
                                let label = div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(b != TextBackdrop::Standard, |d| {
                                        d.px(px(7.))
                                            .py(px(1.))
                                            .bg(raw(0x000000))
                                            .text_color(raw(0xffffff))
                                    })
                                    .when(b == TextBackdrop::Box, |d| d.rounded(px(4.)))
                                    .when(b == TextBackdrop::Pill, |d| d.rounded_full())
                                    .child(backdrop_name(b));
                                row(("tx-bd", i), b == backdrop, label.into_any_element())
                                    .h(px(32.))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.edit_text_kind(id, cx, |t| *t.backdrop = b)
                                    }))
                            }),
                        )
                        .into_any_element(),
                ),
                TextMenu::Align => (
                    264.0,
                    v_flex()
                        .children(
                            [
                                TextAlignment::Left,
                                TextAlignment::Center,
                                TextAlignment::Right,
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, al)| {
                                let label = h_flex()
                                    .gap(px(8.))
                                    .items_center()
                                    .child(icon(align_icon(al), 14.0, MUTED))
                                    .child(align_name(al));
                                row(("tx-al", i), al == align, label.into_any_element()).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.edit_text_kind(id, cx, |t| *t.align = al)
                                    }),
                                )
                            }),
                        )
                        .into_any_element(),
                ),
            };
            motion::pop_in(
                "tx-dropdown-in",
                div()
                    .id("tx-dropdown")
                    .absolute()
                    .left(px(left))
                    .top(px(42.))
                    .min_w(px(120.))
                    .p(px(4.))
                    .rounded(px(10.))
                    .bg(c(PANEL))
                    .border_1()
                    .border_color(ca(HAIRLINE))
                    .shadow(style::float())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(body),
            )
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
                    .rounded(px(R_CONTROL + 2.))
                    .bg(c(PANEL))
                    .border_1()
                    .border_color(ca(HAIRLINE))
                    .shadow(style::float())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(trigger(
                        "tx-style",
                        TextMenu::Style,
                        div()
                            .w(px(52.))
                            .child(motion::morph_text(
                                &self.labels.text_face,
                                "tx-face",
                                face_name(style),
                            ))
                            .into_any_element(),
                    ))
                    .child(sep())
                    .child(trigger(
                        "tx-size",
                        TextMenu::Size,
                        div()
                            .w(px(24.))
                            .child(motion::roll_text(
                                &self.labels.text_size,
                                "tx-size-label",
                                format!("{}", size as i32),
                            ))
                            .into_any_element(),
                    ))
                    .child(sep())
                    .child(trigger(
                        "tx-color",
                        TextMenu::Color,
                        dot(color, 16.0).into_any_element(),
                    ))
                    .child(sep())
                    .child(trigger(
                        "tx-backdrop",
                        TextMenu::Backdrop,
                        icon("drama", 16.0, TEXT).into_any_element(),
                    ))
                    .child(sep())
                    .child(trigger(
                        "tx-align",
                        TextMenu::Align,
                        icon(align_icon(align), 16.0, TEXT).into_any_element(),
                    )),
            )
            .children(dropdown)
            .into_any_element()
    }

    fn edit_text_kind(&mut self, id: u64, cx: &mut Context<Self>, f: impl FnOnce(TextStyleMut)) {
        self.snapshot_for_undo();
        if let Some(a) = self.project.annotations.iter_mut().find(|a| a.id == id) {
            if let AnnotationKind::Text {
                size,
                color,
                style,
                backdrop,
                align,
                ..
            } = &mut a.kind
            {
                f(TextStyleMut {
                    face: style,
                    size,
                    color,
                    backdrop,
                    align,
                });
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
            self.crop_rect = self.project.appearance.crop.unwrap_or(FULL_CROP);
            self.crop_mode = true;
            self.crop_aspect_open = false;
            self.crop_dims_dirty = true;
            self.playing = None;
            self.prepare_crop_still(cx);
        }
        self.dirty = true;
        cx.notify();
    }

    /// The image shown in the crop dialog: the screenshot itself, or a video frame.
    fn prepare_crop_still(&mut self, cx: &mut Context<Self>) {
        if !self.is_video() {
            self.crop_still = Some(crate::store::screenshot_file(&self.dir));
            return;
        }
        if self.crop_still.as_ref().is_some_and(|p| p.exists()) {
            return;
        }
        let video = crate::store::screen_video(&self.dir);
        let (sw, sh) = (self.project.source.width, self.project.source.height);
        let t = self
            .project
            .segments
            .first()
            .map(|s| s.start)
            .unwrap_or(0.0);
        let name = self
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "capture".into());
        let out = std::env::temp_dir().join(format!("cue-crop-{name}.png"));
        cx.spawn(async move |this, cx| {
            let o2 = out.clone();
            let ok = cx
                .background_spawn(async move {
                    let scale = (1600.0 / sw.max(1) as f32).min(1.0);
                    let (w, h) = ((sw as f32 * scale) as u32, (sh as f32 * scale) as u32);
                    crate::media::frame_at(&video, t, w.max(2), h.max(2))
                        .is_some_and(|pm| pm.save_png(&o2).is_ok())
                })
                .await;
            let _ = this.update(cx, |ed, cx| {
                if ok {
                    ed.crop_still = Some(out);
                } else {
                    ed.toast(
                        "Could not read a frame for the crop preview. The crop itself still works on Save.".into(),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_crop(&mut self, cx: &mut Context<Self>) {
        let r = self.crop_rect;
        let full = r.x <= 0.001 && r.y <= 0.001 && r.w >= 0.999 && r.h >= 0.999;
        self.crop_mode = false;
        self.edit(cx, |p| {
            p.appearance.crop = if full { None } else { Some(r) }
        });
    }

    pub fn cancel_crop(&mut self, cx: &mut Context<Self>) {
        self.crop_mode = false;
        self.crop_aspect_open = false;
        self.dirty = true;
        cx.notify();
    }

    /// Crop width/height in source pixels.
    pub fn crop_px(&self) -> (u32, u32) {
        let (sw, sh) = (
            self.project.source.width as f32,
            self.project.source.height as f32,
        );
        (
            (self.crop_rect.w * sw).round() as u32,
            (self.crop_rect.h * sh).round() as u32,
        )
    }

    /// Width-over-height of the crop in fraction units for the chosen aspect, if locked.
    fn crop_k(&self) -> Option<f32> {
        let (sw, sh) = (
            self.project.source.width.max(1) as f32,
            self.project.source.height.max(1) as f32,
        );
        self.crop_aspect.ratio(sw / sh).map(|r| r * sh / sw)
    }

    pub fn set_crop_aspect(&mut self, a: CropAspect, cx: &mut Context<Self>) {
        self.crop_aspect = a;
        self.crop_aspect_open = false;
        if let Some(k) = self.crop_k() {
            // Largest rect of that shape, centred on the current crop.
            let (cx0, cy0) = (
                self.crop_rect.x + self.crop_rect.w / 2.0,
                self.crop_rect.y + self.crop_rect.h / 2.0,
            );
            let (mut w, mut h) = (1.0f32, 1.0 / k);
            if h > 1.0 {
                h = 1.0;
                w = k;
            }
            self.crop_rect = CropRect {
                x: (cx0 - w / 2.0).clamp(0.0, 1.0 - w),
                y: (cy0 - h / 2.0).clamp(0.0, 1.0 - h),
                w,
                h,
            };
        }
        self.crop_dims_dirty = true;
        cx.notify();
    }

    /// Apply a typed width or height (source pixels), keeping the locked aspect.
    pub fn apply_crop_dim(&mut self, width: bool, text: &str, cx: &mut Context<Self>) {
        let Ok(v) = text.trim().parse::<f32>() else {
            self.crop_dims_dirty = true;
            cx.notify();
            return;
        };
        let (sw, sh) = (
            self.project.source.width.max(1) as f32,
            self.project.source.height.max(1) as f32,
        );
        let mut r = self.crop_rect;
        const MIN: f32 = 0.04;
        if width {
            r.w = (v / sw).clamp(MIN, 1.0);
            if let Some(k) = self.crop_k() {
                r.h = (r.w / k).min(1.0);
                r.w = r.h * k;
            }
        } else {
            r.h = (v / sh).clamp(MIN, 1.0);
            if let Some(k) = self.crop_k() {
                r.w = (r.h * k).min(1.0);
                r.h = r.w / k;
            }
        }
        r.x = r.x.min(1.0 - r.w).max(0.0);
        r.y = r.y.min(1.0 - r.h).max(0.0);
        self.crop_rect = r;
        self.crop_dims_dirty = true;
        cx.notify();
    }

    pub fn crop_modal(&self, cx: &mut Context<Self>) -> AnyElement {
        let r = self.crop_rect;
        let (sw, sh) = (
            self.project.source.width.max(1) as f32,
            self.project.source.height.max(1) as f32,
        );
        // Fit the source into the stage measured last frame.
        let fit = self.bounds_of(bkey("crop-stage", 0)).map(|b| {
            let (aw, ah) = (f32::from(b.size.width), f32::from(b.size.height));
            let aspect = sw / sh;
            let (mut w, mut h) = (aw, aw / aspect);
            if h > ah {
                h = ah;
                w = h * aspect;
            }
            ((aw - w) / 2.0, (ah - h) / 2.0, w, h)
        });
        let handle = |h: CropHandle, l: f32, t: f32| {
            div()
                .id(("crop-h", h as usize))
                .absolute()
                .left(relative(l))
                .top(relative(t))
                .ml(px(-7.))
                .mt(px(-7.))
                .size(px(14.))
                .rounded_full()
                // Not theme colours: the handles sit on the picture and on the dialog, so a
                // white face with a dark rim and a shadow reads on light and dark alike.
                .bg(raw(0xffffff))
                .border_1()
                .border_color(raw(0x000000).opacity(0.45))
                .shadow(vec![BoxShadow {
                    color: raw(0x000000).opacity(0.35),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(3.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .cursor(match h {
                    CropHandle::N | CropHandle::S => CursorStyle::ResizeUpDown,
                    CropHandle::E | CropHandle::W => CursorStyle::ResizeLeftRight,
                    _ => CursorStyle::Crosshair,
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.begin_crop_drag(h, e.position, cx)
                    }),
                )
        };
        let shade = |l: f32, t: f32, w: f32, h: f32| {
            div()
                .absolute()
                .left(relative(l))
                .top(relative(t))
                .w(relative(w))
                .h(relative(h))
                .bg(ca(0x000000a6))
        };
        let image = fit.map(|(ox, oy, w, h)| {
            div()
                .absolute()
                .left(px(ox))
                .top(px(oy))
                .w(px(w))
                .h(px(h))
                .child(self.track(bkey("crop-area", 0)))
                .children(
                    self.crop_still
                        .clone()
                        .map(|p| img(p).absolute().size_full().object_fit(ObjectFit::Fill)),
                )
                .child(shade(0.0, 0.0, 1.0, r.y))
                .child(shade(0.0, r.y + r.h, 1.0, 1.0 - r.y - r.h))
                .child(shade(0.0, r.y, r.x, r.h))
                .child(shade(r.x + r.w, r.y, 1.0 - r.x - r.w, r.h))
                .child(
                    div()
                        .id("crop-box")
                        .absolute()
                        .left(relative(r.x))
                        .top(relative(r.y))
                        .w(relative(r.w))
                        .h(relative(r.h))
                        .border_2()
                        .border_color(raw(0xffffff))
                        // A dark hairline outside the white frame keeps it visible on a light
                        // picture or a white dialog.
                        .shadow(vec![BoxShadow {
                            color: raw(0x000000).opacity(0.45),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(1.),
                            inset: false,
                        }])
                        .cursor_move()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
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
                .child(handle(CropHandle::E, r.x + r.w, r.y + r.h / 2.0))
        });
        let dim_field =
            |label: &'static str, input: &Entity<gpui_kit::component::input::InputState>| {
                h_flex()
                    .w(px(112.))
                    .h(px(34.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .gap(px(6.))
                    .items_center()
                    .rounded(px(10.))
                    .bg(c(STACK))
                    .child(
                        div()
                            .text_size(px(T_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(FAINT))
                            .child(label),
                    )
                    .child(
                        div().flex_1().child(
                            gpui_kit::component::input::Input::new(input)
                                .appearance(false)
                                .text_size(px(T_LABEL)),
                        ),
                    )
            };
        let aspect_menu = div()
            .relative()
            .child(
                h_flex()
                    .id("crop-aspect")
                    .h(px(34.))
                    .px(px(12.))
                    .gap(px(8.))
                    .items_center()
                    .rounded(px(10.))
                    .cursor_pointer()
                    .child(veil(10., Hover::Raise).selected(self.crop_aspect_open, STACK))
                    .child(icon("layout-template", 15.0, MUTED))
                    .child(
                        div()
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::MEDIUM)
                            .child(motion::morph_text(
                                &self.labels.crop_aspect,
                                "crop-aspect-label",
                                self.crop_aspect.label(),
                            )),
                    )
                    .child(icon("chevron-down", 13.0, MUTED))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.crop_aspect_open = !this.crop_aspect_open;
                        cx.notify();
                    })),
            )
            .when(self.crop_aspect_open, |d| {
                // Deferred so it paints above the image stage laid out after it.
                d.child(deferred(motion::pop_in(
                    "aspect-menu-in",
                    v_flex()
                        .id("aspect-menu")
                        .occlude()
                        .absolute()
                        .top(px(40.))
                        .left_0()
                        .w(px(160.))
                        .p(px(4.))
                        .rounded(px(10.))
                        .floating(0x181818)
                        .children(CropAspect::ALL.into_iter().enumerate().map(|(i, a)| {
                            h_flex()
                                .id(("aspect", i))
                                .h(px(30.))
                                .px(px(10.))
                                .items_center()
                                .justify_between()
                                .rounded(px(9.))
                                .cursor_pointer()
                                .text_size(px(T_LABEL))
                                .child(veil(9., Hover::Raise))
                                .child(a.label())
                                .when(self.crop_aspect == a, |d| {
                                    d.child(icon("check", 13.0, MUTED))
                                })
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.set_crop_aspect(a, cx)),
                                )
                        })),
                )))
            });
        let header = h_flex()
            .h(px(60.))
            .px(px(16.))
            .items_center()
            .child(
                h_flex().flex_1().child(
                    h_flex()
                        .id("crop-reset")
                        .h(px(32.))
                        .px(px(10.))
                        .gap(px(8.))
                        .items_center()
                        .rounded(px(9.))
                        .cursor_pointer()
                        .child(veil(9., Hover::Raise))
                        .child(icon("rotate-ccw", 16.0, MUTED))
                        .child(
                            div()
                                .text_size(px(T_LABEL))
                                .font_weight(FontWeight::MEDIUM)
                                .child("Reset"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.crop_rect = FULL_CROP;
                            this.crop_aspect = CropAspect::Any;
                            this.crop_dims_dirty = true;
                            cx.notify();
                        })),
                ),
            )
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .child(dim_field("W", &self.crop_w_input))
                    .child(dim_field("H", &self.crop_h_input))
                    .child(aspect_menu),
            )
            .child(
                h_flex().flex_1().justify_end().child(
                    div()
                        .id("crop-x")
                        .size(px(30.))
                        .rounded(px(9.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(veil(9., Hover::Raise))
                        .child(icon("x", 18.0, MUTED))
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_crop(cx))),
                ),
            );
        let footer = h_flex()
            .h(px(62.))
            .px(px(16.))
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .id("crop-cancel")
                    .h(px(34.))
                    .px(px(14.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(10.))
                    .raised_on(0x3a3a40)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(veil(10., Hover::Ink))
                    .child(
                        div()
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Cancel"),
                    )
                    .child(
                        div()
                            .text_size(px(T_SMALL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(FAINT))
                            .child("ESC"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_crop(cx))),
            )
            .child(
                h_flex()
                    .id("crop-save")
                    .h(px(34.))
                    .px(px(14.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(10.))
                    .raised_on(ACCENT)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(veil(10., Hover::Wash(c(ON_ACCENT))))
                    .child(
                        div()
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ON_ACCENT))
                            .child("Save changes"),
                    )
                    .child(icon("corner-down-left", 15.0, ON_ACCENT))
                    .on_click(cx.listener(|this, _, _, cx| this.save_crop(cx))),
            );
        div()
            .id("crop-scrim")
            .absolute()
            .size_full()
            // Clear the title bar so the traffic lights stay free.
            .pt(px(52.))
            .pb(px(28.))
            .px(px(40.))
            .flex()
            .justify_center()
            .bg(ca(0x000000a0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(1040.))
                    .h_full()
                    .max_h(px(780.))
                    .rounded(px(18.))
                    .floating(PANEL)
                    .child(header)
                    .child(
                        div()
                            .flex_1()
                            .relative()
                            .mx(px(28.))
                            .my(px(4.))
                            .child(self.track(bkey("crop-stage", 0)))
                            .children(image),
                    )
                    .child(footer),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.crop_aspect_open {
                        this.crop_aspect_open = false;
                        cx.notify();
                    }
                }),
            )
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
        if let Some(k) = self.crop_k() {
            r = lock_aspect(r, handle, k, self.crop_rect);
        }
        self.crop_rect = r;
        self.crop_dims_dirty = true;
        cx.notify();
    }

    // ------------------------------------------------------------ keyboard

    pub fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = e.keystroke.key.as_str();
        let m = &e.keystroke.modifiers;
        // Typing a speed: no editor shortcuts (Space, ⌫) fire, and Escape cancels.
        if self.speed_dialog.is_some() {
            if k == "escape" {
                self.close_custom_speed(window, cx);
            }
            return;
        }
        // Editing the transcript: Escape cancels, ⌘↩ saves, everything else is typing.
        if self.transcript_edit.is_some() {
            if k == "escape" {
                self.close_transcript_edit(window, cx);
            } else if k == "enter" && m.platform {
                self.save_transcript_edit(window, cx);
            }
            return;
        }
        if self.editing_text.is_some() {
            if k == "escape" || k == "enter" {
                self.end_text_edit(cx);
                self.focus.focus(window, cx);
            }
            return;
        }
        if m.platform && !m.shift && !m.alt && !m.control {
            if k == "\\" {
                haptic::tap();
                self.drawer_open = !self.drawer_open;
                cx.notify();
                return;
            }
            if let Some(Sel::Zoom(i)) = self.sel {
                match k {
                    "c" => return self.copy_zoom(i, cx),
                    "v" => return self.paste_zoom(i, cx),
                    _ => {}
                }
            }
        }
        let command = cx
            .try_global::<crate::settings::AppSettings>()
            .and_then(|s| s.settings.editor_command_for(&e.keystroke));
        if let Some(cmd) = command {
            self.run_command(cmd, window, cx);
            return;
        }
        match k {
            "enter" if self.crop_mode => self.save_crop(cx),
            "escape" => {
                if self.crop_mode {
                    self.crop_mode = false;
                    self.crop_aspect_open = false;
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
        self.start_glaze();
    }

    #[allow(dead_code)]
    fn unused_v(&self) -> impl IntoElement {
        v_flex()
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui exports its own `test` attribute.
    use super::{CropHandle, lock_aspect};
    use crate::project::CropRect;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn inside(r: CropRect) -> bool {
        r.x >= -1e-4 && r.y >= -1e-4 && r.x + r.w <= 1.0 + 1e-4 && r.y + r.h <= 1.0 + 1e-4
    }

    #[test]
    fn corner_drag_keeps_ratio_and_opposite_corner() {
        let old = CropRect {
            x: 0.2,
            y: 0.2,
            w: 0.4,
            h: 0.4,
        };
        let dragged = CropRect {
            x: 0.2,
            y: 0.2,
            w: 0.5,
            h: 0.3,
        };
        let r = lock_aspect(dragged, CropHandle::SE, 1.0, old);
        assert!(approx(r.w / r.h, 1.0));
        assert!(approx(r.x, 0.2) && approx(r.y, 0.2));
        assert!(inside(r));
    }

    #[test]
    fn north_west_drag_stays_anchored_bottom_right() {
        let old = CropRect {
            x: 0.3,
            y: 0.3,
            w: 0.4,
            h: 0.4,
        };
        let dragged = CropRect {
            x: 0.0,
            y: 0.25,
            w: 0.7,
            h: 0.45,
        };
        let r = lock_aspect(dragged, CropHandle::NW, 2.0, old);
        assert!(approx(r.w / r.h, 2.0));
        assert!(approx(r.x + r.w, 0.7) && approx(r.y + r.h, 0.7));
        assert!(inside(r));
    }

    #[test]
    fn locked_rect_never_leaves_the_image() {
        for (i, handle) in [
            CropHandle::N,
            CropHandle::S,
            CropHandle::E,
            CropHandle::W,
            CropHandle::NE,
            CropHandle::NW,
            CropHandle::SE,
            CropHandle::SW,
        ]
        .into_iter()
        .enumerate()
        {
            for k in [0.5f32, 1.0, 1.7, 3.0] {
                let old = CropRect {
                    x: 0.1,
                    y: 0.15,
                    w: 0.6,
                    h: 0.5,
                };
                let dragged = CropRect {
                    x: 0.0,
                    y: 0.0,
                    w: 1.0,
                    h: 1.0,
                };
                let r = lock_aspect(dragged, handle, k, old);
                assert!(inside(r), "case {i} k {k}: {r:?}");
                assert!(approx(r.w / r.h, k), "case {i} k {k}: {r:?}");
            }
        }
    }
}
