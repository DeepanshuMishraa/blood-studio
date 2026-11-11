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
}

/// A copy button on the Agents page that just copied, so its label reads "Copied".
#[derive(Clone, Copy, PartialEq, Eq)]
enum Copied {
    Url,
    /// The config snippet of agent `i`.
    Snippet(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Captures,
    Agents,
}

/// Where an upload started from the Upload button stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Uploading {
    Idle,
    /// The file dialog is open.
    Choosing,
    /// The chosen file is being copied (and, for video, rewrapped) into the library.
    Importing,
}

pub struct Library {
    upload: Uploading,
    captures: Vec<Capture>,
    search: Entity<InputState>,
    query: String,
    /// The ⌘K search palette, when open.
    palette: Option<Palette>,
    palette_scroll: ScrollHandle,
    /// Agent row expanded on the Agents page, as an index into `clients::configs()`.
    agent: Option<usize>,
    /// The copy button showing "Copied", and a counter so an older reset can't clear a newer copy.
    copied: Option<Copied>,
    copy_gen: u64,
    /// Copy button labels morph between Copy and Copied.
    copy_url_text: gpui_motion_kit::TextMotionState,
    copy_snippet_text: gpui_motion_kit::TextMotionState,
    filter: Filter,
    page: Page,
    menu_for: Option<usize>,
    menu_pos: Point<Pixels>,
    confirm_delete: Option<usize>,
    /// The sort pill's caption morphs between Recent and Oldest.
    sort_text: gpui_motion_kit::TextMotionState,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

/// Open ⌘K palette state: which result the arrow keys and Enter act on.
#[derive(Clone, Copy)]
struct Palette {
    selected: usize,
}

pub fn thumb_path(dir: &std::path::Path) -> PathBuf {
    dir.join("thumb.png")
}

impl Library {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Library {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search capture content, keywords and more...")
        });
        let sub = cx.subscribe_in(&search, window, |this, state, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.query = state.read(cx).value().to_string().to_lowercase();
                if let Some(p) = this.palette.as_mut() {
                    p.selected = 0;
                }
                this.palette_scroll.scroll_to_item(0);
                cx.notify();
            }
        });
        let mut lib = Library {
            upload: Uploading::Idle,
            captures: vec![],
            search,
            query: String::new(),
            palette: None,
            palette_scroll: ScrollHandle::new(),
            agent: Some(0),
            filter: Filter::Recent,
            page: Page::Captures,
            menu_for: None,
            menu_pos: point(px(0.), px(0.)),
            confirm_delete: None,
            sort_text: Default::default(),
            copied: None,
            copy_gen: 0,
            copy_url_text: Default::default(),
            copy_snippet_text: Default::default(),
            focus: cx.focus_handle(),
            _subs: vec![sub],
        };
        // ⌘K and ⌘N go to the focused element: focus the library on open, and again whenever
        // the window comes back to the front with nothing focused.
        lib.focus.focus(window, cx);
        let refocus = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && window.focused(cx).is_none() {
                this.focus.focus(window, cx);
            }
        });
        lib._subs.push(refocus);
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

    /// Pick a screenshot or recording made elsewhere, add it to the library and open it in the
    /// editor.
    fn upload(&mut self, cx: &mut Context<Self>) {
        if self.upload != Uploading::Idle {
            return;
        }
        self.upload = Uploading::Choosing;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let set = |state: Uploading, cx: &mut AsyncApp| {
                let _ = this.update(cx, |lib, cx| {
                    lib.upload = state;
                    cx.notify();
                });
            };
            let picked = cx
                .background_spawn(async {
                    super::inspector::pick_file(&crate::upload::Upload::extensions())
                })
                .await;
            let Some(path) = picked else {
                return set(Uploading::Idle, cx);
            };
            set(Uploading::Importing, cx);
            let res = cx
                .background_spawn(async move { crate::upload::Upload::import(&path) })
                .await;
            set(Uploading::Idle, cx);
            let _ = cx.update(|cx| match res {
                Ok(dir) => crate::open_editor(dir, cx),
                Err(e) => super::toast::error(e.to_string(), cx),
            });
        })
        .detach();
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
        let mut v: Vec<(usize, &Capture)> = self.captures.iter().enumerate().collect();
        if self.filter == Filter::Oldest {
            v.reverse();
        }
        v
    }

    /// Palette results: captures whose name contains the query, newest first.
    fn matches(&self) -> Vec<(usize, &Capture)> {
        self.captures
            .iter()
            .enumerate()
            .filter(|(_, c)| self.query.is_empty() || c.name.to_lowercase().contains(&self.query))
            .collect()
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_for = None;
        self.palette = Some(Palette { selected: 0 });
        self.search.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        self.query.clear();
        self.palette_scroll.scroll_to_item(0);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Arrow keys move the highlight, Enter opens it, Escape closes the palette.
    fn palette_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.palette else { return };
        let n = self.matches().len();
        match e.keystroke.key.as_str() {
            "escape" => self.close_palette(window, cx),
            "down" | "up" if n > 0 => {
                let i = if e.keystroke.key == "down" {
                    (p.selected + 1) % n
                } else {
                    (p.selected + n - 1) % n
                };
                self.palette = Some(Palette { selected: i });
                self.palette_scroll.scroll_to_item(i);
                cx.notify();
            }
            "enter" => {
                let dir = self.matches().get(p.selected).map(|(_, c)| c.dir.clone());
                if let Some(dir) = dir {
                    self.close_palette(window, cx);
                    crate::open_editor(dir, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn palette_row(
        &self,
        pos: usize,
        idx: usize,
        cap: &Capture,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let thumb = thumb_path(&cap.dir);
        let has_thumb = thumb.exists();
        let dir = cap.dir.clone();
        let kind = match cap.kind {
            SourceKind::Screenshot => "image",
            SourceKind::Recording => "video",
        };
        h_flex()
            .id(("pal-row", idx))
            .relative()
            // The list is a height-capped flex column: without this, rows shrink to fit it.
            .flex_none()
            .h(px(60.))
            .pl(px(10.))
            .pr(px(8.))
            .gap(px(14.))
            .items_center()
            .rounded(px(10.))
            .cursor_pointer()
            .when(selected, |d| d.bg(ca(0xffffff0a)))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.palette.is_some_and(|p| p.selected != pos) {
                    this.palette = Some(Palette { selected: pos });
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(58.))
                    .h(px(38.))
                    .rounded(px(7.))
                    .overflow_hidden()
                    .bg(c(0x27272a))
                    .border_1()
                    .border_color(ca(0xffffff12))
                    .when(has_thumb, |d| {
                        d.child(
                            img(thumb)
                                .size_full()
                                .rounded(px(6.))
                                .object_fit(ObjectFit::Cover),
                        )
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(px(T_LABEL))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(TEXT))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(cap.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(T_BODY))
                            .line_height(px(14.))
                            .text_color(c(FAINT))
                            .child(store::relative_age(cap.created)),
                    ),
            )
            .child(icon(kind, 14.0, FAINT))
            .child(
                div()
                    .id(("pal-more", idx))
                    .size(px(26.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(veil(7., Hover::Raise))
                    .child(icon("ellipsis", 14.0, MUTED))
                    .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_palette(window, cx);
                        this.menu_for = Some(idx);
                        this.menu_pos = e.position();
                    })),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_palette(window, cx);
                crate::open_editor(dir.clone(), cx);
            }))
            .into_any_element()
    }

    /// The ⌘K palette: a search field over a list of matching captures.
    fn palette(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette?;
        let matches = self.matches();
        let selected = p.selected.min(matches.len().saturating_sub(1));
        let list: AnyElement = if matches.is_empty() {
            div()
                .py(px(28.))
                .flex()
                .justify_center()
                .text_size(px(T_LABEL))
                .text_color(c(MUTED))
                .child(if self.captures.is_empty() {
                    "No captures yet.".to_string()
                } else {
                    "No captures match your search.".to_string()
                })
                .into_any_element()
        } else {
            v_flex()
                .id("pal-list")
                .max_h(px(420.))
                .overflow_y_scroll()
                .track_scroll(&self.palette_scroll)
                .p(px(8.))
                .gap(px(4.))
                .children(
                    matches
                        .iter()
                        .enumerate()
                        .map(|(pos, (i, cap))| self.palette_row(pos, *i, cap, pos == selected, cx)),
                )
                .into_any_element()
        };
        Some(
            div()
                .id("pal-scrim")
                .occlude()
                .absolute()
                .size_full()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(72.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
                )
                .capture_key_down(
                    cx.listener(|this, e, window, cx| this.palette_key(e, window, cx)),
                )
                .child(motion::pop_in(
                    "pal-in",
                    v_flex()
                        .id("pal")
                        .w(px(540.))
                        .max_w(relative(0.8))
                        .h_auto()
                        .rounded(px(14.))
                        .overflow_hidden()
                        .floating(0x1c1c1e)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            h_flex()
                                .h(px(50.))
                                .px(px(18.))
                                .gap(px(10.))
                                .items_center()
                                .child(icon("search", 16.0, FAINT))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(T_LABEL))
                                        .child(Input::new(&self.search).appearance(false)),
                                ),
                        )
                        .child(div().h(px(1.)).bg(ca(0xffffff0d)))
                        .child(list),
                ))
                .into_any_element(),
        )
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
        let label_el = div()
            .text_size(px(T_LABEL))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(TEXT))
            .child(motion::morph_text(
                &self.sort_text,
                SharedString::from(format!("{id}-label")),
                label,
            ));
        h_flex()
            .id(id)
            .h(px(40.))
            .px_4()
            .gap_2()
            .items_center()
            .rounded(px(12.))
            .cursor_pointer()
            .raised_on(0x27272a)
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(11., Hover::Ink).selected(on, 0x3f3f46))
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
                    .child(veil(11., Hover::Ring(ca(0xffffff33), 1.)))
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
                                    .child(veil(8., Hover::Raise))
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
                                    .child(veil(8., Hover::Raise))
                                    .child(icon("ellipsis", 14.0, MUTED))
                                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                        this.menu_for = if this.menu_for == Some(idx) {
                                            None
                                        } else {
                                            Some(idx)
                                        };
                                        this.menu_pos = e.position();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Popover for the card "…" menu. Anchored at the click so it doesn't push the grid.
    fn card_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let idx = self.menu_for?;
        let cap = self.captures.get(idx)?;
        let dir_a = cap.dir.clone();
        let x = f32::from(self.menu_pos.x);
        let y = f32::from(self.menu_pos.y);
        Some(
            motion::pop_in(
                ("card-menu-in", idx),
                v_flex()
                    .id(("card-menu", idx))
                    .occlude()
                    .absolute()
                    .left(px((x - 176.0).max(8.0)))
                    .top(px(y + 6.0))
                    .w(px(188.))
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
                            .child(veil(6., Hover::Raise))
                            .child("Reveal in Finder")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                            .child(veil(6., Hover::Raise))
                            .child("Delete")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_delete = Some(idx);
                                this.menu_for = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),
        )
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = self.page;
        let nav = |id: &'static str,
                   ic: &'static str,
                   label: &'static str,
                   count: Option<usize>,
                   target: Page,
                   color: u32| {
            let on = page == target;
            h_flex()
                .id(id)
                .h(px(46.))
                .px_3()
                .gap_3()
                .items_center()
                .justify_between()
                .rounded(px(12.))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = target;
                    this.menu_for = None;
                    this.confirm_delete = None;
                    cx.notify();
                }))
                .child(veil(12., Hover::Raise).selected(on, STACK))
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(icon(ic, 20.0, if on { color } else { MUTED }))
                        .child(
                            div()
                                .text_size(px(T_TITLE))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(c(if on { TEXT } else { MUTED }))
                                .child(label),
                        ),
                )
                .children(count.map(|count| {
                    div()
                        .text_size(px(T_LABEL))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(MUTED))
                        .child(format!("{count}"))
                }))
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
                    .child("Cue"),
            )
            .child(nav(
                "nav-all",
                "images",
                "All captures",
                Some(self.captures.len()),
                Page::Captures,
                ACCENT,
            ))
            .child(nav(
                "nav-agents",
                "agents",
                "Agents",
                None,
                Page::Agents,
                ACCENT,
            ))
            .child(div().flex_1())
            .child(
                h_flex()
                    .id("open-settings")
                    .h(px(42.))
                    .px_3()
                    .gap_3()
                    .items_center()
                    .rounded(px(10.))
                    .cursor_pointer()
                    .child(veil(10., Hover::Raise))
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

    /// Copy `text`, then show "Copied" on button `what` for a moment.
    fn copy(&mut self, what: Copied, text: &str, cx: &mut Context<Self>) {
        if let Err(e) = crate::clipboard::copy_string(text) {
            eprintln!("copy failed: {e}");
            super::toast::error(
                "Couldn't copy that. Select the text and copy it by hand.",
                cx,
            );
            return;
        }
        self.copy_gen += 1;
        let stamp = self.copy_gen;
        self.copied = Some(what);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1600))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copy_gen == stamp {
                    this.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn agents(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (url, live) = match crate::mcp::url() {
            Some(url) => (url, true),
            None => (
                format!("http://127.0.0.1:{}/mcp", crate::mcp::DEFAULT_PORT),
                false,
            ),
        };
        let configs = crate::mcp::clients::configs();
        let n = configs.len();
        let open = self.agent;
        let url_done = self.copied == Some(Copied::Url);

        // Same shape as the Captures page's search bar and Capture button.
        let bar = h_flex()
            .gap_4()
            .items_center()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h(px(46.))
                    .px_4()
                    .gap_3()
                    .items_center()
                    .rounded(px(14.))
                    .sunken()
                    .child(div().size(px(7.)).flex_none().rounded_full().bg(c(if live {
                        GREEN
                    } else {
                        ORANGE
                    })))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(MONO)
                            .text_size(px(T_LABEL))
                            .text_color(c(TEXT))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(url.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(T_LABEL))
                            .text_color(c(FAINT))
                            .child(if live { "Running" } else { "Not running" }),
                    ),
            )
            .child(
                h_flex()
                    .id("copy-url")
                    .h(px(46.))
                    .px_5()
                    .gap_2()
                    .items_center()
                    .rounded(px(12.))
                    .raised()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(veil(12., Hover::Ink))
                    .child(copy_icon("url", url_done, 16.0))
                    .child(
                        div()
                            .text_size(px(T_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(TEXT))
                            .child(motion::morph_text(
                                &self.copy_url_text,
                                "copy-url-label",
                                if url_done { "Copied" } else { "Copy URL" },
                            )),
                    )
                    .on_click({
                        let url = url.clone();
                        cx.listener(move |this, _, _, cx| this.copy(Copied::Url, &url, cx))
                    }),
            );

        let rows = configs.iter().enumerate().map(|(i, a)| {
            let on = open == Some(i);
            let head = h_flex()
                .id(("agent", i))
                .h(px(56.))
                .px(px(10.))
                .gap_3()
                .items_center()
                .rounded(px(10.))
                .cursor_pointer()
                .child(veil(10., Hover::Raise))
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.agent = if this.agent == Some(i) { None } else { Some(i) };
                    cx.notify();
                }))
                .child(agent_logo(a.icon))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(T_LABEL))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(TEXT))
                        .child(a.name),
                )
                .child(
                    div()
                        .text_size(px(T_SMALL))
                        .text_color(c(FAINT))
                        .child(a.via),
                )
                .child(icon(
                    if on { "chevron-down" } else { "chevron-right" },
                    14.0,
                    FAINT,
                ));
            let body = on.then(|| {
                let snippet = (a.render)(&url);
                let snippet_done = self.copied == Some(Copied::Snippet(i));
                v_flex()
                    .px(px(10.))
                    .pb(px(14.))
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(T_BODY))
                            .text_color(c(MUTED))
                            .child(a.place),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_start()
                            .gap_3()
                            .pl_4()
                            .pr(px(6.))
                            .py(px(6.))
                            .rounded(px(10.))
                            .sunken()
                            .child(v_flex().flex_1().min_w_0().py(px(6.)).gap(px(3.)).children(
                                snippet.lines().map(|line| {
                                    div()
                                        .font_family(MONO)
                                        .text_size(px(T_BODY))
                                        .text_color(c(TEXT))
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(if line.is_empty() {
                                            " ".to_string()
                                        } else {
                                            line.to_string()
                                        })
                                }),
                            ))
                            .child(
                                h_flex()
                                    .id(("copy-snippet", i))
                                    .flex_none()
                                    .h(px(28.))
                                    .px(px(10.))
                                    .gap(px(6.))
                                    .items_center()
                                    .rounded(px(7.))
                                    .raised()
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                    .child(veil(7., Hover::Ink))
                                    .child(copy_icon(("snippet", i), snippet_done, 13.0))
                                    .child(
                                        div()
                                            .text_size(px(T_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(c(TEXT))
                                            .child(motion::morph_text(
                                                &self.copy_snippet_text,
                                                ("copy-snippet-label", i),
                                                if snippet_done { "Copied" } else { "Copy" },
                                            )),
                                    )
                                    .on_click({
                                        let snippet = snippet.clone();
                                        cx.listener(move |this, _, _, cx| {
                                            this.copy(Copied::Snippet(i), &snippet, cx)
                                        })
                                    }),
                            ),
                    )
            });
            v_flex()
                .when(i + 1 < n, |d| d.border_b_1().border_color(ca(HAIRLINE)))
                .py(px(4.))
                .child(head)
                .children(body)
        });

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .pt(px(18.))
            .pl(px(20.))
            .pr(px(28.))
            .gap(px(22.))
            .child(bar)
            .child(
                div()
                    .id("agents")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_6()
                    .child(
                        v_flex()
                            .max_w(px(760.))
                            .gap_3()
                            .child(
                                v_flex()
                                    .px_1()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(T_LABEL))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(c(TEXT))
                                            .child("Connect an agent"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(T_SMALL))
                                            .text_color(c(FAINT))
                                            .child("Agents edit your captures through Cue's local server. No token needed."),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(14.))
                                    .floating(0x1f1f22)
                                    .children(rows),
                            ),
                    ),
            )
    }
}

/// The copy glyph, swapped for a check while its button reads "Copied". Keyed by state so
/// each swap fades in.
fn copy_icon(key: impl Into<ElementId>, done: bool, size: f32) -> impl IntoElement {
    let key: ElementId = key.into();
    motion::swap_in(
        (SharedString::from(format!("copy-ic-{key}-{done}")), 0usize),
        icon(if done { "check" } else { "copy" }, size, TEXT),
    )
}

/// An agent's logo, monochrome on a raised tile like the rest of the controls.
fn agent_logo(path: &'static str) -> impl IntoElement {
    div()
        .size(px(32.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(9.))
        .raised()
        .child(svg().path(path).size(px(17.)).text_color(c(TEXT)))
}

impl Render for Library {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible();
        let rows: Vec<Vec<(usize, &Capture)>> = visible.chunks(2).map(|c| c.to_vec()).collect();
        let delete_name = self
            .confirm_delete
            .and_then(|i| self.captures.get(i))
            .map(|c| c.name.clone());
        let grid = v_flex()
            .gap_5()
            .children(rows.into_iter().enumerate().map(|(ri, row)| {
                let n = row.len();
                let mut r = h_flex()
                    .gap_5()
                    .items_start()
                    .children(row.into_iter().map(|(i, c)| self.card(i, c, cx)));
                if n == 1 {
                    r = r.child(div().flex_1());
                }
                motion::stagger_in(("row-in", ri), ri, r)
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
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if !e.keystroke.modifiers.platform {
                    return;
                }
                match e.keystroke.key.as_str() {
                    "n" => super::capture_bar::open_capture_bar(cx),
                    "k" if this.palette.is_some() => this.close_palette(window, cx),
                    "k" => this.open_palette(window, cx),
                    _ => {}
                }
            }))
            .child(self.sidebar(cx))
            .child(if self.page == Page::Agents {
                self.agents(cx).into_any_element()
            } else {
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
                                    .id("search")
                                    .flex_1()
                                    .h(px(46.))
                                    .px_4()
                                    .gap_3()
                                    .items_center()
                                    .rounded(px(14.))
                                    .sunken()
                                    .cursor_text()
                                    .child(icon("search", 18.0, MUTED))
                                    .child(div().flex_1().text_size(px(T_LABEL)).text_color(c(FAINT)).child("Search..."))
                                    .child(div().text_size(px(T_LABEL)).text_color(c(FAINT)).child("\u{2318} K"))
                                    .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx))),
                            )
                            .child({
                                let importing = self.upload == Uploading::Importing;
                                h_flex()
                                    .id("upload")
                                    .h(px(46.))
                                    .px_5()
                                    .gap_2()
                                    .items_center()
                                    .rounded(px(12.))
                                    .sunken()
                                    .cursor_pointer()
                                    .when(importing, |d| d.opacity(0.6).cursor_default())
                                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                    .child(veil(12., Hover::Ink))
                                    .child(icon("upload", 18.0, MUTED))
                                    .child(div().text_size(px(T_TITLE)).font_weight(FontWeight::SEMIBOLD).text_color(c(TEXT)).child(if importing { "Importing…" } else { "Upload" }))
                                    .tooltip(|window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new("Edit a screenshot or recording made elsewhere").build(window, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| this.upload(cx)))
                            })
                            .child(
                                h_flex()
                                    .id("capture")
                                    .h(px(46.))
                                    .px_5()
                                    .gap_2()
                                    .items_center()
                                    .rounded(px(12.))
                                    .raised()
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                    .child(veil(12., Hover::Ink))
                                    .child(icon("scan", 18.0, TEXT))
                                    .child(div().text_size(px(T_TITLE)).font_weight(FontWeight::SEMIBOLD).text_color(c(TEXT)).child("Capture"))
                                    .on_click(cx.listener(|_, _, _, cx| super::capture_bar::open_capture_bar(cx))),
                            ),
                    )
                    .child(
                        h_flex().gap_3().child(self.pill(
                            "f-recent",
                            if self.filter == Filter::Oldest {
                                "arrow-up"
                            } else {
                                "chevron-down"
                            },
                            if self.filter == Filter::Oldest {
                                "Oldest"
                            } else {
                                "Recent"
                            },
                            Filter::Recent,
                            cx,
                        )),
                    )
                    .child(
                        div().id("grid").flex_1().min_h_0().overflow_y_scroll().pb_6().child(if empty {
                            div().pt_16().flex().justify_center().text_size(px(T_LABEL)).text_color(c(MUTED)).child("No captures yet. Press Capture to take a screenshot or record your screen, or Upload to edit one you already have.").into_any_element()
                        } else {
                            grid.into_any_element()
                        }),
                    )
            .into_any_element()
            })
            .children(self.card_menu(cx))
            .children(self.palette(cx))
            .children(delete_name.map(|name| {
                motion::dialog_in("del-scrim", div().absolute().size_full().flex().items_center().justify_center().bg(ca(0x000000a0)).child(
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
                                .child(div().id("del-cancel").h(px(32.)).px_5().rounded(px(9.)).flex().items_center().raised().text_size(px(T_BODY)).cursor_pointer().on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap()).child(veil(9., Hover::Ink)).child("Cancel").on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_delete = None;
                                    cx.notify();
                                })))
                                .child(div().id("del-ok").h(px(32.)).px_5().rounded(px(9.)).flex().items_center().raised_on(DANGER).text_color(c(0xffffff)).text_size(px(T_BODY)).cursor_pointer().on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap()).child(veil(9., Hover::Wash(raw(0xffffff)))).child("Delete capture").on_click(cx.listener(|this, _, _, cx| {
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
                ))
            }))
    }
}

#[allow(dead_code)]
fn _kind(_: SourceKind) {}
