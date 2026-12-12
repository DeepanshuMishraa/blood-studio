//! Library window: a contact sheet of captures under a page switch, with a floating command dock.

use super::*;
use crate::app::AppState;
use crate::export;
use crate::project::SourceKind;
use crate::store::{self, Capture};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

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
    grid: ListState,
    scan: Option<Task<()>>,
    visible_thumbs: HashSet<usize>,
    checked_thumbs: HashSet<usize>,
    thumb_check: Option<Task<()>>,
    search: Entity<InputState>,
    query: String,
    /// The ⌘K search palette, when open.
    palette: Option<Palette>,
    palette_scroll: UniformListScrollHandle,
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

/// Thumbnails being drawn, so the library and editors don't draw the same one twice.
static DRAWING: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
/// Captures whose thumbnail failed to draw, with the edit time it failed at. They are retried
/// only after the next edit, not on every poll.
static FAILED: LazyLock<Mutex<HashMap<PathBuf, SystemTime>>> = LazyLock::new(Mutex::default);

fn modified(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Whether a capture's thumbnail is missing or older than its last edit.
fn thumb_stale(dir: &std::path::Path) -> bool {
    let edited = modified(&store::project_path(dir));
    if edited.is_some()
        && FAILED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(dir)
            .copied()
            == edited
    {
        return false;
    }
    match (modified(&thumb_path(dir)), edited) {
        (None, _) => true,
        (Some(thumb), Some(edited)) => edited > thumb,
        (Some(_), None) => false,
    }
}

/// Redraws the missing or out-of-date thumbnails among `dirs` off the main thread, then evicts
/// the old images from the image cache so every window shows what the editor last saved.
pub fn refresh_thumbs(dirs: impl IntoIterator<Item = PathBuf>, cx: &mut App) {
    let todo: Vec<_> = dirs.into_iter().collect();
    if todo.is_empty() {
        return;
    }
    let renderer = cx.global::<AppState>().renderer.clone();
    cx.spawn(async move |cx| {
        let todo = cx
            .background_spawn(async move {
                let mut drawing = DRAWING.lock().unwrap_or_else(|e| e.into_inner());
                todo.into_iter()
                    .filter(|d| !drawing.contains(d) && thumb_stale(d) && drawing.insert(d.clone()))
                    .collect::<Vec<_>>()
            })
            .await;
        // Publish the first screen without waiting on the entire library.
        for batch in todo.chunks(6) {
            let renderer = renderer.clone();
            let batch = batch.to_vec();
            let drawn = cx
                .background_spawn(async move {
                    let mut drawn = Vec::new();
                    for dir in batch {
                        let edited = modified(&store::project_path(&dir));
                        let ok = store::load(&dir).is_ok_and(|mut p| {
                            p.appearance.aspect = crate::project::AspectRatio { w: 640, h: 400 };
                            export::render_still(&renderer, &dir, &p, (640, 400))
                                .is_ok_and(|pm| pm.save_png(thumb_path(&dir)).is_ok())
                        });
                        // Date the thumbnail by the edit it shows, so edits saved while it was
                        // drawing still make it stale.
                        if let (true, Some(at)) = (ok, edited) {
                            let _ = std::fs::File::options()
                                .write(true)
                                .open(thumb_path(&dir))
                                .and_then(|f| f.set_modified(at));
                        }
                        let mut failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
                        failed.remove(&dir);
                        match (ok, edited) {
                            (true, _) => drawn.push(dir.clone()),
                            (false, Some(at)) => {
                                failed.insert(dir.clone(), at);
                            }
                            (false, None) => {}
                        }
                        drop(failed);
                        DRAWING
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&dir);
                    }
                    drawn
                })
                .await;
            if drawn.is_empty() {
                continue;
            }
            cx.update(|cx| {
                for dir in drawn {
                    ImageSource::from(thumb_path(&dir)).remove_asset(cx);
                }
                cx.refresh_windows();
            });
        }
    })
    .detach();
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
                this.palette_scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        });
        let mut lib = Library {
            upload: Uploading::Idle,
            captures: vec![],
            grid: ListState::new(0, ListAlignment::Top, px(100.)),
            scan: None,
            visible_thumbs: HashSet::new(),
            checked_thumbs: HashSet::new(),
            thumb_check: None,
            search,
            query: String::new(),
            palette: None,
            palette_scroll: UniformListScrollHandle::new(),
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

    // The grid and search palette both report the cards they actually draw.
    // Gather one batch after layout so a fast scroll can skip intermediate rows.
    fn show_thumb(&mut self, i: usize, cx: &mut Context<Self>) {
        self.visible_thumbs.insert(i);
        if self.thumb_check.is_some() || self.checked_thumbs.contains(&i) {
            return;
        }
        self.thumb_check = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let _ = this.update(cx, |lib, cx| {
                lib.check_thumbs(cx);
                lib.thumb_check = None;
            });
        }));
    }

    fn check_thumbs(&mut self, cx: &mut Context<Self>) {
        let dirs = self
            .visible_thumbs
            .difference(&self.checked_thumbs)
            .filter_map(|&i| self.captures.get(i).map(|c| c.dir.clone()));
        refresh_thumbs(dirs, cx);
        self.checked_thumbs.clone_from(&self.visible_thumbs);
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        // Restarting after a deletion cancels the previous scan's UI update.
        self.scan = Some(cx.spawn(async move |this, cx| {
            loop {
                let fresh = cx.background_spawn(async { store::list() }).await;
                let updated = this.update(cx, |lib, cx| {
                    lib.checked_thumbs.clear();
                    if fresh != lib.captures {
                        // A new capture can shift every index while a menu is open.
                        let remap = |i| {
                            lib.captures.get(i).and_then(|old: &Capture| {
                                fresh.iter().position(|c| c.dir == old.dir)
                            })
                        };
                        lib.confirm_delete = lib.confirm_delete.and_then(remap);
                        lib.menu_for = lib.menu_for.and_then(remap);
                        lib.captures = fresh;
                        lib.visible_thumbs.clear();
                        cx.notify();
                    } else {
                        // Edits to the appearance needn't change the card metadata.
                        lib.check_thumbs(cx);
                    }
                });
                if updated.is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(1200))
                    .await;
            }
        }));
    }

    /// Palette results: captures whose name contains the query, newest first.
    fn matches(&self) -> Vec<usize> {
        self.captures
            .iter()
            .enumerate()
            .filter(|(_, c)| self.query.is_empty() || c.name.to_lowercase().contains(&self.query))
            .map(|(i, _)| i)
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
        self.palette_scroll.scroll_to_item(0, ScrollStrategy::Top);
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
        let matches = self.matches();
        let n = matches.len();
        match e.keystroke.key.as_str() {
            "escape" => self.close_palette(window, cx),
            "down" | "up" if n > 0 => {
                let i = if e.keystroke.key == "down" {
                    (p.selected + 1) % n
                } else {
                    (p.selected + n - 1) % n
                };
                self.palette = Some(Palette { selected: i });
                self.palette_scroll
                    .scroll_to_item(i, ScrollStrategy::Nearest);
                cx.notify();
            }
            "enter" => {
                let dir = matches
                    .get(p.selected)
                    .map(|&i| self.captures[i].dir.clone());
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
            .when(selected, |d| d.raised())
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
                    .rounded(px(9.))
                    .overflow_hidden()
                    .bg(c(STACK))
                    .border_1()
                    .border_color(ca(0xffffff12))
                    .when(has_thumb, |d| {
                        d.child(
                            img(thumb)
                                .size_full()
                                .rounded(px(R_CONTROL))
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
                    .rounded(px(9.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(veil(9., Hover::Raise))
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
            let count = matches.len();
            uniform_list(
                "pal-list",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|pos| {
                            let idx = matches[pos];
                            this.show_thumb(idx, cx);
                            let cap = this.captures.get(idx)?;
                            Some(div().pb(px(4.)).child(this.palette_row(
                                pos,
                                idx,
                                cap,
                                pos == selected,
                                cx,
                            )))
                        })
                        .collect()
                }),
            )
            .w_full()
            .h(px((count as f32 * 64. + 12.).min(420.)))
            .track_scroll(&self.palette_scroll)
            .p(px(8.))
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
                        .rounded(px(R_SHEET))
                        .overflow_hidden()
                        .floating(PANEL)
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
            .text_size(px(T_BODY))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(if on { TEXT } else { MUTED }))
            .child(motion::morph_text(
                &self.sort_text,
                SharedString::from(format!("{id}-label")),
                label,
            ));
        h_flex()
            .id(id)
            .h(px(30.))
            .px(px(12.))
            .gap(px(6.))
            .items_center()
            .rounded(px(R_CONTROL))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| {
                haptic::play(haptic::Haptic::Tick)
            })
            .child(veil(R_CONTROL, Hover::Ink))
            .child(icon("arrow-down-up", 13.0, FAINT))
            .child(label_el)
            .when(recent, |d| d.child(icon(icon_name, 12.0, FAINT)))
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

    /// A capture in the grid: the picture on its own, rounded and hairlined like a photo in
    /// Photos, with its name and age set underneath. Hover rings the picture and shows "…".
    fn card(&self, idx: usize, cap: &Capture, cx: &mut Context<Self>) -> AnyElement {
        const R: f32 = 10.;
        let thumb = thumb_path(&cap.dir);
        let has_thumb = thumb.exists();
        let dir_open = cap.dir.clone();
        let menu_open = self.menu_for == Some(idx);
        let meta = match cap.duration {
            Some(d) => format!(
                "{}  ·  {}",
                store::relative_age(cap.created),
                store::format_duration(d)
            ),
            None => store::relative_age(cap.created),
        };
        v_flex()
            .id(("card", idx))
            .flex_1()
            .min_w_0()
            .gap(px(8.))
            .cursor_pointer()
            .group("card")
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(LIB_THUMB_H))
                    .child(
                        div()
                            .id(("thumb", idx))
                            .relative()
                            .size_full()
                            .rounded(px(R))
                            .overflow_hidden()
                            .bg(c(PANEL))
                            .shadow(style::rest())
                            .when(has_thumb, |d| {
                                d.child(
                                    img(thumb)
                                        .absolute()
                                        .size_full()
                                        .rounded(px(R))
                                        .object_fit(ObjectFit::Cover),
                                )
                            })
                            .when(!has_thumb, |d| {
                                // Still preparing: a slow breathing fill, so the slot reads as busy.
                                d.child(
                                    div()
                                        .absolute()
                                        .size_full()
                                        .bg(ca(0xffffff08))
                                        .with_animation(
                                            ("thumb-wait", idx),
                                            Animation::new(std::time::Duration::from_millis(1400))
                                                .repeat()
                                                .with_easing(ease_in_out),
                                            |d, t| {
                                                d.opacity(0.4 + 0.6 * (1. - (2. * t - 1.).abs()))
                                            },
                                        ),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon(
                                            if cap.duration.is_some() {
                                                "video"
                                            } else {
                                                "image"
                                            },
                                            20.0,
                                            FAINT,
                                        )),
                                )
                            })
                            // Recordings show their length in the corner, the way Photos marks a video.
                            .children(cap.duration.map(|d| {
                                div()
                                    .absolute()
                                    .right(px(8.))
                                    .bottom(px(8.))
                                    .h(px(20.))
                                    .px(px(6.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .bg(raw(0x000000).opacity(0.55))
                                    .font_family(MONO)
                                    .text_size(px(T_MICRO))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(raw(0xffffff))
                                    .child(store::format_duration(d))
                            }))
                            .child(
                                div()
                                    .id(("more", idx))
                                    .absolute()
                                    .top(px(8.))
                                    .right(px(8.))
                                    .size(px(26.))
                                    .rounded(px(7.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(raw(0x000000).opacity(0.5))
                                    .hover(|s| s.bg(raw(0x000000).opacity(0.72)))
                                    .when(!menu_open, |d| {
                                        d.opacity(0.).group_hover("card", |s| s.opacity(1.))
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        haptic::tap();
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        svg()
                                            .path("icons/ellipsis.svg")
                                            .size(px(14.))
                                            .text_color(raw(0xffffff)),
                                    )
                                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        this.menu_for = if this.menu_for == Some(idx) {
                                            None
                                        } else {
                                            Some(idx)
                                        };
                                        this.menu_pos = e.position();
                                        cx.notify();
                                    })),
                            ),
                    )
                    // Hover: a ring set 3pt off the picture, like a focus ring, fading in. It
                    // sits outside the clipped thumbnail so the whole ring shows.
                    .child(
                        div()
                            .absolute()
                            .top(px(-3.))
                            .left(px(-3.))
                            .right(px(-3.))
                            .bottom(px(-3.))
                            .child(veil(R + 3., Hover::Ring(c(MUTED), 1.5))),
                    ),
            )
            .child(
                v_flex()
                    .px(px(2.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(T_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(TEXT))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(cap.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(T_SMALL))
                            .text_color(c(FAINT))
                            .child(meta),
                    ),
            )
            .on_click(cx.listener(move |_, _, _, cx| crate::open_editor(dir_open.clone(), cx)))
            .into_any_element()
    }

    /// The toolbar, as a Mac app has one: the page switch beside the traffic lights, then
    /// search, sort and settings, and Capture as the one tinted button at the end.
    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const SEG_W: f32 = 80.;
        let page = self.page;
        let tab = |id: &'static str, label: &'static str, target: Page| {
            let on = page == target;
            div()
                .id(id)
                .w(px(SEG_W))
                .h(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(R_CONTROL))
                .cursor_pointer()
                .text_size(px(T_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(if on { TEXT } else { MUTED }))
                .when(!on, |d| d.hover(|s| s.text_color(c(TEXT))))
                .on_mouse_down(MouseButton::Left, |_, _, _| {
                    haptic::play(haptic::Haptic::Tick)
                })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = target;
                    this.menu_for = None;
                    this.confirm_delete = None;
                    cx.notify();
                }))
        };
        // Two words on the toolbar; the current one sits on a flat tint that slides across.
        let switch = h_flex()
            .relative()
            .gap(px(2.))
            .child(segment_pill(usize::from(page == Page::Agents), 2, 0., 2., R_CONTROL).tint())
            .child(tab("page-captures", "Captures", Page::Captures))
            .child(tab("page-agents", "Agents", Page::Agents));
        let importing = self.upload == Uploading::Importing;
        let tool = |id: &'static str| {
            h_flex()
                .id(id)
                .h(px(28.))
                .px(px(9.))
                .gap(px(6.))
                .items_center()
                .rounded(px(R_CONTROL))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                .child(veil(R_CONTROL, Hover::Ink))
        };
        let search = h_flex()
            .id("search")
            .w(px(200.))
            .h(px(28.))
            .pl(px(9.))
            .pr(px(4.))
            .gap(px(6.))
            .items_center()
            .rounded(px(R_CONTROL))
            .sunken()
            .cursor_text()
            .child(icon("search", 13.0, FAINT))
            .child(
                div()
                    .flex_1()
                    .text_size(px(T_BODY))
                    .text_color(c(FAINT))
                    .child("Search"),
            )
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(T_MICRO))
                    .text_color(c(FAINT))
                    .child("⌘K"),
            )
            .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx)));
        let capture = h_flex()
            .id("capture")
            .h(px(28.))
            .pl(px(10.))
            .pr(px(12.))
            .gap(px(7.))
            .items_center()
            .rounded(px(R_CONTROL))
            .bg(c(SIGNAL))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(R_CONTROL, Hover::Wash(raw(0xffffff))))
            .child(div().size(px(7.)).rounded_full().bg(c(ON_ACCENT)))
            .child(
                div()
                    .text_size(px(T_BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(ON_ACCENT))
                    .child("Capture"),
            )
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("New capture   ⌘N").build(window, cx)
            })
            .on_click(cx.listener(|_, _, _, cx| super::capture_bar::open_capture_bar(cx)));
        h_flex()
            .h(px(52.))
            .w_full()
            .flex_none()
            .pl(px(84.))
            .pr(px(14.))
            .gap(px(8.))
            .items_center()
            .child(switch)
            .child(div().flex_1())
            .when(page == Page::Captures, |d| {
                d.child(search)
                    .child(self.pill(
                        "f-recent",
                        if self.filter == Filter::Oldest {
                            "arrow-up"
                        } else {
                            "chevron-down"
                        },
                        if self.filter == Filter::Oldest {
                            "Oldest"
                        } else {
                            "Newest"
                        },
                        Filter::Recent,
                        cx,
                    ))
                    .child(
                        tool("upload")
                            .when(importing, |d| d.opacity(0.5).cursor_default())
                            .child(icon("upload", 14.0, MUTED))
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "Import a screenshot or recording",
                                )
                                .build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.upload(cx))),
                    )
            })
            .child(
                tool("open-settings")
                    .child(icon("settings", 15.0, MUTED))
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Settings   ⌘,")
                            .build(window, cx)
                    })
                    .on_click(|_, _, cx| super::settings::open_settings(cx)),
            )
            .child(capture)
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
                    .floating(0x181818)
                    .child(
                        div()
                            .id(("reveal", idx))
                            .h(px(30.))
                            .px_3()
                            .flex()
                            .items_center()
                            .rounded(px(R_CONTROL))
                            .text_size(px(T_BODY))
                            .cursor_pointer()
                            .child(veil(R_CONTROL, Hover::Raise))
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
                            .rounded(px(R_CONTROL))
                            .text_size(px(T_BODY))
                            .text_color(c(DANGER))
                            .cursor_pointer()
                            .child(veil(R_CONTROL, Hover::Raise))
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
                    .rounded(px(R_PLATE))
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
                    .rounded(px(R_PLATE - 2.))
                    .raised()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(veil(R_PLATE - 2., Hover::Ink))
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
                                    .rounded(px(9.))
                                    .raised()
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                    .child(veil(9., Hover::Ink))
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

        // One centred column: a page you read, not a pane in a split view.
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .pt(px(8.))
            .px(px(28.))
            .gap(px(22.))
            .items_center()
            .child(div().w_full().max_w(px(760.)).child(bar))
            .child(
                div()
                    .id("agents")
                    .w_full()
                    .max_w(px(760.))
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
                                    .rounded(px(R_PLATE))
                                    .grouped()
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

impl Library {
    fn delete_dialog(&self, name: String, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(34.))
                .px_4()
                .rounded(px(R_CONTROL))
                .flex()
                .items_center()
                .text_size(px(T_BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .child(label)
        };
        motion::dialog_in(
            "del-scrim",
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(ca(0x0000008c))
                .child(
                    v_flex()
                        .relative()
                        .w(px(360.))
                        .p(px(22.))
                        .gap(px(10.))
                        .items_center()
                        .rounded(px(R_SHEET))
                        .floating(PANEL)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .h(px(110.))
                                .rounded_t(px(R_SHEET))
                                .bg(linear_gradient(
                                    180.,
                                    linear_color_stop(c(DANGER).opacity(0.22), 0.),
                                    linear_color_stop(c(DANGER).opacity(0.0), 1.),
                                )),
                        )
                        .child(
                            div()
                                .size(px(40.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .raised_on(DANGER)
                                .child(icon("trash", 17.0, 0xffffff)),
                        )
                        .child(
                            div()
                                .pt(px(4.))
                                .text_size(px(T_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_center()
                                .child(format!("Delete \"{name}\"?")),
                        )
                        .child(
                            div()
                                .text_size(px(T_BODY))
                                .text_color(c(MUTED))
                                .text_center()
                                .child("The capture and its edits leave your library for good."),
                        )
                        .child(
                            h_flex()
                                .pt(px(10.))
                                .w_full()
                                .gap_2()
                                .child(
                                    button("del-cancel", "Keep it")
                                        .flex_1()
                                        .justify_center()
                                        .raised()
                                        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                        .child(veil(R_CONTROL, Hover::Ink))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_delete = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    button("del-ok", "Delete")
                                        .flex_1()
                                        .justify_center()
                                        .raised_on(DANGER)
                                        .text_color(c(0xffffff))
                                        .on_mouse_down(MouseButton::Left, |_, _, _| {
                                            haptic::play(haptic::Haptic::Edge)
                                        })
                                        .child(veil(R_CONTROL, Hover::Wash(raw(0xffffff))))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(i) = this.confirm_delete.take() {
                                                if let Some(c) = this.captures.get(i)
                                                    && let Err(e) = store::delete(&c.dir)
                                                {
                                                    eprintln!("delete of {} failed: {e}", c.dir.display());
                                                    super::toast::error(
                                                        "Couldn't delete that capture. It's still in your library.",
                                                        cx,
                                                    );
                                                }
                                                this.reload(cx);
                                            }
                                            cx.notify();
                                        })),
                                ),
                        ),
                ),
        )
    }
}

#[allow(dead_code)]
fn _kind(_: SourceKind) {}

/// Height of a thumbnail in the grid; widths follow the window.
const LIB_THUMB_H: f32 = 160.0;
/// Narrowest a grid column gets before the grid drops a column.
const LIB_COL_MIN: f32 = 230.0;

impl Library {
    fn heading(&self) -> impl IntoElement + use<> {
        let shown = self.captures.len();
        let recordings = self
            .captures
            .iter()
            .filter(|c| c.duration.is_some())
            .count();
        v_flex()
            .pt(px(18.))
            .pb(px(22.))
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(26.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(TEXT))
                    .child("Captures"),
            )
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(T_SMALL))
                    .text_color(c(FAINT))
                    .child(format!(
                        "{shown} shown  ·  {} stills  ·  {recordings} recordings",
                        self.captures.len() - recordings
                    )),
            )
    }

    fn grid_row(&mut self, row: usize, cols: usize, cx: &mut Context<Self>) -> AnyElement {
        let len = self.captures.len();
        let start = row * cols;
        let end = (start + cols).min(len);
        let cards = (start..end).map(|pos| {
            let i = match self.filter {
                Filter::Recent => pos,
                Filter::Oldest => len - 1 - pos,
            };
            self.show_thumb(i, cx);
            self.card(i, &self.captures[i], cx)
        });
        let items = h_flex()
            .w_full()
            .gap(px(18.))
            .items_start()
            .children(cards)
            .children((end.saturating_sub(start)..cols).map(|_| div().flex_1()));
        // Rows created while scrolling should already be visible when they enter the viewport.
        let items = if row < 4 {
            motion::stagger_in(("row-in", row), row, items).into_any_element()
        } else {
            items.into_any_element()
        };
        v_flex()
            .w_full()
            .px(px(28.))
            .pb(px(if end == len { 32. } else { 22. }))
            .when(row == 0, |d| d.child(self.heading()))
            .child(items)
            .into_any_element()
    }
}

impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.visible_thumbs.clear();
        let width = f32::from(window.viewport_size().width);
        let cols = (((width - 40.0) / LIB_COL_MIN).floor() as usize).clamp(2, 6);
        let rows = self.captures.len().div_ceil(cols);
        let prev = self.grid.item_count();
        if prev != rows {
            // Re-measure the previous last row as its bottom inset may have changed.
            let keep = prev.min(rows).saturating_sub(1);
            self.grid.splice(keep..prev, rows - keep);
        }
        let delete_name = self
            .confirm_delete
            .and_then(|i| self.captures.get(i))
            .map(|c| c.name.clone());
        let page = if self.page == Page::Agents {
            self.agents(cx).into_any_element()
        } else if rows == 0 {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .px(px(28.))
                .pt(px(18.))
                .child(empty_state())
                .into_any_element()
        } else {
            list(
                self.grid.clone(),
                cx.processor(move |this, row, _, cx| this.grid_row(row, cols, cx)),
            )
            .flex_1()
            .min_h_0()
            .w_full()
            .into_any_element()
        };
        v_flex()
            .id("library-root")
            .font_family(SANS)
            .relative()
            .size_full()
            .bg(c(BASE))
            .text_color(c(TEXT))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if !e.keystroke.modifiers.platform {
                    return;
                }
                match e.keystroke.key.as_str() {
                    "n" => super::capture_bar::open_capture_bar(cx),
                    "," => super::settings::open_settings(cx),
                    "k" if this.palette.is_some() => this.close_palette(window, cx),
                    "k" => this.open_palette(window, cx),
                    _ => {}
                }
            }))
            .child(self.toolbar(cx))
            .child(page)
            .children(self.card_menu(cx))
            .children(self.palette(cx))
            .children(delete_name.map(|name| self.delete_dialog(name, cx)))
    }
}

/// Nothing captured yet: a short invitation, centred, with the shortcut to start.
fn empty_state() -> impl IntoElement {
    v_flex()
        .mt(px(120.))
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .relative()
                .size(px(52.))
                .mb(px(6.))
                .rounded(px(R_PLATE))
                .flex()
                .items_center()
                .justify_center()
                .grouped()
                .child(icon("aperture", 22.0, MUTED))
                // The one thing moving on an empty page: a signal dot breathing in the corner.
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .right(px(8.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(c(SIGNAL))
                        .with_animation(
                            "empty-dot",
                            Animation::new(std::time::Duration::from_millis(1800))
                                .repeat()
                                .with_easing(ease_in_out),
                            |d, t| d.opacity(0.35 + 0.65 * (1. - (2. * t - 1.).abs())),
                        ),
                ),
        )
        .child(
            div()
                .text_size(px(T_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(TEXT))
                .child("No captures yet"),
        )
        .child(
            div()
                .max_w(px(320.))
                .text_center()
                .text_size(px(T_BODY))
                .text_color(c(MUTED))
                .child("Capture a still or a recording, or import one you already have."),
        )
        .child(
            h_flex()
                .pt(px(6.))
                .gap(px(6.))
                .items_center()
                .text_size(px(T_SMALL))
                .text_color(c(FAINT))
                .child(keycap("⌘N"))
                .child("to capture"),
        )
}
