//! Process-wide state shared by every window.

use crate::render::Renderer;
use crate::resources::{Resources, WALLPAPER_COUNT};
use gpui_kit::Global;
use std::sync::{Arc, LazyLock};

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
pub fn thumb_dir() -> &'static std::path::Path {
    static DIR: LazyLock<std::path::PathBuf> = LazyLock::new(|| {
        let d = dirs::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("cue")
            .join("thumbs");
        let _ = std::fs::create_dir_all(&d);
        d
    });
    &DIR
}

pub fn wallpaper_thumb_path(i: usize) -> std::path::PathBuf {
    // Resolve once, including the fallback for source builds without packaged tiles.
    static PATHS: LazyLock<[std::path::PathBuf; WALLPAPER_COUNT]> = LazyLock::new(|| {
        let thumbs = Resources::dir().join("thumbs");
        std::array::from_fn(|i| {
            let bundled = thumbs.join(format!("wallpaper-{:03}.jpg", i + 1));
            if bundled.is_file() {
                bundled
            } else {
                thumb_dir().join(format!("wallpaper-{i:03}.png"))
            }
        })
    });
    PATHS[i.min(WALLPAPER_COUNT - 1)].clone()
}

pub fn shadow_thumb_path(i: usize) -> std::path::PathBuf {
    // v3: coloured card on a photo, not the old grey flatten of the mask.
    thumb_dir().join(format!("shadow-v3-{i:02}.png"))
}

/// Picker image for scene shadow `i`: the shipped colour thumbnail when one exists,
/// otherwise the generated card preview.
pub fn shadow_preview_path(res: &Resources, i: usize) -> std::path::PathBuf {
    let bundled = res.path(&format!("ui/Shadow-thumb-{:02}.png", i + 1));
    if bundled.exists() {
        bundled
    } else {
        shadow_thumb_path(i)
    }
}

/// Generate any missing picker thumbnails. Safe to call repeatedly; runs on a worker thread.
pub fn ensure_thumbs(res: Arc<Resources>) {
    std::thread::spawn(move || {
        let save = |pm: &tiny_skia::Pixmap, path: &std::path::Path| {
            let _ = pm.save_png(path);
        };
        for i in 0..WALLPAPER_COUNT {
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
            if out.exists() || shadow_preview_path(&res, i) != out {
                continue;
            }
            if let Some(preview) = scene_shadow_preview(&res, i) {
                save(&preview, &out);
            }
        }
    });
}

/// How a scene shadow reads in the picker: the mask over a blue photo and a white card,
/// the same arrangement as the overlay / underlay samples.
fn scene_shadow_preview(res: &Resources, i: usize) -> Option<tiny_skia::Pixmap> {
    use crate::project::Rgb;
    use crate::render::gfx::{self, R};
    use tiny_skia::*;

    let (w, h) = (168u32, 126u32);
    let mut pm =
        crate::render::wallpaper::linear(Rgb(0x14, 0x5c, 0x9e), Rgb(0x9a, 0xd0, 0xee), w, h)?;
    let card = R::new(
        w as f32 * 0.30,
        h as f32 * 0.08,
        w as f32 * 0.40,
        h as f32 * 0.84,
    );
    gfx::fill_rounded(
        &mut pm,
        card,
        10.0,
        &gfx::paint_color(gfx::color(Rgb::WHITE, 1.0)),
        None,
    );
    let mask = res.load(&Resources::shadow_rel(i))?;
    let paint = PixmapPaint {
        opacity: 0.92,
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    pm.draw_pixmap(
        0,
        0,
        Pixmap::as_ref(&mask),
        &paint,
        Transform::from_scale(
            w as f32 / mask.width() as f32,
            h as f32 / mask.height() as f32,
        ),
        None,
    );
    Some(pm)
}

/// Asset source: the full Lucide set from `assets/icons` and agent logos from `assets/agents`,
/// falling back to the Kit's bundled assets.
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
        if path.starts_with("icons/") || path.starts_with("agents/") {
            if let Ok(bytes) = std::fs::read(self.dir.join(path)) {
                return Ok(Some(std::borrow::Cow::Owned(bytes)));
            }
        }
        gpui_kit::AssetSource::load(&gpui_kit::assets::Assets, path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<gpui_kit::SharedString>> {
        gpui_kit::AssetSource::list(&gpui_kit::assets::Assets, path)
    }
}
