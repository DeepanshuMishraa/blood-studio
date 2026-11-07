//! Library window: sidebar, search, and a grid of captures.

use super::*;
use crate::app::AppState;
use crate::export;
use crate::project::SourceKind;
use crate::store::{self, Capture};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    Recent,
    Oldest,
    Reminders,
    Notes,
    Shared,
}

pub struct Library {
    captures: Vec<Capture>,
    search: Entity<InputState>,
    query: String,
    filter: Filter,
    menu_for: Option<usize>,
    confirm_delete: Option<usize>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

pub fn thumb_path(dir: &std::path::Path) -> PathBuf {
    dir.join("thumb.png")
}

impl Library {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Library {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search..."));
        let sub = cx.subscribe_in(&search, window, |this, state, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.query = state.read(cx).value().to_string().to_lowercase();
                cx.notify();
            }
        });
        let mut lib = Library {
            captures: vec![],
            search,
            query: String::new(),
            filter: Filter::Recent,
            menu_for: None,
            confirm_delete: None,
            focus: cx.focus_handle(),
            _subs: vec![sub],
        };
        lib.reload(cx);
        // Poll for new captures / finished thumbnails.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(1200))
                    .await;
                if this.update(cx, |l, cx| l.reload(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        lib
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let fresh = store::list();
        let changed = fresh.len() != self.captures.len()
            || fresh.iter().zip(&self.captures).any(|(a, b)| {
                a.dir != b.dir
                    || a.name != b.name
                    || thumb_path(&a.dir).exists() != thumb_path(&b.dir).exists()
            });
        if changed {
            self.captures = fresh;
            self.make_thumbs(cx);
            cx.notify();
        }
    }

    fn make_thumbs(&mut self, cx: &mut Context<Self>) {
        let missing: Vec<PathBuf> = self
            .captures
            .iter()
            .filter(|c| !thumb_path(&c.dir).exists())
            .map(|c| c.dir.clone())
            .collect();
        if missing.is_empty() {
            return;
        }
        let renderer = cx.global::<AppState>().renderer.clone();
        std::thread::spawn(move || {
            for dir in missing {
                let Ok(mut p) = store::load(&dir) else {
                    continue;
                };
                p.appearance.aspect = crate::project::AspectRatio { w: 640, h: 400 };
                if let Ok(pm) = export::render_still(&renderer, &dir, &p, (640, 400)) {
                    let _ = pm.save_png(thumb_path(&dir));
                }
            }
        });
    }

    fn visible(&self) -> Vec<(usize, &Capture)> {
        let mut v: Vec<(usize, &Capture)> = self
            .captures
            .iter()
            .enumerate()
            .filter(|(_, c)| self.query.is_empty() || c.name.to_lowercase().contains(&self.query))
            .collect();
        match self.filter {
            Filter::Recent => {}
            Filter::Oldest => v.reverse(),
            Filter::Reminders | Filter::Notes | Filter::Shared => v.clear(),
        }
        v
    }

    fn pill(
        &self,
        id: &'static str,
        icon_name: &'static str,
        label: &'static str,
        f: Filter,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let on = self.filter == f || (f == Filter::Recent && self.filter == Filter::Oldest);
        let recent = f == Filter::Recent;
        // Chip colours from the reference tokens: reminders emerald, notes orange, shared sky.
        let tint = match f {
            Filter::Reminders => 0x00bc7d,
            Filter::Notes => 0xff6900,
            Filter::Shared => 0x00a6f4,
            Filter::Recent | Filter::Oldest => MUTED,
        };
        let label_el = div()
            .text_size(px(T_LABEL))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(TEXT))
            .child(label);
        h_flex()
            .id(id)
            .h(px(40.))
            .px_4()
            .gap_2()
            .items_center()
            .rounded(px(12.))
            .cursor_pointer()
            .raised_on(if on { 0x3f3f46 } else { 0x27272a })
            .hover(|s| s.bg(style::hover_bg(0x3f3f46)))
            .active(|s| s.opacity(0.85))
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .when(!recent, |d| d.child(icon(icon_name, 16.0, tint)))
            .child(label_el)
            .when(recent, |d| d.child(icon(icon_name, 14.0, MUTED)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.filter = if this.filter == f && f != Filter::Recent {
                    Filter::Recent
                } else if f == Filter::Recent && this.filter == Filter::Recent {
                    Filter::Oldest
                } else {
                    f
                };
                cx.notify();
            }))
    }

    fn card(&self, idx: usize, cap: &Capture, cx: &mut Context<Self>) -> AnyElement {
        let dir = cap.dir.clone();
        let thumb = thumb_path(&cap.dir);
        let has_thumb = thumb.exists();
        let dir_open = cap.dir.clone();
        let menu_open = self.menu_for == Some(idx);
        v_flex()
            .id(("card", idx))
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(
                div()
                    .id(("thumb", idx))
                    .relative()
                    .w_full()
                    .h(px(200.))
                    .rounded(px(12.))
                    .overflow_hidden()
                    .bg(c(0x27272a))
                    .border_1()
                    .border_color(ca(0xffffff12))
                    .shadow(style::float())
                    .cursor_pointer()
                    .hover(|s| s.border_color(ca(0xffffff33)))
                    .active(|s| s.opacity(0.9))
                    .when(has_thumb, |d| {
                        // img doesn't inherit the parent's rounded clip, so round it too.
                        d.child(
                            img(thumb)
                                .size_full()
                                .rounded(px(11.))
                                .object_fit(ObjectFit::Cover),
                        )
                    })
                    .children(cap.duration.map(|d| {
                        div()
                            .absolute()
                            .left(px(10.))
                            .top(px(10.))
                            .px_2()
                            .py(px(3.))
                            .rounded(px(8.))
                            .bg(ca(0x052f4ae6))
                            .text_size(px(T_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(0x74d4ff))
                            .child(store::format_duration(d))
                    }))
                    .on_click(
                        cx.listener(move |_, _, _, cx| crate::open_editor(dir_open.clone(), cx)),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_start()
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(T_LABEL))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(c(TEXT))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .child(cap.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(T_LABEL))
                                    .text_color(c(FAINT))
                                    .child(store::relative_age(cap.created)),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                div()
                                    .id(("edit", idx))
                                    .size(px(28.))
                                    .rounded(px(8.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.raised())
                                    .child(icon("pencil", 14.0, MUTED))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        crate::open_editor(dir.clone(), cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id(("more", idx))
                                    .size(px(28.))
                                    .rounded(px(8.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.raised())
                                    .child(icon("ellipsis", 14.0, MUTED))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.menu_for = if this.menu_for == Some(idx) {
                                            None
                                        } else {
                                            Some(idx)
                                        };
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when(menu_open, |d| {
                let dir_a = cap.dir.clone();
                d.child(
                    v_flex()
                        .p(px(5.))
                        .rounded(px(10.))
                        .floating(0x121214)
                        .child(
                            div()
                                .id(("reveal", idx))
                                .h(px(30.))
                                .px_3()
                                .flex()
                                .items_center()
                                .rounded(px(6.))
                                .text_size(px(T_BODY))
                                .cursor_pointer()
                                .hover(|s| s.raised())
                                .child("Reveal in Finder")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = std::process::Command::new("open")
                                        .arg("-R")
                                        .arg(&dir_a)
                                        .spawn();
                                    this.menu_for = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id(("delete", idx))
                                .h(px(30.))
                                .px_3()
                                .flex()
                                .items_center()
                                .rounded(px(6.))
                                .text_size(px(T_BODY))
                                .text_color(c(DANGER))
                                .cursor_pointer()
                                .hover(|s| s.raised())
                                .child("Delete")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm_delete = Some(idx);
                                    this.menu_for = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    fn sidebar(&self, _cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nav = |id: &'static str,
                   ic: &'static str,
                   label: &'static str,
                   count: usize,
                   on: bool,
                   color: u32| {
            h_flex()
                .id(id)
                .h(px(46.))
                .px_3()
                .gap_3()
                .items_center()
                .justify_between()
                .rounded(px(12.))
                .cursor_pointer()
                .when(on, |d| d.raised())
                .when(!on, |d| d.hover(|s| s.raised()))
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(icon(ic, 20.0, color))
                        .child(
                            div()
                                .text_size(px(T_TITLE))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(c(TEXT))
                                .child(label),
                        ),
                )
                .child(
                    div()
                        .text_size(px(T_LABEL))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(MUTED))
                        .child(format!("{count}")),
                )
        };
        v_flex()
            .w(px(240.))
            .h_full()
            .pt(px(18.))
            .px(px(14.))
            .pb(px(14.))
            .gap_2()
            .child(div().h(px(26.)))
            .child(
                div()
                    .px_1()
                    .pb_3()
                    .text_size(px(T_HEADING))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(0x71717a))
                    .child("Rec"),
            )
            .child(nav(
                "nav-all",
                "images",
                "All captures",
                self.captures.len(),
                true,
                ACCENT,
            ))
            .child(nav("nav-shared", "cloud", "Shared", 0, false, ACCENT))
            .child(
                h_flex()
                    .px_3()
                    .pt_5()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(T_LABEL))
                            .text_color(c(MUTED))
                            .child("Folders"),
                    )
                    .child(icon("plus", 16.0, MUTED)),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .h(px(42.))
                    .px_3()
                    .gap_3()
                    .items_center()
                    .child(icon("circle-question-mark", 18.0, MUTED))
                    .child(
                        div()
                            .text_size(px(T_TITLE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(MUTED))
                            .child("Feedback"),
                    ),
            )
            .child(
                h_flex()
                    .id("open-settings")
                    .h(px(42.))
                    .px_3()
                    .gap_3()
                    .items_center()
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|s| s.raised())
                    .child(icon("settings", 18.0, MUTED))
                    .child(
                        div()
                            .text_size(px(T_TITLE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(MUTED))
                            .child("Settings"),
                    )
                    .on_click(|_, _, cx| super::settings::open_settings(cx)),
            )
    }
}

impl Render for Library {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible();
        let rows: Vec<Vec<(usize, &Capture)>> = visible.chunks(2).map(|c| c.to_vec()).collect();
        let delete_name = self
            .confirm_delete
            .and_then(|i| self.captures.get(i))
            .map(|c| c.name.clone());
        let grid = v_flex().gap_5().children(rows.into_iter().map(|row| {
            let n = row.len();
            let mut r = h_flex()
                .gap_5()
                .items_start()
                .children(row.into_iter().map(|(i, c)| self.card(i, c, cx)));
            if n == 1 {
                r = r.child(div().flex_1());
            }
            r
        }));
        let empty = self.captures.is_empty();
        div()
            .id("library-root")
            .font_family(SANS)
            .relative()
            .size_full()
            .flex()
            .bg(c(BASE))
            .text_color(c(TEXT))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, _, cx| {
                if e.keystroke.modifiers.platform && e.keystroke.key == "n" {
                    super::capture_bar::open_capture_bar(cx);
                }
            }))
            .child(self.sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pt(px(18.))
                    .pr(px(24.))
                    .gap_4()
                    .child(
                        h_flex()
                            .gap_4()
                            .items_center()
                            .child(
                                h_flex()
                                    .flex_1()
                                    .h(px(46.))
                                    .px_4()
                                    .gap_3()
                                    .items_center()
                                    .rounded(px(14.))
                                    .sunken()
                                    .child(icon("search", 18.0, MUTED))
                                    .child(div().flex_1().child(Input::new(&self.search).appearance(false)))
                                    .child(div().text_size(px(T_LABEL)).text_color(c(FAINT)).child("\u{2318} K")),
                            )
                            .child(
                                h_flex()
                                    .id("capture")
                                    .h(px(46.))
                                    .px_5()
                                    .gap_2()
                                    .items_center()
                                    .rounded(px(12.))
                                    .raised_on(ACCENT)
                                    .cursor_pointer()
.hover(|s| s.bg(style::hover_bg(ACCENT)))
.active(|s| s.opacity(0.85))
.on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                    .child(icon("scan", 18.0, 0xffffff))
                                    .child(div().text_size(px(T_TITLE)).font_weight(FontWeight::SEMIBOLD).text_color(c(0xffffff)).child("Capture"))
                                    .on_click(cx.listener(|_, _, _, cx| super::capture_bar::open_capture_bar(cx))),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(self.pill("f-recent", if self.filter == Filter::Oldest { "arrow-up" } else { "chevron-down" }, if self.filter == Filter::Oldest { "Oldest" } else { "Recent" }, Filter::Recent, cx))
                            .child(self.pill("f-rem", "bell", "Reminders", Filter::Reminders, cx))
                            .child(self.pill("f-notes", "message-square", "Notes", Filter::Notes, cx))
                            .child(self.pill("f-shared", "cloud", "Shared", Filter::Shared, cx)),
                    )
                    .child(
                        div().id("grid").flex_1().min_h_0().overflow_y_scroll().pb_6().child(if empty {
                            div().pt_16().flex().justify_center().text_size(px(T_LABEL)).text_color(c(MUTED)).child("No captures yet. Press Capture to take a screenshot or record your screen.").into_any_element()
                        } else {
                            grid.into_any_element()
                        }),
                    ),
            )
            .children(delete_name.map(|name| {
                div().absolute().size_full().flex().items_center().justify_center().bg(ca(0x000000a0)).child(
                    v_flex()
                        .w(px(380.))
                        .p_5()
                        .gap_3()
                        .rounded(px(16.))
                        .floating(0x1d1d20)
                        .child(div().text_size(px(T_TITLE)).font_weight(FontWeight::SEMIBOLD).child(format!("Delete \"{name}\"?")))
                        .child(div().text_size(px(T_BODY)).text_color(c(MUTED)).child("The capture and its edits are removed from your library. This can't be undone."))
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(div().id("del-cancel").h(px(32.)).px_5().rounded(px(9.)).flex().items_center().raised().text_size(px(T_BODY)).cursor_pointer().on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap()).child("Cancel").on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_delete = None;
                                    cx.notify();
                                })))
                                .child(div().id("del-ok").h(px(32.)).px_5().rounded(px(9.)).flex().items_center().raised_on(DANGER).text_color(c(0xffffff)).text_size(px(T_BODY)).cursor_pointer().on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap()).child("Delete capture").on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(i) = this.confirm_delete.take() {
                                        if let Some(c) = this.captures.get(i) {
                                            if let Err(e) = store::delete(&c.dir) {
                                                eprintln!("delete failed: {e}");
                                            }
                                        }
                                        this.reload(cx);
                                    }
                                    cx.notify();
                                }))),
                        ),
                )
            }))
    }
}

#[allow(dead_code)]
fn _kind(_: SourceKind) {}
