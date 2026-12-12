//! Low-level raster helpers on top of tiny-skia: rounded paths, blur, warp, text.

use crate::project::{Rgb, TextBackdrop};
use rayon::prelude::*;
use std::sync::LazyLock;
use tiny_skia::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> R {
        R { x, y, w, h }
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn inset(&self, d: f32) -> R {
        R::new(
            self.x + d,
            self.y + d,
            (self.w - 2.0 * d).max(1.0),
            (self.h - 2.0 * d).max(1.0),
        )
    }
    pub fn skia(&self) -> Option<Rect> {
        Rect::from_xywh(self.x, self.y, self.w.max(0.01), self.h.max(0.01))
    }
    /// Largest rect of aspect `aspect` (w/h) centred inside self.
    pub fn fit(&self, aspect: f32) -> R {
        let (mut w, mut h) = (self.w, self.w / aspect);
        if h > self.h {
            h = self.h;
            w = h * aspect;
        }
        R::new(self.cx() - w / 2.0, self.cy() - h / 2.0, w, h)
    }
    /// Smallest rect of aspect `aspect` centred on self that covers it.
    pub fn cover(&self, aspect: f32) -> R {
        let (mut w, mut h) = (self.w, self.w / aspect);
        if h < self.h {
            h = self.h;
            w = h * aspect;
        }
        R::new(self.cx() - w / 2.0, self.cy() - h / 2.0, w, h)
    }
}

pub fn color(c: Rgb, a: f32) -> Color {
    Color::from_rgba8(c.0, c.1, c.2, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

pub fn paint_color(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

pub fn rounded_rect_path(r: R, radius: f32) -> Option<Path> {
    let rad = radius.clamp(0.0, r.w.min(r.h) / 2.0);
    let (x, y, w, h) = (r.x, r.y, r.w, r.h);
    if rad < 0.5 {
        return PathBuilder::from_rect(r.skia()?).into();
    }
    const K: f32 = 0.552_284_75;
    let k = rad * K;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x + w - rad, y);
    pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
    pb.line_to(x + w, y + h - rad);
    pb.cubic_to(
        x + w,
        y + h - rad + k,
        x + w - rad + k,
        y + h,
        x + w - rad,
        y + h,
    );
    pb.line_to(x + rad, y + h);
    pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
    pb.finish()
}

/// The point `u` (wrapping, 0..1) of the way round the outline of `rounded_rect_path(r, radius)`,
/// measured by distance, clockwise from the start of the top edge.
pub fn rounded_rect_point(r: R, radius: f32, u: f32) -> (f32, f32) {
    let rad = radius.clamp(0.0, r.w.min(r.h) / 2.0);
    let (sw, sh) = ((r.w - 2.0 * rad).max(0.0), (r.h - 2.0 * rad).max(0.0));
    let arc = std::f32::consts::FRAC_PI_2 * rad;
    let total = 2.0 * (sw + sh) + 4.0 * arc;
    if total <= 0.0 {
        return (r.x, r.y);
    }
    let mut d = u.rem_euclid(1.0) * total;
    // Corner centres, clockwise from top-right, with each arc's starting angle.
    let corners = [
        (r.x + r.w - rad, r.y + rad, -std::f32::consts::FRAC_PI_2),
        (r.x + r.w - rad, r.y + r.h - rad, 0.0),
        (r.x + rad, r.y + r.h - rad, std::f32::consts::FRAC_PI_2),
        (r.x + rad, r.y + rad, std::f32::consts::PI),
    ];
    // Each side: where it starts, its direction, its length; then the corner after it.
    let sides = [
        ((r.x + rad, r.y), (1.0, 0.0), sw),
        ((r.x + r.w, r.y + rad), (0.0, 1.0), sh),
        ((r.x + r.w - rad, r.y + r.h), (-1.0, 0.0), sw),
        ((r.x, r.y + r.h - rad), (0.0, -1.0), sh),
    ];
    for (((sx, sy), (dx, dy), len), (cx, cy, a0)) in sides.into_iter().zip(corners) {
        if d <= len {
            return (sx + dx * d, sy + dy * d);
        }
        d -= len;
        if d <= arc {
            let a = a0 + if rad > 0.0 { d / rad } else { 0.0 };
            return (cx + rad * a.cos(), cy + rad * a.sin());
        }
        d -= arc;
    }
    (r.x + rad, r.y)
}

pub fn ellipse_path(r: R) -> Option<Path> {
    PathBuilder::from_oval(r.skia()?)
}

pub fn rounded_mask(w: u32, h: u32, r: R, radius: f32) -> Option<Mask> {
    let mut m = Mask::new(w, h)?;
    m.fill_path(
        &rounded_rect_path(r, radius)?,
        FillRule::Winding,
        true,
        Transform::identity(),
    );
    Some(m)
}

pub fn fill_rounded(pm: &mut Pixmap, r: R, radius: f32, paint: &Paint, mask: Option<&Mask>) {
    if let Some(p) = rounded_rect_path(r, radius) {
        pm.fill_path(&p, paint, FillRule::Winding, Transform::identity(), mask);
    }
}

/// Draw `src` source-over into `dst`, mapped by `dst = src * scale + offset`, bilinear and
/// edge-clamped, covering `rect` (fractional edges antialiased) and clipped by `mask`, which
/// must be `dst`-sized when given. It matches a tiny-skia bilinear `Pattern` fill, but in fixed point
/// and row-parallel: that fill was the single biggest cost of every composed frame.
/// `opaque` is an optional integral interior where both source and mask are fully opaque.
pub fn blit_scaled(
    dst: &mut Pixmap,
    src: &Pixmap,
    rect: R,
    scale: (f32, f32),
    offset: (f32, f32),
    mask: Option<&Mask>,
    opaque: Option<R>,
) {
    let (w, h) = (dst.width() as usize, dst.height() as usize);
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    if mask.is_some_and(|m| m.width() as usize != w || m.height() as usize != h) {
        debug_assert!(false, "blit_scaled: mask size differs from the destination");
        return;
    }
    if !(scale.0 > 0.0 && scale.1 > 0.0) {
        return;
    }
    let span = |lo: f32, len: f32, n: usize| {
        let a = (lo.floor().max(0.0) as usize).min(n);
        let b = ((lo + len).ceil().max(0.0) as usize).min(n);
        (a, b)
    };
    let (x_lo, x_hi) = span(rect.x, rect.w, w);
    let (y_lo, y_hi) = span(rect.y, rect.h, h);
    if x_lo >= x_hi || y_lo >= y_hi {
        return;
    }
    // Pixel overlap with [lo, hi] as 0..=256.
    let cover = |p: usize, lo: f32, hi: f32| {
        let c = ((p as f32 + 1.0).min(hi) - (p as f32).max(lo)).clamp(0.0, 1.0);
        (c * 256.0).round() as u32
    };
    // Source taps for destination pixel `d` (pixel centres at +0.5) and the far weight 0..=256.
    let tap = |d: usize, s: f32, off: f32, n: usize| {
        let u = ((d as f32 + 0.5 - off) / s - 0.5).clamp(0.0, (n - 1) as f32);
        let i0 = u.floor() as usize;
        (
            i0,
            (i0 + 1).min(n - 1),
            ((u - i0 as f32) * 256.0).round() as u32,
        )
    };
    // Source columns the span touches; taps are stored relative to the first.
    let s_lo = tap(x_lo, scale.0, offset.0, sw).0;
    let s_hi = tap(x_hi - 1, scale.0, offset.0, sw).1;
    let cols: Vec<(usize, usize, u32, u32)> = (x_lo..x_hi)
        .map(|x| {
            let (a, b, f) = tap(x, scale.0, offset.0, sw);
            (a - s_lo, b - s_lo, f, cover(x, rect.x, rect.x + rect.w))
        })
        .collect();
    let (sdata, stride) = (src.data(), sw * 4);
    let mdata = mask.map(|m| m.data());
    dst.data_mut()
        .par_chunks_mut(w * 4)
        .enumerate()
        .skip(y_lo)
        .take(y_hi - y_lo)
        // Keep scratch buffers hot across adjacent rows. A narrow shadow strip
        // shouldn't dispatch a separate task for every handful of pixels.
        .with_min_len((65_536 / (x_hi - x_lo)).max(8))
        .for_each_init(Vec::<[u32; 4]>::new, |vrow, (y, row)| {
            let cy = cover(y, rect.y, rect.y + rect.h);
            if cy == 0 {
                return;
            }
            // Vertical pass once per source column, so each output pixel only blends across.
            let (y0, y1, fy) = tap(y, scale.1, offset.1, sh);
            let r0 = &sdata[y0 * stride + s_lo * 4..y0 * stride + (s_hi + 1) * 4];
            let r1 = &sdata[y1 * stride + s_lo * 4..y1 * stride + (s_hi + 1) * 4];
            vrow.clear();
            vrow.extend(
                r0.as_chunks::<4>()
                    .0
                    .iter()
                    .zip(r1.as_chunks::<4>().0)
                    .map(|(a, b)| {
                        std::array::from_fn(|k| a[k] as u32 * (256 - fy) + b[k] as u32 * fy)
                    }),
            );
            let sample = |(x0, x1, fx, _): (usize, usize, u32, u32)| -> [u32; 4] {
                let (left, right) = (&vrow[x0], &vrow[x1]);
                std::array::from_fn(|k| (left[k] * (256 - fx) + right[k] * fx + (1 << 15)) >> 16)
            };
            let mrow = mdata.map(|m| &m[y * w..(y + 1) * w]);
            let pixels = &mut row.as_chunks_mut::<4>().0[x_lo..x_hi];
            let (a, b) = match opaque {
                Some(r) if y >= r.y as usize && y < (r.y + r.h) as usize => (
                    (r.x as usize).clamp(x_lo, x_hi) - x_lo,
                    ((r.x + r.w) as usize).clamp(x_lo, x_hi) - x_lo,
                ),
                _ => (0, 0),
            };
            for (d, &col) in pixels[a..b].iter_mut().zip(&cols[a..b]) {
                *d = sample(col).map(|v| v as u8);
            }
            for i in (0..a).chain(b..pixels.len()) {
                // Coverage 0..=256.
                let d = &mut pixels[i];
                let cx = cols[i].3;
                let m = mrow.map_or(255, |r| r[x_lo + i]) as u32;
                let a = (((m * cx) >> 8) * cy) >> 8;
                let a = a + (a >> 7);
                if a == 0 {
                    continue;
                }
                let px = sample(cols[i]);
                // Premultiplied: zero alpha means nothing to draw (most of a shadow layer).
                if px[3] == 0 {
                    continue;
                }
                if a >= 256 && px[3] == 255 {
                    *d = px.map(|v| v as u8);
                    continue;
                }
                let inv = 255 - ((px[3] * a) >> 8);
                for k in 0..4 {
                    let s = (px[k] * a) >> 8;
                    d[k] = (s + (d[k] as u32 * inv + 127) / 255).min(255) as u8;
                }
            }
        });
}

/// Separable box blur (three passes approximate a gaussian) on premultiplied RGBA.
/// Rows are blurred in parallel; the vertical pass runs on a transposed copy so every
/// pass is a cache-friendly horizontal sweep.
pub fn blur(pm: &mut Pixmap, radius: f32) {
    blur_passes(pm, radius, 3);
}

pub fn blur_passes(pm: &mut Pixmap, radius: f32, passes: usize) {
    let r = radius.round() as usize;
    if r == 0 {
        return;
    }
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let a = pm.data_mut();
    let mut b = vec![0u8; a.len()];
    for _ in 0..passes {
        box_rows(a, w, r);
    }
    transpose(a, &mut b, w, h);
    for _ in 0..passes {
        box_rows(&mut b, h, r);
    }
    transpose(&b, a, h, w);
}

fn transpose(src: &[u8], dst: &mut [u8], w: usize, h: usize) {
    // dst is h wide, w tall.
    dst.par_chunks_mut(h * 4)
        .with_min_len((16_384 / h).max(16))
        .enumerate()
        .for_each(|(x, col)| {
            for y in 0..h {
                let s = (y * w + x) * 4;
                col[y * 4..y * 4 + 4].copy_from_slice(&src[s..s + 4]);
            }
        });
}

fn box_rows(data: &mut [u8], w: usize, r: usize) {
    data.par_chunks_mut(w * 4)
        .with_min_len((16_384 / w).max(8))
        .for_each_init(
            || vec![0u8; w * 4],
            |scratch, row| {
                scratch.copy_from_slice(row);
                let win = (2 * r + 1) as u32;
                for c in 0..4 {
                    let mut sum: u32 = scratch[c] as u32 * r as u32;
                    for i in 0..=r {
                        sum += scratch[i.min(w - 1) * 4 + c] as u32;
                    }
                    for i in 0..w {
                        row[i * 4 + c] = (sum / win) as u8;
                        let add = (i + r + 1).min(w - 1);
                        let sub = i.saturating_sub(r);
                        sum = sum + scratch[add * 4 + c] as u32 - scratch[sub * 4 + c] as u32;
                    }
                }
            },
        );
}

/// Deterministic film-grain noise, amount 0..=100.
pub fn add_noise(pm: &mut Pixmap, amount: f32) {
    if amount <= 0.0 {
        return;
    }
    let w = pm.width() as usize;
    let strength = amount / 100.0 * 40.0;
    pm.data_mut()
        .par_chunks_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..w {
                let mut n =
                    (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
                n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
                let v = ((n ^ (n >> 16)) & 0xFF) as f32 / 255.0 - 0.5;
                let d = v * strength;
                for c in 0..3 {
                    let a = row[x * 4 + 3] as f32;
                    let p = &mut row[x * 4 + c];
                    *p = (*p as f32 + d).clamp(0.0, a) as u8;
                }
            }
        });
}

/// Mosaic over a region of the pixmap.
pub fn pixelate(pm: &mut Pixmap, r: R, cell: usize) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let x0 = (r.x.floor() as i32).clamp(0, w);
    let y0 = (r.y.floor() as i32).clamp(0, h);
    let x1 = ((r.x + r.w).ceil() as i32).clamp(0, w);
    let y1 = ((r.y + r.h).ceil() as i32).clamp(0, h);
    let cell = cell.max(2) as i32;
    let data = pm.data_mut();
    let mut cy = y0;
    while cy < y1 {
        let mut cx = x0;
        while cx < x1 {
            let (ex, ey) = ((cx + cell).min(x1), (cy + cell).min(y1));
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for y in cy..ey {
                for x in cx..ex {
                    let i = ((y * w + x) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += data[i + c] as u32;
                    }
                    n += 1;
                }
            }
            if n > 0 {
                for y in cy..ey {
                    for x in cx..ex {
                        let i = ((y * w + x) * 4) as usize;
                        for c in 0..4 {
                            data[i + c] = (acc[c] / n) as u8;
                        }
                    }
                }
            }
            cx += cell;
        }
        cy += cell;
    }
}

pub fn sample(pm: &Pixmap, x: f32, y: f32) -> [f32; 4] {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let fx = x - 0.5;
    let fy = y - 0.5;
    let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let d = pm.data();
    let px = |xx: i32, yy: i32| -> [f32; 4] {
        if xx < 0 || yy < 0 || xx >= w || yy >= h {
            return [0.0; 4];
        }
        let i = ((yy * w + xx) * 4) as usize;
        [
            d[i] as f32,
            d[i + 1] as f32,
            d[i + 2] as f32,
            d[i + 3] as f32,
        ]
    };
    let (a, b, c, e) = (
        px(x0, y0),
        px(x0 + 1, y0),
        px(x0, y0 + 1),
        px(x0 + 1, y0 + 1),
    );
    let mut o = [0.0; 4];
    for i in 0..4 {
        let top = a[i] + (b[i] - a[i]) * tx;
        let bot = c[i] + (e[i] - c[i]) * tx;
        o[i] = top + (bot - top) * ty;
    }
    o
}

/// 3x3 homography mapping (x,y) -> (x',y').
pub type H = [[f64; 3]; 3];

pub fn homography(src: [(f64, f64); 4], dst: [(f64, f64); 4]) -> Option<H> {
    // Solve 8x8 for h11..h32 with h33 = 1.
    let mut a = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = src[i];
        let (u, v) = dst[i];
        a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    for col in 0..8 {
        let piv =
            (col..8).max_by(|&i, &j| a[i][col].abs().partial_cmp(&a[j][col].abs()).unwrap())?;
        if a[piv][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, piv);
        let d = a[col][col];
        for k in col..9 {
            a[col][k] /= d;
        }
        for r in 0..8 {
            if r != col {
                let f = a[r][col];
                for k in col..9 {
                    a[r][k] -= f * a[col][k];
                }
            }
        }
    }
    let s: Vec<f64> = (0..8).map(|i| a[i][8]).collect();
    Some([[s[0], s[1], s[2]], [s[3], s[4], s[5]], [s[6], s[7], 1.0]])
}

pub fn apply(h: &H, x: f64, y: f64) -> (f64, f64) {
    let w = h[2][0] * x + h[2][1] * y + h[2][2];
    (
        (h[0][0] * x + h[0][1] * y + h[0][2]) / w,
        (h[1][0] * x + h[1][1] * y + h[1][2]) / w,
    )
}

/// Warp `layer` (same size as the output) so that its corners land on `quad`.
pub fn warp_to_quad(layer: &Pixmap, quad: [(f64, f64); 4]) -> Option<Pixmap> {
    let (w, h) = (layer.width(), layer.height());
    let corners = [
        (0.0, 0.0),
        (w as f64, 0.0),
        (w as f64, h as f64),
        (0.0, h as f64),
    ];
    let inv = homography(quad, corners)?;
    let mut out = Pixmap::new(w, h)?;
    out.data_mut()
        .par_chunks_mut(w as usize * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..w as usize {
                let (sx, sy) = apply(&inv, x as f64 + 0.5, y as f64 + 0.5);
                if sx < 0.0 || sy < 0.0 || sx >= w as f64 || sy >= h as f64 {
                    continue;
                }
                let p = sample(layer, sx as f32, sy as f32);
                let i = x * 4;
                for c in 0..4 {
                    row[i + c] = p[c].round().clamp(0.0, 255.0) as u8;
                }
            }
        });
    Some(out)
}

// ------------------------------------------------------------------ text

pub struct Fonts {
    pub regular: LazyLock<Option<fontdue::Font>>,
    pub bold: LazyLock<Option<fontdue::Font>>,
    pub mono: LazyLock<Option<fontdue::Font>>,
    pub rounded: LazyLock<Option<fontdue::Font>>,
    /// Caption faces from macOS: a book serif and a handwritten one.
    pub serif: LazyLock<Option<fontdue::Font>>,
    pub hand: LazyLock<Option<fontdue::Font>>,
    /// Faces with the keyboard symbols (⌘ ⌥ ⇧ ⏎ ⌫) Geist lacks, tried in order.
    pub symbols: LazyLock<Vec<fontdue::Font>>,
}

/// Load one face. Faces fontdue parses but can't draw (e.g. the variable SFNS.ttf rasterizes
/// every glyph empty) are rejected so the caller falls back to the next candidate.
fn load_font(path: &str, index: u32) -> Option<fontdue::Font> {
    let bytes = std::fs::read(path).ok()?;
    let font = fontdue::Font::from_bytes(
        bytes,
        fontdue::FontSettings {
            collection_index: index,
            ..fontdue::FontSettings::default()
        },
    )
    .ok()?;
    let (m, _) = font.rasterize('H', 32.0);
    (m.width > 0 && m.height > 0).then_some(font)
}

impl Fonts {
    pub fn load() -> Fonts {
        // Bundled Geist first (matches the UI), system faces as fallback.
        fn geist(f: &str) -> Option<fontdue::Font> {
            let p = crate::resources::Resources::dir().join("fonts").join(f);
            load_font(&p.to_string_lossy(), 0)
        }
        // A plain recording doesn't need a font, and a caption usually needs
        // just one. Parsing every system face stalls the first text frame.
        Fonts {
            regular: LazyLock::new(|| {
                geist("Geist-Medium.ttf")
                    .or_else(|| load_font("/System/Library/Fonts/HelveticaNeue.ttc", 10))
                    .or_else(|| load_font("/System/Library/Fonts/SFNS.ttf", 0))
                    .or_else(|| load_font("/System/Library/Fonts/Helvetica.ttc", 0))
            }),
            bold: LazyLock::new(|| {
                geist("Geist-Bold.ttf")
                    .or_else(|| load_font("/System/Library/Fonts/HelveticaNeue.ttc", 1))
                    .or_else(|| load_font("/System/Library/Fonts/Helvetica.ttc", 1))
            }),
            mono: LazyLock::new(|| {
                geist("GeistMono-Medium.ttf")
                    .or_else(|| load_font("/System/Library/Fonts/Menlo.ttc", 0))
            }),
            rounded: LazyLock::new(|| load_font("/System/Library/Fonts/SFNSRounded.ttf", 0)),
            serif: LazyLock::new(|| {
                load_font("/System/Library/Fonts/Supplemental/Georgia.ttf", 0)
                    .or_else(|| load_font("/System/Library/Fonts/NewYork.ttf", 0))
            }),
            hand: LazyLock::new(|| {
                load_font("/System/Library/Fonts/Noteworthy.ttc", 0)
                    .or_else(|| load_font("/System/Library/Fonts/Supplemental/ChalkboardSE.ttc", 0))
            }),
            symbols: LazyLock::new(|| {
                [
                    "/System/Library/Fonts/LucidaGrande.ttc",
                    "/System/Library/Fonts/Apple Symbols.ttf",
                    "/System/Library/Fonts/Menlo.ttc",
                ]
                .into_iter()
                .filter_map(|p| load_font(p, 0))
                .collect()
            }),
        }
    }
}

pub fn text_width(font: &fontdue::Font, text: &str, px: f32) -> f32 {
    let mut prev = None;
    text.chars()
        .map(|c| {
            let kern = prev
                .and_then(|p| font.horizontal_kern(p, c, px))
                .unwrap_or(0.0);
            prev = Some(c);
            font.metrics(c, px).advance_width + kern
        })
        .sum()
}

/// Layout of a text annotation's box, in pixels at the size it was asked for.
/// The text's left edge sits `pad_x` inside the box; its baseline is `pad + ascent` from the top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextBox {
    pub w: f32,
    pub h: f32,
    pub pad: f32,
    pub pad_x: f32,
    pub ascent: f32,
}

impl TextBox {
    /// Box for text drawn with `backdrop`. A box or pill gets more breathing room, and a pill
    /// enough side padding that its round ends never cut into the first or last letter.
    pub fn measure(font: &fontdue::Font, text: &str, px: f32, backdrop: TextBackdrop) -> TextBox {
        let (ascent, descent) = font
            .horizontal_line_metrics(px)
            .map(|m| (m.ascent, m.descent))
            .unwrap_or((px * 0.8, -px * 0.2));
        let (pad, pad_x) = match backdrop {
            TextBackdrop::Standard => (px * 0.16, px * 0.16),
            TextBackdrop::Box => (px * 0.22, px * 0.32),
            TextBackdrop::Pill => (px * 0.22, px * 0.5),
        };
        let (pad, pad_x) = (pad.max(2.0), pad_x.max(2.0));
        TextBox {
            w: text_width(font, text, px) + pad_x * 2.0,
            h: ascent - descent + pad * 2.0,
            pad,
            pad_x,
            ascent,
        }
    }

    /// Corner radius of the backdrop behind this box.
    pub fn radius(&self, backdrop: TextBackdrop) -> f32 {
        match backdrop {
            TextBackdrop::Standard => 0.0,
            TextBackdrop::Box => self.h * 0.2,
            TextBackdrop::Pill => self.h / 2.0,
        }
    }
}

/// Text with a soft drop shadow below it, so light text stays readable on light backgrounds.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_shadowed(
    pm: &mut Pixmap,
    font: &fontdue::Font,
    text: &str,
    x: f32,
    y_base: f32,
    px: f32,
    c: Rgb,
) {
    let radius = (px * 0.08).max(1.0);
    let margin = (radius * 3.0).ceil();
    let (ascent, descent) = font
        .horizontal_line_metrics(px)
        .map(|m| (m.ascent, m.descent))
        .unwrap_or((px * 0.8, -px * 0.2));
    let (sw, sh) = (
        (text_width(font, text, px) + margin * 2.0).ceil() as u32,
        (ascent - descent + margin * 2.0).ceil() as u32,
    );
    // Dark text gets no shadow: it would only muddy the edges.
    let light = (c.0 as u32 + c.1 as u32 + c.2 as u32) > 3 * 110;
    if light {
        if let Some(mut sh_pm) = Pixmap::new(sw.max(1), sh.max(1)) {
            draw_text(
                &mut sh_pm,
                font,
                text,
                margin,
                margin + ascent,
                px,
                Rgb::BLACK,
                1.0,
            );
            blur(&mut sh_pm, radius);
            let paint = tiny_skia::PixmapPaint {
                opacity: 0.45,
                ..tiny_skia::PixmapPaint::default()
            };
            pm.draw_pixmap(
                (x - margin).round() as i32,
                (y_base - ascent - margin + px * 0.04).round() as i32,
                sh_pm.as_ref(),
                &paint,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }
    draw_text(pm, font, text, x, y_base, px, c, 1.0);
}

/// Draw `text` with its baseline-left at (x, y_baseline).
pub fn draw_text(
    pm: &mut Pixmap,
    font: &fontdue::Font,
    text: &str,
    x: f32,
    y_base: f32,
    px: f32,
    c: Rgb,
    alpha: f32,
) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let mut pen = x;
    let data = pm.data_mut();
    let mut prev = None;
    for ch in text.chars() {
        if let Some(k) = prev.and_then(|p| font.horizontal_kern(p, ch, px)) {
            pen += k;
        }
        prev = Some(ch);
        let (m, bitmap) = font.rasterize(ch, px);
        let gx = (pen + m.xmin as f32).round() as i32;
        let gy = (y_base - m.height as f32 - m.ymin as f32).round() as i32;
        for row in 0..m.height {
            for col in 0..m.width {
                let cov = bitmap[row * m.width + col] as f32 / 255.0 * alpha;
                if cov <= 0.0 {
                    continue;
                }
                let (px_, py_) = (gx + col as i32, gy + row as i32);
                if px_ < 0 || py_ < 0 || px_ >= w || py_ >= h {
                    continue;
                }
                let i = ((py_ * w + px_) * 4) as usize;
                let inv = 1.0 - cov;
                data[i] = (c.0 as f32 * cov + data[i] as f32 * inv) as u8;
                data[i + 1] = (c.1 as f32 * cov + data[i + 1] as f32 * inv) as u8;
                data[i + 2] = (c.2 as f32 * cov + data[i + 2] as f32 * inv) as u8;
                data[i + 3] = (255.0 * cov + data[i + 3] as f32 * inv) as u8;
            }
        }
        pen += m.advance_width;
    }
}

/// Pixmap from straight-alpha RGBA bytes.
pub fn pixmap_from_rgba(w: u32, h: u32, mut rgba: Vec<u8>) -> Option<Pixmap> {
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a != 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
    Pixmap::from_vec(rgba, IntSize::from_wh(w, h)?)
}

pub fn scaled(pm: &Pixmap, w: u32, h: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(w.max(1), h.max(1))?;
    let sx = out.width() as f32 / pm.width() as f32;
    let sy = out.height() as f32 / pm.height() as f32;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    out.draw_pixmap(
        0,
        0,
        pm.as_ref(),
        &paint,
        Transform::from_scale(sx, sy),
        None,
    );
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_rect_point_walks_the_outline_clockwise() {
        let r = R::new(0.0, 0.0, 100.0, 60.0);
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
        // Square corners, perimeter 320: top edge, then down the right side.
        assert!(close(rounded_rect_point(r, 0.0, 0.0), (0.0, 0.0)));
        assert!(close(rounded_rect_point(r, 0.0, 50.0 / 320.0), (50.0, 0.0)));
        assert!(close(
            rounded_rect_point(r, 0.0, 130.0 / 320.0),
            (100.0, 30.0)
        ));
        assert!(close(rounded_rect_point(r, 0.0, 1.0), (0.0, 0.0)));
        // Rounded: every point lies on the outline, at most `radius` in from the box edge.
        for i in 0..200 {
            let (x, y) = rounded_rect_point(r, 20.0, i as f32 / 200.0);
            let on_edge = x.abs() < 0.01
                || (x - 100.0).abs() < 0.01
                || y.abs() < 0.01
                || (y - 60.0).abs() < 0.01;
            let corners = [(20.0, 20.0), (80.0, 20.0), (80.0, 40.0), (20.0, 40.0)];
            let on_arc = corners.iter().any(|(cx, cy)| {
                ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - 20.0 < 0.01
                    && ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() > 19.99
            });
            assert!(on_edge || on_arc, "({x}, {y}) is off the outline");
        }
    }

    #[test]
    fn blit_scaled_matches_tiny_skia_pattern_fill() {
        // A noisy opaque source, downscaled and offset into a rounded clip on a background.
        let mut src = Pixmap::new(97, 61).unwrap();
        for (i, px) in src.data_mut().chunks_exact_mut(4).enumerate() {
            let v = (i * 2_654_435_761usize) >> 7;
            px.copy_from_slice(&[
                (v & 255) as u8,
                ((v >> 8) & 255) as u8,
                ((v >> 16) & 255) as u8,
                255,
            ]);
        }
        let mut bg = Pixmap::new(80, 50).unwrap();
        bg.fill(Color::from_rgba8(20, 120, 220, 255));
        let rect = R::new(6.3, 4.7, 61.5, 38.2);
        let (sx, sy) = (rect.w / 97.0, rect.h / 61.0);
        let off = (rect.x, rect.y);
        let mask = rounded_mask(80, 50, rect, 7.0).unwrap();

        let mut fast = bg.clone();
        blit_scaled(&mut fast, &src, rect, (sx, sy), off, Some(&mask), None);
        let mut interior = bg.clone();
        blit_scaled(
            &mut interior,
            &src,
            rect,
            (sx, sy),
            off,
            Some(&mask),
            Some(R::new(10., 9., 54., 30.)),
        );
        assert_eq!(interior, fast);

        let mut slow = bg.clone();
        let paint = Paint {
            shader: Pattern::new(
                src.as_ref(),
                SpreadMode::Pad,
                FilterQuality::Bilinear,
                1.0,
                Transform::from_row(sx, 0.0, 0.0, sy, off.0, off.1),
            ),
            anti_alias: true,
            ..Paint::default()
        };
        slow.fill_rect(
            rect.skia().unwrap(),
            &paint,
            Transform::identity(),
            Some(&mask),
        );

        let worst = fast
            .data()
            .iter()
            .zip(slow.data())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(worst <= 3, "max channel difference {worst}");
    }

    #[test]
    fn fit_keeps_aspect_and_centres() {
        let r = R::new(0.0, 0.0, 200.0, 100.0).fit(1.0);
        assert_eq!((r.w, r.h), (100.0, 100.0));
        assert_eq!(r.x, 50.0);
    }

    #[test]
    fn cover_fills_target() {
        let r = R::new(0.0, 0.0, 200.0, 100.0).cover(1.0);
        assert_eq!((r.w, r.h), (200.0, 200.0));
    }

    #[test]
    fn homography_identity() {
        let q = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let h = homography(q, q).unwrap();
        let (x, y) = apply(&h, 3.0, 4.0);
        assert!((x - 3.0).abs() < 1e-6 && (y - 4.0).abs() < 1e-6);
    }

    #[test]
    fn blur_preserves_flat_colour() {
        let mut pm = Pixmap::new(16, 16).unwrap();
        pm.fill(Color::from_rgba8(100, 120, 140, 255));
        blur(&mut pm, 3.0);
        let p = pm.pixel(8, 8).unwrap();
        assert!((p.red() as i32 - 100).abs() <= 2);
    }
}
