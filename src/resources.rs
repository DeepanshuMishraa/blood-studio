//! Runtime asset loading: wallpapers, cursors, scene shadows, sounds.
//! Files live in `assets/` (see `Resources::dir`), extracted from the reference app.

use crate::project::CursorShape;
use crate::render::gfx::pixmap_from_rgba;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tiny_skia::Pixmap;

pub const WALLPAPER_COUNT: usize = 55;
pub const SHADOW_COUNT: usize = 14;

pub struct Resources {
    dir: PathBuf,
    cache: Mutex<Vec<CachedImage>>,
}

struct CachedImage {
    path: PathBuf,
    pixels: Arc<Pixmap>,
    opaque: bool,
}

// Editors hold their own Arc while using an image. The shared cache only needs
// a few recent full-size assets, even after browsing a large capture library.
const CACHE_BYTES: usize = 192 * 1024 * 1024;

pub struct CursorImage {
    pub pm: Arc<Pixmap>,
    /// Hotspot as a fraction of the image size.
    pub hot: (f32, f32),
}

impl Resources {
    /// `CUE_ASSETS`, then `assets/` (or the bundle's `Resources/assets`) near the executable,
    /// then the source tree.
    pub fn dir() -> PathBuf {
        if let Ok(d) = std::env::var("CUE_ASSETS") {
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
            cache: Mutex::new(Vec::new()),
        }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    pub fn load(&self, rel: &str) -> Option<Arc<Pixmap>> {
        self.load_abs(&self.dir.join(rel))
    }

    /// Loads an arbitrary file and caches it (user wallpapers).
    pub fn load_abs(&self, path: &Path) -> Option<Arc<Pixmap>> {
        {
            let mut cache = self.cache.lock().ok()?;
            if let Some(i) = cache.iter().rposition(|entry| entry.path == path) {
                let entry = cache.remove(i);
                let image = entry.pixels.clone();
                cache.push(entry);
                return Some(image);
            }
        }
        let (pixels, opaque) = load_pixmap(path)?;
        let image = Arc::new(pixels);
        let mut bytes = image.data().len();
        if bytes <= CACHE_BYTES {
            let mut cache = self.cache.lock().ok()?;
            cache.retain(|entry| entry.path != path);
            let keep = cache
                .iter()
                .rev()
                .take(63)
                .take_while(|entry| {
                    bytes += entry.pixels.data().len();
                    bytes <= CACHE_BYTES
                })
                .count();
            let excess = cache.len() - keep;
            cache.drain(..excess);
            cache.push(CachedImage {
                path: path.to_owned(),
                pixels: image.clone(),
                opaque,
            });
        }
        Some(image)
    }

    /// Only skip compositing behind the exact image we checked at decode time.
    /// An evicted image or a different version at the same path takes the full path.
    pub fn known_opaque(&self, pixels: &Pixmap) -> bool {
        self.cache.lock().is_ok_and(|cache| {
            cache
                .iter()
                .rev()
                .any(|entry| entry.opaque && std::ptr::eq(entry.pixels.as_ref(), pixels))
        })
    }

    /// Picker thumbnails are cached on disk. Don't retain all 55 original wallpapers.
    pub fn thumb(&self, rel: &str, w: u32) -> Option<Pixmap> {
        let (src, _) = load_pixmap(&self.dir.join(rel))?;
        let h = ((w as f32 * src.height() as f32 / src.width() as f32).round() as u32).max(1);
        crate::render::gfx::scaled(&src, w, h)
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

fn load_pixmap(path: &Path) -> Option<(Pixmap, bool)> {
    let img = image::open(path).ok()?;
    let alpha = img.color().has_alpha();
    let rgba = img.into_rgba8();
    // Many captures are RGBA PNGs even when every pixel is opaque.
    if alpha && rgba.pixels().any(|px| px[3] != 255) {
        let pm = pixmap_from_rgba(rgba.width(), rgba.height(), rgba.into_raw())?;
        Some((pm, false))
    } else {
        let size = tiny_skia::IntSize::from_wh(rgba.width(), rgba.height())?;
        Some((Pixmap::from_vec(rgba.into_raw(), size)?, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_does_not_keep_the_full_wallpaper_or_evict_the_current_image() {
        let res = Resources::new();
        let cursor = res.cursor(CursorShape::Pointer).unwrap();
        let thumb = res.thumb(&Resources::wallpaper_rel(0), 160).unwrap();
        assert_eq!(thumb.width(), 160);
        assert_eq!(res.cache.lock().unwrap().len(), 1);
        assert!(Arc::ptr_eq(
            &cursor.pm,
            &res.cursor(CursorShape::Pointer).unwrap().pm
        ));
    }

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
