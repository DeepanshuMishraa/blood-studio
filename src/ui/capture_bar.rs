//! Floating capture bar, window picker, countdown, area selector and recording HUD.

use super::*;
use crate::app::AppState;
use crate::media::{self, Devices, RecordOptions, Recording, Target};
use crate::project::SourceKind;
use crate::settings::{AppSettings, SoundEvent};
use crate::sound;
use crate::store;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use std::time::{Duration, Instant};

// Capture overlay tokens (dark).
const BAR_BASE: u32 = 0x18181b;
const BAR_STACK: u32 = 0x09090b;
const BAR_BORDER: u32 = 0x3f3f46;
const BAR_HOVER: u32 = 0x27272a;
const BAR_OPEN: u32 = 0x52525b;
const ICON_IDLE: u32 = 0xa1a1aa;
const MOD_BASE: u32 = 0x052f4a; // active modifier base
const MOD_HOVER: u32 = 0x0069a8; // active modifier base (hover)
const MOD_ICON: u32 = 0x00bcff; // active modifier icon & text
const MODE_ON: u32 = 0x4cb4ff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureMode {
    Screenshot,
    Video,
    Web,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarMenu {
    Camera,
    Mic,
    Timer,
    Windows,
}

pub struct CaptureBar {
    mode: CaptureMode,
    devices: Devices,
    devices_error: Option<String>,
    camera: Option<String>,
    mic: Option<String>,
    system_audio: bool,
    timer: u32,
    menu: Option<BarMenu>,
    busy: Option<String>,
    web_input: Entity<gpui_kit::component::input::InputState>,
    focus: FocusHandle,
}

impl CaptureBar {
    pub fn new(mode: CaptureMode, window: &mut Window, cx: &mut Context<Self>) -> CaptureBar {
        let web_input = cx.new(|cx| {
            gpui_kit::component::input::InputState::new(window, cx)
                .placeholder("https://example.com")
        });
        let timer = cx
            .try_global::<AppSettings>()
            .map(|s| s.settings.countdown)
            .unwrap_or(0);
        let mut bar = CaptureBar {
            mode,
            devices: Devices::default(),
            devices_error: None,
            camera: None,
            mic: None,
            system_audio: false,
            timer,
            menu: None,
            busy: None,
            web_input,
            focus: cx.focus_handle(),
        };
        bar.refresh_devices(cx);
        bar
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

    fn primary_display(&self) -> Option<u32> {
        self.devices
            .displays
            .iter()
            .find(|d| d.x == 0.0 && d.y == 0.0)
            .or_else(|| self.devices.displays.first())
            .map(|d| d.id)
    }

    fn opts(&self) -> RecordOptions {
        RecordOptions {
            camera: self.camera.clone(),
            mic: self.mic.clone(),
            system_audio: self.system_audio,
            fps: 60,
        }
    }

    fn begin(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let (mode, opts, timer) = (self.mode, self.opts(), self.timer);
        // Close the bar first so it isn't in the capture.
        window.remove_window();
        start_after_countdown(timer, cx, move |cx| match mode {
            CaptureMode::Screenshot => run_screenshot(target, cx),
            CaptureMode::Video => run_recording(target, opts, cx),
            CaptureMode::Web => {}
        });
    }

    fn toggle_menu(&mut self, m: BarMenu, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(m) { None } else { Some(m) };
        cx.notify();
    }

    fn mode_btn(
        &self,
        id: &'static str,
        name: &'static str,
        tip: &'static str,
        mode: CaptureMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let on = self.mode == mode;
        div()
            .id(id)
            .size(px(42.))
            .rounded(px(10.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if on { c(MODE_ON) } else { ca(0x00000000) })
            .when(!on, |d| d.hover(|s| s.bg(c(BAR_HOVER))))
            .active(|s| s.opacity(0.85))
            .child(icon(name, 18.0, if on { 0xffffff } else { 0xd4d4d8 }))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.mode = mode;
                this.menu = None;
                cx.notify();
            }))
    }

    /// Icon with a caption underneath (Display / Window / Area / Timer).
    #[allow(clippy::too_many_arguments)]
    fn target_btn(
        &self,
        id: &'static str,
        name: &'static str,
        label: String,
        on: bool,
        open: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let fg = if on { MOD_ICON } else { ICON_IDLE };
        v_flex()
            .id(id)
            .w(px(58.))
            .h(px(44.))
            .items_center()
            .justify_center()
            .gap(px(3.))
            .rounded(px(9.))
            .cursor_pointer()
            .bg(if open {
                c(BAR_OPEN)
            } else if on {
                c(MOD_BASE)
            } else {
                ca(0x00000000)
            })
            .hover(move |s| {
                s.bg(c(if open {
                    BAR_OPEN
                } else if on {
                    MOD_HOVER
                } else {
                    BAR_HOVER
                }))
            })
            .active(|s| s.opacity(0.8))
            .child(icon(name, 17.0, fg))
            .child(
                div()
                    .text_size(px(11.))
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
        div()
            .id(id)
            .w(px(50.))
            .h(px(44.))
            .rounded(px(9.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if open {
                c(BAR_OPEN)
            } else if on {
                c(MOD_BASE)
            } else {
                ca(0x00000000)
            })
            .hover(move |s| {
                s.bg(c(if open {
                    BAR_OPEN
                } else if on {
                    MOD_HOVER
                } else {
                    BAR_HOVER
                }))
            })
            .active(|s| s.opacity(0.8))
            .child(icon(
                name,
                19.0,
                if open {
                    0xffffff
                } else if on {
                    MOD_ICON
                } else {
                    0x71717a
                },
            ))
            .when(!open, |d| {
                d.tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx)
                })
            })
            .on_click(cx.listener(move |this, _, window, cx| f(this, window, cx)))
    }

    fn menu_item(&self, id: impl Into<ElementId>, label: String, checked: bool) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(30.))
            .px(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(TEXT))
            .cursor_pointer()
            .rounded(px(6.))
            .hover(|s| s.bg(c(BAR_HOVER)))
            .active(|s| s.bg(c(BAR_BORDER)))
            .child(
                div()
                    .max_w(px(230.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(label),
            )
            .when(checked, |d| d.child(icon("check", 13.0, MUTED)))
    }

    fn sep(&self) -> Div {
        div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(c(BAR_HOVER))
    }

    /// Popover anchored above its button.
    fn popover(body: impl IntoElement, align_right: bool) -> impl IntoElement {
        div()
            .absolute()
            .bottom(px(54.))
            .when(align_right, |d| d.right(px(-6.)))
            .when(!align_right, |d| d.left(px(-6.)))
            .child(
                div()
                    .p(px(5.))
                    .rounded(px(12.))
                    .bg(c(BAR_STACK))
                    .border_1()
                    .border_color(c(BAR_HOVER))
                    .shadow_lg()
                    .child(body),
            )
            .with_animation(
                "pop-in",
                Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()),
                |d, t| d.opacity(t).mb(px(-6.0 * (1.0 - t))),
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
                            cx.notify();
                        }),
                    ));
                }
                v.child(self.sep())
                    .child(
                        self.menu_item("cam-preview", "Show preview".into(), false)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.menu = None;
                                if let Some(id) = this
                                    .camera
                                    .clone()
                                    .or_else(|| this.devices.cameras.first().map(|d| d.id.clone()))
                                {
                                    show_camera_preview(id, cx);
                                }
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
            BarMenu::Windows => {
                let mut v = v_flex()
                    .id("win-list")
                    .w(px(300.))
                    .max_h(px(280.))
                    .overflow_y_scroll();
                if self.devices.windows.is_empty() {
                    v = v.child(
                        div()
                            .p_3()
                            .text_size(px(12.))
                            .text_color(c(MUTED))
                            .child("No capturable windows found. Grant Screen Recording access in System Settings, then reopen the bar."),
                    );
                }
                for (i, w) in self.devices.windows.iter().enumerate() {
                    let id = w.id;
                    let label = if w.title.is_empty() {
                        w.app.clone()
                    } else {
                        format!("{} \u{2014} {}", w.app, w.title)
                    };
                    v = v.child(
                        self.menu_item(("win", i), label, false)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.begin(Target::Window(id), window, cx)
                            })),
                    );
                }
                v.into_any_element()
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
        let vdiv = || {
            div()
                .w(px(1.5))
                .h(px(22.))
                .mx(px(6.))
                .rounded_full()
                .bg(c(BAR_BORDER))
        };
        let menu = self.menu;
        let timer_label = if self.timer == 0 {
            "Timer".to_string()
        } else {
            format!("{}s", self.timer)
        };
        let timer_btn = self.target_btn(
            "t-timer",
            "timer",
            timer_label,
            self.timer > 0,
            menu == Some(BarMenu::Timer),
            cx,
            |this, _, cx| this.toggle_menu(BarMenu::Timer, cx),
        );
        let bar = h_flex()
            .id("capture-bar")
            .h(px(60.))
            .px(px(6.))
            .gap(px(2.))
            .items_center()
            .rounded(px(16.))
            .bg(c(BAR_BASE))
            .border_1()
            .border_color(c(BAR_BORDER))
            .shadow_lg()
            .child(
                h_flex()
                    .gap(px(2.))
                    .p(px(4.))
                    .rounded(px(13.))
                    .bg(c(BAR_STACK))
                    .child(self.mode_btn("m-shot", "image", "Screenshot", CaptureMode::Screenshot, cx))
                    .child(self.mode_btn("m-video", "video", "Screen recording", CaptureMode::Video, cx))
                    .child(self.mode_btn("m-web", "globe", "Web page", CaptureMode::Web, cx)),
            )
            .child(vdiv())
            .when(self.mode != CaptureMode::Web, |d| {
                let window_btn = self.target_btn(
                    "t-window",
                    "app-window",
                    "Window".into(),
                    false,
                    menu == Some(BarMenu::Windows),
                    cx,
                    |this, _, cx| {
                        this.toggle_menu(BarMenu::Windows, cx);
                        this.refresh_devices(cx);
                    },
                );
                d.child(self.target_btn("t-display", "monitor", "Display".into(), false, false, cx, |this, window, cx| {
                    if let Some(id) = this.primary_display() {
                        this.begin(Target::Display(id), window, cx);
                    } else {
                        this.devices_error = Some("No display found. Grant Screen Recording access in System Settings, then reopen the bar.".into());
                        cx.notify();
                    }
                }))
                .child(self.anchored(window_btn, BarMenu::Windows, false, cx))
                .child(self.target_btn("t-area", "scan", "Area".into(), false, false, cx, |this, window, cx| {
                    let (mode, opts, display, timer) = (this.mode, this.opts(), this.primary_display(), this.timer);
                    if let Some(display) = display {
                        window.remove_window();
                        open_area_selector(display, mode, opts, timer, cx);
                    }
                }))
            })
            .when(self.mode == CaptureMode::Web, |d| {
                d.child(div().w(px(300.)).child(gpui_kit::component::input::Input::new(&self.web_input)))
                    .child(
                        div()
                            .id("web-go")
                            .h(px(34.))
                            .px_3()
                            .ml_1()
                            .rounded(px(9.))
                            .flex()
                            .items_center()
                            .bg(c(MODE_ON))
                            .text_color(c(0xffffff))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .active(|s| s.opacity(0.75))
                            .child("Capture page")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let url = this.web_input.read(cx).value().to_string();
                                this.begin_web(url, window, cx);
                            })),
                    )
            })
            .child(vdiv())
            .when(video, |d| {
                let cam = self.icon_btn(
                    "b-cam",
                    if self.camera.is_some() { "video" } else { "video-off" },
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
                d.child(self.anchored(cam, BarMenu::Camera, false, cx))
                    .child(self.anchored(mic, BarMenu::Mic, false, cx))
                    .child(self.icon_btn(
                        "b-sys",
                        if self.system_audio { "volume-2" } else { "volume-x" },
                        if self.system_audio { "System audio on" } else { "System audio off" },
                        self.system_audio,
                        false,
                        cx,
                        |this, _, cx| {
                            this.system_audio = !this.system_audio;
                            this.menu = None;
                            cx.notify();
                        },
                    ))
                    .child(vdiv())
            })
            .child(self.anchored(timer_btn, BarMenu::Timer, true, cx))
            .child(vdiv())
            .child(
                div()
                    .id("b-close")
                    .size(px(40.))
                    .rounded(px(9.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(c(BAR_HOVER)))
                    .active(|s| s.opacity(0.7))
                    .child(icon("x", 19.0, 0xd4d4d8))
                    .on_click(cx.listener(|_, _, window, _| window.remove_window())),
            );

        let status = self.busy.clone().or_else(|| self.devices_error.clone());
        div()
            .id("bar-root")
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
                    if this.menu.is_some() {
                        this.menu = None;
                        cx.notify();
                    } else {
                        window.remove_window();
                    }
                }
            }))
            .children(status.map(|s| {
                div()
                    .mb_2()
                    .max_w(px(560.))
                    .px_3()
                    .py_2()
                    .rounded(px(10.))
                    .bg(c(BAR_STACK))
                    .border_1()
                    .border_color(c(BAR_HOVER))
                    .text_size(px(12.))
                    .text_color(c(TEXT))
                    .child(s)
            }))
            .child(bar.with_animation(
                "bar-in",
                Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()),
                |d, t| d.opacity(t).mb(px(-14.0 * (1.0 - t))),
            ))
    }
}

impl CaptureBar {
    fn begin_web(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let url = if url.starts_with("http") {
            url
        } else {
            format!("https://{url}")
        };
        window.remove_window();
        run_web(url, cx);
    }
}

// ------------------------------------------------------------------ countdown

/// Run `then` after a visible countdown of `secs` seconds (ticking each second). 0 runs it right away
/// (after a short pause so closing windows aren't captured). Cancelling skips `then`.
pub fn start_after_countdown(secs: u32, cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    if secs == 0 {
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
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
    let side = 168.0;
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
            .child(
                v_flex()
                    .id("countdown-card")
                    .size(px(150.))
                    .rounded(px(36.))
                    .bg(ca(0x18181be6))
                    .border_1()
                    .border_color(c(BAR_BORDER))
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancelled = true;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(64.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(0xffffff))
                            .child(format!("{n}"))
                            .with_animation(
                                ("tick", n as usize),
                                Animation::new(Duration::from_millis(420))
                                    .with_easing(ease_out_quint()),
                                |d, t| d.opacity(0.35 + 0.65 * t).mt(px(10.0 * (1.0 - t))),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(c(MUTED))
                            .child("Click or Esc to cancel"),
                    ),
            )
    }
}

// ------------------------------------------------------------------ orchestration

fn run_screenshot(target: Target, cx: &mut App) {
    cx.spawn(async move |cx| {
        let dir = match store::new_capture_dir(SourceKind::Screenshot) {
            Ok(d) => d,
            Err(e) => {
                return notify_error(&format!("Could not create the capture folder: {e}"), &cx);
            }
        };
        let out = store::screenshot_file(&dir);
        let t2 = target.clone();
        let res = cx
            .background_spawn(async move { media::screenshot(&t2, &out) })
            .await;
        match res {
            Ok((w, h)) => match store::import_screenshot(&dir, w, h) {
                Ok(_) => {
                    let _ = cx.update(|cx| {
                        crate::sound::play(crate::settings::SoundEvent::Screenshot, cx);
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

fn run_web(url: String, cx: &mut App) {
    cx.spawn(async move |cx| {
        let dir = match store::new_capture_dir(SourceKind::Screenshot) {
            Ok(d) => d,
            Err(e) => {
                return notify_error(&format!("Could not create the capture folder: {e}"), &cx);
            }
        };
        let out = store::screenshot_file(&dir);
        let res = cx
            .background_spawn(async move { media::webshot(&url, &out) })
            .await;
        match res {
            Ok((w, h)) => match store::import_screenshot(&dir, w, h) {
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
    let _ = cx.update(|cx| {
        let opts = WindowOptions {
            titlebar: None,
            kind: WindowKind::PopUp,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(480.), px(180.)),
                cx,
            ))),
            ..Default::default()
        };
        let _ = cx.open_window(opts, move |_, cx| cx.new(|_| ErrorBox { msg: msg.clone() }));
    });
}

struct ErrorBox {
    msg: String,
}

impl Render for ErrorBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_5()
            .gap_3()
            .bg(c(0x1d1d20))
            .text_color(c(TEXT))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Capture didn't work"),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(c(MUTED))
                    .child(self.msg.clone()),
            )
            .child(div().flex_1())
            .child(
                h_flex().justify_end().child(
                    div()
                        .id("err-ok")
                        .h(px(30.))
                        .px_4()
                        .rounded(px(9.))
                        .flex()
                        .items_center()
                        .bg(c(ACCENT))
                        .text_color(c(0x04141e))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .child("OK")
                        .on_click(cx.listener(|_, _, window, _| window.remove_window())),
                ),
            )
    }
}

fn show_camera_preview(camera_id: String, cx: &mut App) {
    cx.spawn(async move |cx| {
        let out = std::env::temp_dir().join("rec-camera-preview.png");
        let o2 = out.clone();
        let res = cx
            .background_spawn(async move {
                std::process::Command::new(media::helper_path()).args(["camera-preview", "--camera", &camera_id, "--out"]).arg(&o2).output()
            })
            .await;
        if res.is_ok() && out.exists() {
            let _ = std::process::Command::new("open").arg(&out).spawn();
        } else {
            notify_error("The camera preview could not start. Check Camera access in System Settings > Privacy & Security.", &cx);
        }
    })
    .detach();
}

// ------------------------------------------------------------------ recording HUD

fn run_recording(target: Target, opts: RecordOptions, cx: &mut App) {
    let dir = match store::new_capture_dir(SourceKind::Recording) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("capture folder: {e}");
            return;
        }
    };
    let (system, mic) = (opts.system_audio, opts.mic.is_some());
    cx.spawn(async move |cx| {
        let d2 = dir.clone();
        let res = cx
            .background_spawn(async move { Recording::start(&target, &d2, &opts) })
            .await;
        match res {
            Ok(rec) => {
                let _ = cx.update(|cx| {
                    crate::sound::play(crate::settings::SoundEvent::RecordingStarted, cx);
                    open_hud(rec, dir, system, mic, cx)
                });
            }
            Err(e) => notify_error(&e.to_string(), &cx),
        }
    })
    .detach();
}

/// The live recording HUD, so a global shortcut can stop it.
pub struct ActiveHud(pub Option<WeakEntity<Hud>>);
impl Global for ActiveHud {}

pub struct Hud {
    rec: Option<Recording>,
    dir: std::path::PathBuf,
    started: Instant,
    system: bool,
    mic: bool,
    stopping: bool,
}

fn open_hud(rec: Recording, dir: std::path::PathBuf, system: bool, mic: bool, cx: &mut App) {
    let bounds = cx
        .primary_display()
        .map(|d| d.bounds())
        .unwrap_or(Bounds::centered(None, size(px(1440.), px(900.)), cx));
    let (w, h) = (190.0, 52.0);
    let origin = point(
        bounds.origin.x + bounds.size.width / 2.0 - px(w / 2.0),
        bounds.origin.y + bounds.size.height - px(h + 28.0),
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
    let mut rec = Some(rec);
    let _ = cx.open_window(opts, move |window, cx| {
        let hud = cx.new(|_| Hud {
            rec: rec.take(),
            dir: dir.clone(),
            started: Instant::now(),
            system,
            mic,
            stopping: false,
        });
        cx.set_global(ActiveHud(Some(hud.downgrade())));
        let h2 = hud.clone();
        window.on_window_should_close(cx, move |_, cx| {
            h2.update(cx, |_, _| {});
            true
        });
        // Redraw every 250 ms for the clock.
        let weak = hud.downgrade();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if weak.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        hud
    });
}

impl Hud {
    fn stop(&mut self, handle: AnyWindowHandle, cx: &mut Context<Self>) {
        if self.stopping {
            return;
        }
        self.stopping = true;
        let Some(rec) = self.rec.take() else { return };
        crate::sound::play(crate::settings::SoundEvent::RecordingStopped, cx);
        let (dir, system, mic) = (self.dir.clone(), self.system, self.mic);
        cx.spawn(async move |_, cx| {
            let res = cx.background_spawn(async move { rec.stop() }).await;
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            match res {
                Ok(_) => {
                    let d2 = dir.clone();
                    let imp = cx
                        .background_spawn(async move { store::import_recording(&d2, system, mic) })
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
                            &cx,
                        ),
                    }
                }
                Err(e) => notify_error(&e.to_string(), &cx),
            }
        })
        .detach();
        cx.notify();
    }
}

impl Render for Hud {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let secs = self.started.elapsed().as_secs();
        let blink = (self.started.elapsed().as_millis() / 500) % 2 == 0;
        h_flex()
            .size_full()
            .px(px(10.))
            .gap_3()
            .items_center()
            .rounded(px(26.))
            .bg(c(0x1b1b1e))
            .border_1()
            .border_color(c(0x303034))
            .text_color(c(TEXT))
            .child(div().size(px(10.)).rounded_full().bg(c(if blink {
                0xef4444
            } else {
                0x7f1d1d
            })))
            .child(
                div()
                    .w(px(50.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("{}:{:02}", secs / 60, secs % 60)),
            )
            .child(
                div()
                    .id("hud-stop")
                    .h(px(34.))
                    .px_4()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .bg(c(0xef4444))
                    .text_color(c(0xffffff))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .child(if self.stopping { "Saving…" } else { "Stop" })
                    .on_click(cx.listener(|this, _, window, cx| {
                        let handle = window.window_handle();
                        this.stop(handle, cx);
                    })),
            )
    }
}

// ------------------------------------------------------------------ area selector

struct AreaSelector {
    display: u32,
    mode: CaptureMode,
    opts: RecordOptions,
    countdown: u32,
    start: Option<Point<Pixels>>,
    cur: Option<Point<Pixels>>,
    focus: FocusHandle,
}

fn open_area_selector(
    display: u32,
    mode: CaptureMode,
    opts: RecordOptions,
    countdown: u32,
    cx: &mut App,
) {
    let Some(d) = cx.primary_display() else {
        return;
    };
    let opts_w = WindowOptions {
        titlebar: None,
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(d.bounds())),
        ..Default::default()
    };
    let _ = cx.open_window(opts_w, move |window, cx| {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.new(|_| AreaSelector {
            display,
            mode,
            opts: opts.clone(),
            countdown,
            start: None,
            cur: None,
            focus,
        })
    });
}

impl AreaSelector {
    fn rect(&self) -> Option<(f32, f32, f32, f32)> {
        let (a, b) = (self.start?, self.cur?);
        let (x0, y0) = (
            f32::from(a.x).min(f32::from(b.x)),
            f32::from(a.y).min(f32::from(b.y)),
        );
        Some((
            x0,
            y0,
            (f32::from(a.x) - f32::from(b.x)).abs(),
            (f32::from(a.y) - f32::from(b.y)).abs(),
        ))
    }
}

impl Render for AreaSelector {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rect = self.rect();
        div()
            .id("area")
            .size_full()
            .track_focus(&self.focus)
            .cursor_crosshair()
            .bg(ca(if rect.is_none() {
                0x00000040
            } else {
                0x00000000
            }))
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, window, _| {
                if e.keystroke.key == "escape" {
                    window.remove_window();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.start = Some(e.position);
                    this.cur = Some(e.position);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.start.is_some() {
                    this.cur = Some(e.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    let Some((x, y, w, h)) = this.rect() else {
                        return;
                    };
                    if w < 24.0 || h < 24.0 {
                        this.start = None;
                        this.cur = None;
                        cx.notify();
                        return;
                    }
                    let target = Target::Area {
                        display: this.display,
                        x,
                        y,
                        w,
                        h,
                    };
                    let (mode, opts, secs) = (this.mode, this.opts.clone(), this.countdown);
                    window.remove_window();
                    start_after_countdown(secs, cx, move |cx| match mode {
                        CaptureMode::Screenshot => run_screenshot(target, cx),
                        _ => run_recording(target, opts, cx),
                    });
                }),
            )
            .children(rect.map(|(x, y, w, h)| {
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .border_2()
                    .border_color(c(ACCENT))
                    .bg(ca(0x19a1f214))
                    .child(
                        div()
                            .absolute()
                            .left(px(4.))
                            .top(px(-22.))
                            .px_2()
                            .rounded(px(6.))
                            .bg(c(0x0c0c0e))
                            .text_size(px(11.))
                            .text_color(c(TEXT))
                            .child(format!("{} x {}", w as i32, h as i32)),
                    )
            }))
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
    let (w, h) = (860.0, 380.0);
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
        is_movable: false,
        ..Default::default()
    };
    let _ = cx.open_window(opts, |window, cx| {
        let bar = cx.new(|cx| CaptureBar::new(mode, window, cx));
        window.focus(&bar.read(cx).focus.clone(), cx);
        bar
    });
}

#[allow(dead_code)]
fn _state(cx: &App) -> AppState {
    cx.global::<AppState>().clone()
}

// ------------------------------------------------------------------ global shortcuts

fn primary_display_blocking() -> Result<u32, String> {
    let d = media::list_devices().map_err(|e| e.to_string())?;
    d.displays
        .iter()
        .find(|d| d.x == 0.0 && d.y == 0.0)
        .or_else(|| d.displays.first())
        .map(|d| d.id)
        .ok_or_else(|| {
            "No display found. Grant Screen Recording access in System Settings.".to_string()
        })
}

/// The live recording HUD, if a recording is running.
fn live_hud(cx: &App) -> Option<Entity<Hud>> {
    let hud = cx.try_global::<ActiveHud>()?.0.as_ref()?.upgrade()?;
    (!hud.read(cx).stopping).then_some(hud)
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
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.new(|_| StopConfirm { focus })
    });
    cx.activate(true);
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
                .rounded(px(9.))
                .flex()
                .items_center()
                .justify_center()
                .bg(c(bg))
                .text_color(c(0xffffff))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .active(|s| s.opacity(0.75))
                .child(label)
        };
        v_flex()
            .id("stop-confirm")
            .track_focus(&self.focus)
            .size_full()
            .p(px(14.))
            .gap(px(8.))
            .rounded(px(16.))
            .bg(ca(0x1b1b1ef2))
            .border_1()
            .border_color(c(BAR_BORDER))
            .text_color(c(TEXT))
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, window, _| {
                if e.keystroke.key == "escape" {
                    window.remove_window();
                }
            }))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Stop current recording?"),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(c(MUTED))
                    .child("A screen recording is already in progress. Stop it before starting another capture."),
            )
            .child(div().flex_1())
            .child(btn("sc-stop", "Stop Recording", DANGER).on_click(cx.listener(
                |_, _, window, cx| {
                    window.remove_window();
                    stop_recording(cx);
                },
            )))
            .child(btn("sc-keep", "Keep Recording", 0x3f3f46).on_click(cx.listener(
                |_, _, window, _| window.remove_window(),
            )))
    }
}

pub fn handle_hotkey(action: crate::hotkeys::Action, cx: &mut App) {
    use crate::hotkeys::Action as A;
    let opts = RecordOptions {
        fps: 60,
        ..Default::default()
    };
    match action {
        A::ShowBar => open_capture_bar(cx),
        A::StopRecording => stop_recording(cx),
        A::ScreenshotDisplay | A::RecordDisplay => {
            let video = action == A::RecordDisplay;
            cx.spawn(async move |cx| {
                match cx
                    .background_spawn(async { primary_display_blocking() })
                    .await
                {
                    Ok(id) => {
                        let _ = cx.update(|cx| {
                            if video {
                                run_recording(Target::Display(id), opts, cx)
                            } else {
                                run_screenshot(Target::Display(id), cx)
                            }
                        });
                    }
                    Err(e) => notify_error(&e, &cx),
                }
            })
            .detach();
        }
        A::ScreenshotWindow => {
            cx.spawn(async move |cx| {
                match cx
                    .background_spawn(async { media::frontmost_window() })
                    .await
                {
                    Ok(id) => {
                        let _ = cx.update(|cx| run_screenshot(Target::Window(id), cx));
                    }
                    Err(e) => notify_error(&e.to_string(), &cx),
                }
            })
            .detach();
        }
        A::ScreenshotArea | A::RecordArea => {
            let mode = if action == A::RecordArea {
                CaptureMode::Video
            } else {
                CaptureMode::Screenshot
            };
            cx.spawn(async move |cx| {
                match cx
                    .background_spawn(async { primary_display_blocking() })
                    .await
                {
                    Ok(id) => {
                        let _ = cx.update(|cx| open_area_selector(id, mode, opts, 0, cx));
                    }
                    Err(e) => notify_error(&e, &cx),
                }
            })
            .detach();
        }
    }
}
