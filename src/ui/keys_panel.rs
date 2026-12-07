//! The Keys panel: show the keys pressed while recording, and how they look and move.

use super::editor::*;
use super::params::Param;
use super::*;
use crate::keys::{Capture, Filter, Finish, Layout, Motion, Preset, Tone};
use gpui_kit::component::{h_flex, v_flex};
use std::path::PathBuf;
use std::sync::OnceLock;

/// Behind the preset samples: a mid grey, so dark and light caps both read.
const SAMPLE_WELL: u32 = 0x55585f;
/// Pixel size the samples are rendered at (2x the tile).
const SAMPLE_PX: (u32, u32) = (320, 128);

impl Editor {
    pub fn keys_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let keys = &self.project.keys;
        match keys.capture {
            Capture::Off => {
                return empty_state(
                    "No keystrokes in this recording",
                    "Turn on Keystrokes (the keyboard button in the capture bar) before you record.",
                )
                .into_any_element();
            }
            Capture::Denied => return self.denied(cx),
            Capture::Recorded => {}
        }
        if keys.presses.is_empty() {
            return empty_state(
                "No keys were pressed",
                "Nothing was typed while recording. Keys pressed in password fields are never recorded.",
            )
            .into_any_element();
        }
        let st = keys.style;
        let shown = crate::keys::shown(&self.project).len();

        let show = v_flex()
            .gap_2()
            .child(self.toggle_row(
                "keys-visible",
                "Show keystrokes",
                keys.visible,
                cx,
                |p, v| p.keys.visible = v,
            ))
            .child(self.segmented_gated(
                "keys-filter",
                [
                    ("Shortcuts", st.filter == Filter::Shortcuts),
                    ("All keys", st.filter == Filter::All),
                ],
                [false; 2],
                cx,
                |this, i, cx| {
                    let f = [Filter::Shortcuts, Filter::All][i];
                    this.edit(cx, |p| {
                        p.keys.style.filter = f;
                        p.keys.visible = true;
                    })
                },
            ))
            .child(note(match (st.filter, shown) {
                (Filter::Shortcuts, 0) => {
                    "No shortcuts were pressed. Choose All keys to show typing too.".to_string()
                }
                (Filter::Shortcuts, n) => {
                    format!(
                        "{n} shortcut{} with ⌘, ⌃ or ⌥, plus esc and F-keys. Typing stays hidden.",
                        plural(n)
                    )
                }
                (Filter::All, n) => {
                    format!("{n} on screen. Typing gathers into one cap as you type.")
                }
            }));

        let current = Preset::of(&st);
        let presets =
            h_flex()
                .flex_wrap()
                .gap_2()
                .children(Preset::ALL.into_iter().enumerate().map(|(i, pr)| {
                    let on = current == Some(pr);
                    v_flex()
                        .w(px(118.))
                        .gap(px(6.))
                        .child(
                            self.tile(
                                ("key-preset", i),
                                on,
                                118.,
                                56.,
                                div()
                                    .size_full()
                                    .bg(raw(SAMPLE_WELL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when_some(sample(&self.app.renderer, pr), |d, path| {
                                        d.child(img(path).w(px(118.)).h(px(47.)))
                                    }),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.edit(cx, |p| {
                                        // Keep where the keys were placed and what shows.
                                        let keep = p.keys.style;
                                        p.keys.style = crate::keys::KeyStyle {
                                            position: keep.position,
                                            filter: keep.filter,
                                            ..pr.style()
                                        };
                                        p.keys.visible = true;
                                    })
                                },
                            )),
                        )
                        .child(
                            div()
                                .text_size(px(T_SMALL))
                                .text_color(c(if on { TEXT } else { MUTED }))
                                .text_center()
                                .child(pr.name()),
                        )
                }));

        let finishes = Finish::ALL;
        let tones = Tone::ALL;
        let look = v_flex()
            .gap_2()
            .child(label("Finish"))
            .child(self.segmented_gated(
                "keys-finish",
                finishes.map(|f| (f.label(), st.finish == f)),
                [false; 4],
                cx,
                move |this, i, cx| this.edit(cx, |p| p.keys.style.finish = finishes[i]),
            ))
            .child(label("Color"))
            .child(self.segmented_gated(
                "keys-tone",
                tones.map(|t| (t.label(), st.tone == t)),
                [false; 3],
                cx,
                move |this, i, cx| this.edit(cx, |p| p.keys.style.tone = tones[i]),
            ))
            .child(label("Combination"))
            .child(self.segmented_gated(
                "keys-layout",
                [
                    ("⌘  ⇧  K", st.layout == Layout::Separate),
                    ("⌘⇧K", st.layout == Layout::Joined),
                ],
                [false; 2],
                cx,
                |this, i, cx| {
                    let l = [Layout::Separate, Layout::Joined][i];
                    this.edit(cx, |p| p.keys.style.layout = l)
                },
            ))
            .child(self.slider(Param::KeySize, cx));

        let motions = Motion::ALL;
        let motion = v_flex()
            .gap_2()
            .child(self.segmented_gated(
                "keys-motion",
                motions.map(|m| (m.label(), st.motion == m)),
                [false; 3],
                cx,
                move |this, i, cx| this.edit(cx, |p| p.keys.style.motion = motions[i]),
            ))
            .child(self.slider(Param::KeyLinger, cx))
            .child(note(
                "How long keys stay after you let go. The next press replaces them.",
            ));

        let place = v_flex()
            .gap_2()
            .child(self.pos_grid(PosTarget::Keys, st.position, false, cx));

        v_flex()
            .gap_4()
            .child(self.section("keys-show", "Show", show, cx))
            .child(self.section("keys-presets", "Presets", presets, cx))
            .child(self.section("keys-look", "Look", look, cx))
            .child(self.section("keys-motion", "Motion", motion, cx))
            .child(self.section("keys-place", "Position", place, cx))
            .into_any_element()
    }

    /// macOS refused Input Monitoring for this recording: say how to allow it.
    fn denied(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = div()
            .id("keys-open-settings")
            .relative()
            .h(px(30.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded(px(R_CONTROL))
            .raised()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .text_size(px(T_BODY))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(TEXT))
            .child(veil(R_CONTROL, Hover::Ink))
            .child("Open Input Monitoring…")
            .on_click(cx.listener(|this, _, _, cx| {
                let opened = std::process::Command::new("open")
                    .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent")
                    .status()
                    .is_ok_and(|s| s.success());
                if !opened {
                    this.toast(
                        "Couldn't open System Settings. Open it yourself and go to Privacy & Security › Input Monitoring.".into(),
                        cx,
                    );
                }
            }));
        empty_state(
            "Cue couldn't read the keyboard",
            "macOS needs Input Monitoring for Cue. Allow it in System Settings, then record again; this recording has no keys to show.",
        )
        .child(open)
        .into_any_element()
    }
}

/// The preset's sample image, rendered once per run by the same compositor the video uses.
fn sample(renderer: &crate::render::Renderer, pr: Preset) -> Option<PathBuf> {
    static PATHS: OnceLock<Vec<Option<PathBuf>>> = OnceLock::new();
    let paths = PATHS.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("cue-key-presets-{}", std::process::id()));
        if let Err(e) = std::fs::create_dir_all(&dir) {
            eprintln!(
                "Key preset samples skipped: could not create {} ({e}). The presets still work.",
                dir.display()
            );
            return vec![None; Preset::ALL.len()];
        }
        Preset::ALL
            .iter()
            .map(|p| {
                let pm = renderer.key_sample(&p.style(), SAMPLE_PX.0, SAMPLE_PX.1)?;
                let path = dir.join(format!("{}.png", p.name()));
                pm.save_png(&path).ok()?;
                Some(path)
            })
            .collect()
    });
    let i = Preset::ALL.iter().position(|p| *p == pr)?;
    paths.get(i).cloned().flatten()
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn empty_state(title: &'static str, body: &'static str) -> Div {
    v_flex()
        .py(px(24.))
        .px(px(8.))
        .gap(px(8.))
        .items_center()
        .child(icon("keyboard-fill", 20.0, FAINT))
        .child(
            div()
                .text_size(px(T_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(MUTED))
                .text_center()
                .child(title),
        )
        .child(note(body).text_center())
}

fn label(text: &'static str) -> Div {
    div()
        .pt(px(4.))
        .text_size(px(T_SMALL))
        .text_color(c(MUTED))
        .child(text)
}

fn note(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(T_MICRO))
        .text_color(c(FAINT))
        .child(text.into())
}
