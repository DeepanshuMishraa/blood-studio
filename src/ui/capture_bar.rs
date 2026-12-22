//! Floating capture bar, countdown and recording HUD. Target pickers live in `picker`.

use super::picker::{self, PickJob, PickKind, PickPurpose};
use super::*;
use crate::app::AppState;
use crate::media::{self, DeviceInfo, Devices, RecordOptions, Recording, Target};
use crate::phone::PhoneWatch;
use crate::project::{Framing, SourceKind};
use crate::settings::{AppSettings, SoundEvent};
use crate::sound;
use crate::store;
use gpui_kit::component::{h_flex, v_flex};
use std::time::{Duration, Instant};

// One tray, like a camera's top plate: a grip to carry it on the left, and a raised plate
// holding the keys. The chosen target is a lit blue key; toggles that are on sit up as soft
// keys; the record key is the one glossy button at the end.
const BAR_BASE: u32 = 0x1c1c1c;
const BAR_POP: u32 = 0x1f1f1f;
const BAR_RULE: u32 = 0x2c2c2c;
/// A toggle that is on: a soft key a step up from the plate.
const KEY_ON: u32 = 0x3a3a3a;
const ICON_IDLE: u32 = MUTED;
const ICON_ON: u32 = TEXT;
/// Height of every key on the plate.
const KEY_H: f32 = 34.0;
/// Width of a mode word in the dial, and the gap between words.
const TAB_W: f32 = 74.0;
const TAB_GAP: f32 = 2.0;

fn mode_index(m: CaptureMode) -> usize {
    match m {
        CaptureMode::Screenshot => 0,
        CaptureMode::Video => 1,
        CaptureMode::Web => 2,
        CaptureMode::Phone => 3,
    }
}

fn mode_name(m: CaptureMode) -> &'static str {
    match m {
        CaptureMode::Screenshot => "Still",
        CaptureMode::Video => "Record",
        CaptureMode::Web => "Web",
        CaptureMode::Phone => "iPhone",
    }
}

/// The plate the keys sit on: white in light mode, a lit step up from the tray in dark.
fn plate_base() -> u32 {
    if theme::is_light() {
        0xffffff
    } else {
        0x2a2a2a
    }
}

/// A dashed rule between groups of keys.
fn dashed() -> Div {
    div()
        .w(px(0.))
        .h(px(18.))
        .mx(px(5.))
        .border_l_1()
        .border_dashed()
        .border_color(style::edge(0x2a, 0x2a))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureMode {
    Screenshot,
    Video,
    Web,
    /// The bar's iPhone tab. Its buttons start a `Screenshot` or `Video` job on the phone.
    Phone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarMenu {
    Camera,
    Mic,
    Timer,
    WebSize,
    WebConfig,
    Phone,
}

const WEB_SIZES: [(u32, u32); 3] = [(1280, 800), (1440, 900), (1920, 1080)];

pub struct CaptureBar {
    mode: CaptureMode,
    /// What the record key captures: the lit key among Area, Window and Display.
    target: PickKind,
    devices: Devices,
    devices_error: Option<String>,
    camera: Option<String>,
    mic: Option<String>,
    system_audio: bool,
    /// Log key presses for the editor's Keys panel.
    keys: bool,
    timer: u32,
    menu: Option<BarMenu>,
    busy: Option<String>,
    web_input: Entity<gpui_kit::component::input::InputState>,
    web_size: (u32, u32),
    web_scroll: bool,
    /// Morphing labels: the Timer caption and the web page size.
    timer_text: gpui_motion_kit::TextMotionState,
    size_text: gpui_motion_kit::TextMotionState,
    web_dark: bool,
    web_chat: bool,
    web_cookies: bool,
    /// Connected iPhones and iPads, kept live while the iPhone tab has been opened.
    phones: Vec<DeviceInfo>,
    /// False until the watcher has answered once, so the bar can say it is still looking.
    phones_known: bool,
    /// The device picked from the list; the first connected one when unset or unplugged.
    phone: Option<String>,
    phone_watch: Option<PhoneWatch>,
    /// The teleprompter script sheet above the bar is open.
    prompter_open: bool,
    prompter_on: bool,
    script: Entity<gpui_kit::component::input::TextareaState>,
    focus: FocusHandle,
    _web_enter: Subscription,
    _script_change: Subscription,
}

impl CaptureBar {
    pub fn new(mode: CaptureMode, window: &mut Window, cx: &mut Context<Self>) -> CaptureBar {
        let web_input = cx.new(|cx| {
            gpui_kit::component::input::InputState::new(window, cx).placeholder("Enter URL...")
        });
        // Return in the address field captures the page, like the Capture button.
        let web_enter = cx.subscribe_in(&web_input, window, |this, state, ev, window, cx| {
            if matches!(
                ev,
                gpui_kit::component::input::InputEvent::PressEnter { .. }
            ) {
                let url = state.read(cx).value().to_string();
                this.begin_web(url, window, cx);
            }
        });
        let (prompter_on, saved_script) = cx
            .try_global::<AppSettings>()
            .map(|s| (s.settings.prompter_on, s.settings.prompter_script.clone()))
            .unwrap_or_default();
        let script = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx)
                .placeholder("Paste or type what you'll say. The words light up as you speak them.")
                .default_value(saved_script)
        });
        // The script is saved as it is typed; a first script switches the teleprompter on.
        let script_change = cx.subscribe(&script, |this, state, ev, cx| {
            if !matches!(ev, gpui_kit::component::input::InputEvent::Change) {
                return;
            }
            let text = state.read(cx).value().to_string();
            let had = cx
                .try_global::<AppSettings>()
                .is_some_and(|s| !s.settings.prompter_script.trim().is_empty());
            if !had && !text.trim().is_empty() {
                this.prompter_on = true;
            }
            let on = this.prompter_on;
            super::settings::update_settings(cx, |s| {
                s.prompter_script = text;
                s.prompter_on = on;
            });
            cx.notify();
        });
        let (timer, system_audio, keys) = cx
            .try_global::<AppSettings>()
            .map(|s| {
                (
                    s.settings.countdown,
                    s.settings.system_audio,
                    s.settings.record_keys,
                )
            })
            .unwrap_or((0, false, true));
        let mut bar = CaptureBar {
            mode,
            target: PickKind::Area,
            devices: Devices::default(),
            devices_error: None,
            camera: None,
            mic: None,
            system_audio,
            keys,
            timer,
            menu: None,
            busy: None,
            web_input,
            web_size: (1920, 1080),
            web_scroll: false,
            timer_text: Default::default(),
            size_text: Default::default(),
            web_dark: false,
            web_chat: false,
            web_cookies: false,
            phones: vec![],
            phones_known: false,
            phone: None,
            phone_watch: None,
            prompter_open: false,
            prompter_on,
            script,
            focus: cx.focus_handle(),
            _web_enter: web_enter,
            _script_change: script_change,
        };
        bar.refresh_devices(cx);
        if mode == CaptureMode::Phone {
            bar.watch_phones(cx);
        }
        bar
    }

    /// Start following which iPhones are connected. Runs until the bar closes.
    fn watch_phones(&mut self, cx: &mut Context<Self>) {
        if self.phone_watch.is_some() {
            return;
        }
        match PhoneWatch::start() {
            Ok(w) => self.phone_watch = Some(w),
            Err(e) => {
                self.devices_error = Some(e.to_string());
                return;
            }
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let alive = this.update(cx, |bar, cx| {
                    if let Some(list) = bar.phone_watch.as_ref().and_then(PhoneWatch::take) {
                        bar.phones = list;
                        bar.phones_known = true;
                        if bar.phones.len() < 2 {
                            bar.menu = bar.menu.filter(|m| *m != BarMenu::Phone);
                        }
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The phone a capture would use: the picked one while it is connected, else the first.
    fn selected_phone(&self) -> Option<&DeviceInfo> {
        self.phones
            .iter()
            .find(|d| Some(d.id.as_str()) == self.phone.as_deref())
            .or_else(|| self.phones.first())
    }

    /// Screenshot or record the selected phone's whole screen.
    fn begin_phone(&mut self, mode: CaptureMode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected_phone().map(|d| d.id.clone()) else {
            return;
        };
        let job = PickJob {
            mode,
            opts: RecordOptions {
                camera: None,
                ..self.opts()
            },
            countdown: self.timer,
            purpose: PickPurpose::Capture,
        };
        self.close(false, window, cx);
        capture(Target::Phone(id), job, cx);
    }

    fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let res = cx.background_spawn(async { media::list_devices() }).await;
            let _ = this.update(cx, |bar, cx| {
                match res {
                    Ok(d) => bar.devices = d,
                    Err(e) => bar.devices_error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn opts(&self) -> RecordOptions {
        RecordOptions {
            camera: self.camera.clone(),
            camera_preview: false,
            mic: self.mic.clone(),
            system_audio: self.system_audio,
            keys: self.keys,
            fps: 60,
        }
    }

    /// Close the bar and let the user pick a window, display or area on screen.
    fn pick(&mut self, kind: PickKind, window: &mut Window, cx: &mut Context<Self>) {
        let job = PickJob {
            mode: self.mode,
            opts: self.opts(),
            countdown: self.timer,
            purpose: PickPurpose::Capture,
        };
        // Stop the standalone preview feed before recording so only the recorder's single
        // AVCaptureSession opens the camera (critical for Continuity Camera stability).
        self.close(false, window, cx);
        picker::open(kind, job, cx);
    }

    /// Show or hide the live camera bubble to match the camera choice and the preview setting.
    fn sync_bubble(&mut self, cx: &mut Context<Self>) {
        let preview = cx
            .try_global::<AppSettings>()
            .is_some_and(|s| s.settings.camera_preview);
        match (&self.camera, preview && self.mode == CaptureMode::Video) {
            (Some(id), true) => {
                if let Err(e) = super::camera_bubble::show_bubble(id, cx) {
                    self.devices_error = Some(e.to_string());
                }
            }
            _ => super::camera_bubble::hide_bubble(false, cx),
        }
    }

    /// Close the bar. The camera keeps running only if a recording is about to use it.
    fn close(&mut self, keep_camera: bool, window: &mut Window, cx: &mut Context<Self>) {
        super::camera_bubble::hide_bubble(keep_camera, cx);
        window.remove_window();
    }

    fn toggle_menu(&mut self, m: BarMenu, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(m) { None } else { Some(m) };
        cx.notify();
    }

    /// A mode on the dial: its word alone. The sliding pill behind it marks the choice: ink,
    /// or the tally red while the bar is armed to record.
    fn mode_tab(
        &self,
        id: &'static str,
        _name: &'static str,
        mode: CaptureMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let on = self.mode == mode;
        h_flex()
            .id(id)
            .relative()
            .w(px(TAB_W))
            .h(px(26.))
            .rounded(px(R_CONTROL - 2.))
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| {
                haptic::play(haptic::Haptic::Tick)
            })
            .when(!on, |d| d.child(veil(R_CONTROL - 2., Hover::Ink)))
            .child(
                div()
                    .text_size(px(T_BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(if on { TEXT } else { MUTED }))
                    .child(mode_name(mode)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.mode = mode;
                this.menu = None;
                this.prompter_open &= mode == CaptureMode::Video;
                this.sync_bubble(cx);
                if mode == CaptureMode::Web {
                    window.focus(&this.web_input.read(cx).focus_handle(cx), cx);
                }
                if mode == CaptureMode::Phone {
                    this.watch_phones(cx);
                }
                cx.notify();
            }))
    }

    /// Icon with a caption underneath (Display / Window / Area / Timer).
    #[allow(clippy::too_many_arguments)]
    fn target_btn(
        &self,
        id: &'static str,
        name: &'static str,
        label: impl IntoElement,
        on: bool,
        open: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let fg = if on || open { ICON_ON } else { ICON_IDLE };
        h_flex()
            .id(id)
            .relative()
            .h(px(KEY_H))
            .pl(px(9.))
            .pr(px(11.))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .rounded(px(R_CONTROL))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(selection_veil(on, open))
            .child(icon(name, 16.0, fg))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(px(T_BODY))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(fg))
                    .child(label),
            )
            .on_click(cx.listener(move |this, _, window, cx| f(this, window, cx)))
    }

    fn icon_btn(
        &self,
        id: &'static str,
        name: &'static str,
        tip: &'static str,
        on: bool,
        open: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        // A toggle key: when on it sits up as a soft key and its icon brightens.
        div()
            .id(id)
            .relative()
            .size(px(KEY_H))
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(selection_veil(on, open))
            .child(motion::swap_in(
                SharedString::from(format!("{id}-{name}")),
                icon(name, 16.0, if open || on { ICON_ON } else { ICON_IDLE }),
            ))
            .when(!open, |d| {
                d.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                })
            })
            .on_click(cx.listener(move |this, _, window, cx| f(this, window, cx)))
    }

    /// A capture target: icon only. The chosen one is the lit blue key; picking it arms the
    /// record key rather than starting at once.
    fn target_key(
        &self,
        id: &'static str,
        name: &'static str,
        tip: &'static str,
        kind: PickKind,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let on = self.target == kind;
        div()
            .id(id)
            .relative()
            .size(px(KEY_H))
            .flex_none()
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| {
                haptic::play(haptic::Haptic::Tick)
            })
            .child(veil(R_CONTROL, Hover::Ink).selected(on, SIGNAL))
            .child(icon(name, 16.0, if on { ON_ACCENT } else { ICON_IDLE }))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                // A double click picks at once, as the record key would.
                if e.click_count() > 1 {
                    return this.pick(kind, window, cx);
                }
                this.target = kind;
                this.menu = None;
                cx.notify();
            }))
    }

    /// The one glossy key: Record (with its tally dot) or Capture. Picks the chosen target.
    fn record_key(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let video = self.mode == CaptureMode::Video;
        h_flex()
            .id("b-record")
            .relative()
            .h(px(KEY_H))
            .pl(px(12.))
            .pr(px(15.))
            .ml(px(2.))
            .gap(px(8.))
            .flex_none()
            .items_center()
            .rounded(px(R_CONTROL))
            .raised_on(if theme::is_light() {
                0xffffff
            } else {
                0x3a3a3a
            })
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(R_CONTROL, Hover::Ink))
            .child(if video {
                div()
                    .size(px(8.))
                    .rounded_full()
                    .bg(c(DANGER))
                    .into_any_element()
            } else {
                icon("aperture", 14.0, TEXT).into_any_element()
            })
            .child(
                div()
                    .text_size(px(T_BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(TEXT))
                    .child(if video { "Record" } else { "Capture" }),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                let kind = this.target;
                this.pick(kind, window, cx)
            }))
    }

    fn menu_item(&self, id: impl Into<ElementId>, label: String, checked: bool) -> Stateful<Div> {
        // Radio row: a dot slot on the left that fills signal when this is the pick.
        div()
            .id(id)
            .h(px(32.))
            .pl(px(8.))
            .pr(px(12.))
            .flex()
            .items_center()
            .gap(px(9.))
            .text_size(px(T_BODY))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(if checked { TEXT } else { MUTED }))
            .cursor_pointer()
            .rounded(px(R_CONTROL - 2.))
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(R_CONTROL - 2., Hover::Raise))
            .child(
                div()
                    .size(px(14.))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .sunken()
                    .when(checked, |d| {
                        d.child(
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .bg(c(SIGNAL))
                                .with_animation(
                                    "dot-in",
                                    Animation::new(Duration::from_millis(180))
                                        .with_easing(ease_out_quint()),
                                    |d, t| d.opacity(t).size(px(2. + 4. * t)),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .max_w(px(230.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(label),
            )
    }

    fn sep(&self) -> Div {
        div().h(px(1.)).mx(px(10.)).my(px(5.)).bg(c(BAR_RULE))
    }

    /// Popover rising from its key.
    fn popover(body: impl IntoElement, align_right: bool) -> impl IntoElement {
        div()
            .absolute()
            .bottom(px(KEY_H + 20.))
            .when(align_right, |d| d.right(px(-8.)))
            .when(!align_right, |d| d.left(px(-8.)))
            .child(
                div()
                    .relative()
                    .p(px(6.))
                    .rounded(px(R_PLATE))
                    .overlaid(BAR_POP)
                    .child(body),
            )
            .with_animation(
                "pop-in",
                Animation::new(Duration::from_millis(170)).with_easing(ease_out_quint()),
                |d, t| d.opacity(t).mb(px(-8.0 * (1.0 - t))),
            )
    }

    fn menu_body(&self, menu: BarMenu, cx: &mut Context<Self>) -> AnyElement {
        match menu {
            BarMenu::Camera => {
                let mut v = v_flex().min_w(px(200.)).child(
                    self.menu_item("cam-off", "Off".into(), self.camera.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.camera = None;
                            this.menu = None;
                            this.sync_bubble(cx);
                            cx.notify();
                        })),
                );
                v = v.child(self.sep());
                for (i, d) in self.devices.cameras.iter().enumerate() {
                    let id = d.id.clone();
                    let on = self.camera.as_deref() == Some(d.id.as_str());
                    v = v.child(self.menu_item(("cam", i), d.name.clone(), on).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.camera = Some(id.clone());
                            this.menu = None;
                            this.sync_bubble(cx);
                            cx.notify();
                        }),
                    ));
                }
                let preview = cx
                    .try_global::<AppSettings>()
                    .is_some_and(|s| s.settings.camera_preview);
                v.child(self.sep())
                    .child(
                        self.menu_item("cam-preview", "Show preview".into(), preview)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.menu = None;
                                super::settings::update_settings(cx, |s| {
                                    s.camera_preview = !preview
                                });
                                this.sync_bubble(cx);
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            }
            BarMenu::Mic => {
                let mut v = v_flex().min_w(px(200.)).child(
                    self.menu_item("mic-off", "Off".into(), self.mic.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mic = None;
                            this.menu = None;
                            cx.notify();
                        })),
                );
                v = v.child(self.sep());
                for (i, d) in self.devices.mics.iter().enumerate() {
                    let id = d.id.clone();
                    let on = self.mic.as_deref() == Some(d.id.as_str());
                    v = v.child(self.menu_item(("mic", i), d.name.clone(), on).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.mic = Some(id.clone());
                            this.menu = None;
                            cx.notify();
                        }),
                    ));
                }
                v.into_any_element()
            }
            BarMenu::Timer => {
                let mut v = v_flex().min_w(px(150.));
                for (i, (label, secs)) in [
                    ("Off", 0u32),
                    ("3 seconds", 3),
                    ("5 seconds", 5),
                    ("10 seconds", 10),
                ]
                .into_iter()
                .enumerate()
                {
                    if i == 1 {
                        v = v.child(self.sep());
                    }
                    v = v.child(
                        self.menu_item(("timer", i), label.into(), self.timer == secs)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.timer = secs;
                                this.menu = None;
                                super::settings::update_settings(cx, |s| s.countdown = secs);
                                cx.notify();
                            })),
                    );
                }
                v.into_any_element()
            }
            BarMenu::WebSize => {
                let mut v = v_flex().min_w(px(160.));
                for (i, (w, h)) in WEB_SIZES.into_iter().enumerate() {
                    let on = self.web_size == (w, h);
                    v = v.child(
                        self.menu_item(("web-size", i), format!("{w} × {h}"), on)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.web_size = (w, h);
                                this.menu = None;
                                cx.notify();
                            })),
                    );
                }
                v.into_any_element()
            }
            BarMenu::Phone => {
                let current = self.selected_phone().map(|d| d.id.clone());
                let mut v = v_flex().min_w(px(200.));
                for (i, d) in self.phones.iter().enumerate() {
                    let id = d.id.clone();
                    let on = current.as_deref() == Some(d.id.as_str());
                    v = v.child(self.menu_item(("phone", i), d.name.clone(), on).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.phone = Some(id.clone());
                            this.menu = None;
                            cx.notify();
                        }),
                    ));
                }
                v.into_any_element()
            }
            BarMenu::WebConfig => {
                let row = |id: &'static str, label: &'static str, on: bool| {
                    h_flex()
                        .id(id)
                        .w(px(220.))
                        .h(px(36.))
                        .px(px(8.))
                        .items_center()
                        .justify_between()
                        .rounded(px(R_CONTROL - 2.))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                        .child(veil(R_CONTROL - 2., Hover::Raise))
                        .child(
                            div()
                                .text_size(px(T_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(c(if on { TEXT } else { MUTED }))
                                .child(label),
                        )
                        .child(switch(id, on))
                };
                v_flex()
                    .p(px(4.))
                    .gap(px(2.))
                    .child(
                        row("web-dark", "Dark mode", self.web_dark).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.web_dark = !this.web_dark;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        row("web-chat", "Chat widgets", self.web_chat).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.web_chat = !this.web_chat;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        row("web-cookies", "Cookie banners", self.web_cookies).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.web_cookies = !this.web_cookies;
                                cx.notify();
                            }),
                        ),
                    )
                    .into_any_element()
            }
        }
    }

    /// Wrap a bar button so its menu (when open) floats directly above it.
    fn anchored(
        &self,
        btn: impl IntoElement,
        menu: BarMenu,
        right: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.menu == Some(menu);
        div().relative().child(btn).when(open, |d| {
            let body = self.menu_body(menu, cx);
            d.child(Self::popover(body, right))
        })
    }
}

impl Render for CaptureBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let video = self.mode == CaptureMode::Video;
        // Groups part by a dashed rule.
        let vdiv = dashed;
        let menu = self.menu;
        let timer_label = if self.timer == 0 {
            "Timer".to_string()
        } else {
            format!("{}s", self.timer)
        };
        // Icon only until a countdown is set; then it says how long.
        let timer_btn = if self.timer == 0 {
            self.icon_btn(
                "t-timer",
                "timer",
                "Countdown",
                false,
                menu == Some(BarMenu::Timer),
                cx,
                |this, _, cx| this.toggle_menu(BarMenu::Timer, cx),
            )
        } else {
            self.target_btn(
                "t-timer",
                "timer",
                motion::morph_text(&self.timer_text, "timer-label", timer_label),
                true,
                menu == Some(BarMenu::Timer),
                cx,
                |this, _, cx| this.toggle_menu(BarMenu::Timer, cx),
            )
        };
        let controls = h_flex()
            .h(px(KEY_H + 8.))
            .px(px(4.))
            .gap(px(2.))
            .items_center()
            .child(motion::morph_box(
                "bar-middle",
                self.mode as u64,
                h_flex()
                    .gap(px(2.))
                    .items_center()
                    .when(self.mode == CaptureMode::Phone, |d| {
                        let phone = self.selected_phone().map(|p| p.name.clone());
                        let ready = phone.is_some();
                        let several = self.phones.len() > 1;
                        let open = menu == Some(BarMenu::Phone);
                        let label = match (phone, self.phones_known) {
                            (Some(name), _) => name,
                            (None, false) => "Looking for iPhone…".to_string(),
                            (None, true) => "No iPhone connected".to_string(),
                        };
                        let device_btn = h_flex()
                            .id("phone-device")
                            .h(px(KEY_H))
                            .px(px(10.))
                            .gap(px(8.))
                            .flex_shrink_0()
                            .items_center()
                            .rounded(px(R_CONTROL))
                            .when(several, |d| {
                                d.cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                    .child(selection_veil(false, open))
                            })
                            // Connection lamp: green when a device is ready, grey while looking.
                            .child(div().size(px(8.)).rounded_full().bg(c(if ready {
                                GREEN
                            } else {
                                FAINT
                            })))
                            .child(
                                div()
                                    .max_w(px(180.))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(T_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(c(if ready { ICON_ON } else { ICON_IDLE }))
                                    .child(label),
                            )
                            .when(several, |d| {
                                d.child(icon("chevrons-up-down", 12.0, ICON_IDLE))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if several {
                                    this.toggle_menu(BarMenu::Phone, cx)
                                }
                            }));
                        // Inert and dimmed until a phone is connected.
                        let action = |btn: Stateful<Div>| {
                            btn.w(px(72.))
                                .when(!ready, |b| b.opacity(0.35).cursor_default())
                        };
                        let mic = self.icon_btn(
                            "b-mic",
                            if self.mic.is_some() { "mic" } else { "mic-off" },
                            "Microphone",
                            self.mic.is_some(),
                            menu == Some(BarMenu::Mic),
                            cx,
                            |this, _, cx| this.toggle_menu(BarMenu::Mic, cx),
                        );
                        d.child(self.anchored(device_btn, BarMenu::Phone, false, cx))
                            .child(vdiv())
                            .child(action(self.target_btn(
                                "p-shot",
                                "image",
                                "Screenshot",
                                false,
                                false,
                                cx,
                                |this, window, cx| {
                                    this.begin_phone(CaptureMode::Screenshot, window, cx)
                                },
                            )))
                            .child(action(self.target_btn(
                                "p-record",
                                "record",
                                "Record",
                                false,
                                false,
                                cx,
                                |this, window, cx| this.begin_phone(CaptureMode::Video, window, cx),
                            )))
                            .child(vdiv())
                            .child(self.anchored(mic, BarMenu::Mic, false, cx))
                            .child(self.icon_btn(
                                "b-phone-audio",
                                if self.system_audio {
                                    "volume-2"
                                } else {
                                    "volume-x"
                                },
                                if self.system_audio {
                                    "iPhone audio on"
                                } else {
                                    "iPhone audio off"
                                },
                                self.system_audio,
                                false,
                                cx,
                                |this, _, cx| {
                                    this.system_audio = !this.system_audio;
                                    let on = this.system_audio;
                                    super::settings::update_settings(cx, |s| s.system_audio = on);
                                    this.menu = None;
                                    cx.notify();
                                },
                            ))
                    })
                    .when(
                        matches!(self.mode, CaptureMode::Screenshot | CaptureMode::Video),
                        |d| {
                            d.child(self.target_key(
                                "t-area",
                                "square-dashed",
                                "Area",
                                PickKind::Area,
                                cx,
                            ))
                            .child(self.target_key(
                                "t-window",
                                "app-window",
                                "Window",
                                PickKind::Window,
                                cx,
                            ))
                            .child(self.target_key(
                                "t-display",
                                "monitor",
                                "Display",
                                PickKind::Display,
                                cx,
                            ))
                        },
                    )
                    .when(self.mode == CaptureMode::Web, |d| {
                        let (ww, wh) = self.web_size;
                        let size_open = menu == Some(BarMenu::WebSize);
                        // Horizontal, and not allowed to shrink: the old 58px column wrapped
                        // "1920 × 1080" so each digit sat on its own line.
                        let size_btn =
                            h_flex()
                                .id("web-size")
                                .h(px(KEY_H))
                                .px(px(10.))
                                .gap(px(6.))
                                .flex_shrink_0()
                                .items_center()
                                .rounded(px(R_CONTROL))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                .child(selection_veil(false, size_open))
                                .child(icon("monitor", 16.0, ICON_IDLE))
                                .child(
                                    div()
                                        .whitespace_nowrap()
                                        .font_family(MONO)
                                        .text_size(px(T_SMALL))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(c(ICON_IDLE))
                                        .child(motion::roll_text(
                                            &self.size_text,
                                            "size-label",
                                            format!("{ww} × {wh}"),
                                        )),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_menu(BarMenu::WebSize, cx)
                                }));
                        let config_btn = self.target_btn(
                            "web-config",
                            "settings-2",
                            "Config",
                            false,
                            menu == Some(BarMenu::WebConfig),
                            cx,
                            |this, _, cx| this.toggle_menu(BarMenu::WebConfig, cx),
                        );
                        d.child(
                            div()
                                .id("web-url")
                                .w(px(260.))
                                .h(px(KEY_H))
                                .pl(px(10.))
                                .pr(px(4.))
                                .gap(px(6.))
                                .rounded(px(R_CONTROL))
                                .sunken()
                                .child(icon("globe", 14.0, FAINT))
                                // This window has no kit Root to set a default text colour; without
                                // this the typed URL inherits black.
                                .text_color(c(TEXT))
                                .flex()
                                .items_center()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.focus(&this.web_input.read(cx).focus_handle(cx), cx);
                                    }),
                                )
                                .child(
                                    gpui_kit::component::input::Input::new(&self.web_input)
                                        .appearance(false)
                                        .w_full(),
                                ),
                        )
                        .child(
                            div()
                                .id("web-go")
                                .size(px(KEY_H))
                                .ml(px(4.))
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .raised_on(SIGNAL)
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                                .child(veil(R_CONTROL, Hover::Wash(raw(0xffffff))))
                                .child(icon("scan", 16.0, ON_ACCENT))
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new("Capture page")
                                        .build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let url = this.web_input.read(cx).value().to_string();
                                    this.begin_web(url, window, cx);
                                })),
                        )
                        .child(vdiv())
                        .child(self.anchored(size_btn, BarMenu::WebSize, false, cx))
                        .child(self.target_btn(
                            "web-scroll",
                            "chevrons-up-down",
                            "Scroll",
                            self.web_scroll,
                            false,
                            cx,
                            |this, _, cx| {
                                this.web_scroll = !this.web_scroll;
                                this.menu = None;
                                cx.notify();
                            },
                        ))
                        .child(self.anchored(
                            config_btn,
                            BarMenu::WebConfig,
                            true,
                            cx,
                        ))
                    })
                    .when(video, |d| {
                        let cam = self.icon_btn(
                            "b-cam",
                            if self.camera.is_some() {
                                "video"
                            } else {
                                "video-off"
                            },
                            "Camera",
                            self.camera.is_some(),
                            menu == Some(BarMenu::Camera),
                            cx,
                            |this, _, cx| this.toggle_menu(BarMenu::Camera, cx),
                        );
                        let mic = self.icon_btn(
                            "b-mic",
                            if self.mic.is_some() { "mic" } else { "mic-off" },
                            "Microphone",
                            self.mic.is_some(),
                            menu == Some(BarMenu::Mic),
                            cx,
                            |this, _, cx| this.toggle_menu(BarMenu::Mic, cx),
                        );
                        d.child(vdiv())
                            .child(self.anchored(cam, BarMenu::Camera, false, cx))
                            .child(self.anchored(mic, BarMenu::Mic, false, cx))
                            .child(self.icon_btn(
                                "b-sys",
                                if self.system_audio {
                                    "volume-2"
                                } else {
                                    "volume-x"
                                },
                                if self.system_audio {
                                    "System audio on"
                                } else {
                                    "System audio off"
                                },
                                self.system_audio,
                                false,
                                cx,
                                |this, _, cx| {
                                    this.system_audio = !this.system_audio;
                                    let on = this.system_audio;
                                    super::settings::update_settings(cx, |s| s.system_audio = on);
                                    this.menu = None;
                                    cx.notify();
                                },
                            ))
                            .child(self.icon_btn(
                                "b-keys",
                                if self.keys {
                                    "keyboard"
                                } else {
                                    "keyboard-off"
                                },
                                if self.keys {
                                    "Keystrokes on"
                                } else {
                                    "Keystrokes off"
                                },
                                self.keys,
                                false,
                                cx,
                                |this, _, cx| {
                                    this.keys = !this.keys;
                                    let on = this.keys;
                                    super::settings::update_settings(cx, |s| s.record_keys = on);
                                    this.menu = None;
                                    cx.notify();
                                },
                            ))
                            .child(self.icon_btn(
                                "b-prompter",
                                "scroll-text",
                                "Teleprompter",
                                self.prompter_live(cx),
                                self.prompter_open,
                                cx,
                                |this, window, cx| this.toggle_prompter(window, cx),
                            ))
                    })
                    .when(self.mode != CaptureMode::Web, |d| {
                        d.when(self.mode != CaptureMode::Video, |d| d.child(vdiv()))
                            .child(self.anchored(timer_btn, BarMenu::Timer, true, cx))
                    })
                    .when(
                        matches!(self.mode, CaptureMode::Screenshot | CaptureMode::Video),
                        |d| d.child(vdiv()).child(self.record_key(cx)),
                    ),
            ));

        // The dial: modes as words in their own small tray above the controls, the chosen one
        // on a sliding lit key.
        let pill = segment_pill(mode_index(self.mode), 4, 3., TAB_GAP, R_CONTROL - 2.);
        let dial = h_flex()
            .id("mode-dial")
            .relative()
            .p(px(3.))
            .gap(px(TAB_GAP))
            .rounded(px(R_CONTROL + 1.))
            .overlaid(BAR_BASE)
            .child(pill)
            .child(self.mode_tab("m-shot", "image", CaptureMode::Screenshot, cx))
            .child(self.mode_tab("m-video", "video", CaptureMode::Video, cx))
            .child(self.mode_tab("m-web", "globe", CaptureMode::Web, cx))
            .child(self.mode_tab("m-phone", "iphone", CaptureMode::Phone, cx));
        let close = div()
            .id("b-close")
            .relative()
            .size(px(28.))
            .rounded(px(R_CONTROL - 2.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
            .child(veil(R_CONTROL - 2., Hover::Ink))
            .child(icon("x", 13.0, FAINT))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Close  esc").build(window, cx)
            })
            .on_click(cx.listener(|this, _, window, cx| this.close(false, window, cx)));
        // A menu rising from a key takes the dial's place: the dial steps aside while it's open.
        let menu_open = self.menu.is_some();
        let dial = dial.with_animation(
            ("dial-fade", usize::from(menu_open)),
            Animation::new(Duration::from_millis(if menu_open { 120 } else { 220 }))
                .with_easing(ease_out_quint()),
            move |d, t| {
                let k = if menu_open { 1. - t } else { t };
                d.opacity(k).when(k <= 0.001, |d| d.invisible())
            },
        );
        let bar = v_flex().items_center().gap(px(10.)).child(dial).child(
            h_flex()
                .id("capture-bar")
                .relative()
                .p(px(4.))
                .items_center()
                .rounded(px(R_PLATE + 2.))
                .overlaid(BAR_BASE)
                // The grip: carry the bar anywhere on screen.
                .child(
                    div()
                        .id("bar-grip")
                        .w(px(22.))
                        .h(px(KEY_H + 8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_grab()
                        .child(icon("grip-vertical", 14.0, FAINT))
                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                            window.start_window_move()
                        }),
                )
                .child(
                    div()
                        .rounded(px(R_PLATE - 2.))
                        .raised_on(plate_base())
                        .child(controls),
                )
                .child(div().pl(px(4.)).pr(px(2.)).child(close)),
        );

        let phone_hint = (self.mode == CaptureMode::Phone
            && self.phones_known
            && self.phones.is_empty())
        .then(|| {
            "Connect an iPhone with a cable, unlock it and tap Trust on its screen.".to_string()
        });
        let status = self
            .busy
            .clone()
            .or_else(|| self.devices_error.clone())
            .or(phone_hint);
        div()
            .id("bar-root")
            .font_family(SANS)
            .relative()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .items_center()
            .pb(px(12.))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    if this.prompter_open {
                        this.prompter_open = false;
                        window.focus(&this.focus, cx);
                        cx.notify();
                        return;
                    }
                    if this.menu.is_some() {
                        this.menu = None;
                        cx.notify();
                    } else {
                        this.close(false, window, cx);
                    }
                }
            }))
            .children(status.map(|s| {
                h_flex()
                    .id("bar-status")
                    .mb(px(10.))
                    .max_w(px(560.))
                    .pl(px(10.))
                    .pr(px(14.))
                    .py(px(8.))
                    .gap(px(8.))
                    .items_center()
                    .rounded(px(R_CONTROL))
                    .overlaid(BAR_POP)
                    .text_size(px(T_BODY))
                    .text_color(c(TEXT))
                    .child(div().size(px(6.)).flex_none().rounded_full().bg(c(SIGNAL)))
                    .child(s)
                    .with_animation(
                        "status-in",
                        Animation::new(Duration::from_millis(200)).with_easing(ease_out_quint()),
                        |d, t| d.opacity(t).mb(px(10.0 - 6.0 * (1.0 - t))),
                    )
            }))
            .when(self.prompter_open && video, |d| {
                d.child(self.prompter_sheet(cx))
            })
            // The console rises and settles, landing a touch past its rest point.
            .child(bar.with_animation(
                "bar-in",
                Animation::new(Duration::from_millis(420)).with_easing(|t| {
                    let s = 1.4;
                    let t = t - 1.0;
                    1.0 + t * t * ((s + 1.0) * t + s)
                }),
                |d, t| d.opacity(t.min(1.0)).mb(px(-18.0 * (1.0 - t))),
            ))
    }
}

/// Key background: a soft lit key while toggled on or its popover is open, else a hover wash.
fn selection_veil(on: bool, open: bool) -> super::motion::Veil {
    veil(R_CONTROL, Hover::Ink).selected(on || open, KEY_ON)
}

impl CaptureBar {
    /// The teleprompter will show while recording: switched on, with words to read.
    fn prompter_live(&self, cx: &App) -> bool {
        self.prompter_on && !self.script.read(cx).value().trim().is_empty()
    }

    fn toggle_prompter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompter_open = !self.prompter_open;
        self.menu = None;
        if self.prompter_open {
            window.focus(&self.script.read(cx).focus_handle(cx), cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The script sheet: rises out of the bar to take what you'll say.
    fn prompter_sheet(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let text = self.script.read(cx).value();
        let words = text.split_whitespace().count();
        let on = self.prompter_on;
        let length = match words {
            0 => "No script yet".to_string(),
            n => {
                // Speaking pace: about 150 words a minute.
                let secs = (n as f32 / 150.0 * 60.0).round() as u32;
                format!(
                    "{n} word{} · about {}:{:02}",
                    if n == 1 { "" } else { "s" },
                    secs / 60,
                    secs % 60
                )
            }
        };
        let header = h_flex()
            .h(px(36.))
            .pl(px(10.))
            .pr(px(4.))
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(icon("scroll-text", 15.0, TEXT))
                    .child(
                        div()
                            .text_size(px(T_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(TEXT))
                            .child("Teleprompter"),
                    )
                    .child(
                        div()
                            .font_family(MONO)
                            .text_size(px(T_SMALL))
                            .text_color(c(FAINT))
                            .child(length),
                    ),
            )
            .child(
                h_flex()
                    .id("prompter-on")
                    .h(px(30.))
                    .px(px(8.))
                    .gap(px(8.))
                    .items_center()
                    .rounded(px(R_CONTROL - 2.))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                    .child(veil(R_CONTROL - 2., Hover::Raise))
                    .child(
                        div()
                            .text_size(px(T_SMALL))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(if on { TEXT } else { MUTED }))
                            .child("Show while recording"),
                    )
                    .child(switch("prompter-switch", on))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.prompter_on = !this.prompter_on;
                        let on = this.prompter_on;
                        super::settings::update_settings(cx, |s| s.prompter_on = on);
                        cx.notify();
                    })),
            );
        let field = div()
            .id("prompter-script")
            .h(px(172.))
            .mx(px(4.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(R_CONTROL))
            .sunken()
            // This window has no kit Root to set a default text colour.
            .text_color(c(TEXT))
            .text_size(px(T_BODY))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.script.read(cx).focus_handle(cx), cx);
                }),
            )
            .child(
                gpui_kit::component::input::Textarea::new(&self.script)
                    .appearance(false)
                    .h_full(),
            );
        let footer = h_flex()
            .h(px(30.))
            .px(px(10.))
            .gap(px(7.))
            .items_center()
            .child(icon("mic", 12.0, FAINT))
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .text_color(c(FAINT))
                    .child("Shows in the notch and follows your voice. Never in the recording."),
            );
        v_flex()
            .id("prompter-sheet")
            .w(px(540.))
            .mb(px(10.))
            .p(px(6.))
            .rounded(px(R_SHEET))
            .overlaid(BAR_BASE)
            .child(header)
            .child(field)
            .child(footer)
            .with_animation(
                "sheet-in",
                Animation::new(Duration::from_millis(280)).with_easing(ease_out_quint()),
                |d, t| d.opacity(t).mb(px(10.0 - 16.0 * (1.0 - t))),
            )
    }

    fn begin_web(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let url = url.trim().to_string();
        if url.is_empty() {
            self.devices_error = Some("Enter a page address first.".into());
            cx.notify();
            return;
        }
        let url = if url.starts_with("http") {
            url
        } else {
            format!("https://{url}")
        };
        let opt = media::WebOptions {
            width: self.web_size.0,
            height: self.web_size.1,
            full_page: self.web_scroll,
            dark: self.web_dark,
            hide_chat: self.web_chat,
            hide_cookies: self.web_cookies,
        };
        self.close(false, window, cx);
        run_web(url, opt, cx);
    }
}

// ------------------------------------------------------------------ countdown

/// Time for windows that were just closed (bar, picker) to leave the screen before capture.
const SETTLE: Duration = Duration::from_millis(50);

/// Run `then` after a visible countdown of `secs` seconds (ticking each second). 0 runs it after
/// `SETTLE`, so the bar or picker that just closed isn't captured. Cancelling skips `then`.
pub fn start_after_countdown(secs: u32, cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    if secs == 0 {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = cx.update(then);
        })
        .detach();
        return;
    }
    let Some(d) = cx.primary_display() else {
        then(cx);
        return;
    };
    let b = d.bounds();
    // Room around the card for its shadow.
    let side = 220.0;
    let origin = point(
        b.origin.x + b.size.width / 2.0 - px(side / 2.0),
        b.origin.y + b.size.height / 2.0 - px(side / 2.0),
    );
    let opts = WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: size(px(side), px(side)),
        })),
        is_movable: false,
        focus: true,
        ..Default::default()
    };
    let mut then = Some(then);
    let opened = cx.open_window(opts, move |window, cx| {
        native::frameless(window);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.new(|_| Countdown {
            left: secs,
            cancelled: false,
            focus,
        })
    });
    let Ok(handle) = opened else {
        if let Some(f) = then.take() {
            f(cx);
        }
        return;
    };
    sound::play(SoundEvent::CountdownTick, cx);
    haptic::play(haptic::Haptic::Tick);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let step = handle.update(cx, |view, window, cx| {
                if view.cancelled {
                    window.remove_window();
                    return None;
                }
                view.left = view.left.saturating_sub(1);
                if view.left == 0 {
                    window.remove_window();
                    Some(true)
                } else {
                    sound::play(SoundEvent::CountdownTick, cx);
                    haptic::play(haptic::Haptic::Tick);
                    cx.notify();
                    Some(false)
                }
            });
            match step {
                Ok(Some(true)) => break,
                Ok(Some(false)) => continue,
                // Cancelled or the window went away.
                _ => return,
            }
        }
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        if let Some(f) = then.take() {
            let _ = cx.update(f);
        }
    })
    .detach();
}

struct Countdown {
    left: u32,
    cancelled: bool,
    focus: FocusHandle,
}

impl Render for Countdown {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.left;
        div()
            .id("countdown")
            .font_family(SANS)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    this.cancelled = true;
                    cx.notify();
                }
            }))
            // A round plate. Each second a soft signal pulse blooms out from the centre and
            // fades, and the numeral drops into place.
            .child(
                v_flex()
                    .id("countdown-card")
                    .relative()
                    .size(px(160.))
                    .rounded_full()
                    .overlaid(BAR_BASE)
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancelled = true;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .absolute()
                            .size_full()
                            .rounded_full()
                            .bg(c(SIGNAL).opacity(0.35))
                            .with_animation(
                                ("pulse", n as usize),
                                Animation::new(Duration::from_millis(900))
                                    .with_easing(ease_out_quint()),
                                |d, t| d.opacity(0.55 * (1.0 - t)),
                            ),
                    )
                    .child(
                        div()
                            .font_family(MONO)
                            .text_size(px(64.))
                            .line_height(px(72.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(TEXT))
                            .child(format!("{n}"))
                            .with_animation(
                                ("tick", n as usize),
                                Animation::new(Duration::from_millis(380))
                                    .with_easing(ease_out_quint()),
                                |d, t| d.opacity(t).mt(px(-12.0 * (1.0 - t))),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(5.))
                            .items_center()
                            .child(keycap("esc"))
                            .child(
                                div()
                                    .text_size(px(T_SMALL))
                                    .text_color(c(FAINT))
                                    .child("to cancel"),
                            ),
                    ),
            )
    }
}

// ------------------------------------------------------------------ orchestration

/// Capture a picked target: countdown (if any), then a screenshot or a recording.
pub(super) fn capture(target: Target, job: PickJob, cx: &mut App) {
    let PickJob {
        mode,
        opts,
        countdown,
        purpose,
    } = job;
    if let Target::Window(id) = &target {
        crate::screens::raise_owner(*id);
    }
    if purpose == PickPurpose::Text {
        crate::media::log_ocr_event("capture: text job dispatched");
        start_after_countdown(countdown, cx, move |cx| run_text(target, cx));
        return;
    }
    start_after_countdown(countdown, cx, move |cx| match mode {
        CaptureMode::Screenshot => run_screenshot(target, cx),
        CaptureMode::Video => run_recording(target, opts, cx),
        // Bar tabs, not jobs: the web tab captures by URL, the phone tab starts one of the above.
        CaptureMode::Web | CaptureMode::Phone => {}
    });
}

/// Capture the region, read it with Apple's Vision OCR, and copy the text.
fn run_text(target: Target, cx: &mut App) {
    crate::media::log_ocr_event("capture: OCR worker started");
    // Vision answers in tens of milliseconds once its engine is warm, but the first scan after a
    // cold start can take much longer. Say so instead of leaving the screen silent.
    super::toast::busy("Reading text…", cx);
    cx.spawn(async move |cx| {
        let res = cx
            .background_spawn(async move { media::recognize_text(&target) })
            .await;
        match res {
            Ok(text) => {
                crate::media::log_ocr_event(&format!(
                    "capture: OCR completed with {} bytes",
                    text.len()
                ));
                crate::media::log_ocr_event("capture: dispatching clipboard callback to UI");
                cx.update(|cx| {
                    let text = text.trim();
                    if text.is_empty() {
                        crate::media::log_ocr_event("capture: OCR returned no text");
                        super::toast::error(
                            "No text recognized in that selection. Try a larger area.",
                            cx,
                        );
                        return;
                    }
                    match crate::clipboard::copy_string(text) {
                        Ok(()) => {
                            crate::media::log_ocr_event("capture: clipboard write succeeded");
                            crate::sound::play(SoundEvent::Copied, cx);
                            super::toast::success("Copied to clipboard", cx);
                        }
                        Err(e) => {
                            crate::media::log_ocr_event(&format!(
                                "capture: clipboard write failed: {e}"
                            ));
                            show_error(format!("Could not copy recognized text: {e}"), cx)
                        }
                    }
                });
            }
            Err(e) => {
                crate::media::log_ocr_event(&format!("capture: OCR failed: {e}"));
                notify_error(&format!("Text recognition failed: {e}"), &cx);
            }
        }
    })
    .detach();
}

fn run_screenshot(target: Target, cx: &mut App) {
    cx.spawn(async move |cx| {
        let dir = match store::new_capture_dir(SourceKind::Screenshot) {
            Ok(d) => d,
            Err(e) => {
                return notify_error(&format!("Could not create the capture folder: {e}"), &cx);
            }
        };
        let out = store::screenshot_file(&dir);
        let framing = target.framing();
        let t2 = target.clone();
        let res = cx
            .background_spawn(async move { media::screenshot(&t2, &out) })
            .await;
        match res {
            Ok((w, h)) => match store::import_screenshot(&dir, w, h, framing) {
                Ok(_) => {
                    let _ = cx.update(|cx| {
                        crate::sound::play(crate::settings::SoundEvent::Screenshot, cx);
                        let auto_copy = cx
                            .try_global::<AppSettings>()
                            .is_some_and(|s| s.settings.auto_copy_screenshot);
                        if auto_copy {
                            match crate::export::copy_png_to_clipboard(&store::screenshot_file(
                                &dir,
                            )) {
                                Ok(()) => super::toast::success("Copied to clipboard", cx),
                                Err(e) => super::toast::error(e.to_string(), cx),
                            }
                        }
                        super::preview_card::show(dir, cx)
                    });
                }
                Err(e) => notify_error(
                    &format!("Saved the screenshot but could not create its project: {e}"),
                    &cx,
                ),
            },
            Err(e) => notify_error(&e.to_string(), &cx),
        }
    })
    .detach();
}

fn run_web(url: String, opt: media::WebOptions, cx: &mut App) {
    // The page is given time to finish loading, so say something is happening.
    super::toast::success("Capturing page… waiting for it to fully load", cx);
    cx.spawn(async move |cx| {
        let dir = match store::new_capture_dir(SourceKind::Screenshot) {
            Ok(d) => d,
            Err(e) => {
                return notify_error(&format!("Could not create the capture folder: {e}"), &cx);
            }
        };
        let out = store::screenshot_file(&dir);
        let res = cx
            .background_spawn(async move { media::webshot(&url, &out, &opt) })
            .await;
        match res {
            Ok((w, h)) => match store::import_screenshot(&dir, w, h, Framing::Framed) {
                Ok(_) => {
                    let _ = cx.update(|cx| super::preview_card::show(dir, cx));
                }
                Err(e) => notify_error(
                    &format!("Saved the page but could not create its project: {e}"),
                    &cx,
                ),
            },
            Err(e) => notify_error(&e.to_string(), &cx),
        }
    })
    .detach();
}

pub fn notify_error(msg: &str, cx: &AsyncApp) {
    let msg = msg.to_string();
    let _ = cx.update(|cx| show_error(msg, cx));
}

fn show_error(msg: String, cx: &mut App) {
    let opts = WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(480.), px(180.)),
            cx,
        ))),
        ..Default::default()
    };
    let _ = cx.open_window(opts, move |window, cx| {
        native::frameless(window);
        cx.new(|_| ErrorBox { msg: msg.clone() })
    });
}

struct ErrorBox {
    msg: String,
}

impl Render for ErrorBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .relative()
            .size_full()
            .font_family(SANS)
            .p_5()
            .gap_3()
            .rounded(px(R_SHEET))
            .bg(style::gradient(BAR_BASE))
            .border_1()
            .border_color(ca(0xffffff14))
            .text_color(c(TEXT))
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .child(
                        div()
                            .size(px(30.))
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(c(DANGER).opacity(0.16))
                            .child(icon("triangle-alert", 14.0, DANGER)),
                    )
                    .child(
                        div()
                            .font_family(SERIF)
                            .text_size(px(24.))
                            .child("Capture didn't work"),
                    ),
            )
            .child(
                div()
                    .text_size(px(T_BODY))
                    .text_color(c(MUTED))
                    .child(self.msg.clone()),
            )
            .child(div().flex_1())
            .child(
                h_flex().justify_end().child(
                    div()
                        .id("err-ok")
                        .relative()
                        .h(px(32.))
                        .px(px(18.))
                        .rounded(px(R_CONTROL))
                        .flex()
                        .items_center()
                        .raised_on(ACCENT)
                        .text_color(c(ON_ACCENT))
                        .text_size(px(T_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                        .child(veil(R_CONTROL, Hover::Wash(c(ON_ACCENT))))
                        .child("OK")
                        .on_click(cx.listener(|_, _, window, _| window.remove_window())),
                ),
            )
    }
}

// ------------------------------------------------------------------ recording HUD

fn run_recording(target: Target, mut opts: RecordOptions, cx: &mut App) {
    // Release any pre-recording camera preview process before the recorder opens the camera.
    super::camera_bubble::release_feed(cx);
    opts.camera_preview = cx
        .try_global::<AppSettings>()
        .is_some_and(|s| s.settings.camera_preview);
    let dir = match store::new_capture_dir(SourceKind::Recording) {
        Ok(d) => d,
        Err(e) => {
            super::toast::error(format!("Could not create the recording folder: {e}"), cx);
            return;
        }
    };
    cx.spawn(async move |cx| {
        let (d2, t2, o2) = (dir.clone(), target.clone(), opts.clone());
        let res = cx
            .background_spawn(async move { Recording::start(&t2, &d2, &o2) })
            .await;
        match res {
            Ok(rec) => {
                let _ = cx.update(|cx| {
                    crate::sound::play(crate::settings::SoundEvent::RecordingStarted, cx);
                    open_prompter(opts.mic.clone(), cx);
                    open_hud(rec, dir, target, opts, cx)
                });
            }
            Err(e) => {
                let _ = cx.update(super::camera_bubble::release_feed);
                notify_error(&e.to_string(), &cx)
            }
        }
    })
    .detach();
}

/// Show the teleprompter when it is on and has a script.
fn open_prompter(mic: Option<String>, cx: &mut App) {
    let Some(s) = cx.try_global::<AppSettings>().map(|s| &s.settings) else {
        return;
    };
    if s.prompter_on {
        let script = s.prompter_script.clone();
        super::prompter::open(&script, mic, cx);
    }
}

/// The live recording HUD, so a global shortcut can stop it.
pub struct ActiveHud(pub Option<WeakEntity<Hud>>);
impl Global for ActiveHud {}

#[derive(Clone, Copy, Debug, PartialEq)]
enum HudPhase {
    Recording,
    Paused {
        since: Instant,
    },
    /// Stopping, restarting or deleting; controls are inert.
    Busy,
}

pub struct Hud {
    rec: Option<Recording>,
    dir: std::path::PathBuf,
    target: Target,
    opts: RecordOptions,
    started: Instant,
    paused_total: Duration,
    phase: HudPhase,
    /// Trash was pressed once; the next press deletes.
    confirm_delete: bool,
    clock_text: gpui_motion_kit::TextMotionState,
    camera: Option<(
        std::rc::Rc<crate::camera::CameraFeed>,
        super::camera_bubble::CameraPicture,
    )>,
    edge: crate::settings::HudEdge,
}

const HUD_PAD: f32 = 14.0;
const STRIP_W: f32 = 56.0;
const STRIP_H: f32 = 212.0;
const CAM_GAP: f32 = 6.0;

fn open_hud(
    mut rec: Recording,
    dir: std::path::PathBuf,
    target: Target,
    opts: RecordOptions,
    cx: &mut App,
) {
    use super::camera_bubble as cb;
    use crate::settings::HudEdge;
    let camera = rec
        .take_camera_feed()
        .map(|f| (std::rc::Rc::new(f), cb::CameraPicture::default()));
    let edge = cx
        .try_global::<AppSettings>()
        .map(|s| s.settings.hud_edge)
        .unwrap_or_default();
    let bounds = cx
        .primary_display()
        .map(|d| d.bounds())
        .unwrap_or(Bounds::centered(None, size(px(1440.), px(900.)), cx));
    let inner_w = if camera.is_some() {
        cb::SIDE + CAM_GAP + STRIP_W + 12.0
    } else {
        STRIP_W
    };
    let inner_h = if camera.is_some() {
        cb::SIDE + 12.0
    } else {
        STRIP_H
    };
    let (w, h) = (inner_w + HUD_PAD * 2.0, inner_h + HUD_PAD * 2.0);
    let spot = cx.default_global::<cb::LiveCamera>().spot;
    let origin = match (camera.is_some(), spot, edge) {
        // Keep the camera where the user left the preview bubble.
        (true, Some(s), HudEdge::Right) => point(s.x - px(3.0), s.y - px(3.0)),
        (true, Some(s), HudEdge::Left) => point(s.x - px(STRIP_W + CAM_GAP + 3.0), s.y - px(3.0)),
        (_, _, HudEdge::Right) => point(
            bounds.origin.x + bounds.size.width - px(w + 8.0),
            bounds.origin.y + bounds.size.height / 2.0 - px(h / 2.0),
        ),
        (_, _, HudEdge::Left) => point(
            bounds.origin.x + px(8.0),
            bounds.origin.y + bounds.size.height / 2.0 - px(h / 2.0),
        ),
    };
    // Never open off screen.
    let origin = point(
        origin
            .x
            .clamp(bounds.origin.x, bounds.origin.x + bounds.size.width - px(w)),
        origin.y.clamp(
            bounds.origin.y,
            bounds.origin.y + bounds.size.height - px(h),
        ),
    );
    let opts_w = WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: size(px(w), px(h)),
        })),
        is_movable: true,
        focus: false,
        ..Default::default()
    };
    let mut rec = Some(rec);
    let mut camera = Some(camera);
    let opened = cx.open_window(opts_w, move |window, cx| {
        native::frameless(window);
        let hud = cx.new(|_| Hud {
            rec: rec.take(),
            dir: dir.clone(),
            target: target.clone(),
            opts: opts.clone(),
            started: Instant::now(),
            paused_total: Duration::ZERO,
            phase: HudPhase::Recording,
            confirm_delete: false,
            clock_text: Default::default(),
            camera: camera.take().flatten(),
            edge,
        });
        cx.set_global(ActiveHud(Some(hud.downgrade())));
        hud
    });
    let Ok(handle) = opened else { return };
    let Ok(hud) = handle.entity(cx) else { return };
    let has_camera = hud.read(cx).camera.is_some();
    if has_camera {
        let mut last_secs = u64::MAX;
        cb::drive(hud.downgrade(), handle.into(), cx, move |h, window, cx| {
            let mut changed = false;
            if let Some((feed, pic)) = h.camera.as_mut() {
                changed |= pic.pump(feed, window);
            }
            let secs = h.elapsed().as_secs();
            if secs != last_secs {
                last_secs = secs;
                changed = true;
            }
            if changed {
                cx.notify();
            }
        });
    } else {
        // Redraw only when the displayed whole second advances.
        let weak = hud.downgrade();
        cx.spawn(async move |cx| {
            let mut last_secs = u64::MAX;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let ok = weak.update(cx, |h, cx| {
                    let secs = h.elapsed().as_secs();
                    if secs != last_secs {
                        last_secs = secs;
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Hud {
    fn elapsed(&self) -> Duration {
        let paused_now = match self.phase {
            HudPhase::Paused { since } => since.elapsed(),
            _ => Duration::ZERO,
        };
        self.started
            .elapsed()
            .saturating_sub(self.paused_total + paused_now)
    }

    /// Close the HUD window and stop the camera feed.
    fn close(handle: AnyWindowHandle, cx: &mut AsyncApp) {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
        let _ = cx.update(super::prompter::close);
        let _ = cx.update(super::camera_bubble::release_feed);
    }

    fn stop(&mut self, handle: AnyWindowHandle, cx: &mut Context<Self>) {
        if self.phase == HudPhase::Busy {
            return;
        }
        let Some(rec) = self.rec.take() else { return };
        self.phase = HudPhase::Busy;
        crate::sound::play(crate::settings::SoundEvent::RecordingStopped, cx);
        let (dir, system, mic, framing) = (
            self.dir.clone(),
            self.opts.system_audio,
            self.opts.mic.is_some(),
            self.target.framing(),
        );
        let phone = matches!(self.target, Target::Phone(_));
        cx.spawn(async move |_, cx| {
            let res = cx.background_spawn(async move { rec.stop() }).await;
            Self::close(handle, cx);
            match res {
                Ok(_) => {
                    let d2 = dir.clone();
                    let imp = cx
                        .background_spawn(async move {
                            if phone {
                                store::import_phone_recording(&d2)
                            } else {
                                store::import_recording(&d2, system, mic, framing)
                            }
                        })
                        .await;
                    match imp {
                        Ok(_) => {
                            let _ = cx.update(|cx| super::preview_card::show(dir, cx));
                        }
                        Err(e) => notify_error(
                            &format!(
                                "The recording was saved to {} but could not be opened: {e}",
                                dir.display()
                            ),
                            cx,
                        ),
                    }
                }
                Err(e) => notify_error(&e.to_string(), cx),
            }
        })
        .detach();
        cx.notify();
    }

    fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let Some(rec) = self.rec.as_mut() else { return };
        let res = match self.phase {
            HudPhase::Recording => rec.pause().map(|_| HudPhase::Paused {
                since: Instant::now(),
            }),
            HudPhase::Paused { since } => rec.resume().map(|_| {
                self.paused_total += since.elapsed();
                HudPhase::Recording
            }),
            HudPhase::Busy => return,
        };
        match res {
            Ok(p) => {
                super::prompter::set_paused(matches!(p, HudPhase::Paused { .. }), cx);
                self.phase = p;
            }
            Err(e) => super::toast::error(e.to_string(), cx),
        }
        cx.notify();
    }

    /// Throw away what was recorded so far and start again with the same target and devices.
    fn restart(&mut self, handle: AnyWindowHandle, cx: &mut Context<Self>) {
        if self.phase == HudPhase::Busy {
            return;
        }
        let Some(rec) = self.rec.take() else { return };
        self.phase = HudPhase::Busy;
        self.confirm_delete = false;
        let (old, target, opts) = (self.dir.clone(), self.target.clone(), self.opts.clone());
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_spawn(async move {
                    let _ = rec.stop();
                    let _ = store::delete(&old);
                    let dir = store::new_capture_dir(SourceKind::Recording)
                        .map_err(|e| format!("Could not create the recording folder: {e}"))?;
                    Recording::start(&target, &dir, &opts)
                        .map(|r| (r, dir))
                        .map_err(|e| e.to_string())
                })
                .await;
            match res {
                Ok((mut rec, dir)) => {
                    let _ = this.update(cx, |h, cx| {
                        if let Some(feed) = rec.take_camera_feed() {
                            h.camera = Some((
                                std::rc::Rc::new(feed),
                                super::camera_bubble::CameraPicture::default(),
                            ));
                        }
                        h.rec = Some(rec);
                        h.dir = dir;
                        h.started = Instant::now();
                        h.paused_total = Duration::ZERO;
                        h.phase = HudPhase::Recording;
                        super::prompter::restart(cx);
                        crate::sound::play(crate::settings::SoundEvent::RecordingStarted, cx);
                        cx.notify();
                    });
                }
                Err(e) => {
                    Self::close(handle, cx);
                    notify_error(
                        &format!("Restart failed: {e}. The earlier take was discarded."),
                        cx,
                    );
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn delete(&mut self, handle: AnyWindowHandle, cx: &mut Context<Self>) {
        if self.phase == HudPhase::Busy {
            return;
        }
        if !self.confirm_delete {
            self.confirm_delete = true;
            cx.notify();
            return;
        }
        let Some(rec) = self.rec.take() else { return };
        self.phase = HudPhase::Busy;
        let dir = self.dir.clone();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_spawn(async move {
                    let _ = rec.stop();
                    store::delete(&dir).map_err(|e| (dir, e))
                })
                .await;
            Self::close(handle, cx);
            let _ = cx.update(|cx| match res {
                Ok(()) => super::toast::success("Recording deleted", cx),
                Err((dir, e)) => {
                    super::toast::error(format!("Could not delete {}: {e}", dir.display()), cx)
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn ctl(
        id: &'static str,
        name: &'static str,
        tip: &'static str,
        color: u32,
        armed: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, AnyWindowHandle, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .relative()
            .size(px(36.))
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(veil(R_CONTROL, Hover::Ink).selected(armed, DANGER))
            .child(motion::swap_in(
                SharedString::from(format!("{id}-{name}")),
                icon(name, 16.0, color),
            ))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                haptic::tap();
                cx.stop_propagation()
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                let handle = window.window_handle();
                f(this, handle, cx)
            }))
    }

    /// The capture bar's tray, carried on into the recording: the record key has become the
    /// running clock, and pressing it stops. Pause, restart and delete sit under it.
    fn strip(&self, cx: &mut Context<Self>) -> Div {
        let secs = self.elapsed().as_secs();
        let paused = matches!(self.phase, HudPhase::Paused { .. });
        let busy = self.phase == HudPhase::Busy;
        // The stop square breathes while recording and rests grey while paused.
        let square = div()
            .size(px(10.))
            .rounded(px(2.5))
            .bg(c(if paused { FAINT } else { DANGER }))
            .with_animation(
                ("tally-breathe", usize::from(paused)),
                Animation::new(Duration::from_millis(1600))
                    .repeat()
                    .with_easing(ease_in_out),
                move |d, t| {
                    if paused {
                        d
                    } else {
                        d.opacity(0.55 + 0.45 * (1. - (2. * t - 1.).abs()))
                    }
                },
            );
        let stop = v_flex()
            .id("hud-stop")
            .relative()
            .w(px(40.))
            .h(px(50.))
            .gap(px(6.))
            .items_center()
            .justify_center()
            .rounded(px(R_CONTROL))
            .raised_on(if theme::is_light() { 0xffffff } else { 0x3a3a3a })
            .cursor_pointer()
            .child(veil(R_CONTROL, Hover::Ink))
            .child(square)
            .child(
                div()
                    .text_size(px(T_SMALL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .font_family(MONO)
                    .text_color(c(if paused { MUTED } else { TEXT }))
                    .child(motion::roll_text(
                        &self.clock_text,
                        "clock",
                        format!("{}:{:02}", secs / 60, secs % 60),
                    )),
            )
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Stop and open").build(window, cx)
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                haptic::play(haptic::Haptic::Edge);
                cx.stop_propagation()
            })
            .on_click(cx.listener(|this, _, window, cx| {
                let handle = window.window_handle();
                this.stop(handle, cx);
            }))
            // The record key turning into the clock: it lands with a small settle.
            .with_animation(
                "hud-stop-in",
                Animation::new(Duration::from_millis(320)).with_easing(ease_out_quint()),
                |d, t| d.opacity(t).mt(px(6. * (1. - t))),
            );
        let rule = div()
            .w(px(24.))
            .h(px(0.))
            .my(px(4.))
            .border_t_1()
            .border_dashed()
            .border_color(style::edge(0x2a, 0x2a));
        v_flex()
            .w(px(STRIP_W))
            .items_center()
            .gap(px(4.))
            .when(busy, |d| d.opacity(0.5))
            .child(icon("grip-horizontal", 14.0, FAINT))
            .child(
                v_flex()
                    .p(px(4.))
                    .gap(px(2.))
                    .items_center()
                    .rounded(px(R_PLATE - 2.))
                    .raised_on(plate_base())
                    .child(stop)
                    .child(rule)
                    .child(Self::ctl(
                        "hud-pause",
                        if paused { "play" } else { "pause" },
                        if paused { "Resume" } else { "Pause" },
                        if paused { TEXT } else { MUTED },
                        false,
                        cx,
                        |this, _, cx| this.toggle_pause(cx),
                    ))
                    .child(Self::ctl(
                        "hud-restart",
                        "rotate-ccw",
                        "Start over",
                        MUTED,
                        false,
                        cx,
                        |this, handle, cx| this.restart(handle, cx),
                    ))
                    .child(Self::ctl(
                        "hud-delete",
                        "trash",
                        if self.confirm_delete {
                            "Click again to delete"
                        } else {
                            "Delete"
                        },
                        if self.confirm_delete { 0xffffff } else { MUTED },
                        self.confirm_delete,
                        cx,
                        |this, handle, cx| this.delete(handle, cx),
                    )),
            )
    }
}

impl Render for Hud {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let strip = self.strip(cx);
        let camera = self.camera.as_ref().map(|(_, pic)| {
            div()
                .size(px(super::camera_bubble::SIDE))
                .flex_none()
                .child(pic.element(16.0))
        });
        let left_edge = self.edge == crate::settings::HudEdge::Left;
        let body = h_flex()
            .id("hud")
            .relative()
            .p(px(6.))
            .gap(px(CAM_GAP))
            .items_center()
            .rounded(px(if camera.is_some() {
                R_SHEET
            } else {
                R_PLATE + 2.
            }))
            .overlaid(BAR_BASE)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, window, _| window.start_window_move()),
            )
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered && this.confirm_delete {
                    this.confirm_delete = false;
                    cx.notify();
                }
            }));
        let body = match (camera, left_edge) {
            (Some(cam), false) => body.child(cam).child(strip),
            (Some(cam), true) => body.child(strip).child(cam),
            (None, _) => body.px_0().py(px(6.)).child(strip),
        };
        div()
            .size_full()
            .font_family(SANS)
            .p(px(HUD_PAD))
            .flex()
            .items_center()
            .justify_center()
            .child(body)
    }
}

pub fn open_capture_bar(cx: &mut App) {
    open_capture_bar_with(CaptureMode::Video, cx);
}

pub fn open_capture_bar_with(mode: CaptureMode, cx: &mut App) {
    let Some(d) = cx.primary_display() else {
        return;
    };
    let b = d.bounds();
    let (w, h) = (860.0, 420.0);
    let origin = point(
        b.origin.x + b.size.width / 2.0 - px(w / 2.0),
        b.origin.y + b.size.height - px(h + 16.0),
    );
    let opts = WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: size(px(w), px(h)),
        })),
        is_movable: true,
        ..Default::default()
    };
    let _ = cx.open_window(opts, |window, cx| {
        native::frameless(window);
        let bar = cx.new(|cx| CaptureBar::new(mode, window, cx));
        if mode == CaptureMode::Web {
            window.focus(&bar.read(cx).web_input.read(cx).focus_handle(cx), cx);
        } else {
            window.focus(&bar.read(cx).focus.clone(), cx);
        }
        bar
    });
    // The bar is a non-activating panel that takes keys on its own. Activating the app would
    // raise the library and editor over the app about to be recorded.
}

#[allow(dead_code)]
fn _state(cx: &App) -> AppState {
    cx.global::<AppState>().clone()
}

// ------------------------------------------------------------------ global shortcuts

/// The live recording HUD, if a recording is running.
fn live_hud(cx: &App) -> Option<Entity<Hud>> {
    let hud = cx.try_global::<ActiveHud>()?.0.as_ref()?.upgrade()?;
    (hud.read(cx).phase != HudPhase::Busy).then_some(hud)
}

pub fn is_recording(cx: &App) -> bool {
    live_hud(cx).is_some()
}

pub fn stop_recording(cx: &mut App) {
    let Some(hud) = live_hud(cx) else { return };
    let handle = cx.windows().into_iter().find(|w| {
        w.downcast::<Hud>()
            .and_then(|h| h.entity(cx).ok())
            .is_some_and(|e| e == hud)
    });
    if let Some(handle) = handle {
        hud.update(cx, |h, cx| h.stop(handle, cx));
    }
}

/// Ask before starting another capture while a recording runs. Stopping saves the recording.
pub fn confirm_stop_recording(cx: &mut App) {
    for w in cx.windows() {
        if let Some(h) = w.downcast::<StopConfirm>() {
            let _ = h.update(cx, |_, window, _| window.activate_window());
            return;
        }
    }
    let (w, h) = (260.0, 170.0);
    let opts = WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(w), px(h)),
            cx,
        ))),
        focus: true,
        ..Default::default()
    };
    let _ = cx.open_window(opts, |window, cx| {
        native::frameless(window);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.new(|_| StopConfirm { focus })
    });
    // A non-activating panel, like the bar: keep Cue's other windows where they are.
}

struct StopConfirm {
    focus: FocusHandle,
}

impl Render for StopConfirm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let btn = |id: &'static str, label: &'static str, bg: u32| {
            div()
                .id(id)
                .h(px(30.))
                .w_full()
                .rounded(px(R_CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .raised_on(bg)
                // White on the red fill; theme text on the neutral one.
                .text_color(c(if bg == SIGNAL { ON_ACCENT } else { TEXT }))
                .text_size(px(T_BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, _| haptic::tap())
                .child(veil(
                    R_CONTROL,
                    if bg == SIGNAL {
                        Hover::Wash(raw(0xffffff))
                    } else {
                        Hover::Ink
                    },
                ))
                .child(label)
        };
        v_flex()
            .id("stop-confirm")
            .font_family(SANS)
            .track_focus(&self.focus)
            .size_full()
            .p(px(14.))
            .gap(px(8.))
            .rounded(px(R_SHEET - 4.))
            .overlaid(BAR_BASE)
            .text_color(c(TEXT))
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, window, _| {
                if e.keystroke.key == "escape" {
                    window.remove_window();
                }
            }))
            .child(
                div()
                    .text_size(px(T_LABEL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Stop current recording?"),
            )
            .child(
                div()
                    .text_size(px(T_BODY))
                    .text_color(c(MUTED))
                    .child("A screen recording is already in progress. Stop it before starting another capture."),
            )
            .child(div().flex_1())
            .child(btn("sc-stop", "Stop Recording", SIGNAL).on_click(cx.listener(
                |_, _, window, cx| {
                    window.remove_window();
                    stop_recording(cx);
                },
            )))
            .child(btn("sc-keep", "Keep Recording", STACK).on_click(cx.listener(
                |_, _, window, _| window.remove_window(),
            )))
    }
}

pub fn handle_hotkey(action: crate::hotkeys::Action, cx: &mut App) {
    use crate::hotkeys::Action as A;
    let (system_audio, keys) = cx.try_global::<AppSettings>().map_or((false, true), |s| {
        (s.settings.system_audio, s.settings.record_keys)
    });
    let job = |mode| PickJob {
        mode,
        opts: RecordOptions {
            fps: 60,
            system_audio,
            keys,
            ..Default::default()
        },
        countdown: 0,
        purpose: PickPurpose::Capture,
    };
    match action {
        A::ShowBar => open_capture_bar(cx),
        A::StopRecording => stop_recording(cx),
        A::CaptureText => {
            let mut job = job(CaptureMode::Screenshot);
            job.purpose = PickPurpose::Text;
            picker::open(PickKind::Area, job, cx);
        }
        // No picker: the display under the pointer, right away.
        A::ScreenshotDisplay | A::RecordDisplay => {
            let Some(screen) = crate::screens::Screen::under_pointer() else {
                return super::toast::error(
                    "No display found to capture. Check that a display is connected, then try again.",
                    cx,
                );
            };
            let target = Target::Display(screen.id);
            if action == A::RecordDisplay {
                run_recording(target, job(CaptureMode::Video).opts, cx)
            } else {
                run_screenshot(target, cx)
            }
        }
        A::ScreenshotWindow => picker::open(PickKind::Window, job(CaptureMode::Screenshot), cx),
        A::ScreenshotArea => picker::open(PickKind::Area, job(CaptureMode::Screenshot), cx),
        A::RecordArea => picker::open(PickKind::Area, job(CaptureMode::Video), cx),
    }
}
