mod app;
mod cursor;
mod export;
mod fetch;
mod hotkeys;
mod media;
mod preview;
mod project;
mod render;
mod resources;
mod settings;
mod sound;
mod store;
mod timeline;
mod ui;

use gpui_kit::*;

pub fn open_editor(dir: std::path::PathBuf, cx: &mut App) {
    let project = match store::load(&dir) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return;
        }
    };
    let opts = WindowOptions {
        titlebar: Some(TitlebarOptions {
            appears_transparent: true,
            traffic_light_position: Some(point(px(16.), px(16.))),
            title: None,
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1280.), px(860.)),
            cx,
        ))),
        ..Default::default()
    };
    open_window(opts, cx, move |window, cx| {
        cx.new(|cx| ui::editor::Editor::new(dir.clone(), project.clone(), window, cx))
    })
    .expect("failed to open editor window");
}

fn open_library(cx: &mut App) {
    let opts = WindowOptions {
        titlebar: Some(TitlebarOptions {
            appears_transparent: true,
            traffic_light_position: Some(point(px(16.), px(16.))),
            title: None,
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1180.), px(780.)),
            cx,
        ))),
        ..Default::default()
    };
    open_window(opts, cx, |window, cx| {
        cx.new(|cx| ui::library::Library::new(window, cx))
    })
    .expect("failed to open library window");
}

fn main() {
    let arg = std::env::args().nth(1);
    application()
        .with_assets(app::AppAssets::new())
        .run(move |cx| {
            init(cx);
            cx.set_global(app::AppState::new());
            app::ensure_thumbs(cx.global::<app::AppState>().res.clone());
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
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
                    cx.spawn(async move |cx| {
                        loop {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(40))
                                .await;
                            let action = cx.update(|cx| cx.global::<hotkeys::Hotkeys>().poll());
                            if let Some(a) = action {
                                cx.update(|cx| ui::capture_bar::handle_hotkey(a, cx));
                            }
                        }
                    })
                    .detach();
                }
                Err(e) => eprintln!("{e}"),
            }
            cx.set_global(settings::AppSettings {
                settings: loaded,
                problem,
            });
            match arg.as_deref() {
                Some("--capture-bar") => ui::capture_bar::open_capture_bar(cx),
                Some("--settings") => ui::settings::open_settings(cx),
                Some(dir) => open_editor(std::path::PathBuf::from(dir), cx),
                None => open_library(cx),
            }
            cx.activate(true);
        });
}
