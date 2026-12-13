//! Floating UI: menus, dialogs, progress, toasts and the colour picker.

use super::editor::*;
use super::inspector::ColorTarget;
use super::*;
use crate::export::{ImageFormat, Resolution, VideoFormat};
use crate::project::Fill;
use crate::project::*;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::{h_flex, v_flex};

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

/// What sits at the right edge of a menu row.
#[derive(Clone, Copy)]
enum Trailing {
    None,
    Key(&'static str),
    Submenu,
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
            ColorTarget::CaptionFill => self.project.captions.style.fill,
            ColorTarget::CaptionStroke => self
                .project
                .captions
                .style
                .stroke
                .map_or(Rgb::BLACK, |s| s.color),
            ColorTarget::CaptionBg => self
                .project
                .captions
                .style
                .backdrop
                .map_or(Rgb::BLACK, |b| b.color),
            ColorTarget::CaptionActive => match self.project.captions.style.active {
                crate::captions::Active::Fill(c) => c,
                crate::captions::Active::Marker { swatch, .. } => swatch,
                crate::captions::Active::Plain => Rgb::WHITE,
            },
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
            ColorTarget::CaptionFill => p.captions.style.fill = col,
            ColorTarget::CaptionStroke => {
                if let Some(s) = p.captions.style.stroke.as_mut() {
                    s.color = col;
                }
            }
            ColorTarget::CaptionBg => {
                if let Some(b) = p.captions.style.backdrop.as_mut() {
                    b.color = col;
                }
            }
            ColorTarget::CaptionActive => match &mut p.captions.style.active {
                crate::captions::Active::Fill(c) => *c = col,
                crate::captions::Active::Marker { swatch, .. } => *swatch = col,
                crate::captions::Active::Plain => {}
            },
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
            .rounded(px(R_TILE))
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
                .rounded(px(R_PLATE - 2.))
                .floating(PANEL)
                .child(
                    div()
                        .id("picker-sv")
                        .relative()
                        .w_full()
                        .h(px(140.))
                        .rounded(px(R_TILE))
                        .overflow_hidden()
                        .cursor_crosshair()
                        .bg(raw(hue_col.u32()))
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
                                .border_color(c(0xffffff))
                                .shadow(style::lift()),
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
                                .shadow(style::lift())
                                .bg(raw(hue_col.u32())),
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
        let trailing = match shortcut {
            Some(k) => Trailing::Key(k),
            None => Trailing::None,
        };
        self.menu_row(id, None, label, enabled, checked, trailing, danger)
    }

    #[allow(clippy::too_many_arguments)]
    fn menu_row(
        &self,
        id: impl Into<ElementId>,
        lead: Option<&'static str>,
        label: &str,
        enabled: bool,
        checked: bool,
        trailing: Trailing,
        danger: bool,
    ) -> Stateful<Div> {
        let fg = if !enabled {
            0x4f4f4f
        } else if danger {
            DANGER
        } else {
            TEXT
        };
        let icon_fg = if !enabled {
            0x4f4f4f
        } else if danger {
            DANGER
        } else {
            MUTED
        };
        div()
            .id(id)
            .h(px(28.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(R_CONTROL))
            .text_size(px(T_LABEL))
            .text_color(c(fg))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(veil(R_CONTROL, Hover::Ink))
            })
            .children(lead.map(|i| icon(i, 14.0, icon_fg)))
            .child(div().flex_1().whitespace_nowrap().child(label.to_string()))
            .when(checked, |d| d.child(icon("check", 13.0, TEXT)))
            .map(|d| match trailing {
                Trailing::None => d,
                Trailing::Key(k) => d.child(
                    div()
                        .text_color(c(if enabled { FAINT } else { 0x4f4f4f }))
                        .text_size(px(T_SMALL))
                        .child(k),
                ),
                Trailing::Submenu => d.child(icon("chevron-right", 13.0, FAINT)),
            })
    }

    /// Hover handler for a submenu row: resting on it opens `sub`, as a Mac menu does.
    fn open_sub(
        &self,
        sub: Popup,
        cx: &mut Context<Self>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered && this.menu.is_some() && this.menu != Some(sub) {
                this.menu = Some(sub);
                cx.notify();
            }
        })
    }

    /// Hover handler for a plain row of menu `parent`: moving onto it closes any open submenu.
    fn back_to(
        &self,
        parent: Popup,
        cx: &mut Context<Self>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered && this.menu.is_some() && this.menu != Some(parent) {
                this.menu = Some(parent);
                cx.notify();
            }
        })
    }

    /// Right-click menu of a camera layer on the timeline.
    fn camera_layer_menu(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let own = self
            .project
            .camera
            .clips
            .get(i)
            .is_some_and(|c| c.look.is_some());
        let row = |id: &'static str,
                   ic: &'static str,
                   label: &str,
                   on: bool,
                   key: Option<&'static str>,
                   danger: bool| {
            let trailing = key.map(Trailing::Key).unwrap_or(Trailing::None);
            self.menu_row(id, Some(ic), label, on, false, trailing, danger)
        };
        self.popup(220.0)
            .child(
                row("cl-edit", "settings-2", "Edit layer", true, None, false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.sel = Some(Sel::CamClip(i));
                        this.panel = Panel::Camera;
                        this.drawer_open = true;
                        cx.notify();
                    }),
                ),
            )
            .child(
                row(
                    "cl-match",
                    "rotate-ccw",
                    "Match video look",
                    own,
                    None,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.edit(cx, |p| {
                        if let Some(c) = p.camera.clips.get_mut(i) {
                            c.look = None;
                        }
                    });
                })),
            )
            .child(
                row("cl-dup", "copy", "Duplicate", true, None, false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.menu = None;
                        this.duplicate_camera_clip(i, cx);
                    },
                )),
            )
            .child(Self::menu_sep())
            .child(
                row("cl-delete", "trash", "Delete", true, Some("⌫"), true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.menu = None;
                        this.sel = None;
                        this.edit(cx, |p| {
                            if i < p.camera.clips.len() {
                                p.camera.clips.remove(i);
                            }
                        });
                    },
                )),
            )
    }

    /// Right-click menu of a clip on the music track.
    fn music_menu(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let music = self.project.audio.music.as_ref();
        let on = music.is_some_and(|m| m.level.on);
        let n = music.map_or(0, |m| m.clips.len());
        let can_split = music.is_some_and(|m| m.splittable_at(self.playhead).is_some());
        let parent = Popup::Music(i);
        let row = |id: &'static str,
                   ic: &'static str,
                   label: &str,
                   enabled: bool,
                   key: Option<&'static str>,
                   danger: bool| {
            let trailing = key.map(Trailing::Key).unwrap_or(Trailing::None);
            self.menu_row(id, Some(ic), label, enabled, false, trailing, danger)
        };
        self.popup(226.0)
            .child(
                row("mu-file", "file-music", "Select audio…", true, None, false)
                    .on_hover(self.back_to(parent, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        this.choose_music(cx);
                    })),
            )
            .child(
                self.menu_row(
                    "mu-speed",
                    Some("gauge"),
                    "Speed",
                    true,
                    false,
                    Trailing::Submenu,
                    false,
                )
                .on_hover(self.open_sub(Popup::Speed(SpeedTarget::Music(i)), cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = Some(Popup::Speed(SpeedTarget::Music(i)));
                    cx.notify();
                })),
            )
            .child(Self::menu_sep())
            .child(
                row(
                    "mu-split",
                    "scissors",
                    "Split at playhead",
                    can_split,
                    None,
                    false,
                )
                .on_hover(self.back_to(parent, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.split_music_at_playhead(cx);
                })),
            )
            .child(
                row(
                    "mu-fill",
                    "rotate-ccw",
                    "Reset to full length",
                    true,
                    None,
                    false,
                )
                .on_hover(self.back_to(parent, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.sel = Some(Sel::Music(0));
                    this.edit(cx, |p| {
                        let total = p.out_duration();
                        if let Some(m) = p.audio.music.as_mut() {
                            m.clips = vec![crate::project::MusicClip::whole(total)];
                        }
                    });
                })),
            )
            .child(
                row(
                    "mu-mute",
                    if on { "volume-x" } else { "volume-2" },
                    if on { "Mute music" } else { "Unmute music" },
                    true,
                    None,
                    false,
                )
                .on_hover(self.back_to(parent, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    if on {
                        this.music_preview = None;
                    }
                    this.edit(cx, |p| {
                        if let Some(m) = p.audio.music.as_mut() {
                            m.level.on = !on;
                        }
                    });
                })),
            )
            .child(
                row(
                    "mu-sound",
                    "sliders-horizontal",
                    "Sound settings",
                    true,
                    None,
                    false,
                )
                .on_hover(self.back_to(parent, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.panel = Panel::Sound;
                    this.drawer_open = true;
                    cx.notify();
                })),
            )
            .child(Self::menu_sep())
            .child(
                row(
                    "mu-delete",
                    "trash",
                    if n > 1 { "Delete clip" } else { "Remove music" },
                    true,
                    Some("⌫"),
                    true,
                )
                .on_hover(self.back_to(parent, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.sel = None;
                    this.remove_music_clip(i, cx);
                })),
            )
    }

    /// The custom speed dialog: type any speed for a video segment or music clip.
    fn speed_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.speed_dialog.as_ref()?;
        let what = match d.target {
            SpeedTarget::Segment(_) => "this clip",
            SpeedTarget::Music(_) => "this music clip",
        };
        let hint = d.error.clone().unwrap_or_else(|| {
            format!(
                "Playback speed for {what}, from {}x to {}x.",
                crate::project::SPEED_MIN,
                crate::project::SPEED_MAX
            )
        });
        let error = d.error.is_some();
        Some(
            self.modal(
                v_flex()
                    .id("speed-dialog")
                    .w(px(320.))
                    .p_5()
                    .gap_3()
                    .rounded(px(R_SHEET))
                    .floating(PANEL)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .font_family(SERIF)
                            .text_size(px(26.))
                            .line_height(px(30.))
                            .child("Custom speed"),
                    )
                    .child(Input::new(&self.speed_input))
                    .child(
                        div()
                            .text_size(px(T_SMALL))
                            .text_color(c(if error { DANGER } else { MUTED }))
                            .child(hint),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                self.dialog_btn("speed-cancel", "Cancel", false, false)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_custom_speed(window, cx)
                                    })),
                            )
                            .child(self.dialog_btn("speed-ok", "Apply", true, false).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.apply_custom_speed(window, cx)
                                }),
                            )),
                    ),
            )
            // Clicking the dim around the sheet cancels, and never reaches the timeline.
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_custom_speed(window, cx)),
            )
            .into_any_element(),
        )
    }

    /// The transcript edit dialog: the whole transcript as text, to fix or replace.
    fn transcript_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let error = self.transcript_edit.as_ref()?;
        let hint = error.clone().unwrap_or_else(|| {
            "Words you keep stay in time. Changed words take the place of the ones they replace."
                .into()
        });
        Some(
            self.modal(
                v_flex()
                    .id("transcript-dialog")
                    .w(px(560.))
                    .max_w(relative(0.9))
                    .p_5()
                    .gap_3()
                    .rounded(px(R_SHEET))
                    .floating(PANEL)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .font_family(SERIF)
                            .text_size(px(26.))
                            .line_height(px(30.))
                            .child("Edit transcript"),
                    )
                    .child(Textarea::new(&self.transcript_input).h(px(340.)))
                    .child(
                        div()
                            .text_size(px(T_SMALL))
                            .text_color(c(if error.is_some() { DANGER } else { MUTED }))
                            .child(hint),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                self.dialog_btn("transcript-cancel", "Cancel", false, false)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_transcript_edit(window, cx)
                                    })),
                            )
                            .child(
                                self.dialog_btn("transcript-save", "Save", true, false)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_transcript_edit(window, cx)
                                    })),
                            ),
                    ),
            )
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_transcript_edit(window, cx)),
            )
            .into_any_element(),
        )
    }

    /// Menu surface. Position it with `place`, which keeps it inside the window.
    fn popup(&self, w: f32) -> Div {
        v_flex()
            .w(px(w))
            .p(px(5.))
            .rounded(px(R_PLATE - 2.))
            .floating(0x1c1c1c)
            .occlude()
    }

    /// Put a popup at window position (x, y); it flips or slides to stay fully on screen.
    fn place(x: f32, y: f32, el: impl IntoElement) -> AnyElement {
        anchored()
            .position(point(px(x), px(y)))
            .snap_to_window_with_margin(px(8.))
            .child(el)
            .into_any_element()
    }

    /// A pause between groups of menu rows: space, not a rule.
    fn menu_sep() -> Div {
        div().h(px(8.))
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
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        cx.notify();
                    }),
                )
                .into_any_element(),
        );
        match menu {
            Popup::Export => {
                out.push(Self::place(
                    mx - 150.0,
                    my + 14.0,
                    self.popup(180.0)
                        .child(
                            self.menu_item("m-clip", "Copy to clipboard", true, false, None, false)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.export_to_clipboard(cx)),
                                ),
                        )
                        .when(!self.is_video(), |d| {
                            d.child(
                                self.menu_item(
                                    "m-share",
                                    "Show in Finder",
                                    true,
                                    false,
                                    None,
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.share_sheet(cx))),
                            )
                        }),
                ));
            }
            Popup::Shapes => {
                let items = [
                    ("sh-rect", "Rectangle", "square", ShapeKind::Rect),
                    ("sh-ell", "Ellipse", "circle", ShapeKind::Ellipse),
                    ("sh-line", "Line", "minus", ShapeKind::Line),
                    ("sh-arrow", "Arrow", "arrow-up-right", ShapeKind::Arrow),
                ];
                let mut p = self.popup(150.0);
                for (id, label, ic, kind) in items {
                    p = p.child(
                        h_flex()
                            .id(id)
                            .h(px(28.))
                            .px_2()
                            .gap_2()
                            .items_center()
                            .rounded(px(R_CONTROL))
                            .cursor_pointer()
                            .child(veil(R_CONTROL, Hover::Ink))
                            .child(icon(ic, 14.0, MUTED))
                            .child(div().text_size(px(T_BODY)).child(label))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_tool(Tool::Shape(kind), cx)
                            })),
                    );
                }
                out.push(Self::place(mx - 40.0, my - 150.0, p));
            }
            Popup::Segment(i) => {
                out.push(Self::place(
                    mx,
                    my,
                    motion::pop_in(("seg-menu", i), self.segment_menu(i, cx)),
                ));
            }
            Popup::Speed(target) => {
                let cur = self.speed_of(target).unwrap_or(1.0);
                let preset = SPEEDS.iter().any(|sp| (cur - sp).abs() < 0.01);
                let mut p = self.popup(120.0);
                for (k, sp) in SPEEDS.iter().enumerate() {
                    let sp = *sp;
                    if k == 6 {
                        p = p.child(Self::menu_sep());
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
                            this.set_speed(target, sp, cx);
                        })),
                    );
                }
                let custom = if preset {
                    "Custom…".to_string()
                } else {
                    format!("Custom ({cur}x)…")
                };
                p = p.child(Self::menu_sep()).child(
                    self.menu_item("speed-custom", &custom, true, !preset, None, false)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_custom_speed(target, window, cx)
                        })),
                );
                let (base, sub_x) = match target {
                    SpeedTarget::Segment(i) => (
                        motion::pop_in(("seg-menu", i), self.segment_menu(i, cx)),
                        216.0,
                    ),
                    SpeedTarget::Music(i) => (
                        motion::pop_in(("music-menu", i), self.music_menu(i, cx)),
                        226.0,
                    ),
                };
                out.push(Self::place(mx, my, base));
                out.push(Self::place(
                    mx + sub_x,
                    my,
                    slide_in(SharedString::from(format!("speed-sub-{target:?}")), p),
                ));
            }
            Popup::Music(i) => {
                out.push(Self::place(
                    mx,
                    my,
                    motion::pop_in(("music-menu", i), self.music_menu(i, cx)),
                ));
            }
            Popup::Zoom(i) => {
                out.push(Self::place(
                    mx,
                    my,
                    motion::pop_in(("zoom-menu", i), self.zoom_menu(i, cx)),
                ));
            }
            Popup::CameraLayer(i) => {
                out.push(Self::place(
                    mx,
                    my,
                    motion::pop_in(("cam-menu", i), self.camera_layer_menu(i, cx)),
                ));
            }
            Popup::Easing(i) => {
                let cur = self.project.zoom.blocks.get(i).map(|b| b.easing);
                let mut p = self.popup(150.0);
                for (k, e) in Easing::ALL.into_iter().enumerate() {
                    p = p.child(
                        self.menu_item(("easing", k), e.label(), true, cur == Some(e), None, false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                this.set_easing(i, e, cx);
                            })),
                    );
                }
                out.push(Self::place(
                    mx,
                    my,
                    motion::pop_in(("zoom-menu", i), self.zoom_menu(i, cx)),
                ));
                out.push(Self::place(mx + 238.0, my, slide_in(("easing-sub", i), p)));
            }
        }
        out
    }

    fn segment_menu(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let seg = self.project.segments.get(i).copied();
        let n = self.project.segments.len();
        let hidden = seg.map(|s| s.hide_cursor).unwrap_or(false);
        let trimmed = seg
            .map(|s| s.start > 0.001 || s.end < self.project.source.duration - 0.001)
            .unwrap_or(false);
        self.popup(210.0)
            .child(
                self.menu_row(
                    "sg-speed",
                    None,
                    "Speed",
                    true,
                    false,
                    Trailing::Submenu,
                    false,
                )
                .on_hover(self.open_sub(Popup::Speed(SpeedTarget::Segment(i)), cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = Some(Popup::Speed(SpeedTarget::Segment(i)));
                    cx.notify();
                })),
            )
            .child(Self::menu_sep())
            .child(
                self.menu_item("sg-hide", "Hide cursor", true, hidden, None, false)
                    .on_hover(self.back_to(Popup::Segment(i), cx))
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
                    "Split at playhead",
                    true,
                    false,
                    Some("C"),
                    false,
                )
                .on_hover(self.back_to(Popup::Segment(i), cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.split_at_playhead(cx);
                })),
            )
            .child(Self::menu_sep())
            .child(
                self.menu_item("sg-clear", "Clear trims", trimmed, false, None, false)
                    .on_hover(self.back_to(Popup::Segment(i), cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.edit(cx, |p| p.clear_trims(i));
                    })),
            )
            .child(
                self.menu_item("sg-next", "Merge with next", i + 1 < n, false, None, false)
                    .on_hover(self.back_to(Popup::Segment(i), cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.edit(cx, |p| {
                            p.merge_with_next(i);
                        });
                    })),
            )
            .child(
                self.menu_item("sg-prev", "Merge with previous", i > 0, false, None, false)
                    .on_hover(self.back_to(Popup::Segment(i), cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.edit(cx, |p| {
                            p.merge_with_next(i - 1);
                        });
                    })),
            )
            .child(Self::menu_sep())
            .child(
                self.menu_item("sg-remove", "Delete", n > 1, false, Some("⌫"), true)
                    .on_hover(self.back_to(Popup::Segment(i), cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.edit(cx, |p| {
                            p.remove_segment(i);
                        });
                    })),
            )
    }

    /// Right-click menu of a zoom block on the effects track.
    fn zoom_menu(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let blocks = &self.project.zoom.blocks;
        let disabled = blocks.get(i).is_some_and(|b| b.disabled);
        let all_disabled = !blocks.is_empty() && blocks.iter().all(|b| b.disabled);
        let can_paste = self.zoom_clipboard.is_some();
        let can_restore = self.project.source.kind == SourceKind::Recording;
        let row = |id: &'static str,
                   ic: &'static str,
                   label: &str,
                   on: bool,
                   key: Option<&'static str>,
                   danger: bool| {
            let trailing = key.map(Trailing::Key).unwrap_or(Trailing::None);
            self.menu_row(id, Some(ic), label, on, false, trailing, danger)
        };
        self.popup(232.0)
            .child(
                row(
                    "zm-toggle",
                    if disabled { "eye" } else { "eye-off" },
                    if disabled { "Enable" } else { "Disable" },
                    true,
                    None,
                    false,
                )
                .on_hover(self.back_to(Popup::Zoom(i), cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.edit(cx, |p| {
                        if let Some(b) = p.zoom.blocks.get_mut(i) {
                            b.disabled = !b.disabled;
                        }
                    });
                })),
            )
            .child(
                self.menu_row(
                    "zm-easing",
                    Some("spline"),
                    "Easing",
                    true,
                    false,
                    Trailing::Submenu,
                    false,
                )
                .on_hover(self.open_sub(Popup::Easing(i), cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = Some(Popup::Easing(i));
                    cx.notify();
                })),
            )
            .child(Self::menu_sep())
            .child(
                row("zm-copy", "copy", "Copy effects", true, Some("⌘C"), false)
                    .on_hover(self.back_to(Popup::Zoom(i), cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.copy_zoom(i, cx);
                    })),
            )
            .child(
                row(
                    "zm-paste",
                    "clipboard",
                    "Paste effects",
                    can_paste,
                    Some("⌘V"),
                    false,
                )
                .on_hover(self.back_to(Popup::Zoom(i), cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.paste_zoom(i, cx);
                })),
            )
            .child(Self::menu_sep())
            .child(
                row(
                    "zm-restore",
                    "rotate-ccw",
                    "Restore all click zooms",
                    can_restore,
                    None,
                    false,
                )
                .on_hover(self.back_to(Popup::Zoom(i), cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.restore_click_zooms(cx);
                })),
            )
            .child(
                row(
                    "zm-disable-all",
                    if all_disabled { "eye" } else { "eye-off" },
                    if all_disabled {
                        "Enable all effects"
                    } else {
                        "Disable all effects"
                    },
                    true,
                    None,
                    false,
                )
                .on_hover(self.back_to(Popup::Zoom(i), cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.edit(cx, |p| {
                        for b in &mut p.zoom.blocks {
                            b.disabled = !all_disabled;
                        }
                    });
                })),
            )
            .child(
                row(
                    "zm-clear",
                    "delete",
                    "Delete all effects",
                    true,
                    None,
                    false,
                )
                .on_hover(self.back_to(Popup::Zoom(i), cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.sel = None;
                    this.edit(cx, |p| p.zoom.blocks.clear());
                })),
            )
            .child(Self::menu_sep())
            .child(
                row("zm-delete", "trash", "Delete", true, Some("⌫"), true)
                    .on_hover(self.back_to(Popup::Zoom(i), cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.sel = Some(Sel::Zoom(i));
                        this.delete_selected_timeline_item(cx);
                    })),
            )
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
            // A plain, even dim (lighter on paper) and nothing else, the way a macOS sheet dims
            // its window. The sheet's own shadow does the lifting.
            .bg(raw(0x000000).opacity(if super::theme::is_light() { 0.22 } else { 0.5 }))
            .child(body)
    }

    fn dialog_btn(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        danger: bool,
    ) -> Stateful<Div> {
        let base = if danger {
            DANGER
        } else if primary {
            ACCENT
        } else {
            STACK
        };
        div()
            .id(id)
            .h(px(32.))
            .px_4()
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(T_BODY))
            .cursor_pointer()
            .raised_on(base)
            .text_color(c(if primary || danger { ON_ACCENT } else { TEXT }))
            .font_weight(FontWeight::MEDIUM)
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(
                R_CONTROL,
                if primary || danger {
                    Hover::Wash(c(ON_ACCENT))
                } else {
                    Hover::Ink
                },
            ))
            .child(label)
    }

    /// Pill segmented control used by the export dialog.
    fn export_seg<const N: usize>(
        &self,
        id: &'static str,
        items: [(&'static str, bool); N],
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, usize, &mut Context<Self>) + Clone + 'static,
    ) -> Stateful<Div> {
        // The id scopes the sliding pill's animation state to this control; without it every
        // control in the dialog shares one pill state and they drag each other around.
        h_flex()
            .id(id)
            .w_full()
            .h(px(36.))
            .p(px(3.))
            .gap(px(2.))
            .rounded(px(R_CONTROL + 2.))
            .sunken()
            .children(
                items
                    .iter()
                    .position(|(_, sel)| *sel)
                    .map(|i| segment_pill(i, N, 3., 2., R_CONTROL - 1.)),
            )
            .children(items.into_iter().enumerate().map(|(i, (label, sel))| {
                let on = on.clone();
                div()
                    .id((id, i))
                    .flex_1()
                    .h_full()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(T_LABEL))
                    .font_weight(FontWeight::MEDIUM)
                    .when(sel, |d| d.text_color(c(TEXT)))
                    .when(!sel, |d| {
                        d.text_color(c(MUTED)).hover(|s| s.text_color(c(TEXT)))
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !sel {
                            haptic::play(haptic::Haptic::Tick);
                        }
                        this.fps_menu = false;
                        on(this, i, cx)
                    }))
            }))
    }

    fn export_field(label: &'static str, body: impl IntoElement) -> Div {
        v_flex()
            .flex_1()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(FAINT))
                    .child(label),
            )
            .child(body)
    }

    fn export_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        match &self.export_ui {
            ExportUi::Closed => None,
            ExportUi::Settings => Some(self.video_export_dialog(cx)),
            ExportUi::Running {
                stage,
                done,
                total,
                bytes,
                remaining,
            } => {
                let frac = (*done as f32 / (*total).max(1) as f32).clamp(0.0, 1.0);
                let mb = *bytes as f64 / 1_048_576.0;
                let rem = *remaining as u64;
                let analysing = *stage == crate::export::Stage::AnalysingCamera;
                let title = match (self.is_video(), self.export_after, analysing) {
                    (true, _, true) => "Finding you in the camera video",
                    (true, ExportTarget::Clipboard, false) => "Preparing clipboard copy",
                    (true, ExportTarget::File, false) => "Exporting video",
                    (false, _, _) => "Exporting",
                };
                let first_stat = if analysing {
                    ("camera-layer", format!("{done} of {total} frames"))
                } else {
                    ("hard-drive", format!("{mb:.1} MB"))
                };
                let stat = |name: &'static str, text: String| {
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .child(icon(name, 13.0, FAINT))
                        .child(text)
                };
                Some(
                    self.modal(
                        v_flex()
                            .id("export-progress")
                            .w(px(420.))
                            .p(px(22.))
                            .gap(px(16.))
                            .rounded(px(R_SHEET))
                            .floating(PANEL)
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        div()
                                            .font_family(SERIF)
                                            .text_size(px(26.))
                                            .line_height(px(30.))
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(T_LABEL))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(c(MUTED))
                                            .child(format!("{}%", (frac * 100.0).round() as u32)),
                                    ),
                            )
                            .child(
                                div().w_full().h(px(8.)).rounded_full().sunken().child(
                                    div()
                                        .h_full()
                                        .w(relative(frac.max(0.02)))
                                        .rounded_full()
                                        .raised_on(ACCENT),
                                ),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap(px(16.))
                                            .text_size(px(T_BODY))
                                            .text_color(c(MUTED))
                                            .child(stat(first_stat.0, first_stat.1))
                                            .child(stat(
                                                "clock",
                                                format!("{:02}:{:02} left", rem / 60, rem % 60),
                                            )),
                                    )
                                    .child(
                                        self.dialog_btn("exp-stop", "Stop", false, false).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.export_cancel.store(
                                                    true,
                                                    std::sync::atomic::Ordering::Relaxed,
                                                );
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .into_any_element(),
                )
            }
            ExportUi::Failed(msg) => Some(
                self.modal(
                    v_flex()
                        .w(px(440.))
                        .p(px(22.))
                        .gap_3()
                        .rounded(px(R_SHEET))
                        .floating(PANEL)
                        .child(
                            div()
                                .font_family(SERIF)
                                .text_size(px(26.))
                                .line_height(px(30.))
                                .child("Export failed"),
                        )
                        .child(
                            div()
                                .text_size(px(T_BODY))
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

    fn video_export_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.export_settings;
        let target = self.export_target;
        let res = self.export_res;
        let size = crate::export::output_size(&self.project, res.scale(&self.project));
        let secs = self.out_duration();
        let est = s.estimated_bytes(size, secs) as f64 / 1_048_576.0;
        let dur = secs.round() as u64;
        let tab = |id: &'static str,
                   name: &'static str,
                   label: &'static str,
                   t: ExportTarget,
                   cx: &mut Context<Self>| {
            let on = target == t;
            let fg = if on { TEXT } else { MUTED };
            h_flex()
                .id(id)
                .flex_1()
                .h(px(30.))
                .gap(px(7.))
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .child(icon(name, 14.0, fg))
                .child(
                    div()
                        .text_size(px(T_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(fg))
                        .child(label),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.export_target != t {
                        haptic::tap();
                    }
                    this.export_target = t;
                    this.fps_menu = false;
                    cx.notify();
                }))
        };
        let fmt = self.export_seg(
            "vfmt",
            [
                ("MP4", s.format == VideoFormat::Mp4),
                ("GIF", s.format == VideoFormat::Gif),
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
        );
        let fps_label = if s.format == VideoFormat::Gif {
            format!("{} fps", s.effective_fps())
        } else {
            format!("{} fps", s.fps)
        };
        let fps_btn = div()
            .relative()
            .w_full()
            .child(
                h_flex()
                    .id("vfps")
                    .w_full()
                    .h(px(36.))
                    .px(px(14.))
                    .items_center()
                    .justify_between()
                    .rounded(px(10.))
                    .raised_on(0x3a3a40)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(veil(10., Hover::Ink))
                    .child(
                        div()
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::MEDIUM)
                            .child(motion::roll_text(
                                &self.labels.export_fps,
                                "fps-label",
                                fps_label,
                            )),
                    )
                    .child(icon("chevron-down", 14.0, MUTED))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.fps_menu = !this.fps_menu;
                        cx.notify();
                    })),
            )
            .when(self.fps_menu, |d| {
                // Deferred so it paints above the Resolution row laid out after it.
                d.child(deferred(motion::pop_in(
                    "fps-menu-in",
                    v_flex()
                        .id("fps-menu")
                        .occlude()
                        .absolute()
                        .top(px(40.))
                        .left_0()
                        .right_0()
                        .p(px(4.))
                        .rounded(px(10.))
                        .floating(0x181818)
                        .children([24u32, 30, 60].into_iter().map(|f| {
                            h_flex()
                                .id(("fps-opt", f as usize))
                                .h(px(30.))
                                .px(px(10.))
                                .items_center()
                                .justify_between()
                                .rounded(px(9.))
                                .cursor_pointer()
                                .text_size(px(T_LABEL))
                                .child(veil(9., Hover::Raise))
                                .child(format!("{f} fps"))
                                .when(s.fps == f, |d| d.child(icon("check", 13.0, MUTED)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    haptic::tap();
                                    this.export_settings.fps = f;
                                    this.fps_menu = false;
                                    cx.notify();
                                }))
                        })),
                )))
            });
        let resolution = self.export_seg(
            "vres",
            [
                ("480p", res == Resolution::P480),
                ("720p", res == Resolution::P720),
                ("1080p", res == Resolution::P1080),
                ("4K", res == Resolution::P2160),
            ],
            cx,
            |this, i, cx| {
                this.export_res = [
                    Resolution::P480,
                    Resolution::P720,
                    Resolution::P1080,
                    Resolution::P2160,
                ][i];
                cx.notify();
            },
        );
        let stat = |name: &'static str, text: String| {
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(icon(name, 15.0, FAINT))
                .child(text)
        };
        let cta = match target {
            ExportTarget::File => "Export to file",
            ExportTarget::Clipboard => "Copy to clipboard",
        };
        let body = v_flex()
            .id("export-dialog")
            .w(px(560.))
            .rounded(px(R_SHEET))
            .floating(PANEL)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .px(px(24.))
                    .pt(px(20.))
                    .pb(px(8.))
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .font_family(SERIF)
                            .text_size(px(26.))
                            .line_height(px(30.))
                            .child("Export"),
                    )
                    .child(
                        div()
                            .id("exp-x")
                            .size(px(28.))
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                            .child(veil(R_CONTROL, Hover::Raise))
                            .child(icon("x", 16.0, MUTED))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export_ui = ExportUi::Closed;
                                this.fps_menu = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .id("export-target")
                    .relative()
                    .mx(px(20.))
                    .p(px(2.))
                    .gap(px(2.))
                    .rounded(px(8.))
                    .sunken()
                    .child(segment_pill(
                        usize::from(target == ExportTarget::Clipboard),
                        2,
                        2.,
                        2.,
                        6.,
                    ))
                    .child(tab("tab-file", "file", "File", ExportTarget::File, cx))
                    .child(tab(
                        "tab-clip",
                        "clipboard",
                        "Clipboard",
                        ExportTarget::Clipboard,
                        cx,
                    )),
            )
            .child(
                v_flex()
                    .p(px(24.))
                    .gap(px(22.))
                    .child(
                        h_flex()
                            .gap(px(20.))
                            .child(Self::export_field("Format", fmt))
                            .child(Self::export_field("Frame rate", fps_btn)),
                    )
                    .child(Self::export_field("Resolution", resolution)),
            )
            .child(
                h_flex()
                    .px(px(24.))
                    .py(px(16.))
                    .justify_between()
                    .items_center()
                    .border_t_1()
                    .border_color(ca(0xffffff12))
                    .child(
                        h_flex()
                            .gap(px(20.))
                            .text_size(px(T_LABEL))
                            .text_color(c(MUTED))
                            .child(stat("video", format!("{:02}:{:02}", dur / 60, dur % 60)))
                            .child(stat("monitor", format!("{} x {}", size.0, size.1)))
                            .child(stat("hard-drive", format!("~{est:.1} MB"))),
                    )
                    .child(
                        div()
                            .id("exp-cta")
                            .h(px(38.))
                            .px(px(18.))
                            .rounded(px(10.))
                            .flex()
                            .items_center()
                            .raised_on(ACCENT)
                            .text_color(c(ON_ACCENT))
                            .text_size(px(T_LABEL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                            .child(veil(10., Hover::Wash(c(ON_ACCENT))))
                            .child(motion::morph_text(
                                &self.labels.export_cta,
                                "exp-cta-label",
                                cta,
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.fps_menu = false;
                                match target {
                                    ExportTarget::File => {
                                        this.export_ui = ExportUi::Closed;
                                        cx.notify();
                                        this.export_via_panel(cx);
                                    }
                                    ExportTarget::Clipboard => this.export_video_to_clipboard(cx),
                                }
                            })),
                    ),
            );
        self.modal(body)
            .id("export-scrim")
            .on_click(cx.listener(|this, _, _, cx| {
                this.export_ui = ExportUi::Closed;
                this.fps_menu = false;
                cx.notify();
            }))
            .into_any_element()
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
                        .rounded(px(R_PLATE))
                        .bg(style::gradient(PANEL))
                        .border_1()
                        .border_color(c(0x303034))
                        .child(div().font_family(SERIF).text_size(px(26.)).line_height(px(30.)).child(format!("Delete \"{}\"?", self.project.name)))
                        .child(div().text_size(px(T_BODY)).text_color(c(MUTED)).child("The capture and all of its edits are removed from your library. This can't be undone."))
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
                        .rounded(px(R_SHEET))
                        .floating(PANEL)
                        .child(div().font_family(SERIF).text_size(px(26.)).line_height(px(30.)).child("Annotations will be applied"))
                        .child(div().text_size(px(T_BODY)).text_color(c(MUTED)).child("Drawings and other annotations will be permanently flattened into this capture and can no longer be edited after switching to Motion. Existing Motion text layers are not affected."))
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
        if self.crop_mode {
            out.push(animate(self.crop_modal(cx), "crop".into(), 200, 8.0));
        }
        for (i, d) in self.confirm_dialogs(cx).into_iter().enumerate() {
            out.push(animate(d, format!("confirm-{i}"), 200, 8.0));
        }
        if let Some(d) = self.speed_dialog(cx) {
            out.push(animate(d, "speed".into(), 200, 8.0));
        }
        if let Some(d) = self.transcript_dialog(cx) {
            out.push(animate(d, "transcript".into(), 200, 8.0));
        }
        if let Some((tone, msg, at)) = &self.toast {
            let toast = div()
                .absolute()
                .bottom(px(20.))
                .right(px(20.))
                .child(
                    h_flex()
                        .max_w(px(520.))
                        .h(px(44.))
                        .pl(px(if *tone == ToastTone::Success {
                            14.
                        } else {
                            18.
                        }))
                        .pr(px(18.))
                        .gap(px(10.))
                        .items_center()
                        .rounded(px(R_PLATE))
                        .floating(PANEL)
                        .when(*tone == ToastTone::Success, |d| {
                            d.child(
                                div()
                                    .size(px(22.))
                                    .flex_none()
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .raised_on(GREEN)
                                    .child(icon("check", 11.0, 0xffffff)),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(T_LABEL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(TEXT))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(msg.clone()),
                        ),
                )
                .into_any_element();
            out.push(animate(toast, format!("toast-{at:?}"), 220, 10.0));
        }
        out
    }
}

/// A submenu arrives from the row that opened it: a quick fade and a short slide to the right.
fn slide_in(id: impl Into<ElementId>, el: Div) -> AnimationElement<Div> {
    el.with_animation(
        id,
        Animation::new(std::time::Duration::from_millis(160)).with_easing(ease_out_quint()),
        |d, t| d.opacity(t).ml(px(-6. * (1. - t))),
    )
}
