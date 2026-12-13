mod app;
mod camera;
mod captions;
mod clipboard;
mod cursor;
mod device;
mod export;
mod fetch;
mod hotkeys;
mod keys;
mod legacy;
mod mcp;
mod media;
mod menubar;
mod pair;
mod phone;
mod preview;
mod project;
mod prompter;
mod render;
mod resources;
mod screens;
mod settings;
mod sound;
mod store;
mod timeline;
mod ui;
mod upload;

use gpui_kit::*;
use std::path::{Path, PathBuf};

actions!(cue, [Quit]);

/// Kit windows host a Base Root. The editor or library is its content.
fn window_content<V: Render>(window: AnyWindowHandle, cx: &App) -> Option<Entity<V>> {
    window
        .read(cx, |root: Entity<base::Root>, cx| {
            root.read(cx).view().clone().downcast::<V>().ok()
        })
        .ok()
        .flatten()
}

fn editor_for(dir: &Path, cx: &App) -> Option<(AnyWindowHandle, Entity<ui::editor::Editor>)> {
    cx.windows().into_iter().find_map(|window| {
        let editor = window_content::<ui::editor::Editor>(window, cx)?;
        (editor.read(cx).dir == dir).then_some((window, editor))
    })
}

pub fn open_editor(dir: PathBuf, cx: &mut App) {
    cx.spawn(async move |cx| {
        if let Err(error) = open_editor_async(dir, cx).await {
            cx.update(|cx| ui::toast::error(error, cx));
        }
    })
    .detach();
}

async fn open_editor_async(dir: PathBuf, cx: &mut AsyncApp) -> Result<(), String> {
    fn activate(dir: &Path, cx: &mut App) -> Option<Result<(), String>> {
        let (window, _) = editor_for(dir, cx)?;
        Some(
            window
                .update(cx, |_, window, _| window.activate_window())
                .map_err(|e| e.to_string()),
        )
    }
    if let Some(result) = cx.update(|cx| activate(&dir, cx)) {
        return result;
    }
    let (dir, project) = cx
        .background_spawn(async move {
            let project = store::load(&dir);
            (dir, project)
        })
        .await;
    cx.update(|cx| {
        // A second request may have opened it while this one was loading.
        if let Some(result) = activate(&dir, cx) {
            return result;
        }
        show_editor(dir, project?, cx)
    })
}

fn show_editor(dir: PathBuf, project: project::Project, cx: &mut App) -> Result<(), String> {
    let opts = WindowOptions {
        titlebar: Some(TitlebarOptions {
            appears_transparent: true,
            // Centred on the editor's 52pt top bar, level with the title.
            traffic_light_position: Some(point(px(18.), px(19.))),
            title: None,
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1280.), px(860.)),
            cx,
        ))),
        window_background: WindowBackgroundAppearance::Blurred,
        ..Default::default()
    };
    open_window(opts, cx, move |window, cx| {
        ui::theme::watch(window);
        cx.new(|cx| ui::editor::Editor::new(dir, project, window, cx))
    })
    .map(|_| ())
    .map_err(|e| format!("Could not open the editor window: {e}. The project is still saved."))
}

fn open_library(cx: &mut App) {
    let opts = WindowOptions {
        titlebar: Some(TitlebarOptions {
            appears_transparent: true,
            // Centred on the library's 52pt toolbar.
            traffic_light_position: Some(point(px(18.), px(19.))),
            title: None,
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1180.), px(780.)),
            cx,
        ))),
        window_background: WindowBackgroundAppearance::Blurred,
        ..Default::default()
    };
    open_window(opts, cx, |window, cx| {
        ui::theme::watch(window);
        cx.new(|cx| ui::library::Library::new(window, cx))
    })
    .expect("failed to open library window");
}

fn handle_menu(action: menubar::MenuAction, cx: &mut App) {
    use menubar::MenuAction as M;
    use settings::GlobalAction as G;
    let starts_capture =
        matches!(action, M::Bar(_) | M::Global(_)) && action != M::Global(G::StopRecording);
    if starts_capture && ui::capture_bar::is_recording(cx) {
        return ui::capture_bar::confirm_stop_recording(cx);
    }
    match action {
        M::OpenLibrary => {
            let existing = cx
                .windows()
                .into_iter()
                .find(|w| window_content::<ui::library::Library>(*w, cx).is_some());
            match existing {
                Some(w) => {
                    let _ = w.update(cx, |_, window, _| window.activate_window());
                }
                None => open_library(cx),
            }
            cx.activate(true);
        }
        M::Bar(mode) => ui::capture_bar::open_capture_bar_with(mode, cx),
        M::Global(g) => ui::capture_bar::handle_hotkey(g, cx),
        M::About => menubar::show_about(),
        M::Settings => {
            ui::settings::open_settings(cx);
            cx.activate(true);
        }
        M::Quit => cx.quit(),
    }
}

fn sync_menu(cx: &App) {
    if let Some(app) = cx.try_global::<settings::AppSettings>() {
        menubar::sync(&app.settings, ui::capture_bar::is_recording(cx));
    }
}

fn main() {
    legacy::migrate();
    let arg = std::env::args().nth(1);
    application()
        .with_assets(app::AppAssets::new())
        .run(move |cx| {
            init(cx);
            ui::style::install_fonts(cx);
            // ⌘Q quits from any Cue window, and from the app menu when Cue is frontmost.
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
            cx.set_menus(vec![Menu {
                name: "Cue".into(),
                items: vec![MenuItem::action("Quit Cue", Quit)],
                disabled: false,
            }]);
            cx.set_global(app::AppState::new());
            app::ensure_thumbs(cx.global::<app::AppState>().res.clone());
            // Bundled MCP server: lets a local agent drive the app.
            mcp::start(cx);
            // The menu bar item keeps the app running after its last window closes.
            let mut menu_actions = menubar::install();
            let (loaded, problem) = settings::Settings::load();
            if let Some(p) = &problem {
                eprintln!("{p}");
            }
            match hotkeys::Hotkeys::register(&loaded) {
                Ok(h) => {
                    for (_, why) in &h.failed {
                        eprintln!(
                            "Shortcut not registered: {why}. Change it in Settings > Shortcuts."
                        );
                    }
                    cx.set_global(h);
                }
                Err(e) => eprintln!("{e}"),
            }
            menubar::set_dock_icon(loaded.show_dock_icon);
            cx.set_global(settings::AppSettings {
                settings: loaded,
                problem,
            });
            ui::theme::sync(cx);
            sync_menu(cx);
            cx.observe_global::<settings::AppSettings>(|cx| {
                ui::theme::sync(cx);
                sync_menu(cx);
            })
            .detach();
            cx.observe_global::<ui::capture_bar::ActiveHud>(|cx| {
                sync_menu(cx);
                let mut live = ui::capture_bar::is_recording(cx);
                if let Some(hud) = cx
                    .global::<ui::capture_bar::ActiveHud>()
                    .0
                    .as_ref()
                    .and_then(|h| h.upgrade())
                {
                    cx.observe(&hud, move |_, cx| {
                        let now = ui::capture_bar::is_recording(cx);
                        if now != live {
                            live = now;
                            sync_menu(cx);
                        }
                    })
                    .detach();
                }
            })
            .detach();
            cx.on_window_closed(|cx, _| sync_menu(cx)).detach();
            // Shortcuts act the moment they fire, not on the next poll tick.
            let mut presses = hotkeys::Hotkeys::listen();
            cx.spawn(async move |cx| {
                use futures_core::Stream;
                while let Some(ev) =
                    std::future::poll_fn(|w| std::pin::Pin::new(&mut presses).poll_next(w)).await
                {
                    cx.update(|cx| {
                        let action = cx
                            .try_global::<hotkeys::Hotkeys>()
                            .and_then(|h| h.action_for(&ev));
                        if let Some(a) = action {
                            ui::capture_bar::handle_hotkey(a, cx);
                        }
                    });
                }
            })
            .detach();
            // Warm the screenshot service so the first shortcut doesn't pay for its launch.
            cx.background_spawn(async { media::warm_screenshots() })
                .detach();
            cx.spawn(async move |cx| {
                use futures_core::Stream;
                while let Some(action) =
                    std::future::poll_fn(|w| std::pin::Pin::new(&mut menu_actions).poll_next(w))
                        .await
                {
                    cx.update(|cx| handle_menu(action, cx));
                }
            })
            .detach();
            match arg.as_deref() {
                // The bar takes keys without activating Cue, so the app in front stays there.
                Some("--capture-bar") => ui::capture_bar::open_capture_bar(cx),
                Some("--settings") => {
                    ui::settings::open_settings(cx);
                    cx.activate(true);
                }
                Some(dir) => {
                    open_editor(std::path::PathBuf::from(dir), cx);
                    cx.activate(true);
                }
                None => {
                    open_library(cx);
                    cx.activate(true);
                }
            }
        });
}
