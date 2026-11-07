//! Runtime asset loading: wallpapers, cursors, scene shadows, sounds.
//! Files live in `assets/` (see `Resources::dir`), extracted from the reference app.

use crate::project::CursorShape;
use crate::render::gfx::pixmap_from_rgba;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tiny_skia::Pixmap;

pub const WALLPAPER_COUNT: usize = 55;
pub const SHADOW_COUNT: usize = 14;

pub struct Resources {
    dir: PathBuf,
    cache: Mutex<HashMap<String, Option<Arc<Pixmap>>>>,
}

pub struct CursorImage {
    pub pm: Arc<Pixmap>,
    /// Hotspot as a fraction of the image size.
    pub hot: (f32, f32),
}

impl Resources {
    /// `REC_ASSETS`, then `assets/` (or the bundle's `Resources/assets`) near the executable,
    /// then the source tree.
    pub fn dir() -> PathBuf {
        if let Ok(d) = std::env::var("REC_ASSETS") {
            return PathBuf::from(d);
        }
        if let Ok(exe) = std::env::current_exe() {
            for anc in exe.ancestors().skip(1).take(4) {
                for p in [anc.join("Resources/assets"), anc.join("assets")] {
                    if p.join("ui").is_dir() {
                        return p;
                    }
                }
            }
        }
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")
    }

    pub fn new() -> Resources {
        Resources {
            dir: Resources::dir(),
            cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    pub fn load(&self, rel: &str) -> Option<Arc<Pixmap>> {
        if let Some(hit) = self.cache.lock().ok()?.get(rel) {
            return hit.clone();
        }
        let loaded = load_pixmap(&self.dir.join(rel)).map(Arc::new);
        self.cache
            .lock()
            .ok()?
            .insert(rel.to_string(), loaded.clone());
        loaded
    }

    /// Loads an arbitrary file and caches it (user wallpapers, watermarks).
    pub fn load_abs(&self, path: &Path) -> Option<Arc<Pixmap>> {
        let key = format!("abs:{}", path.display());
        if let Some(hit) = self.cache.lock().ok()?.get(&key) {
            return hit.clone();
        }
        let loaded = load_pixmap(path).map(Arc::new);
        self.cache.lock().ok()?.insert(key, loaded.clone());
        loaded
    }

    /// Downscaled copy (cached) for picker thumbnails.
    pub fn thumb(&self, rel: &str, w: u32) -> Option<Arc<Pixmap>> {
        let key = format!("thumb:{w}:{rel}");
        if let Some(hit) = self.cache.lock().ok()?.get(&key) {
            return hit.clone();
        }
        let src = self.load(rel)?;
        let h = ((w as f32 * src.height() as f32 / src.width() as f32).round() as u32).max(1);
        let out = crate::render::gfx::scaled(&src, w, h).map(Arc::new);
        self.cache.lock().ok()?.insert(key, out.clone());
        out
    }

    pub fn wallpaper_rel(i: usize) -> String {
        format!("ui/wallpaper-{:03}.jpg", i.min(WALLPAPER_COUNT - 1) + 1)
    }

    pub fn shadow_rel(i: usize) -> String {
        format!("ui/Shadow-{:02}.png", i.min(SHADOW_COUNT - 1) + 1)
    }

    pub fn cursor(&self, style: CursorShape) -> Option<CursorImage> {
        let rel = match style {
            // Transparent cursor art. The *-darkmode.png files are opaque picker tiles.
            CursorShape::Pointer => "ui/Arrow.png",
            CursorShape::Circle => "ui/CircleCursor.png",
            CursorShape::Wedge => "ui/WedgeCursor.png",
        };
        let pm = self.load(rel)?;
        let hot = match style {
            CursorShape::Circle => (0.5, 0.5),
            _ => tip(&pm),
        };
        Some(CursorImage { pm, hot })
    }
}

/// Top-left-most opaque pixel region approximates the pointer tip.
fn tip(pm: &Pixmap) -> (f32, f32) {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let d = pm.data();
    let mut best = (usize::MAX, 0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            if d[(y * w + x) * 4 + 3] > 200 {
                let score = x + y;
                if score < best.0 {
                    best = (score, x, y);
                }
            }
        }
    }
    if best.0 == usize::MAX {
        return (0.2, 0.2);
    }
    // Step in past the white outline.
    let inset = (w as f32 * 0.035).round();
    (
        (best.1 as f32 + inset) / w as f32,
        (best.2 as f32 + inset) / h as f32,
    )
}

pub fn load_pixmap(path: &Path) -> Option<Pixmap> {
    let img = image::open(path).ok()?.to_rgba8();
    pixmap_from_rgba(img.width(), img.height(), img.as_raw())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracted_assets_are_present() {
        let a = Resources::new();
        assert!(
            a.load(&Resources::wallpaper_rel(0)).is_some(),
            "wallpaper-001 missing from {:?}",
            Resources::dir()
        );
        assert!(a.load(&Resources::shadow_rel(0)).is_some());
        for s in [
            CursorShape::Pointer,
            CursorShape::Circle,
            CursorShape::Wedge,
        ] {
            let c = a.cursor(s).expect("cursor image");
            assert!(c.hot.0 > 0.0 && c.hot.0 < 0.6, "hotspot {:?}", c.hot);
        }
    }

    #[test]
    fn all_wallpapers_exist() {
        let a = Resources::new();
        for i in 0..WALLPAPER_COUNT {
            assert!(
                a.path(&Resources::wallpaper_rel(i)).exists(),
                "wallpaper {i}"
            );
        }
    }
}
