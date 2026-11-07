//! Process-wide state shared by every window.

use crate::render::Renderer;
use crate::resources::Resources;
use gpui_kit::Global;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub renderer: Arc<Renderer>,
    pub res: Arc<Resources>,
}

impl Global for AppState {}

impl AppState {
    pub fn new() -> AppState {
        let res = Arc::new(Resources::new());
        AppState {
            renderer: Arc::new(Renderer::new(res.clone())),
            res,
        }
    }
}

/// Cached picker thumbnails live here so the UI never decodes 4K wallpapers.
pub fn thumb_dir() -> std::path::PathBuf {
    let d = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("rec")
        .join("thumbs");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn wallpaper_thumb_path(i: usize) -> std::path::PathBuf {
    thumb_dir().join(format!("wallpaper-{i:03}.png"))
}

pub fn shadow_thumb_path(i: usize) -> std::path::PathBuf {
    thumb_dir().join(format!("shadow-{i:02}.png"))
}

/// Generate any missing picker thumbnails. Safe to call repeatedly; runs on a worker thread.
pub fn ensure_thumbs(res: Arc<Resources>) {
    std::thread::spawn(move || {
        let save = |pm: &tiny_skia::Pixmap, path: &std::path::Path| {
            let _ = pm.save_png(path);
        };
        for i in 0..crate::resources::WALLPAPER_COUNT {
            let out = wallpaper_thumb_path(i);
            if out.exists() {
                continue;
            }
            if let Some(t) = res.thumb(&Resources::wallpaper_rel(i), 160) {
                save(&t, &out);
            }
        }
        for i in 0..crate::resources::SHADOW_COUNT {
            let out = shadow_thumb_path(i);
            if out.exists() {
                continue;
            }
            if let Some(t) = res.thumb(&Resources::shadow_rel(i), 120) {
                // Shadows are translucent greys; flatten on mid grey so the tile reads.
                if let Some(mut bg) = tiny_skia::Pixmap::new(t.width(), t.height()) {
                    bg.fill(tiny_skia::Color::from_rgba8(0xe8, 0xe8, 0xec, 255));
                    bg.draw_pixmap(
                        0,
                        0,
                        t.as_ref().as_ref(),
                        &tiny_skia::PixmapPaint::default(),
                        tiny_skia::Transform::identity(),
                        None,
                    );
                    save(&bg, &out);
                }
            }
        }
    });
}

/// Asset source: full Lucide set from `assets/icons`, falling back to the Kit's bundled assets.
pub struct AppAssets {
    dir: std::path::PathBuf,
}

impl AppAssets {
    pub fn new() -> AppAssets {
        AppAssets {
            dir: Resources::dir(),
        }
    }
}

impl gpui_kit::AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(rel) = path.strip_prefix("icons/") {
            if let Ok(bytes) = std::fs::read(self.dir.join("icons").join(rel)) {
                return Ok(Some(std::borrow::Cow::Owned(bytes)));
            }
        }
        gpui_kit::AssetSource::load(&gpui_kit::assets::Assets, path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<gpui_kit::SharedString>> {
        gpui_kit::AssetSource::list(&gpui_kit::assets::Assets, path)
    }
}
