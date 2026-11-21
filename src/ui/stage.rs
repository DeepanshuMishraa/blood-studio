//! The editor's stage. The canvas owns the window; every control is an island floating over it.
//!
//! - **Spine** (left edge): a column of panel keys. Picking one slides the inspector drawer out
//!   of it; picking the open one again folds the drawer away and gives the canvas the room.
//!   Below it sit the canvas tools (crop, still/motion) and, alone at the foot, delete.
//! - **Drawer**: the inspector, as a sheet that grows out of the spine (⌘\ toggles it).
//! - **Marquee** (top edge): the capture's name as a chip, and the export cluster on the right.
//! - **Deck** (bottom edge): the timeline island, or the annotation tools for a still.

use super::editor::*;
use super::*;
use crate::project::{Mode, SourceKind};
use gpui_kit::component::{h_flex, v_flex};
use std::time::Duration;

/// Spine key size, and the island's padding and gap around the keys.
const KEY: f32 = 38.;
const PAD: f32 = 5.;
const GAP: f32 = 3.;
/// Inspector drawer width, and the gutter between islands.
const DRAWER_W: f32 = 292.;
const GUTTER: f32 = 10.;
/// Room for the traffic lights before the marquee starts.
const LIGHTS: f32 = 84.;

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

/// A key on the spine: an icon in a square, its name in a tooltip.
fn spine_key(
    id: impl Into<ElementId>,
    name: &'static str,
    on: bool,
    tip: SharedString,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .size(px(KEY))
        .flex_none()
        .rounded(px(R_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, _| {
            haptic::play(haptic::Haptic::Tick)
        })
        .when(!on, |d| d.child(veil(R_CONTROL, Hover::Ink)))
        .child(icon(name, 17.0, if on { TEXT } else { FAINT }))
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
}

/// An island on the stage: a floating plate.
fn island(radius: f32) -> Div {
    div().relative().rounded(px(radius)).floating(PANEL)
}

/// A spine island: a plate with a whisper of grain. Spine islands never change size, so
/// their grain is worked out once and costs only its paint.
fn key_island() -> Div {
    island(R_PLATE).child(dither::grain(0.035, ca(0xffffff0c)).radius(R_PLATE))
}

impl Editor {
    /// Open `panel` in the drawer, or fold the drawer away if it already shows it.
    fn pick_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        if self.panel == panel {
            self.drawer_open = !self.drawer_open;
        } else {
            self.panel = panel;
            self.drawer_open = true;
        }
        cx.notify();
    }

    fn spine(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let panels = self.panels();
        let index = panels
            .iter()
            .position(|(p, _)| *p == self.panel)
            .unwrap_or(0);
        let open = self.drawer_open;
        let panel_keys = key_island()
            .p(px(PAD))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(list_pill(index, PAD, KEY, GAP, PAD, R_CONTROL))
            .children(panels.into_iter().map(|(panel, name)| {
                let sel = self.panel == panel;
                let tip = SharedString::from(format!(
                    "{}{}",
                    Self::panel_title(panel),
                    if sel && open { "   ⌘\\ to fold" } else { "" }
                ));
                spine_key(("spine", panel as usize), name, sel, tip)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_panel(panel, cx)))
            }));

        let crop = spine_key(
            "spine-crop",
            "crop-fill",
            self.crop_mode,
            self.tip_for("Crop", crate::settings::EditorCommand::Crop, cx)
                .into(),
        )
        .when(self.crop_mode, |d| {
            d.child(veil(R_CONTROL, Hover::None).selected(true, STACK))
        })
        .on_click(cx.listener(|this, _, _, cx| this.toggle_crop(cx)));
        let canvas_keys = key_island().p(px(PAD)).child(crop);
        let delete = key_island().p(px(PAD)).child(
            div()
                .id("spine-delete")
                .size(px(KEY))
                .rounded(px(R_CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .group("spine-del")
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                .child(veil(R_CONTROL, Hover::Ink))
                .child(
                    icon("trash-fill", 16.0, FAINT)
                        .group_hover("spine-del", |s| s.text_color(c(DANGER))),
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("Delete capture").build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| this.delete_capture(window, cx))),
        );
        // min_h_0: on a short window the spine never props the stage open past the deck.
        v_flex()
            .h_full()
            .min_h_0()
            .flex_none()
            .pl(px(GUTTER + 2.))
            .pb(px(GUTTER))
            .gap(px(GUTTER))
            .child(panel_keys)
            .child(canvas_keys)
            .child(div().flex_1())
            .child(delete)
    }

    /// The inspector as a sheet beside the spine. It stays mounted while folded so folding can
    /// play out; its width runs to zero and the stage takes the room.
    fn drawer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let open = self.drawer_open;
        let title = Self::panel_title(self.panel);
        let card = island(R_PLATE + 2.)
            .w(px(DRAWER_W))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // A faint ember glint in the top corner behind the title, like light catching
            // the edge of the sheet. Fixed size; it fades out before it reaches any edge.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .w(px(200.))
                    .h(px(84.))
                    .child(
                        dither::glow(0.9, c(SIGNAL).opacity(0.2))
                            .cell(2.)
                            .radius(R_PLATE + 2.),
                    ),
            )
            .child(
                h_flex()
                    .pl(px(16.))
                    .pr(px(8.))
                    .h(px(46.))
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(T_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(TEXT))
                            .child(motion::morph_text(
                                &self.labels.panel_title,
                                "panel-title",
                                title,
                            )),
                    )
                    .child(
                        div()
                            .id("drawer-fold")
                            .size(px(28.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                            .child(veil(8., Hover::Ink))
                            .child(icon("sidebar-fold-fill", 15.0, FAINT))
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new("Fold   ⌘\\")
                                    .build(window, cx)
                            })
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
                    .px(px(16.))
                    .pt(px(14.))
                    .pb(px(16.))
                    .overflow_y_scroll()
                    .child(
                        // A new panel settles in: a short fade with a slight rise.
                        div().child(self.inspector(cx)).with_animation(
                            ("panel-in", self.panel as usize),
                            Animation::new(Duration::from_millis(220))
                                .with_easing(ease_out_quint()),
                            |d, t| d.opacity(t).mt(px(8. * (1. - t))),
                        ),
                    ),
            );
        // Nothing clips the sheet: a clip cut its soft shadow into a hard dark box at the
        // corners. The slot's width runs to zero so the stage takes the room, while the sheet
        // itself slides a little toward the spine and fades; folded, it is invisible, which
        // also takes it out of hit-testing.
        let dur = Duration::from_millis(if open { 300 } else { 220 });
        let k_of = move |t: f32| if open { t } else { 1. - t };
        let sheet = div()
            .absolute()
            .top_0()
            .bottom(px(GUTTER))
            .left(px(GUTTER))
            .w(px(DRAWER_W))
            .child(card)
            .with_animation(
                ("drawer-sheet", usize::from(open)),
                Animation::new(dur).with_easing(ease_sheet),
                move |d, t| {
                    let k = k_of(t);
                    d.ml(px(-28. * (1. - k)))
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
                move |d, t| d.w(px((DRAWER_W + GUTTER) * k_of(t))),
            )
    }

    /// The top edge: the capture's name on the left, the way out on the right.
    fn marquee(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // One line: the name, then what it is as a quiet status: a small dot in the kind's
        // colour and the word in secondary text. No box, no border; the dot alone tells a
        // still from a recording at a glance.
        let (kind, tint) = match self.project.source.kind {
            SourceKind::Screenshot => ("Still", MUTED),
            _ => ("Recording", SIGNAL),
        };
        let name = self.project.name.clone();
        let badge = h_flex()
            .gap(px(6.))
            .items_center()
            .child(div().size(px(6.)).rounded_full().bg(c(tint)))
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(MUTED))
                    .child(kind),
            );
        let chip = h_flex()
            .gap(px(10.))
            .items_center()
            .child(
                div()
                    .max_w(px(360.))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(px(T_LABEL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(TEXT))
                    .child(name),
            )
            .child(badge);
        let export = h_flex()
            .h(px(32.))
            .rounded(px(R_CONTROL))
            .raised_on(SIGNAL)
            .child(
                h_flex()
                    .id("export")
                    .h_full()
                    .pl(px(14.))
                    .pr(px(10.))
                    .gap(px(7.))
                    .items_center()
                    .rounded_l(px(R_CONTROL))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(veil(R_CONTROL, Hover::Wash(raw(0xffffff))).corners(
                        R_CONTROL - 1.,
                        0.,
                        0.,
                        R_CONTROL - 1.,
                    ))
                    .child(icon("share", 14.0, ON_ACCENT))
                    .child(
                        div()
                            .text_size(px(T_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(ON_ACCENT))
                            .child("Export"),
                    )
                    .tooltip({
                        let tip = SharedString::from(self.tip_for(
                            "Export",
                            crate::settings::EditorCommand::Export,
                            cx,
                        ));
                        move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                .build(window, cx)
                        }
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.open_export(cx))),
            )
            .child(div().w(px(1.)).h(px(14.)).bg(raw(0x000000).opacity(0.22)))
            .child(
                div()
                    .id("export-menu")
                    .h_full()
                    .w(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_r(px(R_CONTROL))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(veil(R_CONTROL, Hover::Wash(raw(0xffffff))).corners(
                        0.,
                        R_CONTROL - 1.,
                        R_CONTROL - 1.,
                        0.,
                    ))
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
        let done = div()
            .id("done")
            .size(px(32.))
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .raised()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(R_CONTROL, Hover::Ink))
            .child(icon("check", 15.0, TEXT))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Done, close the editor")
                    .build(window, cx)
            })
            .on_click(cx.listener(|_, _, window, _| window.remove_window()));
        // Stills choose how they're shown: a still frame, or a short motion piece. One quiet
        // two-word switch, centred in the title bar, a keycap sliding under the chosen word.
        let motion = self.project.mode == Mode::Motion;
        let mode_word = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .w(px(76.))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(T_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(if on { TEXT } else { MUTED }))
                .when(!on, |d| d.hover(|s| s.text_color(c(TEXT))))
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    if !on {
                        haptic::play(haptic::Haptic::Tick)
                    }
                })
                .child(label)
        };
        let mode_switch = (self.project.source.kind == SourceKind::Screenshot).then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    h_flex()
                        .id("mode-switch")
                        .relative()
                        .p(px(2.))
                        .gap(px(2.))
                        .rounded(px(8.))
                        .sunken()
                        .child(segment_pill(usize::from(motion), 2, 2., 2., 6.))
                        .child(mode_word("mode-still", "Still", !motion).on_click(
                            cx.listener(|this, _, _, cx| this.set_mode(Mode::Static, cx)),
                        ))
                        .child(mode_word("mode-motion", "Motion", motion).on_click(
                            cx.listener(|this, _, _, cx| this.set_mode(Mode::Motion, cx)),
                        )),
                )
        });
        h_flex()
            .relative()
            .h(px(52.))
            .w_full()
            .flex_none()
            .pl(px(LIGHTS))
            .pr(px(GUTTER + 2.))
            .items_center()
            .justify_between()
            .children(mode_switch)
            .child(chip)
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(done)
                    .child(export),
            )
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let deck = if self.has_timeline() {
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
            // No full-window texture: a dither over the whole stage re-rasterises on every
            // resize (the drawer sliding is one per frame) and made the editor stutter.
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
                    .child(self.spine(cx))
                    .child(self.drawer(cx))
                    .child(self.preview(cx)),
            )
            // The deck's top edge is measured so the canvas is kept above it (see `preview`).
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_none()
                    .child(deck)
                    .child(self.track(bkey("deck", 0))),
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
