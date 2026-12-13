//! Settings window: customizable global + editor shortcuts, sounds and countdown.

use super::*;
use crate::hotkeys::Hotkeys;
use crate::settings::{
    AppSettings, EditorCommand, GlobalAction, HudEdge, Mods, SOUND_CHOICES, Settings, Shortcut,
    SoundEvent, ThemePref, sound_name,
};
use gpui_kit::component::{h_flex, v_flex};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Height of an entry in the settings index.
const NAV_ROW: f32 = 28.0;
/// Width of one page in the title bar's switch.
const NAV_W: f32 = 116.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Appearance,
    Shortcuts,
    Sounds,
    Capture,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Global(GlobalAction),
    Editor(EditorCommand),
}

/// A shortcut being recorded: modifiers currently held, and the full chord once a key is pressed.
/// The chord is saved when every key is released.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Recording {
    target: Target,
    held: Mods,
    chord: Option<Shortcut>,
}

impl Recording {
    fn new(target: Target) -> Recording {
        Recording {
            target,
            held: Mods::NONE,
            chord: None,
        }
    }
}

pub struct SettingsView {
    tab: Tab,
    /// The page heading morphs from one tab's name to the next.
    title_text: gpui_motion_kit::TextMotionState,
    recording: Option<Recording>,
    notice: Option<(Target, String, Instant)>,
    open_sound: Option<SoundEvent>,
    volume_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    dragging_volume: bool,
    focus: FocusHandle,
}

pub fn open_settings(cx: &mut App) {
    // One settings window at a time.
    for w in cx.windows() {
        if w.downcast::<SettingsView>().is_some() {
            let _ = w.update(cx, |_, window, _| window.activate_window());
            return;
        }
    }
    let opts = WindowOptions {
        titlebar: Some(TitlebarOptions {
            appears_transparent: true,
            traffic_light_position: Some(point(px(16.), px(16.))),
            title: Some("Settings".into()),
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(760.), px(600.)),
            cx,
        ))),
        window_background: WindowBackgroundAppearance::Blurred,
        ..Default::default()
    };
    let _ = cx.open_window(opts, |window, cx| {
        super::theme::watch(window);
        let view = cx.new(|cx| SettingsView {
            tab: Tab::Appearance,
            title_text: Default::default(),
            recording: None,
            notice: None,
            open_sound: None,
            volume_bounds: Rc::new(RefCell::new(None)),
            dragging_volume: false,
            focus: cx.focus_handle(),
        });
        window.focus(&view.read(cx).focus.clone(), cx);
        view
    });
}

fn settings(cx: &App) -> Settings {
    cx.try_global::<AppSettings>()
        .map(|s| s.settings.clone())
        .unwrap_or_default()
}

/// Apply a change to the shared settings, persist it and re-register global shortcuts.
pub fn update_settings(cx: &mut App, f: impl FnOnce(&mut Settings)) {
    if cx.try_global::<AppSettings>().is_none() {
        cx.set_global(AppSettings {
            settings: Settings::default(),
            problem: None,
        });
    }
    let snapshot = cx.update_global::<AppSettings, _>(|s, _| {
        f(&mut s.settings);
        s.problem = s.settings.save().err();
        s.settings.clone()
    });
    if cx.try_global::<Hotkeys>().is_some() {
        cx.update_global::<Hotkeys, _>(|h, _| h.apply(&snapshot));
    }
    crate::menubar::set_dock_icon(snapshot.show_dock_icon);
    cx.refresh_windows();
}

impl SettingsView {
    fn key_down(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(rec) = &mut self.recording else {
            return;
        };
        let target = rec.target;
        let ks = &e.keystroke;
        if ks.key == "escape" && !ks.modifiers.modified() {
            self.recording = None;
            cx.notify();
            return;
        }
        rec.held = Mods::from_gpui(&ks.modifiers);
        let Some(sc) = Shortcut::from_keystroke(ks) else {
            // Bare modifier or a key we can't bind; keep listening.
            cx.notify();
            return;
        };
        let s = settings(cx);
        let problem = match target {
            Target::Global(a) => {
                if !sc.mods.any() && !sc.key.starts_with('F') {
                    Some("Global shortcuts need \u{2318}, \u{2325}, \u{2303} or \u{21e7} so they don't swallow typing in other apps.".to_string())
                } else {
                    s.global_conflict(&sc, a).map(|o| {
                        format!(
                            "{} is already used by \u{201c}{}\u{201d}.",
                            sc.display(),
                            o.label()
                        )
                    })
                }
            }
            Target::Editor(c) => s.editor_conflict(&sc, c).map(|o| {
                format!(
                    "{} is already used by \u{201c}{}\u{201d}.",
                    sc.display(),
                    o.label()
                )
            }),
        };
        if let Some(msg) = problem {
            rec.chord = None;
            self.notice = Some((target, msg, Instant::now()));
            self.schedule_notice_clear(cx);
            cx.notify();
            return;
        }
        rec.chord = Some(sc);
        self.notice = None;
        cx.notify();
    }

    /// The key itself was released: save once no modifiers are still held.
    fn key_up(&mut self, e: &KeyUpEvent, cx: &mut Context<Self>) {
        if !e.keystroke.modifiers.modified() {
            self.commit(cx);
        }
    }

    /// Show held modifiers live; macOS often drops key-up for ⌘ chords, so releasing
    /// the last modifier also saves.
    fn modifiers_changed(&mut self, e: &ModifiersChangedEvent, cx: &mut Context<Self>) {
        let Some(rec) = &mut self.recording else {
            return;
        };
        rec.held = Mods::from_gpui(&e.modifiers);
        if rec.held.any() {
            cx.notify();
        } else {
            self.commit(cx);
        }
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(rec) = &mut self.recording else {
            return;
        };
        let Some(sc) = rec.chord.take() else {
            cx.notify();
            return;
        };
        let target = rec.target;
        self.recording = None;
        update_settings(cx, |st| match target {
            Target::Global(a) => {
                st.global.insert(a, Some(sc));
            }
            Target::Editor(c) => {
                st.editor.insert(c, Some(sc));
            }
        });
        cx.notify();
    }

    fn schedule_notice_clear(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(4200))
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.notice
                    .as_ref()
                    .is_some_and(|(_, _, t)| t.elapsed() > Duration::from_secs(4))
                {
                    v.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn nav(
        &self,
        tab: Tab,
        ic: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let on = self.tab == tab;
        // A page in the title bar's switch: its glyph and name, on the ink pill when open.
        h_flex()
            .id(label)
            .relative()
            .w(px(NAV_W))
            .h(px(NAV_ROW))
            .gap(px(7.))
            .items_center()
            .justify_center()
            .rounded(px(R_CONTROL))
            .cursor_pointer()
            .when(!on, |d| d.child(veil(R_CONTROL, Hover::Ink)))
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                if !on {
                    haptic::play(haptic::Haptic::Tick)
                }
            })
            .child(icon(ic, 13.0, if on { ON_ACCENT } else { FAINT }))
            .child(
                div()
                    .text_size(px(T_BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(if on { ON_ACCENT } else { MUTED }))
                    .child(label),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tab = tab;
                this.recording = None;
                cx.notify();
            }))
    }

    fn keycaps(glyphs: Vec<String>) -> impl IntoElement + use<> {
        h_flex().gap(px(3.)).children(glyphs.into_iter().map(|g| {
            div()
                .min_w(px(22.))
                .h(px(22.))
                .px(px(6.))
                .rounded(px(5.))
                .font_family(MONO)
                .raised()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(T_SMALL))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(TEXT))
                .child(g)
        }))
    }

    fn shortcut_row(
        &self,
        target: Target,
        label: &'static str,
        current: Option<Shortcut>,
        warning: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let live = self.recording.as_ref().filter(|r| r.target == target);
        let recording = live.is_some();
        // While recording: the chord if a key is down, otherwise the modifiers held so far.
        let live_glyphs = live.map(|r| match &r.chord {
            Some(sc) => sc.glyphs(),
            None => r.held.glyphs(),
        });
        let notice = self
            .notice
            .as_ref()
            .filter(|(t, _, _)| *t == target)
            .map(|(_, m, _)| m.clone());
        let id_n = match target {
            Target::Global(a) => a as usize,
            Target::Editor(c) => 100 + c as usize,
        };
        let has = current.is_some();
        let chip = div()
            .id(("chip", id_n))
            .h(px(30.))
            .min_w(px(132.))
            .px(px(6.))
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .border_1()
            .map(|d| {
                if recording {
                    d.bg(c(ACCENT_DIM)).border_color(c(ACCENT))
                } else {
                    d.raised_on(STACK)
                        .child(veil(R_CONTROL, Hover::Ring(c(0x4a4a4a), 1.)))
                }
            })
            .child(
                if let Some(glyphs) = live_glyphs.filter(|g| !g.is_empty()) {
                    Self::keycaps(glyphs).into_any_element()
                } else if recording {
                    div()
                        .text_size(px(T_BODY))
                        .text_color(c(ACCENT))
                        .child("Press keys\u{2026}")
                        .with_animation(
                            ("rec-pulse", id_n),
                            Animation::new(Duration::from_millis(1100))
                                .repeat()
                                .with_easing(pulsating_between(0.45, 1.0)),
                            |d, t| d.opacity(t),
                        )
                        .into_any_element()
                } else if let Some(sc) = &current {
                    Self::keycaps(sc.glyphs()).into_any_element()
                } else {
                    div()
                        .text_size(px(T_BODY))
                        .text_color(c(FAINT))
                        .child("Record shortcut")
                        .into_any_element()
                },
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.recording = if recording {
                    None
                } else {
                    Some(Recording::new(target))
                };
                this.notice = None;
                window.focus(&this.focus, cx);
                cx.notify();
            }));
        let clear = div()
            .id(("clear", id_n))
            .size(px(24.))
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(!has, |d| d.invisible())
            .child(veil(R_CONTROL, Hover::Raise))
            .child(icon("x", 13.0, FAINT))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Remove shortcut").build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.recording = None;
                update_settings(cx, |st| match target {
                    Target::Global(a) => {
                        st.global.insert(a, None);
                    }
                    Target::Editor(c) => {
                        st.editor.insert(c, None);
                    }
                });
                cx.notify();
            }));
        v_flex()
            .py(px(6.))
            .child(
                h_flex()
                    .min_h(px(34.))
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(T_LABEL))
                            .text_color(c(TEXT))
                            .child(label),
                    )
                    .child(h_flex().gap_1().items_center().child(chip).child(clear)),
            )
            .children(notice.map(|m| {
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(icon("circle-alert", 12.0, DANGER))
                    .child(div().text_size(px(T_SMALL)).text_color(c(DANGER)).child(m))
                    .with_animation(
                        "notice-in",
                        Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                        |d, t| d.opacity(t).mt(px(4.0 * t)),
                    )
            }))
            .children(
                warning
                    .filter(|_| notice_is_none(&self.notice, target))
                    .map(|w| {
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(icon("triangle-alert", 12.0, ORANGE))
                            .child(div().text_size(px(T_SMALL)).text_color(c(ORANGE)).child(w))
                    }),
            )
            .into_any_element()
    }

    /// A section as System Settings draws one: a small bold heading and a quiet line under
    /// it, then the rows in one rounded inset list split by hairlines.
    fn group(title: &'static str, sub: &'static str, rows: Vec<AnyElement>) -> impl IntoElement {
        let n = rows.len();
        v_flex()
            .gap(px(8.))
            .child(
                v_flex()
                    .px(px(4.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(T_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(TEXT))
                            .child(title),
                    )
                    .child(div().text_size(px(T_SMALL)).text_color(c(FAINT)).child(sub)),
            )
            .child(
                inset_list()
                    .px(px(14.))
                    .py(px(2.))
                    .children(rows.into_iter().enumerate().map(move |(i, r)| {
                        div()
                            .when(i + 1 < n, |d| d.border_b_1().border_color(ca(HAIRLINE)))
                            .child(r)
                    })),
            )
    }

    /// Theme: three tiles, each a tiny Cue window painted in that palette. System shows both,
    /// split down the middle; the live mode is named under it so it's clear what it resolved to.
    fn appearance_tab(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pref = settings(cx).theme;
        let showing = if super::theme::is_light() {
            "Light"
        } else {
            "Dark"
        };
        let tiles = [
            ("System", "monitor", ThemePref::System),
            ("Light", "sun", ThemePref::Light),
            ("Dark", "moon", ThemePref::Dark),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (label, ic, p))| {
            let on = pref == p;
            let art = match p {
                ThemePref::Light => mini_window(super::theme::LIGHT_PALETTE).into_any_element(),
                ThemePref::Dark => mini_window(super::theme::DARK_PALETTE).into_any_element(),
                ThemePref::System => h_flex()
                    .size_full()
                    .child(
                        div().w(relative(0.5)).h_full().overflow_hidden().child(
                            div()
                                .w(px(TILE_W))
                                .h_full()
                                .child(mini_window(super::theme::LIGHT_PALETTE)),
                        ),
                    )
                    .child(
                        div().w(relative(0.5)).h_full().overflow_hidden().child(
                            div()
                                .w(px(TILE_W))
                                .h_full()
                                .ml(px(-TILE_W / 2.))
                                .child(mini_window(super::theme::DARK_PALETTE)),
                        ),
                    )
                    .into_any_element(),
            };
            v_flex()
                .id(("theme", i))
                .flex_1()
                .gap(px(10.))
                .items_center()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    if !on {
                        haptic::play(haptic::Haptic::Tick)
                    }
                })
                .child(
                    div()
                        .relative()
                        .w(px(TILE_W))
                        .h(px(TILE_H))
                        .p(px(3.))
                        .rounded(px(R_PLATE))
                        .border_2()
                        .border_color(if on { c(SIGNAL) } else { ca(0x00000000) })
                        .child(
                            div()
                                .size_full()
                                .rounded(px(R_PLATE - 4.))
                                .overflow_hidden()
                                .shadow(style::lift())
                                .child(art),
                        )
                        .child(veil(
                            R_PLATE,
                            if on {
                                Hover::None
                            } else {
                                Hover::Ring(ca(0xffffff40), 2.)
                            },
                        )),
                )
                .child(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .child(icon(ic, 13.0, if on { TEXT } else { MUTED }))
                        .child(
                            div()
                                .text_size(px(T_BODY))
                                .font_weight(if on {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(c(if on { TEXT } else { MUTED }))
                                .child(label),
                        ),
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    update_settings(cx, |s| s.theme = p);
                    super::theme::sync(cx);
                }))
        });
        v_flex().gap_6().child(
            v_flex()
                .gap(px(10.))
                .child(
                    v_flex()
                        .px(px(4.))
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(T_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Theme"),
                        )
                        .child(div().text_size(px(T_SMALL)).text_color(c(FAINT)).child(
                            if pref == ThemePref::System {
                                format!(
                                    "Following macOS, showing {showing} now. Cue switches the moment macOS does."
                                )
                            } else {
                                "Cue stays this way whatever macOS is set to.".to_string()
                            },
                        )),
                )
                .child(
                    inset_list()
                        .flex_row()
                        .px(px(16.))
                        .py(px(18.))
                        .gap(px(12.))
                        .children(tiles),
                ),
        )
    }

    fn shortcuts_tab(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let s = settings(cx);
        let failures: Vec<(GlobalAction, String)> = cx
            .try_global::<Hotkeys>()
            .map(|h| h.failed.clone())
            .unwrap_or_default();
        let global_rows: Vec<AnyElement> = GlobalAction::ALL
            .into_iter()
            .map(|a| {
                let warn = failures
                    .iter()
                    .find(|(x, _)| *x == a)
                    .map(|(_, m)| m.clone());
                self.shortcut_row(
                    Target::Global(a),
                    a.label(),
                    s.global.get(&a).cloned().flatten(),
                    warn,
                    cx,
                )
            })
            .collect();
        let editor_rows: Vec<AnyElement> = EditorCommand::ALL
            .into_iter()
            .map(|c| {
                self.shortcut_row(
                    Target::Editor(c),
                    c.label(),
                    s.editor.get(&c).cloned().flatten(),
                    None,
                    cx,
                )
            })
            .collect();
        v_flex()
            .gap_6()
            .child(Self::group(
                "Global",
                "Work from any app while Cue is running.",
                global_rows,
            ))
            .child(Self::group(
                "Editor",
                "Work while an editor window is focused.",
                editor_rows,
            ))
            .child(
                h_flex().justify_end().child(
                    div()
                        .id("reset-shortcuts")
                        .h(px(30.))
                        .px_3()
                        .rounded(px(R_CONTROL))
                        .flex()
                        .items_center()
                        .gap_2()
                        .raised_on(STACK)
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                        .child(veil(R_CONTROL, Hover::Ink))
                        .child(icon("rotate-ccw", 13.0, MUTED))
                        .child(div().text_size(px(T_BODY)).child("Restore defaults"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.recording = None;
                            update_settings(cx, |st| st.reset_shortcuts());
                            cx.notify();
                        })),
                ),
            )
    }

    fn volume_slider(
        &self,
        volume: f32,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let b = self.volume_bounds.clone();
        slider_body(
            volume,
            self.dragging_volume,
            "Volume".into(),
            format!("{}%", (volume * 100.0).round() as i32).into(),
        )
        .id("volume")
        .when(!enabled, |d| d.opacity(0.4))
        .child(
            canvas(
                move |bounds, _, _| *b.borrow_mut() = Some(bounds),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                this.dragging_volume = true;
                this.set_volume_from(e.position.x, cx);
            }),
        )
    }

    fn set_volume_from(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(b) = *self.volume_bounds.borrow() else {
            return;
        };
        let f = ((f32::from(x) - f32::from(b.origin.x)) / f32::from(b.size.width).max(1.0))
            .clamp(0.0, 1.0);
        let f = (f * 20.0).round() / 20.0;
        // Each 5% step clicks under the finger; the ends land with a firmer bump.
        if f != settings(cx).sounds.volume {
            haptic::play(if f == 0.0 || f == 1.0 {
                haptic::Haptic::Edge
            } else {
                haptic::Haptic::Tick
            });
        }
        update_settings(cx, |s| s.sounds.volume = f);
        cx.notify();
    }

    fn sounds_tab(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let s = settings(cx).sounds;
        let enabled = s.enabled;
        let volume = s.volume;
        let master = h_flex()
            .min_h(px(44.))
            .items_center()
            .justify_between()
            .child(
                v_flex()
                    .child(div().text_size(px(T_LABEL)).child("Play sounds"))
                    .child(
                        div()
                            .text_size(px(T_SMALL))
                            .text_color(c(FAINT))
                            .child("Shutter, countdown, recording and export cues."),
                    ),
            )
            .child(
                div()
                    .id("sounds-on")
                    .cursor_pointer()
                    .child(switch("sounds-on", enabled))
                    .on_click(move |_, _, cx| {
                        haptic::tap();
                        update_settings(cx, |s| s.sounds.enabled = !enabled);
                    }),
            )
            .into_any_element();
        let vol = div()
            .py_2()
            .child(self.volume_slider(volume, enabled, cx))
            .into_any_element();
        let mut rows = vec![master, vol];
        for ev in SoundEvent::ALL {
            let current = s.file_for(ev);
            let open = self.open_sound == Some(ev);
            let label = current
                .as_deref()
                .map(sound_name)
                .unwrap_or("None")
                .to_string();
            let cur2 = current.clone();
            let row = v_flex()
                .py(px(6.))
                .when(!enabled, |d| d.opacity(0.45))
                .child(
                    h_flex()
                        .min_h(px(34.))
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(T_LABEL)).child(ev.label()))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .id(("play", ev as usize))
                                        .size(px(28.))
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .when(cur2.is_none(), |d| d.invisible())
                                        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                        .child(veil(9., Hover::Raise))
                                        .child(icon("play", 12.0, MUTED))
                                        .on_click(move |_, _, _| {
                                            if let Some(f) = &cur2 {
                                                crate::sound::play_file(f, volume.max(0.15));
                                            }
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .id(("pick", ev as usize))
                                        .h(px(28.))
                                        .min_w(px(132.))
                                        .px_3()
                                        .gap_2()
                                        .items_center()
                                        .justify_between()
                                        .rounded(px(R_CONTROL))
                                        .raised_on(STACK)
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                        .child(veil(9., Hover::Ink).selected(open, STACK_HOVER))
                                        .child(div().text_size(px(T_BODY)).child(label))
                                        .child(icon(
                                            if open { "chevron-up" } else { "chevron-down" },
                                            12.0,
                                            MUTED,
                                        ))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_sound = if this.open_sound == Some(ev) {
                                                None
                                            } else {
                                                Some(ev)
                                            };
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .map(|d| {
                    let mut grid = h_flex().flex_wrap().gap(px(6.)).pt_2().pb_1();
                    let opts: Vec<(Option<&'static str>, &'static str)> =
                        std::iter::once((None, "None"))
                            .chain(SOUND_CHOICES.iter().map(|(f, n)| (Some(*f), *n)))
                            .collect();
                    for (i, (file, name)) in opts.into_iter().enumerate() {
                        let sel = current.as_deref() == file;
                        grid = grid.child(
                            h_flex()
                                .id(("opt", ev as usize * 100 + i))
                                .h(px(26.))
                                .px_3()
                                .gap_1()
                                .items_center()
                                .rounded(px(R_PLATE))
                                .cursor_pointer()
                                .raised_on(if sel { ACCENT_DIM } else { STACK })
                                .when(sel, |d| d.border_color(c(ACCENT)))
                                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                .text_size(px(T_SMALL))
                                .text_color(c(if sel { ACCENT } else { TEXT }))
                                .child(veil(R_PLATE - 2., Hover::Ink))
                                .child(name)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    if let Some(f) = file {
                                        crate::sound::play_file(f, volume.max(0.15));
                                    }
                                    update_settings(cx, |s| {
                                        s.sounds.events.insert(ev, file.map(str::to_string));
                                    });
                                })),
                        );
                    }
                    d.child(reveal(("sound-reveal", ev as usize), open, grid))
                })
                .into_any_element();
            rows.push(row);
        }
        v_flex().gap_6().child(Self::group(
            "Sounds",
            "Choose what Cue plays for each event.",
            rows,
        ))
    }

    fn capture_tab(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let s = settings(cx);
        let mut seg = h_flex()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(R_CONTROL + 2.))
            .sunken();
        for (i, (label, secs)) in [("Off", 0u32), ("3s", 3), ("5s", 5), ("10s", 10)]
            .into_iter()
            .enumerate()
        {
            let on = s.countdown == secs;
            seg = seg.child(
                div()
                    .id(("cd", i))
                    .h(px(26.))
                    .px_3()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(T_BODY))
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .text_color(c(if on { TEXT } else { MUTED }))
                    .hover(|st| st.text_color(c(TEXT)))
                    .child(veil(9., Hover::None).selected(on, STACK))
                    .child(label)
                    .on_click(
                        cx.listener(move |_, _, _, cx| update_settings(cx, |s| s.countdown = secs)),
                    ),
            );
        }
        let row = h_flex()
            .min_h(px(48.))
            .items_center()
            .justify_between()
            .child(
                v_flex()
                    .child(
                        div()
                            .text_size(px(T_LABEL))
                            .child("Countdown before capture"),
                    )
                    .child(
                        div()
                            .text_size(px(T_SMALL))
                            .text_color(c(FAINT))
                            .child("Also set from the Timer button in the capture bar."),
                    ),
            )
            .child(seg)
            .into_any_element();
        let toggle_row = |id: &'static str,
                          title: &'static str,
                          sub: &'static str,
                          on: bool,
                          set: fn(&mut Settings, bool),
                          cx: &mut Context<Self>| {
            let _ = &cx;
            // The whole row is the switch's target, not just the knob.
            h_flex()
                .id(id)
                .min_h(px(52.))
                .gap(px(16.))
                .items_center()
                .justify_between()
                .cursor_pointer()
                .child(
                    v_flex()
                        .gap(px(2.))
                        .child(div().text_size(px(T_LABEL)).child(title))
                        .child(div().text_size(px(T_SMALL)).text_color(c(FAINT)).child(sub)),
                )
                .child(switch(id, on))
                .on_click(move |_, _, cx| {
                    haptic::tap();
                    update_settings(cx, |s| set(s, !on));
                })
                .into_any_element()
        };
        let auto_copy = toggle_row(
            "auto-copy",
            "Copy screenshots automatically",
            "Every new screenshot goes straight to the clipboard.",
            s.auto_copy_screenshot,
            |s, v| s.auto_copy_screenshot = v,
            cx,
        );
        let cam_preview = toggle_row(
            "cam-preview",
            "Camera preview",
            "Show a live, movable camera bubble when a camera is selected.",
            s.camera_preview,
            |s, v| s.camera_preview = v,
            cx,
        );
        let dock_icon = toggle_row(
            "dock-icon",
            "Show in Dock",
            "Off keeps Cue in the menu bar only.",
            s.show_dock_icon,
            |s, v| s.show_dock_icon = v,
            cx,
        );
        let mut edge_seg = h_flex()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(R_CONTROL + 2.))
            .sunken();
        for (i, (label, edge)) in [("Left", HudEdge::Left), ("Right", HudEdge::Right)]
            .into_iter()
            .enumerate()
        {
            let on = s.hud_edge == edge;
            edge_seg = edge_seg.child(
                div()
                    .id(("edge", i))
                    .h(px(26.))
                    .px_3()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(T_BODY))
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .text_color(c(if on { TEXT } else { MUTED }))
                    .hover(|st| st.text_color(c(TEXT)))
                    .child(veil(9., Hover::None).selected(on, STACK))
                    .child(label)
                    .on_click(
                        cx.listener(move |_, _, _, cx| update_settings(cx, |s| s.hud_edge = edge)),
                    ),
            );
        }
        let edge_row = h_flex()
            .min_h(px(48.))
            .items_center()
            .justify_between()
            .child(
                v_flex()
                    .child(div().text_size(px(T_LABEL)).child("Recording controls"))
                    .child(div().text_size(px(T_SMALL)).text_color(c(FAINT)).child(
                        "Screen edge for the recording indicator. You can drag it anywhere.",
                    )),
            )
            .child(edge_seg)
            .into_any_element();
        let path = Settings::path().display().to_string();
        let info = h_flex()
            .min_h(px(44.))
            .items_center()
            .justify_between()
            .child(div().text_size(px(T_LABEL)).child("Settings file"))
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .text_color(c(FAINT))
                    .child(path),
            )
            .into_any_element();
        v_flex().gap_6().child(Self::group(
            "Capture",
            "Defaults for new captures.",
            vec![row, auto_copy, cam_preview, dock_icon, edge_row, info],
        ))
    }
}

fn notice_is_none(n: &Option<(Target, String, Instant)>, t: Target) -> bool {
    !n.as_ref().is_some_and(|(x, _, _)| *x == t)
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problem = cx
            .try_global::<AppSettings>()
            .and_then(|s| s.problem.clone());
        let body = match self.tab {
            Tab::Appearance => self.appearance_tab(cx).into_any_element(),
            Tab::Shortcuts => self.shortcuts_tab(cx).into_any_element(),
            Tab::Sounds => self.sounds_tab(cx).into_any_element(),
            Tab::Capture => self.capture_tab(cx).into_any_element(),
        };
        let title = match self.tab {
            Tab::Appearance => "Appearance",
            Tab::Shortcuts => "Shortcuts",
            Tab::Sounds => "Sounds",
            Tab::Capture => "Capture",
        };
        v_flex()
            .id("settings-root")
            .font_family(SANS)
            .size_full()
            .bg(style::frame())
            .text_color(c(TEXT))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| this.key_down(e, cx)))
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| this.key_up(e, cx)))
            .on_modifiers_changed(
                cx.listener(|this, e: &ModifiersChangedEvent, _, cx| this.modifiers_changed(e, cx)),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.dragging_volume {
                    this.set_volume_from(e.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging_volume {
                        this.dragging_volume = false;
                        let v = settings(cx).sounds.volume;
                        crate::sound::play_file("timer-tick.mp3", v);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging_volume = false;
                    cx.notify();
                }),
            )
            // The pages are a switch in the title bar, an ink pill sliding to the open one. The
            // page below is one column on the stage, its name set large in the serif.
            .child(
                h_flex()
                    .w_full()
                    .h(px(52.))
                    .flex_none()
                    .pl(px(80.))
                    .pr(px(80.))
                    .items_center()
                    .justify_center()
                    .child(
                        h_flex()
                            .id("settings-pages")
                            .relative()
                            .p(px(3.))
                            .gap(px(2.))
                            .rounded(px(R_CONTROL + 3.))
                            .sunken()
                            .child(
                                segment_pill(
                                    match self.tab {
                                        Tab::Appearance => 0,
                                        Tab::Shortcuts => 1,
                                        Tab::Sounds => 2,
                                        Tab::Capture => 3,
                                    },
                                    4,
                                    3.,
                                    2.,
                                    R_CONTROL,
                                )
                                .ink(),
                            )
                            .child(self.nav(Tab::Appearance, "appearance-fill", "Appearance", cx))
                            .child(self.nav(Tab::Shortcuts, "keyboard-fill", "Shortcuts", cx))
                            .child(self.nav(Tab::Sounds, "speaker-fill", "Sounds", cx))
                            .child(self.nav(Tab::Capture, "video-camera-fill", "Capture", cx)),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .mx(px(10.))
                    .mb(px(10.))
                    .rounded(px(R_SHEET - 4.))
                    .staged()
                    .when(super::theme::is_light(), |d| d.shadow(style::rest()))
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .w_full()
                            .max_w(px(600.))
                            .mx_auto()
                            .flex_none()
                            .px(px(24.))
                            .pt(px(30.))
                            .pb(px(8.))
                            .font_family(SERIF)
                            .text_size(px(T_DISPLAY + 4.))
                            .line_height(px(T_DISPLAY * 1.2))
                            .text_color(c(TEXT))
                            .child(motion::morph_text(
                                &self.title_text,
                                "settings-title",
                                title,
                            )),
                    )
                    .child(
                        div()
                            .id("settings-scroll")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scroll()
                            .child(
                                v_flex()
                                    .w_full()
                                    .max_w(px(600.))
                                    .mx_auto()
                                    .px(px(24.))
                                    .pt(px(8.))
                                    .pb(px(28.))
                                    .gap(px(22.))
                                    .children(problem.map(|p| {
                                        h_flex()
                                            .p_3()
                                            .gap(px(10.))
                                            .items_start()
                                            .rounded(px(R_PLATE))
                                            .bg(c(PANEL))
                                            .text_size(px(T_BODY))
                                            .text_color(c(TEXT))
                                            .child(icon("triangle-alert", 14.0, ORANGE))
                                            .child(p)
                                    }))
                                    .child(
                                        div().child(body).with_animation(
                                            SharedString::from(format!("tab-in-{title}")),
                                            Animation::new(Duration::from_millis(220))
                                                .with_easing(ease_out_quint()),
                                            |d, t| d.opacity(t).mt(px(8. * (1. - t))),
                                        ),
                                    ),
                            ),
                    ),
            )
    }
}

/// Theme tile size.
const TILE_W: f32 = 150.0;
const TILE_H: f32 = 98.0;

/// A tiny Cue editor in palette `p`: traffic lights and the dock on the frame, the canvas on
/// its stage, the inspector to the right and the timeline under the stage. Painted with raw
/// colours so each tile shows its own palette whichever mode is live.
fn mini_window(p: super::theme::Palette) -> impl IntoElement {
    let bar = |w: f32, color: u32| div().w(relative(w)).h(px(3.)).rounded_full().bg(raw(color));
    v_flex()
        .size_full()
        .bg(raw(p.desk))
        .p(px(5.))
        .gap(px(4.))
        .child(
            h_flex()
                .h(px(7.))
                .items_center()
                .gap(px(3.))
                .child(div().size(px(4.)).rounded_full().bg(raw(0xff5f57)))
                .child(div().size(px(4.)).rounded_full().bg(raw(0xfebc2e)))
                .child(div().size(px(4.)).rounded_full().bg(raw(0x28c840)))
                .child(div().flex_1())
                // The dock: an ink capsule among quiet keys.
                .child(
                    h_flex()
                        .gap(px(2.))
                        .p(px(1.))
                        .rounded_full()
                        .bg(raw(p.well))
                        .child(div().w(px(12.)).h(px(5.)).rounded_full().bg(raw(p.signal)))
                        .child(div().size(px(5.)).rounded_full().bg(raw(p.key)))
                        .child(div().size(px(5.)).rounded_full().bg(raw(p.key))),
                )
                .child(div().flex_1())
                .child(div().w(px(14.)).h(px(6.)).rounded_full().bg(raw(p.signal))),
        )
        .child(
            h_flex()
                .flex_1()
                .gap(px(4.))
                .child(
                    v_flex()
                        .flex_1()
                        .h_full()
                        .gap(px(3.))
                        // The stage, with the canvas on it.
                        .child(
                            div()
                                .flex_1()
                                .rounded(px(4.))
                                .bg(raw(p.stage))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .w(relative(0.62))
                                        .h(relative(0.62))
                                        .rounded(px(2.))
                                        .bg(linear_gradient(
                                            135.,
                                            linear_color_stop(raw(0xf2a63b), 0.),
                                            linear_color_stop(raw(0xee6f97), 1.),
                                        )),
                                ),
                        )
                        // The timeline on its own inset.
                        .child(
                            v_flex()
                                .h(px(14.))
                                .p(px(2.))
                                .gap(px(2.))
                                .rounded(px(3.))
                                .bg(raw(p.stage))
                                .child(
                                    div()
                                        .w(relative(0.3))
                                        .ml(relative(0.35))
                                        .h(px(4.))
                                        .rounded(px(1.))
                                        .bg(raw(0xf2a63b)),
                                )
                                .child(div().w_full().h(px(4.)).rounded(px(1.)).bg(raw(p.key))),
                        ),
                )
                // Inspector.
                .child(
                    v_flex()
                        .w(px(34.))
                        .h_full()
                        .pt(px(2.))
                        .gap(px(4.))
                        .child(bar(0.8, p.text))
                        .child(bar(0.55, p.faint))
                        .child(bar(0.9, p.faint))
                        .child(bar(0.4, p.muted)),
                ),
        )
}

/// The rounded container a settings section sits in: one step up from the window, a hairline
/// edge and a soft shadow, as System Settings lists are, rather than a floating plate.
fn inset_list() -> Div {
    v_flex().rounded(px(R_PLATE - 2.)).grouped()
}
