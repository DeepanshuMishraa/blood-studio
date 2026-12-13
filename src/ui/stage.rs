//! The editor's stage. The window is a frame; the canvas sits on the stage, an inset sheet lit
//! from above by a soft spotlight.
//!
//! - **Title bar**: the capture's name on the left, the panel dock in the middle, the way out
//!   (Done, Export) on the right. The dock is a row of icons; the open panel expands into an ink
//!   capsule that carries its name. Picking it again folds the inspector away.
//! - **Stage**: the canvas, centred, with room around it.
//! - **Deck**: the timeline under the stage, or the annotation tools for a still.
//! - **Inspector**: a full-height column on the right, the panel's name set large in the serif.

use super::editor::*;
use super::*;
use crate::project::{Mode, SourceKind};
use gpui_kit::component::{h_flex, v_flex};
use std::time::Duration;

/// Dock key size and the dock's padding.
const KEY: f32 = 30.;
const PAD: f32 = 3.;
/// Inspector width, and the frame's gutter around the stage.
const DRAWER_W: f32 = 304.;
const GUTTER: f32 = 10.;
/// Room for the traffic lights before the title starts.
const LIGHTS: f32 = 84.;
/// Title bar height.
const BAR_H: f32 = 52.;

/// The iOS sheet curve, cubic-bezier(0.32, 0.72, 0, 1): fast out of the gate, long settle.
fn ease_sheet(t: f32) -> f32 {
    let (x1, y1, x2, y2) = (0.32f32, 0.72f32, 0.0f32, 1.0f32);
    let bez = |a: f32, b: f32, s: f32| {
        3. * a * s * (1. - s).powi(2) + 3. * b * s * s * (1. - s) + s.powi(3)
    };
    let dbez = |a: f32, b: f32, s: f32| {
        3. * a * (1. - s).powi(2) + 6. * (b - a) * s * (1. - s) + 3. * (1. - b) * s * s
    };
    let mut s = t;
    for _ in 0..6 {
        let d = dbez(x1, x2, s);
        if d.abs() < 1e-5 {
            break;
        }
        s = (s - (bez(x1, x2, s) - t) / d).clamp(0., 1.);
    }
    bez(y1, y2, s)
}

/// A round, quiet icon button for the title bar: no fill until hovered.
fn ghost_key(id: &'static str, name: &'static str, color: u32, hover: Hover) -> Stateful<Div> {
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
        .child(veil(R_CONTROL, hover))
        .child(icon(name, 15.0, color))
}

fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
}

impl Editor {
    /// Open `panel` in the inspector, or fold the inspector away if it already shows it.
    fn pick_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        if self.panel == panel {
            self.drawer_open = !self.drawer_open;
        } else {
            self.panel = panel;
            self.drawer_open = true;
        }
        cx.notify();
    }

    /// The panel dock: one icon per panel. The open one widens into an ink capsule with its
    /// name, so the dock always says where you are without a row of words.
    fn dock(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.drawer_open;
        let keys = self.panels().into_iter().map(|(panel, name)| {
            let sel = self.panel == panel;
            let lit = sel && open;
            let title = Self::panel_title(panel);
            let hint = if lit {
                format!("{title}   ⌘\\ to fold")
            } else {
                title.to_string()
            };
            h_flex()
                .id(("dock", panel as usize))
                .relative()
                .h(px(KEY))
                .min_w(px(KEY))
                .px(px(if lit { 11. } else { 0. }))
                .gap(px(7.))
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, _| {
                    haptic::play(haptic::Haptic::Tick)
                })
                .child(
                    veil(R_CONTROL, if lit { Hover::None } else { Hover::Ink })
                        .selected(lit, TEXT)
                        .selected(sel && !open, STACK_HOVER),
                )
                .child(icon(
                    name,
                    15.0,
                    if lit {
                        ON_ACCENT
                    } else if sel {
                        TEXT
                    } else {
                        MUTED
                    },
                ))
                .when(lit, |d| {
                    d.child(
                        div()
                            .text_size(px(T_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ON_ACCENT))
                            .whitespace_nowrap()
                            .child(title)
                            .with_animation(
                                ("dock-word", panel as usize),
                                Animation::new(Duration::from_millis(260))
                                    .with_easing(ease_out_quint()),
                                |d, t| d.opacity(t).ml(px(-6. * (1. - t))),
                            ),
                    )
                })
                .when(!lit, |d| d.tooltip(tip(hint)))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_panel(panel, cx)))
        });
        let crop = div()
            .id("dock-crop")
            .relative()
            .size(px(KEY))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| {
                haptic::play(haptic::Haptic::Tick)
            })
            .child(veil(R_CONTROL, Hover::Ink).selected(self.crop_mode, TEXT))
            .child(icon(
                "crop-fill",
                15.0,
                if self.crop_mode { ON_ACCENT } else { MUTED },
            ))
            .tooltip(tip(
                self.tip_for("Crop", crate::settings::EditorCommand::Crop, cx),
            ))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_crop(cx)));
        h_flex()
            .id("dock")
            .p(px(PAD))
            .gap(px(2.))
            .items_center()
            .rounded_full()
            .sunken()
            .children(keys)
            .child(div().w(px(1.)).h(px(14.)).mx(px(4.)).bg(ca(HAIRLINE)))
            .child(crop)
    }

    /// The inspector: a full-height column on the frame. It stays mounted while folded so
    /// folding can play out; its width runs to zero and the stage takes the room.
    fn drawer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.drawer_open;
        let title = Self::panel_title(self.panel);
        let column = v_flex()
            .w(px(DRAWER_W))
            .h_full()
            .overflow_hidden()
            .child(
                h_flex()
                    .pl(px(20.))
                    .pr(px(10.))
                    .pt(px(6.))
                    .h(px(52.))
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .child(
                        // The title rolls in with each panel, so switching reads as one move.
                        display(title, 28.).with_animation(
                            ("panel-title", self.panel as usize),
                            Animation::new(Duration::from_millis(320))
                                .with_easing(ease_out_quint()),
                            |d, t| d.opacity(t).mt(px(8. * (1. - t))),
                        ),
                    )
                    .child(
                        ghost_key("drawer-fold", "sidebar-fold-fill", FAINT, Hover::Ink)
                            .tooltip(tip("Fold   ⌘\\"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.drawer_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("inspector-scroll")
                    .flex_1()
                    .min_h_0()
                    .px(px(20.))
                    .pt(px(10.))
                    .pb(px(20.))
                    .overflow_y_scroll()
                    .child(
                        // A new panel settles in: a short fade with a slight rise.
                        div()
                            .when(self.inspector_list_open(), |d| d.h_full())
                            .child(self.inspector(cx))
                            .with_animation(
                                ("panel-in", self.panel as usize),
                                Animation::new(Duration::from_millis(240))
                                    .with_easing(ease_out_quint()),
                                |d, t| d.opacity(t).mt(px(10. * (1. - t))),
                            ),
                    ),
            );
        // The slot's width runs to zero so the stage takes the room, while the column slides a
        // little toward the edge and fades; folded, it is invisible and out of hit-testing.
        let dur = Duration::from_millis(if open { 320 } else { 220 });
        let k_of = move |t: f32| if open { t } else { 1. - t };
        let sheet = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(DRAWER_W))
            .child(column)
            .with_animation(
                ("drawer-sheet", usize::from(open)),
                Animation::new(dur).with_easing(ease_sheet),
                move |d, t| {
                    let k = k_of(t);
                    d.ml(px(24. * (1. - k)))
                        .opacity(k.powf(0.6))
                        .when(k <= 0.001, |d| d.invisible())
                },
            );
        div()
            .id("drawer")
            .relative()
            .h_full()
            .flex_none()
            .child(sheet)
            .with_animation(
                ("drawer-slot", usize::from(open)),
                Animation::new(dur).with_easing(ease_sheet),
                move |d, t| d.w(px(DRAWER_W * k_of(t))),
            )
    }

    /// The stage: an inset sheet holding the canvas, with a soft pool of light above it.
    fn stage(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let light = (!theme::is_light()).then(|| {
            div()
                .absolute()
                .top(px(-40.))
                .left(relative(0.3))
                .w(relative(0.4))
                .h(px(60.))
                .rounded_full()
                .shadow(vec![BoxShadow {
                    color: raw(0xffffff).opacity(0.07),
                    offset: point(px(0.), px(40.)),
                    blur_radius: px(220.),
                    spread_radius: px(60.),
                    inset: false,
                }])
        });
        div()
            .id("stage")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded(px(R_SHEET - 4.))
            .staged()
            .when(theme::is_light(), |d| d.shadow(style::rest()))
            .overflow_hidden()
            .children(light)
            .child(h_flex().size_full().child(self.preview(cx)))
    }

    /// The title bar: the capture's name, the dock, and the way out.
    fn marquee(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // The name, then what it is as a quiet mono caption: a still or a recording, with a
        // tally dot for recordings.
        let still = self.project.source.kind == SourceKind::Screenshot;
        let kind = h_flex()
            .gap(px(5.))
            .items_center()
            .when(!still, |d| {
                d.child(div().size(px(5.)).rounded_full().bg(c(DANGER)))
            })
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(T_MICRO))
                    .text_color(c(FAINT))
                    .child(if still { "STILL" } else { "RECORDING" }),
            );
        let name = self.project.name.clone();
        let chip = v_flex()
            .gap(px(1.))
            .child(
                div()
                    .max_w(px(260.))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(px(T_LABEL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(TEXT))
                    .child(name),
            )
            .child(kind);
        // Stills choose how they're shown: a still frame, or a short motion piece. Two words in
        // a trough beside the name, a lifted segment sliding under the chosen one.
        let motion = self.project.mode == Mode::Motion;
        let mode_word = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .w(px(64.))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .text_size(px(T_SMALL))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(if on { TEXT } else { FAINT }))
                .when(!on, |d| d.hover(|s| s.text_color(c(TEXT))))
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    if !on {
                        haptic::play(haptic::Haptic::Tick)
                    }
                })
                .child(label)
        };
        let mode_switch = still.then(|| {
            h_flex()
                .id("mode-switch")
                .relative()
                .p(px(2.))
                .gap(px(2.))
                .rounded_full()
                .sunken()
                .child(segment_pill(usize::from(motion), 2, 2., 2., R_CONTROL))
                .child(mode_word("mode-still", "Still", !motion).on_click(
                    cx.listener(|this, _, _, cx| this.set_mode(Mode::Static, cx)),
                ))
                .child(mode_word("mode-motion", "Motion", motion).on_click(
                    cx.listener(|this, _, _, cx| this.set_mode(Mode::Motion, cx)),
                ))
        });
        let export = h_flex()
            .h(px(32.))
            .rounded_full()
            .bg(c(SIGNAL))
            .child(
                h_flex()
                    .id("export")
                    .relative()
                    .h_full()
                    .pl(px(16.))
                    .pr(px(10.))
                    .gap(px(7.))
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(
                        veil(R_CONTROL, Hover::Wash(c(ON_ACCENT))).corners(
                            16., 0., 0., 16.,
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(T_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ON_ACCENT))
                            .child("Export"),
                    )
                    .tooltip(tip(self.tip_for(
                        "Export",
                        crate::settings::EditorCommand::Export,
                        cx,
                    )))
                    .on_click(cx.listener(|this, _, _, cx| this.open_export(cx))),
            )
            .child(div().w(px(1.)).h(px(14.)).bg(c(ON_ACCENT).opacity(0.16)))
            .child(
                div()
                    .id("export-menu")
                    .relative()
                    .h_full()
                    .w(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(
                        veil(R_CONTROL, Hover::Wash(c(ON_ACCENT))).corners(
                            0., 16., 16., 0.,
                        ),
                    )
                    .child(icon("chevron-down", 12.0, ON_ACCENT))
                    .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                        this.menu = if this.menu == Some(Popup::Export) {
                            None
                        } else {
                            Some(Popup::Export)
                        };
                        this.menu_pos = e.position();
                        cx.notify();
                    })),
            );
        let done = h_flex()
            .id("done")
            .relative()
            .h(px(32.))
            .px(px(14.))
            .items_center()
            .rounded_full()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(R_CONTROL, Hover::Raise))
            .child(
                div()
                    .text_size(px(T_BODY))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(MUTED))
                    .child("Done"),
            )
            .tooltip(tip("Close the editor"))
            .on_click(cx.listener(|_, _, window, _| window.remove_window()));
        // Destructive, but quiet at rest: a faint icon that only warms under the pointer.
        let delete = ghost_key("delete", "trash-fill", FAINT, Hover::Wash(c(DANGER)))
            .tooltip(tip("Delete capture"))
            .on_click(cx.listener(|this, _, window, cx| this.delete_capture(window, cx)));
        let fold = (!self.drawer_open).then(|| {
            ghost_key("drawer-unfold", "sidebar-fold-fill", MUTED, Hover::Ink)
                .tooltip(tip("Show inspector   ⌘\\"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.drawer_open = true;
                    cx.notify();
                }))
        });
        h_flex()
            .relative()
            .h(px(BAR_H))
            .w_full()
            .flex_none()
            .pl(px(LIGHTS))
            .pr(px(GUTTER + 2.))
            .items_center()
            .justify_between()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(self.dock(cx)),
            )
            .child(
                h_flex()
                    .gap(px(14.))
                    .items_center()
                    .child(chip)
                    .children(mode_switch),
            )
            .child(
                h_flex()
                    .gap(px(4.))
                    .items_center()
                    .child(delete)
                    .children(fold)
                    .child(done)
                    .child(div().w(px(4.)))
                    .child(export),
            )
    }
}

impl Render for Editor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let deck = if self.has_timeline() {
            self.timeline(cx).into_any_element()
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
            .child(self.marquee(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .pl(px(GUTTER))
                            .pb(px(GUTTER))
                            .when(!self.drawer_open, |d| d.pr(px(GUTTER)))
                            .child(self.stage(cx))
                            // The deck's top edge is measured so the canvas is kept above it
                            // (see `preview`).
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .flex_none()
                                    .child(deck)
                                    .child(self.track(bkey("deck", 0))),
                            ),
                    )
                    .child(self.drawer(cx)),
            )
            .children(self.overlays(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::ease_sheet;

    #[test]
    fn sheet_curve_runs_from_rest_to_rest_and_front_loads() {
        assert!(ease_sheet(0.0).abs() < 1e-3);
        assert!((ease_sheet(1.0) - 1.0).abs() < 1e-3);
        // Most of the travel happens early: a sheet that leaps out, then settles.
        assert!(ease_sheet(0.3) > 0.6, "{}", ease_sheet(0.3));
        let mut last = 0.0;
        for i in 0..=20 {
            let y = ease_sheet(i as f32 / 20.0);
            assert!(y + 1e-4 >= last, "not monotonic at {i}");
            last = y;
        }
    }
}
