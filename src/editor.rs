//! Editor window: top bar, live preview, inspector rail + panel.

use crate::project::{Fill, Mode, Project, Rgb, Zoom};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{Selectable, h_flex, v_flex};
use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Zoom,
    Background,
    Cursor,
    Camera,
    Layout,
}

impl Panel {
    const ALL: [Panel; 5] = [
        Panel::Zoom,
        Panel::Background,
        Panel::Cursor,
        Panel::Camera,
        Panel::Layout,
    ];

    fn label(self) -> &'static str {
        match self {
            Panel::Zoom => "Zoom",
            Panel::Background => "Background",
            Panel::Cursor => "Cursor",
            Panel::Camera => "Camera",
            Panel::Layout => "Layout",
        }
    }
}

pub struct Editor {
    project: Project,
    mode: Mode,
    panel: Panel,
}

impl Editor {
    pub fn new() -> Self {
        Editor {
            project: Project::default(),
            mode: Mode::Static,
            panel: Panel::Zoom,
        }
    }

    fn set_zoom_kind(&mut self, kind: ZoomKind, cx: &mut Context<Self>) {
        let scale = match self.project.appearance.zoom {
            Zoom::Auto { scale } | Zoom::Manual { scale, .. } => scale,
            Zoom::None => 1.0,
        };
        self.project.appearance.zoom = match kind {
            ZoomKind::Auto => Zoom::Auto { scale },
            ZoomKind::Manual => Zoom::Manual {
                scale,
                focus: (0.0, 0.0),
            },
            ZoomKind::None => Zoom::None,
        };
        cx.notify();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ZoomKind {
    Auto,
    Manual,
    None,
}

const BG: u32 = 0x151517;
const SURFACE: u32 = 0x1c1c1f;
const ACCENT: u32 = 0x1ba1f2;

fn wallpaper_color(fill: &Fill) -> Rgb {
    match fill {
        Fill::Color(c) => *c,
        Fill::Gradient { from, .. } => *from,
        _ => Rgb(0x2b, 0x3a, 0xa8),
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = wallpaper_color(&self.project.appearance.background.fill);
        let pad = self.project.appearance.background.padding;
        let radius = self.project.appearance.border.radius;

        let top_bar = h_flex()
            .h(px(44.))
            .px_3()
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("static")
                            .label("Static")
                            .selected(self.mode == Mode::Static)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = Mode::Static;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("motion")
                            .label("Motion")
                            .selected(self.mode == Mode::Motion)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mode = Mode::Motion;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("crop").label("Crop"))
                    .child(Button::new("export").label("Export"))
                    .child(Button::new("done").primary().label("Done")),
            );

        let preview = div().flex_1().p_6().child(
            div()
                .size_full()
                .rounded(px(10.))
                .bg(rgb(bg.0 as u32 * 0x10000
                    + bg.1 as u32 * 0x100
                    + bg.2 as u32))
                .p(relative(pad / 100.0))
                .child(
                    div()
                        .size_full()
                        .rounded(px(radius))
                        .bg(rgb(0x0c0c0e))
                        .shadow_lg(),
                ),
        );

        let rail = v_flex().gap_1().p_1().children(Panel::ALL.map(|p| {
            Button::new(p.label())
                .label(p.label())
                .selected(self.panel == p)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.panel = p;
                    cx.notify();
                }))
        }));

        let zoom_kind = match self.project.appearance.zoom {
            Zoom::Auto { .. } => ZoomKind::Auto,
            Zoom::Manual { .. } => ZoomKind::Manual,
            Zoom::None => ZoomKind::None,
        };
        let panel_body =
            match self.panel {
                Panel::Zoom => v_flex().gap_2().child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("z-auto")
                                .label("Auto")
                                .selected(zoom_kind == ZoomKind::Auto)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_zoom_kind(ZoomKind::Auto, cx)
                                })),
                        )
                        .child(
                            Button::new("z-manual")
                                .label("Manual")
                                .selected(zoom_kind == ZoomKind::Manual)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_zoom_kind(ZoomKind::Manual, cx)
                                })),
                        )
                        .child(
                            Button::new("z-none")
                                .label("None")
                                .selected(zoom_kind == ZoomKind::None)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_zoom_kind(ZoomKind::None, cx)
                                })),
                        ),
                ),
                other => v_flex().child(other.label()),
            };

        v_flex()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(0xe8e8ea))
            .child(top_bar)
            .child(
                h_flex().flex_1().child(preview).child(rail).child(
                    v_flex()
                        .w(px(300.))
                        .m_2()
                        .p_3()
                        .rounded(px(14.))
                        .bg(rgb(SURFACE))
                        .child(panel_body),
                ),
            )
            .child(div().h(px(160.)).bg(rgb(SURFACE)).border_color(rgb(ACCENT)))
    }
}
