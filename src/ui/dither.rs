//! Dithered texture: Cue's grain.
//!
//! Instead of smooth gradients and glows, Cue lights surfaces with ordered dithering (via
//! `dither-core`): a density field becomes a grid of square cells that are either lit or not.
//! It reads as printed, tactile and calm, and it stays crisp on any display. Ordered thresholds
//! are stable per cell, so animated fields never shimmer.
//!
//! A [`Dither`] is a layer: it fills its parent absolutely, so put it first among a control's
//! children (under the label) and give it the parent's corner radius. Lit cells are painted as
//! one quad per horizontal run and the run list is cached, so a static texture costs a handful of
//! quads per frame. Animated fields step at a low, deliberate frame rate, which is part of the
//! look and keeps them cheap; Reduced Motion freezes them.

use dither_core::{Direction, Field, Matrix};
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Instant;

/// Steps per second for animated fields.
const FIELD_FPS: f32 = 12.0;
/// Cached run lists kept before the cache is dropped and rebuilt.
const CACHE_MAX: usize = 160;

/// What the density follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// From `from` to `to` (0..1) along `dir`.
    Ramp { dir: Direction, from: f32, to: f32 },
    /// Densest at the centre, gone by the edges; `spread` 0..1 widens it.
    Glow { spread: f32 },
    /// A living field (plasma, aurora...) scaled to `peak` density.
    Field { field: Field, peak: f32, speed: f32 },
    /// Even density everywhere: grain.
    Flat(f32),
}

impl Shape {
    fn hash_into(&self, h: &mut impl Hasher) {
        match *self {
            Shape::Ramp { dir, from, to } => (0u8, dir as u8, from.to_bits(), to.to_bits()).hash(h),
            Shape::Glow { spread } => (1u8, spread.to_bits()).hash(h),
            Shape::Field { field, peak, speed } => {
                (2u8, field as u8, peak.to_bits(), speed.to_bits()).hash(h)
            }
            Shape::Flat(d) => (3u8, d.to_bits()).hash(h),
        }
    }

    fn animated(&self) -> bool {
        matches!(self, Shape::Field { .. })
    }

    /// Density (0..1) at normalised `(u, v)` and time `t`.
    fn density(&self, x: usize, y: usize, w: usize, h: usize, t: f32) -> f32 {
        match *self {
            Shape::Ramp { dir, from, to } => from + (to - from) * dir.position(x, y, w, h),
            Shape::Glow { spread } => {
                let r = Direction::Radial.position(x, y, w, h);
                let edge = 0.35 + 0.65 * spread.clamp(0.0, 1.0);
                (1.0 - r / edge).clamp(0.0, 1.0).powf(1.6)
            }
            Shape::Field { field, peak, speed } => {
                let (u, v) = (x as f32 / w.max(1) as f32, y as f32 / h.max(1) as f32);
                field.sample(u, v, t * speed) * peak
            }
            Shape::Flat(d) => d,
        }
    }
}

/// A dithered layer. Build with [`ramp`], [`glow`], [`field`] or [`grain`].
#[derive(IntoElement)]
pub struct Dither {
    shape: Shape,
    color: Hsla,
    cell: f32,
    matrix: Matrix,
    radius: f32,
}

/// Density ramp along `dir`, from `from` to `to`.
pub fn ramp(dir: Direction, from: f32, to: f32, color: Hsla) -> Dither {
    Dither::new(Shape::Ramp { dir, from, to }, color)
}

/// A soft dithered glow from the centre.
pub fn glow(spread: f32, color: Hsla) -> Dither {
    Dither::new(Shape::Glow { spread }, color)
}

/// Even grain at `density`. Keep it to small, fixed-size surfaces: it is many tiny quads.
pub fn grain(density: f32, color: Hsla) -> Dither {
    Dither::new(Shape::Flat(density), color).matrix(Matrix::Noise)
}

/// An animated field.
pub fn field(field: Field, peak: f32, color: Hsla) -> Dither {
    Dither::new(
        Shape::Field {
            field,
            peak,
            speed: 1.0,
        },
        color,
    )
    .matrix(Matrix::Bayer4)
}

impl Dither {
    fn new(shape: Shape, color: Hsla) -> Self {
        Self {
            shape,
            color,
            cell: 2.0,
            matrix: Matrix::Bayer8,
            radius: 0.0,
        }
    }

    /// Size of one dither cell in points.
    pub fn cell(mut self, cell: f32) -> Self {
        self.cell = cell.max(1.0);
        self
    }

    pub fn matrix(mut self, matrix: Matrix) -> Self {
        self.matrix = matrix;
        self
    }

    /// Clip to the parent's corner radius.
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    /// Slow down or speed up an animated field.
    pub fn speed(mut self, k: f32) -> Self {
        if let Shape::Field { speed, .. } = &mut self.shape {
            *speed = k;
        }
        self
    }
}

/// A run of lit cells: column, row, length.
type Runs = Rc<Vec<(u16, u16, u16)>>;

thread_local! {
    static CACHE: RefCell<HashMap<u64, Runs>> = RefCell::new(HashMap::new());
    static EPOCH: Instant = Instant::now();
}

/// Whether cell `(x, y)` lies inside a `w`x`h` grid with rounded corners of `r` cells.
fn inside_rounded(x: usize, y: usize, w: usize, h: usize, r: f32) -> bool {
    if r <= 0.0 {
        return true;
    }
    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
    let (w, h) = (w as f32, h as f32);
    let qx = if cx < r {
        r - cx
    } else if cx > w - r {
        cx - (w - r)
    } else {
        return true;
    };
    let qy = if cy < r {
        r - cy
    } else if cy > h - r {
        cy - (h - r)
    } else {
        return true;
    };
    qx * qx + qy * qy <= r * r
}

fn rasterize(
    shape: Shape,
    matrix: Matrix,
    w: usize,
    h: usize,
    r: f32,
    t: f32,
) -> Vec<(u16, u16, u16)> {
    let mut runs = Vec::new();
    for y in 0..h {
        let mut start: Option<usize> = None;
        for x in 0..=w {
            let on = x < w
                && inside_rounded(x, y, w, h, r)
                && matrix.on(x as i32, y as i32, shape.density(x, y, w, h, t));
            match (on, start) {
                (true, None) => start = Some(x),
                (false, Some(s)) => {
                    runs.push((s as u16, y as u16, (x - s) as u16));
                    start = None;
                }
                _ => {}
            }
        }
    }
    runs
}

/// Grid sizes round up to a multiple of this many cells (see the paint code).
const QUANTUM: usize = 16;

fn quantize(n: usize) -> usize {
    n.div_ceil(QUANTUM) * QUANTUM
}

/// The part of run `(x, y, len)` inside a `cols`x`rows` grid, as a length; None when none is.
fn crop_run(x: u16, y: u16, len: u16, cols: usize, rows: usize) -> Option<u16> {
    let (x, y, len) = (x as usize, y as usize, len as usize);
    if y >= rows || x >= cols {
        return None;
    }
    Some((len.min(cols - x)) as u16)
}

fn runs_for(d: &Dither, cols: usize, rows: usize, frame: u64) -> Runs {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    d.shape.hash_into(&mut h);
    (
        d.matrix as u8,
        cols,
        rows,
        d.radius.to_bits(),
        d.cell.to_bits(),
        frame,
    )
        .hash(&mut h);
    let key = h.finish();
    CACHE.with(|c| {
        if let Some(r) = c.borrow().get(&key) {
            return r.clone();
        }
        let t = frame as f32 / FIELD_FPS;
        let runs: Runs = Rc::new(rasterize(
            d.shape,
            d.matrix,
            cols,
            rows,
            d.radius / d.cell,
            t,
        ));
        let mut c = c.borrow_mut();
        if c.len() >= CACHE_MAX {
            c.clear();
        }
        c.insert(key, runs.clone());
        runs
    })
}

impl RenderOnce for Dither {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let cell = self.cell;
                let cols = (f32::from(bounds.size.width) / cell).ceil() as usize;
                let rows = (f32::from(bounds.size.height) / cell).ceil() as usize;
                if cols == 0 || rows == 0 || cols > u16::MAX as usize || rows > u16::MAX as usize {
                    return;
                }
                let frame = if self.shape.animated() && !cx.reduce_motion() {
                    window.request_animation_frame();
                    let secs = EPOCH.with(|e| e.elapsed().as_secs_f32());
                    (secs * FIELD_FPS) as u64
                } else {
                    0
                };
                // Square-cornered layers rasterise at a grid rounded up to `QUANTUM` cells and
                // are cropped as they paint, so a live resize (a sliding panel, a dragged
                // clip) reuses one cached run list instead of re-rasterising every frame.
                // Rounded ones need their exact grid for the corner mask.
                let (gc, gr) = if self.radius > 0.0 {
                    (cols, rows)
                } else {
                    (quantize(cols), quantize(rows))
                };
                let runs = runs_for(&self, gc, gr, frame);
                let o = bounds.origin;
                for &(x, y, len) in runs.iter() {
                    let Some(len) = crop_run(x, y, len, cols, rows) else {
                        continue;
                    };
                    let b = Bounds::new(
                        point(o.x + px(x as f32 * cell), o.y + px(y as f32 * cell)),
                        size(px(len as f32 * cell), px(cell)),
                    );
                    window.paint_quad(fill(b, self.color));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui exports its own `test` attribute.
    use super::{Direction, Matrix, Shape, crop_run, inside_rounded, quantize, rasterize};

    #[test]
    fn sizes_within_one_quantum_share_a_grid_and_paint_inside_their_own() {
        // A panel sliding from 300 to 310 cells wide keeps one cached grid...
        assert_eq!(quantize(300), quantize(304));
        assert_eq!(quantize(16), 16);
        assert!(quantize(17) >= 17);
        // ...and runs are cropped to the live size: past the edge or below the last row, gone.
        assert_eq!(crop_run(10, 0, 8, 14, 4), Some(4));
        assert_eq!(crop_run(14, 0, 3, 14, 4), None);
        assert_eq!(crop_run(0, 4, 3, 14, 4), None);
        assert_eq!(crop_run(2, 1, 3, 14, 4), Some(3));
    }

    #[test]
    fn rounded_mask_drops_only_corners() {
        // A 10x10 grid with radius 4: the corner cell is out, edge midpoints and centre are in.
        assert!(!inside_rounded(0, 0, 10, 10, 4.0));
        assert!(!inside_rounded(9, 9, 10, 10, 4.0));
        assert!(inside_rounded(5, 0, 10, 10, 4.0));
        assert!(inside_rounded(0, 5, 10, 10, 4.0));
        assert!(inside_rounded(5, 5, 10, 10, 4.0));
        assert!(inside_rounded(0, 0, 10, 10, 0.0));
    }

    #[test]
    fn runs_cover_lit_cells_without_overlap() {
        let runs = rasterize(Shape::Flat(0.5), Matrix::Bayer4, 16, 8, 0.0, 0.0);
        let lit: usize = runs.iter().map(|r| r.2 as usize).sum();
        // Half density on a 4x4 Bayer matrix lights exactly half the cells.
        assert_eq!(lit, 16 * 8 / 2);
        let mut seen = vec![false; 16 * 8];
        for &(x, y, len) in &runs {
            for i in x..x + len {
                let k = y as usize * 16 + i as usize;
                assert!(!seen[k], "cell {i},{y} painted twice");
                seen[k] = true;
            }
        }
    }

    #[test]
    fn ramp_density_grows_along_direction() {
        let runs = rasterize(
            Shape::Ramp {
                dir: Direction::Right,
                from: 0.0,
                to: 1.0,
            },
            Matrix::Bayer8,
            64,
            8,
            0.0,
            0.0,
        );
        let count = |lo: u16, hi: u16| -> usize {
            runs.iter()
                .flat_map(|&(x, _, len)| x..x + len)
                .filter(|&c| c >= lo && c < hi)
                .count()
        };
        assert!(count(0, 16) < count(48, 64));
    }
}
