//! CPU rasteriser for the device mockups.
//!
//! Triangles go into a 2x2 supersampled visibility buffer (depth + triangle id), then each
//! output pixel is shaded once per distinct triangle under it. Screen surfaces are not shaded:
//! they record where they land (screen coords + coverage) so a frame only has to sample the
//! video through that map. The result is a `Shot`, cached while the pose and size hold.

use super::glb::{Alpha, Material, Texture};
use super::{Posed, Rig, Surface};
use glam::{Quat, Vec2, Vec3};
use rayon::prelude::*;
use tiny_skia::Pixmap;

/// Supersampling per axis.
const SS: usize = 3;
/// Sample rows per band; a multiple of SS.
const BAND: usize = 48;
const NONE: u32 = u32::MAX;
/// The shadow renders at 1/SHADOW_Q resolution.
const SHADOW_Q: i32 = 4;

/// Where and how the device is drawn on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Canvas size in pixels.
    pub canvas: (u32, u32),
    /// Canvas rect (x, y, w, h) the framing box fills.
    pub frame: (f32, f32, f32, f32),
    /// Model-space framing box (lo, hi).
    pub bounds: (Vec2, Vec2),
    /// Tilt in degrees, same convention as the flat 3D rotation (x, then y, then z, y down).
    pub tilt: (f32, f32, f32),
}

/// Soft drop shadow under the device, in canvas pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowSpec {
    pub opacity: f32,
    pub blur: f32,
    pub offset: (f32, f32),
}

#[derive(Clone, Copy)]
struct ScreenPx {
    /// Column inside the shot.
    x: u32,
    /// Fraction of the pixel the screen covers.
    cov: f32,
    slot: u8,
    st: Vec2,
}

/// A rendered device: body colour plus the screen map, positioned on the canvas.
pub struct Shot {
    /// Top-left of the shot on the canvas.
    x0: i32,
    y0: i32,
    body: Pixmap,
    /// Screen pixels, per shot row.
    screen: Vec<Vec<ScreenPx>>,
    /// Per screen slot: screen width / height, and its height in canvas pixels.
    slots: Vec<(f32, f32)>,
    shadow: Option<(i32, i32, f32, Pixmap)>,
}

/// Visible part of the video in source pixels (x, y, w, h).
pub type Crop = (f32, f32, f32, f32);

impl Shot {
    pub fn render(rig: &Rig, fold: f32, view: View, shadow: Option<ShadowSpec>) -> Option<Shot> {
        let g = rig.pose(fold);
        render(rig, &g, view, shadow)
    }

    /// Draw the device onto `canvas` with `video` (cropped to `crop`) filling its screens.
    pub fn composite(&self, canvas: &mut Pixmap, video: Option<&Pixmap>, crop: Crop) {
        if let Some((sx, sy, op, pm)) = &self.shadow {
            canvas.draw_pixmap(
                0,
                0,
                pm.as_ref(),
                &tiny_skia::PixmapPaint {
                    opacity: *op,
                    quality: tiny_skia::FilterQuality::Bilinear,
                    ..Default::default()
                },
                tiny_skia::Transform::from_row(
                    SHADOW_Q as f32,
                    0.0,
                    0.0,
                    SHADOW_Q as f32,
                    *sx as f32,
                    *sy as f32,
                ),
                None,
            );
        }

        // When the screen shows the video smaller than its pixels, area-average it down to the
        // size it lands at first: bilinear alone skips source pixels and turns text jagged.
        let screen_h = self
            .slots
            .iter()
            .map(|s| s.1)
            .fold(0.0f32, f32::max)
            .max(1.0);
        let small;
        let (video, crop) = match video {
            Some(v) => {
                let k = crop.3 / screen_h;
                match (k > 1.05).then(|| area_down(v, crop, k)).flatten() {
                    Some((pm, c)) => {
                        small = pm;
                        (Some(&small), c)
                    }
                    None => (Some(v), crop),
                }
            }
            None => (None, crop),
        };

        let (cw, ch) = (canvas.width() as i32, canvas.height() as i32);
        let bw = self.body.width() as i32;
        let body = self.body.data();
        let row_bytes = (cw * 4) as usize;
        let (x0, y0) = (self.x0, self.y0);
        let y_lo = y0.max(0);
        let y_hi = (y0 + self.body.height() as i32).min(ch);
        if y_hi <= y_lo {
            return;
        }
        let slots = &self.slots;
        let map = |slot: u8, st: Vec2| -> (f32, f32) {
            let sa = slots.get(slot as usize).map(|s| s.0).unwrap_or(1.0);
            let va = crop.2 / crop.3.max(1.0);
            let (u, v) = if va > sa {
                (0.5 + (st.x - 0.5) * sa / va, st.y)
            } else {
                (st.x, 0.5 + (st.y - 0.5) * va / sa)
            };
            (crop.0 + u * crop.2, crop.1 + v * crop.3)
        };
        let data = canvas.data_mut();
        let span = &mut data[y_lo as usize * row_bytes..y_hi as usize * row_bytes];
        let vid = video.map(|v| (v.data(), v.width() as usize, v.height() as usize));
        let (bx_lo, bx_hi) = ((-x0).max(0), bw.min(cw - x0));
        span.par_chunks_mut(row_bytes)
            .enumerate()
            .for_each(|(i, row)| {
                let sy = (y_lo + i as i32 - y0) as usize;
                let brow = &body[sy * bw as usize * 4..(sy + 1) * bw as usize * 4];
                let scr = &self.screen[sy];
                let mut si = scr.partition_point(|p| (p.x as i32) < bx_lo);
                for bx in bx_lo..bx_hi {
                    let o = bx as usize * 4;
                    let mut src = [
                        brow[o] as u32,
                        brow[o + 1] as u32,
                        brow[o + 2] as u32,
                        brow[o + 3] as u32,
                    ];
                    // The screen's samples are disjoint from the body's: their premultiplied
                    // colours add before the pixel goes over the canvas.
                    if let Some(p) = scr.get(si).filter(|p| p.x as i32 == bx) {
                        si += 1;
                        let c = match vid {
                            Some((d, w, h)) => {
                                let (u, v) = map(p.slot, p.st);
                                bilerp(d, w, h, u, v)
                            }
                            None => [8, 8, 10],
                        };
                        let k = (p.cov * 256.0) as u32;
                        src[0] += (c[0] * k) >> 8;
                        src[1] += (c[1] * k) >> 8;
                        src[2] += (c[2] * k) >> 8;
                        src[3] += (255 * k) >> 8;
                    }
                    if src[3] == 0 {
                        continue;
                    }
                    let d = &mut row[(x0 + bx) as usize * 4..(x0 + bx) as usize * 4 + 4];
                    if src[3] >= 255 {
                        for c in 0..4 {
                            d[c] = src[c].min(255) as u8;
                        }
                    } else {
                        let k = 255 - src[3];
                        for c in 0..4 {
                            d[c] = (src[c] + (d[c] as u32 * k + 127) / 255).min(255) as u8;
                        }
                    }
                }
            });
    }
}

/// Bilinear RGB sample of an opaque RGBA8 image at pixel coords, clamped to its edges.
#[inline]
fn bilerp(d: &[u8], w: usize, h: usize, x: f32, y: f32) -> [u32; 3] {
    let fx = (x - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (y - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (fx as usize, fy as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (tx, ty) = (
        ((fx - x0 as f32) * 256.0) as u32,
        ((fy - y0 as f32) * 256.0) as u32,
    );
    let p = |x: usize, y: usize| (y * w + x) * 4;
    let (a, b, c, e) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
    let mut o = [0u32; 3];
    for k in 0..3 {
        let top = d[a + k] as u32 * (256 - tx) + d[b + k] as u32 * tx;
        let bot = d[c + k] as u32 * (256 - tx) + d[e + k] as u32 * tx;
        o[k] = (top * (256 - ty) + bot * ty) >> 16;
    }
    o
}

/// Shrink the `crop` region of `pm` by `k` (> 1) with an exact area filter: every output
/// pixel averages the source pixels its footprint covers, weighted by overlap. Returns the
/// small image and the crop that now spans it.
fn area_down(pm: &Pixmap, crop: Crop, k: f32) -> Option<(Pixmap, Crop)> {
    let (sw, sh) = (pm.width() as usize, pm.height() as usize);
    let (cx, cy) = (crop.0.max(0.0), crop.1.max(0.0));
    let (cw, ch) = (
        crop.2.min(sw as f32 - cx).max(1.0),
        crop.3.min(sh as f32 - cy).max(1.0),
    );
    let (ow, oh) = ((cw / k).ceil() as usize, (ch / k).ceil() as usize);
    // Per output index: first source index and the overlap weights from there on.
    let taps = |origin: f32, n: usize, limit: usize| -> Vec<(usize, Vec<f32>)> {
        (0..n)
            .map(|i| {
                let a = origin + i as f32 * k;
                let b = (a + k).min(limit as f32);
                let first = (a.floor() as usize).min(limit - 1);
                let mut w = vec![];
                let mut j = first;
                while (j as f32) < b && j < limit {
                    let lo = a.max(j as f32);
                    let hi = b.min(j as f32 + 1.0);
                    w.push((hi - lo).max(0.0));
                    j += 1;
                }
                let sum: f32 = w.iter().sum::<f32>().max(1e-6);
                w.iter_mut().for_each(|v| *v /= sum);
                (first, w)
            })
            .collect()
    };
    let xt = taps(cx, ow, sw);
    let yt = taps(cy, oh, sh);
    let src = pm.data();
    let mut out = Pixmap::new(ow as u32, oh as u32)?;
    out.data_mut()
        .par_chunks_mut(ow * 4)
        .zip(yt.par_iter())
        .for_each_init(
            || vec![0.0f32; ow * 3],
            |acc, (row, (y0, wy))| {
                acc.fill(0.0);
                for (dy, &wy) in wy.iter().enumerate() {
                    let srow = &src[(y0 + dy) * sw * 4..(y0 + dy + 1) * sw * 4];
                    for (x, (x0, wx)) in xt.iter().enumerate() {
                        let mut c = [0.0f32; 3];
                        for (dx, &wx) in wx.iter().enumerate() {
                            let o = (x0 + dx) * 4;
                            c[0] += srow[o] as f32 * wx;
                            c[1] += srow[o + 1] as f32 * wx;
                            c[2] += srow[o + 2] as f32 * wx;
                        }
                        let a = &mut acc[x * 3..x * 3 + 3];
                        a[0] += c[0] * wy;
                        a[1] += c[1] * wy;
                        a[2] += c[2] * wy;
                    }
                }
                for x in 0..ow {
                    for c in 0..3 {
                        row[x * 4 + c] = acc[x * 3 + c].round().clamp(0.0, 255.0) as u8;
                    }
                    row[x * 4 + 3] = 255;
                }
            },
        );
    Some((out, (0.0, 0.0, cw / k, ch / k)))
}

// ---------------------------------------------------------------- rasterisation

struct Proj {
    /// Sample-space x, y and 1/w.
    p: Vec<Vec3>,
    /// View-space normals.
    n: Vec<Vec3>,
}

fn tilt_quat(t: (f32, f32, f32)) -> Quat {
    // Matches `rotate_quad` (y down): x by -a, then y by b, then z by -c in y-up space.
    Quat::from_rotation_z(-t.2.to_radians())
        * Quat::from_rotation_y(t.1.to_radians())
        * Quat::from_rotation_x(-t.0.to_radians())
}

fn render(rig: &Rig, g: &Posed, view: View, shadow: Option<ShadowSpec>) -> Option<Shot> {
    let (lo, hi) = view.bounds;
    let size = (hi - lo).max(Vec2::splat(1e-6));
    let centre = (lo + hi) * 0.5;
    let scale = (view.frame.2 / size.x).min(view.frame.3 / size.y);
    let (fcx, fcy) = (
        view.frame.0 + view.frame.2 / 2.0,
        view.frame.1 + view.frame.3 / 2.0,
    );
    // A long lens: enough perspective to read as 3D when tilted, none to speak of straight on.
    let dist = size.max_element() * 4.5;
    let q = tilt_quat(view.tilt);
    // Screens sit a hair in front of the glass they're printed under.
    let bias = size.max_element() * 6e-4;

    let mut screen_bias = vec![false; g.pos.len()];
    for (t, s) in g.tris.iter().zip(&g.tri_surface) {
        if matches!(s, Surface::Screen(_)) {
            for &i in t {
                screen_bias[i as usize] = true;
            }
        }
    }
    let (canvas_w, canvas_h) = (view.canvas.0 as f32, view.canvas.1 as f32);
    let mut proj = Proj {
        p: Vec::with_capacity(g.pos.len()),
        n: Vec::with_capacity(g.pos.len()),
    };
    let (mut bx0, mut by0, mut bx1, mut by1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (i, (p, n)) in g.pos.iter().zip(&g.nrm).enumerate() {
        let mut v = q * Vec3::new(p.x - centre.x, p.y - centre.y, p.z);
        if screen_bias[i] {
            v.z += bias;
        }
        let w = (dist - v.z).max(dist * 0.05);
        let f = dist / w;
        let (x, y) = (fcx + v.x * scale * f, fcy - v.y * scale * f);
        bx0 = bx0.min(x);
        by0 = by0.min(y);
        bx1 = bx1.max(x);
        by1 = by1.max(y);
        proj.p.push(Vec3::new(x, y, 1.0 / w));
        proj.n.push(q * *n);
    }
    // Shot rect: the device's projected box, clipped to the canvas.
    let x0 = bx0.floor().max(0.0) as i32;
    let y0 = by0.floor().max(0.0) as i32;
    let x1 = bx1.ceil().min(canvas_w) as i32;
    let y1 = by1.ceil().min(canvas_h) as i32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let (sw, sh) = (w * SS, h * SS);
    for p in &mut proj.p {
        p.x = (p.x - x0 as f32) * SS as f32;
        p.y = (p.y - y0 as f32) * SS as f32;
    }

    // Bin triangles into sample-row bands.
    let bands = sh.div_ceil(BAND);
    let mut bins: Vec<Vec<u32>> = vec![vec![]; bands];
    for (ti, t) in g.tris.iter().enumerate() {
        let (a, b, c) = (
            proj.p[t[0] as usize],
            proj.p[t[1] as usize],
            proj.p[t[2] as usize],
        );
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        // glTF fronts wind counter-clockwise; with y down they project clockwise (area < 0).
        if area > -1e-6 {
            continue;
        }
        let ylo = a.y.min(b.y).min(c.y).max(0.0);
        let yhi = a.y.max(b.y).max(c.y).min(sh as f32 - 1.0);
        let xlo = a.x.min(b.x).min(c.x);
        let xhi = a.x.max(b.x).max(c.x);
        if yhi < ylo || xhi < 0.0 || xlo > sw as f32 {
            continue;
        }
        for band in (ylo as usize / BAND)..=(yhi as usize / BAND).min(bands - 1) {
            bins[band].push(ti as u32);
        }
    }

    let mats = rig.materials();
    let texs = rig.textures();
    let light = Lights::studio();
    // Each band rasterises into its own small, cache-resident visibility buffer and resolves
    // its own output rows, so no full-frame supersampled buffer is ever allocated.
    let mut body = Pixmap::new(w as u32, h as u32)?;
    let out_rows = BAND / SS;
    let screen: Vec<Vec<ScreenPx>> = body
        .data_mut()
        .par_chunks_mut(w * 4 * out_rows)
        .zip(bins.par_iter())
        .enumerate()
        .map_init(
            || (vec![0.0f32; sw * BAND], vec![NONE; sw * BAND]),
            |(dep, id), (band, (out, bin))| {
                let yb = band * BAND;
                let rows = BAND.min(sh - yb);
                dep[..rows * sw].fill(0.0);
                id[..rows * sw].fill(NONE);
                for &ti in bin {
                    raster_tri(g, &proj, mats, texs, ti, yb, rows, sw, dep, id);
                }
                out.chunks_mut(w * 4)
                    .enumerate()
                    .map(|(r, row)| {
                        resolve_row(g, &proj, mats, texs, &light, id, r, yb / SS + r, sw, row)
                    })
                    .collect::<Vec<_>>()
            },
        )
        .flatten()
        .collect();
    let mut slot_rows: Vec<(u32, u32)> = vec![(u32::MAX, 0); rig.screen_aspect.len()];
    for (y, line) in screen.iter().enumerate() {
        for p in line.first().into_iter().chain(line.last()) {
            if let Some(r) = slot_rows.get_mut(p.slot as usize) {
                r.0 = r.0.min(y as u32);
                r.1 = r.1.max(y as u32 + 1);
            }
        }
    }
    let slots = rig
        .screen_aspect
        .iter()
        .zip(&slot_rows)
        .map(|(&a, &(lo, hi))| (a, hi.saturating_sub(lo) as f32))
        .collect();

    let shadow = shadow
        .filter(|s| s.opacity > 0.0)
        .and_then(|s| silhouette_shadow(&body, &screen, s))
        .map(|(dx, dy, op, pm)| (x0 + dx, y0 + dy, op, pm));
    Some(Shot {
        x0,
        y0,
        body,
        screen,
        slots,
        shadow,
    })
}

/// Rasterise triangle `ti` into the band starting at sample row `yb` (`rows` tall).
#[allow(clippy::too_many_arguments)]
fn raster_tri(
    g: &Posed,
    proj: &Proj,
    mats: &[Material],
    texs: &[Texture],
    ti: u32,
    yb: usize,
    rows: usize,
    sw: usize,
    dep: &mut [f32],
    id: &mut [u32],
) {
    let t = g.tris[ti as usize];
    let (a, b, c) = (
        proj.p[t[0] as usize],
        proj.p[t[1] as usize],
        proj.p[t[2] as usize],
    );
    let cutout = match g.tri_surface[ti as usize] {
        Surface::Body(m) => mats
            .get(m as usize)
            .filter(|m| m.alpha == Alpha::Cutout)
            .and_then(|m| m.texture.and_then(|ti| texs.get(ti)).map(|t| (m, t))),
        Surface::Screen(_) => None,
    };
    let xs = (a.x.min(b.x).min(c.x).floor().max(0.0) as usize).min(sw);
    let xe = (a.x.max(b.x).max(c.x).ceil().max(0.0) as usize).min(sw);
    let ys = (a.y.min(b.y).min(c.y).floor().max(yb as f32) as usize).max(yb);
    let ye = (a.y.max(b.y).max(c.y).ceil().max(0.0) as usize).min(yb + rows);
    // Exact fixed-point edge functions (1/256 sample): neighbouring triangles agree on every
    // shared edge, so no sample can fall through a crack between them.
    const FP: f32 = 256.0;
    let q = |v: Vec3| ((v.x * FP).round() as i64, (v.y * FP).round() as i64);
    let (qa, qb, qc) = (q(a), q(b), q(c));
    let edge = |p: (i64, i64), q: (i64, i64), x: i64, y: i64| {
        (q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0)
    };
    let iarea = edge(qa, qb, qc.0, qc.1);
    if iarea >= 0 {
        return; // degenerate once snapped
    }
    // Fronts project clockwise: flip signs so inside is positive.
    let inv_area = 1.0 / -(iarea as f32);
    let step = FP as i64;
    let (s0, s1, s2) = (
        -(qc.1 - qb.1) * step,
        -(qa.1 - qc.1) * step,
        -(qb.1 - qa.1) * step,
    );
    for y in ys..ye {
        let py = (y as i64) * step + step / 2;
        let px = (xs as i64) * step + step / 2;
        // Inside: e0, e1, e2 all >= 0 (negated edges of a clockwise triangle).
        let mut e0 = -edge(qb, qc, px, py);
        let mut e1 = -edge(qc, qa, px, py);
        let mut e2 = -edge(qa, qb, px, py);
        let (d0, d1, d2) = (-s0, -s1, -s2);
        // Clip the row to where all edges are non-negative, so long thin triangles cost their
        // area, not their bounding box.
        let (mut lo, mut hi) = (0i64, (xe - xs) as i64);
        for (ev, d) in [(e0, d0), (e1, d1), (e2, d2)] {
            if d > 0 {
                lo = lo.max((-ev).div_euclid(d) - 1);
            } else if d < 0 {
                hi = hi.min(ev.div_euclid(-d) + 2);
            } else if ev < 0 {
                hi = -1;
            }
        }
        if hi <= lo {
            continue;
        }
        let (k0, k1) = (lo.max(0), hi.min((xe - xs) as i64));
        e0 += d0 * k0;
        e1 += d1 * k0;
        e2 += d2 * k0;
        let r = (y - yb) * sw;
        for x in (xs + k0 as usize)..(xs + k1.max(k0) as usize) {
            let (c0, c1, c2) = (e0, e1, e2);
            e0 += d0;
            e1 += d1;
            e2 += d2;
            if (c0 | c1 | c2) < 0 {
                continue;
            }
            let (l0, l1, l2) = (
                c0 as f32 * inv_area,
                c1 as f32 * inv_area,
                c2 as f32 * inv_area,
            );
            let iw = l0 * a.z + l1 * b.z + l2 * c.z;
            let k = r + x;
            if iw <= dep[k] {
                continue;
            }
            if let Some((m, tex)) = cutout {
                let uv = persp(l0, l1, l2, a.z, b.z, c.z, |i| g.uv[t[i] as usize]);
                if m.base.w * tex_sample(tex, uv)[3] < 0.5 {
                    continue;
                }
            }
            dep[k] = iw;
            id[k] = ti;
        }
    }
}

/// Resolve band row `r` (output row `y`): shade each pixel once per distinct triangle and
/// split body colour from screen coverage.
#[allow(clippy::too_many_arguments)]
fn resolve_row(
    g: &Posed,
    proj: &Proj,
    mats: &[Material],
    texs: &[Texture],
    light: &Lights,
    ids: &[u32],
    r: usize,
    y: usize,
    sw: usize,
    row: &mut [u8],
) -> Vec<ScreenPx> {
    let w = row.len() / 4;
    let mut scr = vec![];
    let n = (SS * SS) as f32;
    let centre = |x: usize| {
        (
            (x * SS) as f32 + SS as f32 / 2.0,
            (y * SS) as f32 + SS as f32 / 2.0,
        )
    };
    for x in 0..w {
        // Interior fast path: all samples on one triangle resolve as one.
        let first = ids[r * SS * sw + x * SS];
        if first != NONE
            && (0..SS).all(|sy| (0..SS).all(|sx| ids[(r * SS + sy) * sw + x * SS + sx] == first))
        {
            let t = g.tris[first as usize];
            let (a, b, c) = (
                proj.p[t[0] as usize],
                proj.p[t[1] as usize],
                proj.p[t[2] as usize],
            );
            let (px, py) = centre(x);
            let (l0, l1, l2) = bary(a, b, c, px, py);
            match g.tri_surface[first as usize] {
                Surface::Screen(slot) => scr.push(ScreenPx {
                    x: x as u32,
                    cov: 1.0,
                    slot,
                    st: persp(l0, l1, l2, a.z, b.z, c.z, |i| g.st[t[i] as usize]),
                }),
                Surface::Body(m) => {
                    let nrm = persp(l0, l1, l2, a.z, b.z, c.z, |i| proj.n[t[i] as usize]);
                    let uv = persp(l0, l1, l2, a.z, b.z, c.z, |i| g.uv[t[i] as usize]);
                    let col = shade(mats.get(m as usize), texs, nrm, uv, light);
                    let o = x * 4;
                    row[o] = (col.x * 255.0).round().clamp(0.0, 255.0) as u8;
                    row[o + 1] = (col.y * 255.0).round().clamp(0.0, 255.0) as u8;
                    row[o + 2] = (col.z * 255.0).round().clamp(0.0, 255.0) as u8;
                    row[o + 3] = 255;
                }
            }
            continue;
        }
        let mut acc = Vec3::ZERO;
        let mut alpha = 0.0f32;
        let (mut sc, mut st, mut slot) = (0.0f32, Vec2::ZERO, 0u8);
        let mut memo: [(u32, Vec3); SS * SS] = [(NONE, Vec3::ZERO); SS * SS];
        let mut nm = 0;
        for sy in 0..SS {
            for sx in 0..SS {
                let ti = ids[(r * SS + sy) * sw + x * SS + sx];
                if ti == NONE {
                    continue;
                }
                let t = g.tris[ti as usize];
                let (a, b, c) = (
                    proj.p[t[0] as usize],
                    proj.p[t[1] as usize],
                    proj.p[t[2] as usize],
                );
                match g.tri_surface[ti as usize] {
                    Surface::Screen(s) => {
                        let (xs, ys) = ((x * SS + sx) as f32 + 0.5, (y * SS + sy) as f32 + 0.5);
                        let (l0, l1, l2) = bary(a, b, c, xs, ys);
                        st += persp(l0, l1, l2, a.z, b.z, c.z, |i| g.st[t[i] as usize]);
                        sc += 1.0;
                        slot = s;
                    }
                    Surface::Body(m) => {
                        let col = match memo[..nm].iter().find(|e| e.0 == ti) {
                            Some(e) => e.1,
                            None => {
                                // Shade at the pixel centre: once per triangle per pixel.
                                let c0 = centre(x);
                                let (l0, l1, l2) = bary(a, b, c, c0.0, c0.1);
                                let nrm =
                                    persp(l0, l1, l2, a.z, b.z, c.z, |i| proj.n[t[i] as usize]);
                                let uv = persp(l0, l1, l2, a.z, b.z, c.z, |i| g.uv[t[i] as usize]);
                                let col = shade(mats.get(m as usize), texs, nrm, uv, light);
                                memo[nm] = (ti, col);
                                nm += 1;
                                col
                            }
                        };
                        acc += col;
                        alpha += 1.0;
                    }
                }
            }
        }
        if alpha > 0.0 {
            // Display-encoded colour summed per covered sample: already premultiplied.
            let c = acc / n;
            let o = x * 4;
            row[o] = (c.x * 255.0).round().clamp(0.0, 255.0) as u8;
            row[o + 1] = (c.y * 255.0).round().clamp(0.0, 255.0) as u8;
            row[o + 2] = (c.z * 255.0).round().clamp(0.0, 255.0) as u8;
            row[o + 3] = (alpha / n * 255.0).round() as u8;
        }
        if sc > 0.0 {
            scr.push(ScreenPx {
                x: x as u32,
                cov: sc / n,
                slot,
                st: st / sc,
            });
        }
    }
    scr
}

/// The device's silhouette at 1/SHADOW_Q resolution, padded and blurred. Returns its offset
/// from the shot's top-left, opacity and pixmap.
fn silhouette_shadow(
    body: &Pixmap,
    screen: &[Vec<ScreenPx>],
    s: ShadowSpec,
) -> Option<(i32, i32, f32, Pixmap)> {
    let q = SHADOW_Q as usize;
    let (w, h) = (body.width() as usize, body.height() as usize);
    let pad = (s.blur * 2.0 / q as f32).ceil() as usize + 2;
    let (qw, qh) = (w / q + pad * 2 + 1, h / q + pad * 2 + 1);
    let mut pm = Pixmap::new(qw as u32, qh as u32)?;
    let src = body.data();
    pm.data_mut()
        .par_chunks_mut(qw * 4)
        .enumerate()
        .for_each(|(qy, out)| {
            let Some(y0) = (qy * q).checked_sub(pad * q) else {
                return;
            };
            let mut acc = vec![0u32; qw];
            for y in y0..(y0 + q).min(h) {
                for x in 0..w {
                    acc[x / q + pad] += src[(y * w + x) * 4 + 3] as u32;
                }
                for p in &screen[y] {
                    acc[p.x as usize / q + pad] += (p.cov * 255.0) as u32;
                }
            }
            for (x, v) in acc.into_iter().enumerate() {
                out[x * 4 + 3] = (v / (q * q) as u32).min(255) as u8;
            }
        });
    super::super::render::gfx::blur_passes(&mut pm, s.blur / q as f32, 2);
    let off = |o: f32| o.round() as i32 - (pad * q) as i32;
    Some((off(s.offset.0), off(s.offset.1), s.opacity, pm))
}

fn bary(a: Vec3, b: Vec3, c: Vec3, px: f32, py: f32) -> (f32, f32, f32) {
    let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if area.abs() < 1e-12 {
        return (1.0, 0.0, 0.0);
    }
    let w0 = ((b.x - px) * (c.y - py) - (b.y - py) * (c.x - px)) / area;
    let w1 = ((c.x - px) * (a.y - py) - (c.y - py) * (a.x - px)) / area;
    (w0, w1, 1.0 - w0 - w1)
}

/// Perspective-correct blend of a per-vertex attribute from screen-space barycentrics.
fn persp<T>(l0: f32, l1: f32, l2: f32, z0: f32, z1: f32, z2: f32, v: impl Fn(usize) -> T) -> T
where
    T: std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>,
{
    let (a, b, c) = (l0 * z0, l1 * z1, l2 * z2);
    let s = (a + b + c).max(1e-12);
    v(0) * (a / s) + v(1) * (b / s) + v(2) * (c / s)
}

// ---------------------------------------------------------------- shading

struct Light {
    dir: Vec3,
    power: f32,
}

struct Lights {
    keys: [Light; 4],
}

impl Lights {
    /// A product-shot studio: soft key top-left, fill right, two rims behind for edge glints.
    fn studio() -> Lights {
        Lights {
            keys: [
                Light {
                    dir: Vec3::new(-0.45, 0.75, 0.55).normalize(),
                    power: 2.4,
                },
                Light {
                    dir: Vec3::new(0.7, 0.15, 0.7).normalize(),
                    power: 0.7,
                },
                Light {
                    dir: Vec3::new(0.95, 0.35, -0.2).normalize(),
                    power: 1.6,
                },
                Light {
                    dir: Vec3::new(-0.95, 0.1, -0.25).normalize(),
                    power: 1.1,
                },
            ],
        }
    }

    /// Radiance seen along reflection `r` from a surface of `rough`ness.
    fn spec(&self, r: Vec3, rough: f32) -> f32 {
        let sharp = (2.0 / (rough * rough + 0.03)).min(70.0);
        let soft = 1.0 - 0.55 * rough;
        let mut s = 0.04 + 0.1 * (r.y * 0.5 + 0.5);
        for l in &self.keys {
            s += l.power * soft * ((r.dot(l.dir) - 1.0) * sharp).exp();
        }
        s
    }

    fn diffuse(&self, n: Vec3) -> f32 {
        let mut d = 0.12 + 0.1 * (n.y * 0.5 + 0.5);
        for l in &self.keys {
            d += l.power * 0.35 * n.dot(l.dir).max(0.0);
        }
        d
    }
}

fn shade(m: Option<&Material>, texs: &[Texture], n: Vec3, uv: Vec2, l: &Lights) -> Vec3 {
    let Some(m) = m else {
        return Vec3::splat(0.02);
    };
    let mut albedo = m.base.truncate();
    if let Some(t) = m.texture.and_then(|i| texs.get(i)) {
        let s = tex_sample(t, uv);
        albedo *= Vec3::new(s[0], s[1], s[2]);
    }
    let mut n = n.normalize_or_zero();
    let v = Vec3::Z;
    if n.z < 0.0 {
        n = -n;
    }
    let nv = n.dot(v).clamp(0.0, 1.0);
    let r = n * (2.0 * nv) - v;
    let rough = m.roughness.clamp(0.03, 1.0);
    let metal = m.metallic.clamp(0.0, 1.0);
    let f0 = Vec3::splat(0.04).lerp(albedo, metal);
    let fres = f0 + (Vec3::ONE - f0) * (1.0 - nv).powi(5) * (1.0 - rough * 0.7);
    let mut c = albedo * (1.0 - metal) * l.diffuse(n) + fres * l.spec(r, rough);
    if m.clearcoat > 0.0 {
        let fc = 0.04 + 0.96 * (1.0 - nv).powi(5);
        c += Vec3::splat(m.clearcoat * fc * l.spec(r, 0.06));
    }
    // Filmic shoulder, then display encoding.
    let c = c * 1.1 / (c + Vec3::splat(0.85));
    Vec3::new(to_srgb(c.x), to_srgb(c.y), to_srgb(c.z))
}

fn to_srgb(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

fn from_srgb(x: f32) -> f32 {
    if x <= 0.040_45 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// Bilinear, repeat-wrapped sample: linear RGB and alpha.
fn tex_sample(t: &Texture, uv: Vec2) -> [f32; 4] {
    let (w, h) = (t.w as i32, t.h as i32);
    if w == 0 || h == 0 {
        return [1.0; 4];
    }
    let fx = uv.x.rem_euclid(1.0) * w as f32 - 0.5;
    let fy = uv.y.rem_euclid(1.0) * h as f32 - 0.5;
    let (x0, y0) = (fx.floor() as i32, fy.floor() as i32);
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let px = |x: i32, y: i32| -> [f32; 4] {
        let i = ((y.rem_euclid(h) * w + x.rem_euclid(w)) * 4) as usize;
        let p = &t.rgba[i..i + 4];
        [
            from_srgb(p[0] as f32 / 255.0),
            from_srgb(p[1] as f32 / 255.0),
            from_srgb(p[2] as f32 / 255.0),
            p[3] as f32 / 255.0,
        ]
    };
    let (a, b, c, d) = (
        px(x0, y0),
        px(x0 + 1, y0),
        px(x0, y0 + 1),
        px(x0 + 1, y0 + 1),
    );
    let mut o = [0.0; 4];
    for i in 0..4 {
        let top = a[i] + (b[i] - a[i]) * tx;
        let bot = c[i] + (d[i] - c[i]) * tx;
        o[i] = top + (bot - top) * ty;
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_down_averages_every_covered_pixel() {
        // One-pixel black/white stripes: bilinear would pick one or the other, the area filter
        // lands on grey.
        let mut pm = Pixmap::new(8, 4).expect("pixmap");
        for (i, px) in pm.data_mut().chunks_exact_mut(4).enumerate() {
            let v = if i % 2 == 0 { 0 } else { 255 };
            px.copy_from_slice(&[v, v, v, 255]);
        }
        let (small, crop) = area_down(&pm, (0.0, 0.0, 8.0, 4.0), 2.0).expect("downsized");
        assert_eq!((small.width(), small.height()), (4, 2));
        assert_eq!(crop, (0.0, 0.0, 4.0, 2.0));
        for px in small.data().chunks_exact(4) {
            assert!((126..=129).contains(&px[0]), "{px:?}");
        }
        // A fractional factor keeps total brightness.
        let (small, _) = area_down(&pm, (0.0, 0.0, 8.0, 4.0), 1.6).expect("downsized");
        let mean = small
            .data()
            .chunks_exact(4)
            .map(|p| p[0] as f32)
            .sum::<f32>()
            / (small.width() * small.height()) as f32;
        assert!((mean - 127.5).abs() < 12.0, "{mean}");
    }
}
