//! 3D device mockups: loads the bundled .glb models, poses them (the Duo's hinge animation),
//! rasterises them on the CPU and maps the recording onto their screens.
//!
//! A render is split so the per-frame cost stays tiny: the device body and a per-pixel screen
//! map are rendered once per pose and size (`Shot`), and each frame only samples the video
//! through that map (`Shot::composite`).

pub mod glb;
mod raster;

pub use raster::{ShadowSpec, Shot, View};

use crate::project::Device;
use glam::{Mat3, Mat4, Quat, Vec2, Vec3};
use glb::{Model, Track};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

/// Which model file, independent of per-project state like the Duo's fold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    IPhone18ProMax,
    GalaxyS26Ultra,
    IPhoneDuo,
    MacBookPro14M4,
}

impl Kind {
    pub const ALL: [Kind; 4] = [
        Kind::IPhone18ProMax,
        Kind::GalaxyS26Ultra,
        Kind::IPhoneDuo,
        Kind::MacBookPro14M4,
    ];

    pub fn of(d: Device) -> Kind {
        match d {
            Device::IPhone18ProMax => Kind::IPhone18ProMax,
            Device::GalaxyS26Ultra => Kind::GalaxyS26Ultra,
            Device::IPhoneDuo(_) => Kind::IPhoneDuo,
            Device::MacBookPro14M4(_) => Kind::MacBookPro14M4,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::IPhone18ProMax => "iPhone 18 Pro Max",
            Kind::GalaxyS26Ultra => "Galaxy S26 Ultra",
            Kind::IPhoneDuo => "iPhone Duo",
            Kind::MacBookPro14M4 => "MacBook Pro 14-inch M4",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Kind::IPhone18ProMax => "devices/iphone-18-pro-max.glb",
            Kind::GalaxyS26Ultra => "devices/galaxy-s26-ultra.glb",
            Kind::IPhoneDuo => "devices/iphone-duo.glb",
            // Sketchfab export is named for the M5 chassis. Same body as the 14-inch M4.
            Kind::MacBookPro14M4 => "devices/macbook_pro_14-inch_m5.glb",
        }
    }

    /// Materials whose surfaces show the recording.
    fn screen_materials(self) -> &'static [&'static str] {
        match self {
            Kind::IPhone18ProMax | Kind::GalaxyS26Ultra => &["Screen"],
            Kind::IPhoneDuo => &["C_NS_Screen_Inner", "C_NS_Screen_Outer"],
            // Sketchfab hashed the display material. It is the only emissive surface.
            Kind::MacBookPro14M4 => &["HlQwFCAPWzetDQy"],
        }
    }
}

/// Inspector tile image, relative to the assets dir.
pub fn thumb_rel(k: Kind) -> &'static str {
    match k {
        Kind::IPhone18ProMax => "ui/device-iphone-18-pro-max.png",
        Kind::GalaxyS26Ultra => "ui/device-galaxy-s26-ultra.png",
        Kind::IPhoneDuo => "ui/device-iphone-duo.png",
        Kind::MacBookPro14M4 => "ui/device-macbook-pro-14-m4.png",
    }
}

// ---------------------------------------------------------------- fold timing

/// Seconds a fold or unfold takes.
pub const FOLD_SECS: f64 = 1.2;

/// Gentle start, firm middle, soft landing: how a hand opens a hinge.
pub fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * x * (x * (x * 6.0 - 15.0) + 10.0)
}

// ---------------------------------------------------------------- rig

/// A loaded model plus everything derived once from it.
pub struct Rig {
    model: Model,
    /// For every mesh prim (mesh, prim), the screen slot it shows, if any.
    screens: HashMap<(usize, usize), usize>,
    /// Per screen slot: per-vertex screen coords (0..1, y down) and the screen's width / height.
    screen_st: Vec<Vec<Vec2>>,
    pub screen_aspect: Vec<f32>,
    /// Per screen slot: its model-space rect (lo, hi) in the pose where it faces the viewer.
    screen_rect: Vec<(Vec2, Vec2)>,
    /// Open and folded x/y bounds.
    open_box: (Vec2, Vec2),
    folded_box: (Vec2, Vec2),
    /// Animation time for the open and the folded pose.
    open_t: f32,
    folded_t: f32,
    /// Turn applied when folded so the cover screen faces the viewer.
    folded_turn: Quat,
    /// Lid swing for models with no authored hinge animation. None on the phones.
    hinge: Option<Hinge>,
}

/// A lid (or any rigid subtree) rotating about a fixed axis as `fold` goes 0 → 1.
struct Hinge {
    /// Root of the swinging subtree.
    root: usize,
    /// Pivot in open-pose world space.
    pivot: Vec3,
    axis: Vec3,
    /// Radians from open to closed, right-handed about `axis`.
    closed: f32,
}

static RIGS: OnceLock<Mutex<HashMap<Kind, Arc<Rig>>>> = OnceLock::new();

/// The rig for `kind`, loaded from `assets` on first use. Errors are logged once per call.
pub fn rig(assets: &Path, kind: Kind) -> Option<Arc<Rig>> {
    let map = RIGS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(r) = map.lock().ok()?.get(&kind) {
        return Some(r.clone());
    }
    let path = assets.join(kind.file());
    let rig = match std::fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|b| glb::parse(&b).map_err(|e| e.to_string()))
        .and_then(|m| Rig::new(kind, m))
    {
        Ok(r) => Arc::new(r),
        Err(e) => {
            eprintln!(
                "rec: the {} mockup could not load from {}: {e}. Frames render without the device.",
                kind.name(),
                path.display()
            );
            return None;
        }
    };
    map.lock().ok()?.insert(kind, rig.clone());
    Some(rig)
}

/// World-space geometry for one pose, flattened for the rasteriser.
pub struct Posed {
    pub pos: Vec<Vec3>,
    pub nrm: Vec<Vec3>,
    pub uv: Vec<Vec2>,
    /// Screen coords; zero for non-screen vertices.
    pub st: Vec<Vec2>,
    pub tris: Vec<[u32; 3]>,
    pub tri_surface: Vec<Surface>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    Body(u16),
    Screen(u8),
}

impl Rig {
    fn new(kind: Kind, model: Model) -> Result<Rig, String> {
        let names = kind.screen_materials();
        let mut screens = HashMap::new();
        for (mi, m) in model.meshes.iter().enumerate() {
            for (pi, p) in m.prims.iter().enumerate() {
                let name = p
                    .material
                    .and_then(|i| model.materials.get(i))
                    .map(|m| m.name.as_str());
                if let Some(slot) = names.iter().position(|n| Some(*n) == name) {
                    screens.insert((mi, pi), slot);
                }
            }
        }
        if screens.is_empty() {
            return Err(format!(
                "no screen surface (material {names:?}) in the model"
            ));
        }
        let (open_t, folded_t) = match &model.animation {
            Some(a) => (0.0, a.duration),
            None => (0.0, 0.0),
        };
        let mut rig = Rig {
            model,
            screens,
            screen_st: vec![vec![]; names.len()],
            screen_aspect: vec![1.0; names.len()],
            screen_rect: vec![(Vec2::ZERO, Vec2::ONE); names.len()],
            open_box: (Vec2::ZERO, Vec2::ONE),
            folded_box: (Vec2::ZERO, Vec2::ONE),
            open_t,
            folded_t,
            folded_turn: Quat::IDENTITY,
            hinge: None,
        };
        // The open pose is the animation end whose first screen faces the viewer most.
        if rig.model.animation.is_some() {
            let facing = |t: f32| rig.screen_facing(&rig.world_prims(t), 0);
            if facing(rig.folded_t) > facing(rig.open_t) {
                std::mem::swap(&mut rig.open_t, &mut rig.folded_t);
            }
            // Folded, the cover screen should face the viewer: turn the phone if it doesn't.
            if names.len() > 1 && rig.screen_facing(&rig.world_prims(rig.folded_t), 1) < 0.0 {
                rig.folded_turn = Quat::from_rotation_y(std::f32::consts::PI);
            }
        }
        // Screen coords come from each screen's own facing pose, so the picture stays upright.
        for slot in 0..names.len() {
            let (t, turn) = if slot == 0 {
                (rig.open_t, Quat::IDENTITY)
            } else {
                (rig.folded_t, rig.folded_turn)
            };
            let prims = rig.world_prims(t);
            let mut st_all = vec![];
            let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
            for (key, pos, _) in &prims {
                if rig.screens.get(key) == Some(&slot) {
                    for p in pos {
                        let q = (turn * *p).truncate();
                        lo = lo.min(q);
                        hi = hi.max(q);
                    }
                }
            }
            let size = (hi - lo).max(Vec2::splat(1e-6));
            for (key, pos, _) in &prims {
                if rig.screens.get(key) == Some(&slot) {
                    st_all.push((
                        *key,
                        pos.iter()
                            .map(|p| {
                                let q = (turn * *p).truncate();
                                Vec2::new((q.x - lo.x) / size.x, (hi.y - q.y) / size.y)
                            })
                            .collect::<Vec<_>>(),
                    ));
                }
            }
            rig.screen_aspect[slot] = size.x / size.y;
            rig.screen_rect[slot] = (lo, hi);
            // Flattened in prim order, matching `pose`.
            rig.screen_st[slot] = st_all.into_iter().flat_map(|(_, v)| v).collect();
        }
        // A model with no hinge clip (the MacBook) still closes: the screen half swings
        // about the axle where it meets the base.
        rig.hinge = rig.detect_hinge();
        rig.open_box = rig.pose_bounds(0.0);
        rig.folded_box = rig.pose_bounds(1.0);
        Ok(rig)
    }

    /// Lid root: the screen's ancestor whose parent also holds the rest of the body.
    fn lid_root(model: &Model, screens: &HashMap<(usize, usize), usize>) -> Option<usize> {
        let mut parent = vec![None; model.nodes.len()];
        for (i, n) in model.nodes.iter().enumerate() {
            for &c in &n.children {
                if c < parent.len() {
                    parent[c] = Some(i);
                }
            }
        }
        let mut on_screen = vec![false; model.nodes.len()];
        for (i, n) in model.nodes.iter().enumerate() {
            let Some(mi) = n.mesh else { continue };
            let Some(mesh) = model.meshes.get(mi) else {
                continue;
            };
            if mesh
                .prims
                .iter()
                .enumerate()
                .any(|(pi, _)| screens.contains_key(&(mi, pi)))
            {
                let mut n = i;
                loop {
                    on_screen[n] = true;
                    match parent[n] {
                        Some(p) => n = p,
                        None => break,
                    }
                }
            }
        }
        let mut best: Option<usize> = None;
        for (i, marked) in on_screen.iter().copied().enumerate() {
            if !marked {
                continue;
            }
            let Some(p) = parent[i] else { continue };
            let splits = model.nodes[p]
                .children
                .iter()
                .any(|&c| c < on_screen.len() && !on_screen[c]);
            if !splits {
                continue;
            }
            best = Some(match best {
                Some(b) if ancestor(model, &parent, b, i) => b,
                _ => i,
            });
        }
        best
    }

    /// Swing the screen half shut. The phones already have a clip, so they stay None.
    fn detect_hinge(&self) -> Option<Hinge> {
        if self.model.animation.is_some() {
            return None;
        }
        let root = Self::lid_root(&self.model, &self.screens)?;
        let worlds = self.worlds(0.0, 0.0);
        let lid = subtree(&self.model, root);
        let mut lid_pts = Vec::new();
        let mut body_pts = Vec::new();
        for (i, node) in self.model.nodes.iter().enumerate() {
            let Some(mi) = node.mesh else { continue };
            let Some(mesh) = self.model.meshes.get(mi) else {
                continue;
            };
            let into = if lid[i] { &mut lid_pts } else { &mut body_pts };
            for prim in &mesh.prims {
                let step = (prim.pos.len() / 800).max(1);
                for p in prim.pos.iter().step_by(step) {
                    into.push(worlds[i].transform_point3(*p));
                }
            }
        }
        if lid_pts.len() < 8 || body_pts.len() < 8 {
            return None;
        }
        let bounds = |pts: &[Vec3]| {
            let mut lo = Vec3::splat(f32::MAX);
            let mut hi = Vec3::splat(f32::MIN);
            for p in pts {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
            (lo, hi)
        };
        let centroid = |pts: &[Vec3]| pts.iter().copied().sum::<Vec3>() / pts.len() as f32;
        let (blo, bhi) = bounds(&body_pts);
        let body_c = centroid(&body_pts);
        let lid_c = centroid(&lid_pts);
        let ext = bhi - blo;
        let thin = if ext.x <= ext.y && ext.x <= ext.z {
            0
        } else if ext.y <= ext.z {
            1
        } else {
            2
        };
        let mut up = Vec3::ZERO;
        up[thin] = if lid_c[thin] >= body_c[thin] {
            1.0
        } else {
            -1.0
        };
        let plane = body_c + up * (ext[thin] * 0.5);
        let height = |p: Vec3| (p - plane).dot(up);
        let mut near: Vec<Vec3> = lid_pts
            .iter()
            .copied()
            .filter(|p| height(*p) < 0.012)
            .collect();
        if near.len() < 12 {
            let mut order = lid_pts.clone();
            order.sort_by(|a, b| height(*a).total_cmp(&height(*b)));
            near = order
                .into_iter()
                .take(lid_pts.len().clamp(12, 80))
                .collect();
        }
        let pivot = centroid(&near);
        let mut axis = principal_axis(&near, pivot);
        if axis.x < 0.0 {
            axis = -axis;
        }
        if axis.length_squared() < 1e-8 {
            return None;
        }
        let perp = |p: Vec3| {
            let d = p - pivot;
            d - axis * d.dot(axis)
        };
        let tip = lid_pts.iter().copied().max_by(|a, b| {
            perp(*a)
                .length_squared()
                .total_cmp(&perp(*b).length_squared())
        })?;
        let rel = perp(tip);
        let mut toward = body_c - pivot;
        toward -= axis * toward.dot(axis);
        toward -= up * toward.dot(up);
        if toward.length_squared() < 1e-10 || rel.length_squared() < 1e-10 {
            return None;
        }
        // Lay the lid onto the keyboard. The barrel centroid sits inside the base,
        // so rotating about it plants the shell in the keys.
        let flat = toward.normalize();
        let reach = rel.length();
        let along = reach;
        let target = flat * along;
        let closed0 = axis.dot(rel.cross(target)).atan2(rel.dot(target));
        if closed0.abs() < 0.2 {
            return None;
        }
        let axle = pivot;
        let over_deck = |pivot: Vec3, angle: f32| -> Option<(f32, f32)> {
            let spin = spin_about(pivot, axis, angle);
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            for p in &lid_pts {
                let q = spin.transform_point3(*p);
                if (q - axle).dot(flat) <= 0.025 {
                    continue;
                }
                let h = (q - plane).dot(up);
                lo = lo.min(h);
                hi = hi.max(h);
            }
            (hi > lo).then_some((lo, hi))
        };
        let mut closed = closed0;
        let mut best_span = f32::MAX;
        for i in -24..=24 {
            let angle = closed0 + i as f32 * 0.25_f32.to_radians();
            let Some((lo, hi)) = over_deck(axle, angle) else {
                continue;
            };
            let span = hi - lo;
            if span < best_span {
                best_span = span;
                closed = angle;
            }
        }
        // Seat the shell on the chassis rim. Clearing the keycaps leaves the seam
        // open, which is the gap around a shut lid.
        let mut width = 0.0f32;
        let mut front = f32::MIN;
        for p in &body_pts {
            width = width.max((p.x - axle.x).abs());
            front = front.max((*p - axle).dot(flat));
        }
        let seat = |pivot: Vec3, angle: f32| -> Option<f32> {
            let spin = spin_about(pivot, axis, angle);
            let mut body_h = Vec::new();
            let mut lid_h = Vec::new();
            let on_rim = |q: Vec3| {
                (q - axle).dot(flat) > front - 0.014 || (q.x - axle.x).abs() > width - 0.01
            };
            for p in &body_pts {
                if on_rim(*p) {
                    body_h.push(p.dot(up));
                }
            }
            for p in &lid_pts {
                let q = spin.transform_point3(*p);
                if on_rim(q) {
                    lid_h.push(q.dot(up));
                }
            }
            if body_h.len() < 12 || lid_h.len() < 12 {
                return None;
            }
            body_h.sort_by(|a, b| a.total_cmp(b));
            lid_h.sort_by(|a, b| a.total_cmp(b));
            // High rim of the base against the low lip of the lid.
            let body_lip = body_h[body_h.len() * 9 / 10];
            let lid_lip = lid_h[lid_h.len() / 12];
            Some(lid_lip - body_lip)
        };
        let mut rise_lo = -0.012f32;
        let mut rise_hi = 0.02f32;
        for _ in 0..22 {
            let mid = (rise_lo + rise_hi) * 0.5;
            match seat(axle + up * mid, closed) {
                // Still above the rim: try a lower axle.
                Some(g) if g > -0.0002 => rise_hi = mid,
                _ => rise_lo = mid,
            }
        }
        let mut pivot = axle + up * rise_lo;
        // Raising the axle also slides the shut lid back, so the front lip of the
        // base (the notch) sticks out. Shift the pivot so the closed lid meets the base.
        let spin = spin_about(pivot, axis, closed);
        let extent = |pts: &[Vec3], spun: bool| {
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            for p in pts {
                let q = if spun { spin.transform_point3(*p) } else { *p };
                let t = (q - pivot).dot(flat);
                lo = lo.min(t);
                hi = hi.max(t);
            }
            (lo, hi)
        };
        let (lid_lo, lid_hi) = extent(&lid_pts, true);
        let (body_lo, body_hi) = extent(&body_pts, false);
        let slide = ((body_lo + body_hi) - (lid_lo + lid_hi)) * 0.5;
        if slide.abs() > 1e-4 && slide.abs() < 0.04 {
            let q = Quat::from_axis_angle(axis, closed);
            let e1 = (up - axis * up.dot(axis)).normalize_or_zero();
            let e2 = axis.cross(e1);
            if e1.length_squared() > 0.5 && e2.length_squared() > 0.5 {
                let col = |e: Vec3| e - q * e;
                let (c1, c2) = (col(e1), col(e2));
                let rhs = flat * slide;
                let (m11, m21, m12, m22) = (c1.dot(e1), c1.dot(e2), c2.dot(e1), c2.dot(e2));
                let det = m11 * m22 - m12 * m21;
                if det.abs() > 1e-8 {
                    let (r1, r2) = (rhs.dot(e1), rhs.dot(e2));
                    let s1 = (r1 * m22 - r2 * m12) / det;
                    let s2 = (m11 * r2 - m21 * r1) / det;
                    pivot += e1 * s1 + e2 * s2;
                }
            }
        }
        Some(Hinge {
            root,
            pivot,
            axis,
            closed,
        })
    }

    /// Average z of a screen slot's normals: +1 faces the viewer.
    fn screen_facing(&self, prims: &[((usize, usize), Vec<Vec3>, Vec<Vec3>)], slot: usize) -> f32 {
        let (mut sum, mut n) = (0.0, 0usize);
        for (key, _, nrm) in prims {
            if self.screens.get(key) == Some(&slot) {
                for v in nrm {
                    sum += v.z;
                    n += 1;
                }
            }
        }
        if n == 0 { 0.0 } else { sum / n as f32 }
    }

    fn anim_time(&self, fold: f32) -> f32 {
        self.open_t + (self.folded_t - self.open_t) * fold.clamp(0.0, 1.0)
    }

    /// Local transforms of every node at animation time `t`.
    fn locals(&self, t: f32) -> Vec<glb::Trs> {
        let mut l: Vec<glb::Trs> = self.model.nodes.iter().map(|n| n.local).collect();
        if let Some(a) = &self.model.animation {
            for c in &a.channels {
                let Some(trs) = l.get_mut(c.node) else {
                    continue;
                };
                let (i, k) = key_at(&c.times, t);
                match &c.track {
                    Track::Translation(v) => trs.t = v[i].lerp(v[(i + 1).min(v.len() - 1)], k),
                    Track::Scale(v) => trs.s = v[i].lerp(v[(i + 1).min(v.len() - 1)], k),
                    Track::Rotation(v) => trs.r = v[i].slerp(v[(i + 1).min(v.len() - 1)], k),
                }
            }
        }
        l
    }

    /// World matrix of every node at animation time `t`, with the lid swung by `fold`.
    fn worlds(&self, t: f32, fold: f32) -> Vec<Mat4> {
        let locals = self.locals(t);
        let mut world = vec![Mat4::IDENTITY; self.model.nodes.len()];
        let mut stack: Vec<(usize, Mat4)> = self
            .model
            .roots
            .iter()
            .map(|&r| (r, Mat4::IDENTITY))
            .collect();
        let swing = self.hinge.as_ref().map(|h| {
            (
                h.root,
                spin_about(h.pivot, h.axis, h.closed * fold.clamp(0.0, 1.0)),
            )
        });
        while let Some((n, parent)) = stack.pop() {
            let mut w = parent * locals[n].matrix();
            if let Some((root, spin)) = swing {
                if n == root {
                    w = spin * w;
                }
            }
            world[n] = w;
            for &c in &self.model.nodes[n].children {
                if c < world.len() {
                    stack.push((c, w));
                }
            }
        }
        world
    }

    /// Every drawable prim in world space at time `t` and lid `fold`: (key, positions, normals).
    #[allow(clippy::type_complexity)]
    fn world_prims(&self, t: f32) -> Vec<((usize, usize), Vec<Vec3>, Vec<Vec3>)> {
        self.posed_prims(t, 0.0)
    }

    #[allow(clippy::type_complexity)]
    fn posed_prims(&self, t: f32, fold: f32) -> Vec<((usize, usize), Vec<Vec3>, Vec<Vec3>)> {
        let world = self.worlds(t, fold);
        let mut out = vec![];
        let mut visit: Vec<usize> = self.model.roots.clone();
        let mut order = vec![];
        while let Some(n) = visit.pop() {
            order.push(n);
            visit.extend(self.model.nodes[n].children.iter().rev().copied());
        }
        for n in order {
            let node = &self.model.nodes[n];
            let Some(mi) = node.mesh else { continue };
            let Some(mesh) = self.model.meshes.get(mi) else {
                continue;
            };
            let joints: Option<Vec<Mat4>> =
                node.skin.and_then(|s| self.model.skins.get(s)).map(|s| {
                    s.joints
                        .iter()
                        .zip(&s.inverse_bind)
                        .map(|(&j, ib)| world.get(j).copied().unwrap_or(Mat4::IDENTITY) * *ib)
                        .collect()
                });
            for (pi, p) in mesh.prims.iter().enumerate() {
                let (pos, nrm) = match (&joints, p.skin.is_empty()) {
                    (Some(js), false) => p
                        .pos
                        .iter()
                        .zip(&p.nrm)
                        .zip(&p.skin)
                        .map(|((v, nv), w)| {
                            let mut m = Mat4::ZERO;
                            for &(j, wt) in w {
                                if wt > 0.0 {
                                    m += js.get(j as usize).copied().unwrap_or(Mat4::IDENTITY) * wt;
                                }
                            }
                            (
                                m.transform_point3(*v),
                                m.transform_vector3(*nv).normalize_or_zero(),
                            )
                        })
                        .unzip(),
                    _ => {
                        let m = world[n];
                        let nm = Mat3::from_mat4(m).inverse().transpose();
                        p.pos
                            .iter()
                            .zip(&p.nrm)
                            .map(|(v, nv)| (m.transform_point3(*v), (nm * *nv).normalize_or_zero()))
                            .unzip()
                    }
                };
                out.push(((mi, pi), pos, nrm));
            }
        }
        out
    }

    /// Geometry at `fold` (0 open .. 1 folded), centred on the open pose's bounds.
    pub fn pose(&self, fold: f32) -> Posed {
        let prims = self.posed_prims(self.anim_time(fold), fold);
        let turn = Quat::IDENTITY.slerp(self.folded_turn, fold.clamp(0.0, 1.0));
        let mut g = Posed {
            pos: vec![],
            nrm: vec![],
            uv: vec![],
            st: vec![],
            tris: vec![],
            tri_surface: vec![],
        };
        let mut st_cursor = vec![0usize; self.screen_st.len()];
        for ((mi, pi), pos, nrm) in prims {
            let p = &self.model.meshes[mi].prims[pi];
            let base = g.pos.len() as u32;
            let screen = self.screens.get(&(mi, pi)).copied();
            let surface = match screen {
                Some(s) => Surface::Screen(s as u8),
                None => Surface::Body(
                    p.material
                        .unwrap_or(u16::MAX as usize)
                        .min(u16::MAX as usize) as u16,
                ),
            };
            // Fully transparent body parts (glass overlays) add nothing; skip them.
            if let Surface::Body(m) = surface {
                if self
                    .model
                    .materials
                    .get(m as usize)
                    .is_some_and(|m| m.base.w < 0.5)
                {
                    continue;
                }
            }
            match screen {
                Some(s) => {
                    let st = &self.screen_st[s];
                    let c = st_cursor[s];
                    g.st.extend(st.get(c..c + pos.len()).unwrap_or(&[]).iter().copied());
                    if g.st.len() < g.pos.len() + pos.len() {
                        g.st.resize(g.pos.len() + pos.len(), Vec2::ZERO);
                    }
                    st_cursor[s] += pos.len();
                }
                None => g.st.extend(std::iter::repeat_n(Vec2::ZERO, pos.len())),
            }
            g.pos.extend(pos.iter().map(|v| turn * *v));
            g.nrm.extend(nrm.iter().map(|v| turn * *v));
            g.uv.extend_from_slice(&p.uv);
            for t in p.idx.chunks_exact(3) {
                // A shut lid faces the screen into the keyboard. Leave those triangles out
                // so the recording does not glow through the seam.
                if screen.is_some() && self.hinge.is_some() {
                    let n = nrm[t[0] as usize] + nrm[t[1] as usize] + nrm[t[2] as usize];
                    if n.y < -0.45 && n.z < 0.25 {
                        continue;
                    }
                }
                g.tris.push([base + t[0], base + t[1], base + t[2]]);
                g.tri_surface.push(surface);
            }
        }
        g
    }

    /// Framing box at `fold`: the open pose's size, its centre gliding to the folded phone's,
    /// so a fold neither zooms nor jumps.
    pub fn frame(&self, fold: f32) -> (Vec2, Vec2) {
        let k = fold.clamp(0.0, 1.0);
        // The phones keep the open size so a fold does not zoom. The laptop's closed
        // lid is a flat slab, so its frame eases down with it.
        if self.hinge.is_some() {
            return (
                self.open_box.0.lerp(self.folded_box.0, k),
                self.open_box.1.lerp(self.folded_box.1, k),
            );
        }
        let c = |b: (Vec2, Vec2)| (b.0 + b.1) * 0.5;
        let centre = c(self.open_box).lerp(c(self.folded_box), k);
        let half = (self.open_box.1 - self.open_box.0) * 0.5;
        (centre - half, centre + half)
    }

    /// Screen slot showing at `fold`.
    pub fn active_screen(&self, fold: f32) -> u8 {
        if fold > 0.5 && self.screen_rect.len() > 1 {
            1
        } else {
            0
        }
    }

    /// Where screen coords `st` (0..1, y down) on `slot` sit inside `frame(fold)`, as 0..1 of
    /// the frame (y down). Straight-on: tilt is ignored.
    pub fn screen_in_frame(&self, fold: f32, slot: u8, st: Vec2) -> Vec2 {
        let (flo, fhi) = self.frame(fold);
        let (lo, hi) = self
            .screen_rect
            .get(slot as usize)
            .copied()
            .unwrap_or((flo, fhi));
        let p = Vec2::new(lo.x + st.x * (hi.x - lo.x), hi.y - st.y * (hi.y - lo.y));
        let fs = (fhi - flo).max(Vec2::splat(1e-6));
        Vec2::new((p.x - flo.x) / fs.x, (fhi.y - p.y) / fs.y)
    }

    fn pose_bounds(&self, fold: f32) -> (Vec2, Vec2) {
        let g = self.pose(fold);
        let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for p in &g.pos {
            lo = lo.min(p.truncate());
            hi = hi.max(p.truncate());
        }
        (lo, hi)
    }

    pub fn materials(&self) -> &[glb::Material] {
        &self.model.materials
    }

    pub fn textures(&self) -> &[glb::Texture] {
        &self.model.textures
    }
}

fn ancestor(model: &Model, parent: &[Option<usize>], older: usize, younger: usize) -> bool {
    let mut n = younger;
    while let Some(p) = parent.get(n).copied().flatten() {
        if p == older {
            return true;
        }
        n = p;
        if n >= model.nodes.len() {
            break;
        }
    }
    false
}

fn subtree(model: &Model, root: usize) -> Vec<bool> {
    let mut mark = vec![false; model.nodes.len()];
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n >= mark.len() || mark[n] {
            continue;
        }
        mark[n] = true;
        stack.extend(model.nodes[n].children.iter().copied());
    }
    mark
}

/// Largest-variance direction of `pts` about `origin`.
fn principal_axis(pts: &[Vec3], origin: Vec3) -> Vec3 {
    let (mut xx, mut xy, mut xz, mut yy, mut yz, mut zz) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for p in pts {
        let d = *p - origin;
        xx += d.x * d.x;
        xy += d.x * d.y;
        xz += d.x * d.z;
        yy += d.y * d.y;
        yz += d.y * d.z;
        zz += d.z * d.z;
    }
    let mut v = Vec3::X;
    for _ in 0..24 {
        let n = Vec3::new(
            xx * v.x + xy * v.y + xz * v.z,
            xy * v.x + yy * v.y + yz * v.z,
            xz * v.x + yz * v.y + zz * v.z,
        );
        if n.length_squared() < 1e-16 {
            return Vec3::X;
        }
        v = n.normalize();
    }
    v
}

/// `T(pivot) * R(axis, angle) * T(-pivot)`.
fn spin_about(pivot: Vec3, axis: Vec3, angle: f32) -> Mat4 {
    Mat4::from_translation(pivot)
        * Mat4::from_quat(Quat::from_axis_angle(axis, angle))
        * Mat4::from_translation(-pivot)
}

/// Index of the keyframe at or before `t` and the blend toward the next one.
fn key_at(times: &[f32], t: f32) -> (usize, f32) {
    if times.len() < 2 || t <= times[0] {
        return (0, 0.0);
    }
    let i = times
        .partition_point(|&x| x <= t)
        .saturating_sub(1)
        .min(times.len() - 2);
    let span = (times[i + 1] - times[i]).max(1e-6);
    (i, ((t - times[i]) / span).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")
    }

    #[test]
    fn every_bundled_device_loads_with_a_screen() {
        for k in Kind::ALL {
            let r = rig(&assets(), k).unwrap_or_else(|| panic!("{k:?} did not load"));
            let g = r.pose(0.0);
            assert!(g.tris.len() > 1000, "{k:?} has {} triangles", g.tris.len());
            assert!(
                g.tri_surface
                    .iter()
                    .any(|s| matches!(s, Surface::Screen(0)))
            );
            assert_eq!(g.st.len(), g.pos.len());
            let (lo, hi) = r.frame(0.0);
            eprintln!(
                "{k:?}: {} tris, bounds {lo} {hi}, screen aspect {:?}",
                g.tris.len(),
                r.screen_aspect
            );
        }
    }

    #[test]
    fn duo_open_faces_inner_screen_and_folded_faces_cover_screen() {
        let r = rig(&assets(), Kind::IPhoneDuo).expect("duo loads");
        let (lo0, hi0) = r.pose_bounds(0.0);
        let (lo1, hi1) = r.pose_bounds(1.0);
        eprintln!(
            "open {lo0} {hi0} / folded {lo1} {hi1} turn {:?} open_t {}",
            r.folded_turn, r.open_t
        );
        let open_w = hi0.x - lo0.x;
        let folded_w = hi1.x - lo1.x;
        assert!(
            folded_w < open_w * 0.7,
            "folded {folded_w} vs open {open_w}"
        );
        assert!(r.screen_facing(&r.world_prims(r.open_t), 0) > 0.5);
    }

    #[test]
    fn macbook_lid_closes_onto_the_deck() {
        let r = rig(&assets(), Kind::MacBookPro14M4).expect("loads");
        let h = r.hinge.as_ref().expect("macbook has a lid hinge");
        let (lo0, hi0) = r.pose_bounds(0.0);
        let (lo1, hi1) = r.pose_bounds(1.0);
        let open_h = hi0.y - lo0.y;
        let shut_h = hi1.y - lo1.y;
        let lid = subtree(&r.model, h.root);
        let worlds = r.worlds(0.0, 1.0);
        let mut lid_top = f32::MIN;
        let mut body_top = f32::MIN;
        for (i, node) in r.model.nodes.iter().enumerate() {
            let Some(mi) = node.mesh else { continue };
            let Some(mesh) = r.model.meshes.get(mi) else {
                continue;
            };
            for prim in &mesh.prims {
                let step = (prim.pos.len() / 400).max(1);
                for p in prim.pos.iter().step_by(step) {
                    let y = worlds[i].transform_point3(*p).y;
                    if lid[i] {
                        lid_top = lid_top.max(y);
                    } else {
                        body_top = body_top.max(y);
                    }
                }
            }
        }
        let mut lid_z = (f32::MAX, f32::MIN);
        let mut body_z = (f32::MAX, f32::MIN);
        for (i, node) in r.model.nodes.iter().enumerate() {
            let Some(mi) = node.mesh else { continue };
            let Some(mesh) = r.model.meshes.get(mi) else {
                continue;
            };
            for prim in &mesh.prims {
                let step = (prim.pos.len() / 300).max(1);
                for p in prim.pos.iter().step_by(step) {
                    let z = worlds[i].transform_point3(*p).z;
                    let slot = if lid[i] { &mut lid_z } else { &mut body_z };
                    slot.0 = slot.0.min(z);
                    slot.1 = slot.1.max(z);
                }
            }
        }
        let front_short = body_z.1 - lid_z.1;
        assert!(
            front_short.abs() < 0.002,
            "closed lid should meet the base lip, short by {front_short}"
        );
        assert!(
            lid_top > body_top + 0.003,
            "closed lid should sit on the keyboard, not in it: lid {lid_top} deck {body_top}"
        );
        assert!(
            shut_h < open_h * 0.45,
            "closed lid should lie flat: {shut_h} vs open {open_h}"
        );
        assert!((hi1.x - lo1.x) > (hi0.x - lo0.x) * 0.9, "width should hold");
    }

    fn checker(w: u32, h: u32) -> tiny_skia::Pixmap {
        let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        for (i, px) in pm.data_mut().chunks_exact_mut(4).enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let on = ((x / 40) + (y / 40)) % 2 == 0;
            let r = (x * 255 / w) as u8;
            px.copy_from_slice(&if on {
                [r, 90, 220, 255]
            } else {
                [240, 240, 240, 255]
            });
        }
        pm
    }

    fn shot(
        k: Kind,
        fold: f32,
        tilt: (f32, f32, f32),
        canvas: (u32, u32),
    ) -> (Shot, tiny_skia::Pixmap) {
        let r = rig(&assets(), k).expect("loads");
        let (lo, hi) = r.frame(fold);
        let view = raster::View {
            canvas,
            frame: (40.0, 40.0, canvas.0 as f32 - 80.0, canvas.1 as f32 - 80.0),
            bounds: (lo, hi),
            tilt,
        };
        let shadow = raster::ShadowSpec {
            opacity: 0.5,
            blur: 30.0,
            offset: (0.0, 12.0),
        };
        let s = Shot::render(&r, fold, view, Some(shadow)).expect("renders");
        let mut pm = tiny_skia::Pixmap::new(canvas.0, canvas.1).expect("canvas");
        pm.fill(tiny_skia::Color::from_rgba8(225, 228, 235, 255));
        let video = checker(1280, 800);
        s.composite(&mut pm, Some(&video), (0.0, 0.0, 1280.0, 800.0));
        (s, pm)
    }

    #[test]
    fn video_fills_the_screen_inside_the_body() {
        let (_, pm) = shot(Kind::IPhone18ProMax, 0.0, (0.0, 0.0, 0.0), (400, 600));
        let px = |x: u32, y: u32| {
            let i = ((y * 400 + x) * 4) as usize;
            [pm.data()[i], pm.data()[i + 1], pm.data()[i + 2]]
        };
        // Centre shows the video (checker colours), the corner shows the background.
        let c = px(200, 300);
        assert!(c == [240, 240, 240] || c[2] > 180, "centre {c:?}");
        assert_eq!(px(2, 2), [225, 228, 235]);
    }

    /// `CUE_DEVICE_PNG=<dir> cargo test --bin cue device::tests::render_pngs -- --ignored`
    #[test]
    #[ignore]
    fn render_pngs() {
        let dir =
            std::path::PathBuf::from(std::env::var("CUE_DEVICE_PNG").expect("CUE_DEVICE_PNG"));
        let cases: &[(&str, Kind, f32, (f32, f32, f32))] = &[
            ("iphone", Kind::IPhone18ProMax, 0.0, (0.0, 0.0, 0.0)),
            ("iphone-tilt", Kind::IPhone18ProMax, 0.0, (8.0, -22.0, 0.0)),
            ("galaxy", Kind::GalaxyS26Ultra, 0.0, (0.0, 0.0, 0.0)),
            ("duo-open", Kind::IPhoneDuo, 0.0, (0.0, 0.0, 0.0)),
            ("duo-half", Kind::IPhoneDuo, 0.5, (0.0, 0.0, 0.0)),
            ("duo-folded", Kind::IPhoneDuo, 1.0, (0.0, 0.0, 0.0)),
            ("macbook", Kind::MacBookPro14M4, 0.0, (0.0, 0.0, 0.0)),
            ("macbook-half", Kind::MacBookPro14M4, 0.45, (0.0, 0.0, 0.0)),
            ("macbook-closed", Kind::MacBookPro14M4, 1.0, (0.0, 0.0, 0.0)),
            (
                "macbook-closed-top",
                Kind::MacBookPro14M4,
                1.0,
                (-68.0, 26.0, 0.0),
            ),
            (
                "macbook-closed-above",
                Kind::MacBookPro14M4,
                1.0,
                (-88.0, 6.0, 0.0),
            ),
            (
                "macbook-closed-front",
                Kind::MacBookPro14M4,
                1.0,
                (-14.0, 0.0, 0.0),
            ),
            (
                "macbook-closed-side",
                Kind::MacBookPro14M4,
                1.0,
                (-6.0, 86.0, 0.0),
            ),
            (
                "macbook-mid",
                Kind::MacBookPro14M4,
                0.72,
                (-18.0, 32.0, 0.0),
            ),
            ("macbook-tilt", Kind::MacBookPro14M4, 0.0, (8.0, -22.0, 0.0)),
        ];
        for (name, k, fold, tilt) in cases {
            let t = std::time::Instant::now();
            let (_, pm) = shot(*k, *fold, *tilt, (900, 900));
            eprintln!("{name}: {:?}", t.elapsed());
            pm.save_png(dir.join(format!("{name}.png"))).expect("png");
        }
    }

    /// Regenerates the inspector tiles: `cargo test --bin cue device::tests::thumbnails -- --ignored`
    #[test]
    #[ignore]
    fn thumbnails() {
        // Product shot: white studio sweep, a slight three-quarter turn, wallpaper on screen.
        let wall = image::open(assets().join("ui/wallpaper-001.jpg"))
            .expect("wallpaper")
            .to_rgba8();
        let mut video = tiny_skia::Pixmap::new(wall.width(), wall.height()).expect("video");
        video.data_mut().copy_from_slice(wall.as_raw());
        let crop = (0.0, 0.0, wall.width() as f32, wall.height() as f32);
        for k in Kind::ALL {
            let r = rig(&assets(), k).expect("loads");
            let (lo, hi) = r.frame(0.0);
            let canvas = (600, 600);
            // Phones fill the square. The laptop is wide, so it sits in a shorter band
            // with a milder turn or the deck and lid get clipped.
            let (frame, tilt) = if k == Kind::MacBookPro14M4 {
                ((24.0, 145.0, 552.0, 310.0), (8.0, -8.0, 0.0))
            } else {
                ((50.0, 36.0, 500.0, 512.0), (4.0, -18.0, 0.0))
            };
            let view = raster::View {
                canvas,
                frame,
                bounds: (lo, hi),
                tilt,
            };
            let shadow = raster::ShadowSpec {
                opacity: 0.28,
                blur: 26.0,
                offset: (0.0, 18.0),
            };
            let s = Shot::render(&r, 0.0, view, Some(shadow)).expect("renders");
            let mut pm = tiny_skia::Pixmap::new(canvas.0, canvas.1).expect("canvas");
            pm.fill(tiny_skia::Color::from_rgba8(246, 246, 247, 255));
            s.composite(&mut pm, Some(&video), crop);
            pm.save_png(assets().join(thumb_rel(k))).expect("png");
        }
    }

    #[test]
    fn ease_settles_at_both_ends() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!((ease(0.5) - 0.5).abs() < 1e-6);
    }
}
