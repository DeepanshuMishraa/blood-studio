//! Just enough glTF 2.0 (binary .glb) to draw the device models: meshopt-compressed buffers,
//! quantized accessors, PBR material factors, WebP base-colour textures, skins and one
//! animation. Anything else in the file is ignored.

use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use serde::Deserialize;
use std::fmt;

#[derive(Debug)]
pub enum GlbError {
    NotGlb,
    Json(serde_json::Error),
    /// The file is valid glTF but uses something this loader does not read.
    Unsupported(String),
    /// An index or byte range points outside the file.
    Corrupt(String),
}

impl fmt::Display for GlbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GlbError::NotGlb => write!(f, "not a binary glTF (.glb) file"),
            GlbError::Json(e) => write!(f, "glTF JSON chunk is invalid: {e}"),
            GlbError::Unsupported(s) => write!(f, "unsupported glTF feature: {s}"),
            GlbError::Corrupt(s) => write!(f, "glTF data is corrupt: {s}"),
        }
    }
}

fn corrupt(s: impl Into<String>) -> GlbError {
    GlbError::Corrupt(s.into())
}

// ---------------------------------------------------------------- JSON subset

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Json {
    #[serde(default)]
    accessors: Vec<JAccessor>,
    #[serde(default)]
    buffer_views: Vec<JView>,
    #[serde(default)]
    images: Vec<JImage>,
    #[serde(default)]
    textures: Vec<JTexture>,
    #[serde(default)]
    materials: Vec<JMaterial>,
    #[serde(default)]
    meshes: Vec<JMesh>,
    #[serde(default)]
    nodes: Vec<JNode>,
    #[serde(default)]
    skins: Vec<JSkin>,
    #[serde(default)]
    animations: Vec<JAnimation>,
    #[serde(default)]
    scenes: Vec<JScene>,
    #[serde(default)]
    scene: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JAccessor {
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    #[serde(default)]
    normalized: bool,
    count: usize,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JView {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
    #[serde(default)]
    extensions: JViewExt,
}

#[derive(Deserialize, Default)]
struct JViewExt {
    #[serde(rename = "EXT_meshopt_compression")]
    meshopt: Option<JMeshopt>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JMeshopt {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: usize,
    count: usize,
    mode: String,
    #[serde(default)]
    filter: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JImage {
    buffer_view: Option<usize>,
}

#[derive(Deserialize)]
struct JTexture {
    source: Option<usize>,
    #[serde(default)]
    extensions: JTextureExt,
}

#[derive(Deserialize, Default)]
struct JTextureExt {
    #[serde(rename = "EXT_texture_webp")]
    webp: Option<JSource>,
}

#[derive(Deserialize)]
struct JSource {
    source: usize,
}

#[derive(Deserialize)]
struct JTexRef {
    index: usize,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct JPbr {
    base_color_factor: Option<[f32; 4]>,
    base_color_texture: Option<JTexRef>,
    metallic_factor: Option<f32>,
    roughness_factor: Option<f32>,
}

#[derive(Deserialize, Default)]
struct JMatExt {
    #[serde(rename = "KHR_materials_clearcoat")]
    clearcoat: Option<JClearcoat>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JClearcoat {
    #[serde(default)]
    clearcoat_factor: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JMaterial {
    #[serde(default)]
    name: String,
    #[serde(default)]
    pbr_metallic_roughness: JPbr,
    #[serde(default)]
    alpha_mode: Option<String>,
    #[serde(default)]
    extensions: JMatExt,
}

#[derive(Deserialize)]
struct JMesh {
    primitives: Vec<JPrim>,
}

#[derive(Deserialize)]
struct JPrim {
    attributes: JAttrs,
    indices: Option<usize>,
    material: Option<usize>,
    mode: Option<u32>,
}

#[derive(Deserialize)]
struct JAttrs {
    #[serde(rename = "POSITION")]
    position: usize,
    #[serde(rename = "NORMAL")]
    normal: Option<usize>,
    #[serde(rename = "TEXCOORD_0")]
    uv: Option<usize>,
    #[serde(rename = "JOINTS_0")]
    joints: Option<usize>,
    #[serde(rename = "WEIGHTS_0")]
    weights: Option<usize>,
}

#[derive(Deserialize)]
struct JNode {
    #[serde(default)]
    children: Vec<usize>,
    mesh: Option<usize>,
    skin: Option<usize>,
    matrix: Option<[f32; 16]>,
    translation: Option<[f32; 3]>,
    rotation: Option<[f32; 4]>,
    scale: Option<[f32; 3]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JSkin {
    joints: Vec<usize>,
    inverse_bind_matrices: Option<usize>,
}

#[derive(Deserialize)]
struct JAnimation {
    channels: Vec<JChannel>,
    samplers: Vec<JSampler>,
}

#[derive(Deserialize)]
struct JChannel {
    sampler: usize,
    target: JTarget,
}

#[derive(Deserialize)]
struct JTarget {
    node: Option<usize>,
    path: String,
}

#[derive(Deserialize)]
struct JSampler {
    input: usize,
    output: usize,
    #[serde(default)]
    interpolation: Option<String>,
}

#[derive(Deserialize)]
struct JScene {
    #[serde(default)]
    nodes: Vec<usize>,
}

// ---------------------------------------------------------------- decoded model

#[derive(Clone, Copy, Debug)]
pub struct Trs {
    pub t: Vec3,
    pub r: Quat,
    pub s: Vec3,
}

impl Trs {
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.s, self.r, self.t)
    }
}

pub struct Node {
    pub children: Vec<usize>,
    pub mesh: Option<usize>,
    pub skin: Option<usize>,
    pub local: Trs,
}

pub struct Prim {
    pub pos: Vec<Vec3>,
    pub nrm: Vec<Vec3>,
    pub uv: Vec<Vec2>,
    /// Up to four (joint slot, weight) pairs per vertex; empty when the prim is not skinned.
    pub skin: Vec<[(u16, f32); 4]>,
    pub idx: Vec<u32>,
    pub material: Option<usize>,
}

pub struct Mesh {
    pub prims: Vec<Prim>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Alpha {
    Opaque,
    /// Fragments below 0.5 alpha are dropped.
    Cutout,
}

pub struct Material {
    pub name: String,
    /// Linear RGBA.
    pub base: Vec4,
    pub texture: Option<usize>,
    pub metallic: f32,
    pub roughness: f32,
    pub clearcoat: f32,
    pub alpha: Alpha,
}

/// sRGB RGBA8 texture.
pub struct Texture {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

pub struct Skin {
    pub joints: Vec<usize>,
    pub inverse_bind: Vec<Mat4>,
}

pub enum Track {
    Translation(Vec<Vec3>),
    Rotation(Vec<Quat>),
    Scale(Vec<Vec3>),
}

pub struct Channel {
    pub node: usize,
    pub times: Vec<f32>,
    pub track: Track,
}

pub struct Animation {
    pub channels: Vec<Channel>,
    pub duration: f32,
}

pub struct Model {
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    pub meshes: Vec<Mesh>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    pub skins: Vec<Skin>,
    pub animation: Option<Animation>,
}

// ---------------------------------------------------------------- parsing

pub fn parse(bytes: &[u8]) -> Result<Model, GlbError> {
    let (json, bin) = chunks(bytes)?;
    let j: Json = serde_json::from_slice(json).map_err(GlbError::Json)?;
    let views = decode_views(&j, bin)?;
    let acc = Accessors {
        j: &j,
        views: &views,
    };

    let mut meshes = Vec::with_capacity(j.meshes.len());
    for (mi, m) in j.meshes.iter().enumerate() {
        let mut prims = vec![];
        for p in &m.primitives {
            if p.mode.is_some_and(|m| m != 4) {
                return Err(GlbError::Unsupported(format!(
                    "mesh {mi} has a non-triangle primitive (mode {:?})",
                    p.mode
                )));
            }
            let pos: Vec<Vec3> = acc
                .read(p.attributes.position)?
                .iter()
                .map(|v| v.truncate())
                .collect();
            let nrm = match p.attributes.normal {
                Some(i) => acc
                    .read(i)?
                    .iter()
                    .map(|v| v.truncate().normalize_or_zero())
                    .collect(),
                None => vec![Vec3::Z; pos.len()],
            };
            let uv = match p.attributes.uv {
                Some(i) => acc.read(i)?.iter().map(|v| Vec2::new(v.x, v.y)).collect(),
                None => vec![Vec2::ZERO; pos.len()],
            };
            let skin = match (p.attributes.joints, p.attributes.weights) {
                (Some(ji), Some(wi)) => {
                    let js = acc.read(ji)?;
                    let ws = acc.read(wi)?;
                    js.iter()
                        .zip(&ws)
                        .map(|(jv, wv)| {
                            let sum = (wv.x + wv.y + wv.z + wv.w).max(1e-6);
                            [
                                (jv.x as u16, wv.x / sum),
                                (jv.y as u16, wv.y / sum),
                                (jv.z as u16, wv.z / sum),
                                (jv.w as u16, wv.w / sum),
                            ]
                        })
                        .collect()
                }
                _ => vec![],
            };
            let idx: Vec<u32> = match p.indices {
                Some(i) => acc.read(i)?.iter().map(|v| v.x as u32).collect(),
                None => (0..pos.len() as u32).collect(),
            };
            if idx.iter().any(|&i| i as usize >= pos.len()) {
                return Err(corrupt(format!(
                    "mesh {mi} has an index past its vertex count"
                )));
            }
            if nrm.len() != pos.len() || uv.len() != pos.len() {
                return Err(corrupt(format!(
                    "mesh {mi} attributes have different lengths"
                )));
            }
            prims.push(Prim {
                pos,
                nrm,
                uv,
                skin,
                idx,
                material: p.material,
            });
        }
        meshes.push(Mesh { prims });
    }

    let materials = j
        .materials
        .iter()
        .map(|m| {
            let pbr = &m.pbr_metallic_roughness;
            let f = pbr.base_color_factor.unwrap_or([1.0; 4]);
            // The phones' black front glass (bezel, island, camera rings) is exported matte or
            // with no roughness (glTF default 1.0); under the studio lights a matte near-black
            // surface reads grey. Untextured near-black parts are glass: keep them glossy so
            // they read black.
            let glass = pbr.base_color_texture.is_none() && f[0].max(f[1]).max(f[2]) < 0.02;
            let roughness = pbr.roughness_factor.unwrap_or(1.0);
            Material {
                name: m.name.clone(),
                base: Vec4::from_array(f),
                texture: pbr.base_color_texture.as_ref().map(|t| t.index),
                metallic: pbr.metallic_factor.unwrap_or(1.0),
                roughness: if glass {
                    roughness.min(0.08)
                } else {
                    roughness
                },
                clearcoat: m
                    .extensions
                    .clearcoat
                    .as_ref()
                    .map(|c| c.clearcoat_factor)
                    .unwrap_or(0.0),
                alpha: match m.alpha_mode.as_deref() {
                    Some("BLEND") | Some("MASK") => Alpha::Cutout,
                    _ => Alpha::Opaque,
                },
            }
        })
        .collect();

    let mut textures = Vec::with_capacity(j.textures.len());
    for (ti, t) in j.textures.iter().enumerate() {
        let src = t.extensions.webp.as_ref().map(|w| w.source).or(t.source);
        let view = src
            .and_then(|s| j.images.get(s))
            .and_then(|im| im.buffer_view)
            .ok_or_else(|| {
                GlbError::Unsupported(format!("texture {ti} is not embedded in the .glb"))
            })?;
        let data = views
            .get(view)
            .ok_or_else(|| corrupt(format!("texture {ti} view")))?;
        let img = image::load_from_memory(data)
            .map_err(|e| corrupt(format!("texture {ti} does not decode: {e}")))?
            .to_rgba8();
        textures.push(Texture {
            w: img.width(),
            h: img.height(),
            rgba: img.into_raw(),
        });
    }

    let mut skins = vec![];
    for s in &j.skins {
        let inverse_bind = match s.inverse_bind_matrices {
            Some(i) => acc.read_mat4(i)?,
            None => vec![Mat4::IDENTITY; s.joints.len()],
        };
        if inverse_bind.len() < s.joints.len() {
            return Err(corrupt("skin has fewer inverse bind matrices than joints"));
        }
        skins.push(Skin {
            joints: s.joints.clone(),
            inverse_bind,
        });
    }

    let animation = match j.animations.first() {
        Some(a) => {
            let mut channels = vec![];
            let mut duration = 0.0f32;
            for c in &a.channels {
                let Some(node) = c.target.node else { continue };
                let s = a
                    .samplers
                    .get(c.sampler)
                    .ok_or_else(|| corrupt("animation sampler"))?;
                if s.interpolation.as_deref().is_some_and(|i| i != "LINEAR") {
                    return Err(GlbError::Unsupported(
                        "non-linear animation interpolation".into(),
                    ));
                }
                let times: Vec<f32> = acc.read(s.input)?.iter().map(|v| v.x).collect();
                let out = acc.read(s.output)?;
                let track = match c.target.path.as_str() {
                    "translation" => Track::Translation(out.iter().map(|v| v.truncate()).collect()),
                    "scale" => Track::Scale(out.iter().map(|v| v.truncate()).collect()),
                    "rotation" => Track::Rotation(
                        out.iter()
                            .map(|v| Quat::from_xyzw(v.x, v.y, v.z, v.w).normalize())
                            .collect(),
                    ),
                    _ => continue,
                };
                duration = duration.max(times.last().copied().unwrap_or(0.0));
                channels.push(Channel { node, times, track });
            }
            Some(Animation { channels, duration })
        }
        None => None,
    };

    let nodes = j
        .nodes
        .iter()
        .map(|n| {
            let local = match n.matrix {
                Some(m) => {
                    let (s, r, t) = Mat4::from_cols_array(&m).to_scale_rotation_translation();
                    Trs { t, r, s }
                }
                None => Trs {
                    t: n.translation.map(Vec3::from).unwrap_or(Vec3::ZERO),
                    r: n.rotation
                        .map(|r| Quat::from_xyzw(r[0], r[1], r[2], r[3]).normalize())
                        .unwrap_or(Quat::IDENTITY),
                    s: n.scale.map(Vec3::from).unwrap_or(Vec3::ONE),
                },
            };
            Node {
                children: n.children.clone(),
                mesh: n.mesh,
                skin: n.skin,
                local,
            }
        })
        .collect::<Vec<_>>();
    let roots = j
        .scenes
        .get(j.scene)
        .map(|s| s.nodes.clone())
        .unwrap_or_default();
    for &r in &roots {
        if r >= nodes.len() {
            return Err(corrupt("scene root"));
        }
    }

    Ok(Model {
        nodes,
        roots,
        meshes,
        materials,
        textures,
        skins,
        animation,
    })
}

fn chunks(b: &[u8]) -> Result<(&[u8], &[u8]), GlbError> {
    let u32_at =
        |o: usize| -> Option<u32> { Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) };
    if b.get(0..4) != Some(b"glTF") {
        return Err(GlbError::NotGlb);
    }
    let mut off = 12;
    let (mut json, mut bin) = (None, None);
    while off + 8 <= b.len() {
        let len = u32_at(off).ok_or(GlbError::NotGlb)? as usize;
        let kind = u32_at(off + 4).ok_or(GlbError::NotGlb)?;
        let data = b
            .get(off + 8..off + 8 + len)
            .ok_or_else(|| corrupt("chunk past end of file"))?;
        match kind {
            0x4E4F534A => json = Some(data),
            0x004E4942 => bin = Some(data),
            _ => {}
        }
        off += 8 + len;
    }
    Ok((json.ok_or(GlbError::NotGlb)?, bin.unwrap_or(&[])))
}

/// Every buffer view as plain bytes, meshopt views decoded. Only buffer 0 (the GLB's BIN
/// chunk) carries data; other buffers are meshopt fallbacks with no bytes.
fn decode_views(j: &Json, bin: &[u8]) -> Result<Vec<Vec<u8>>, GlbError> {
    j.buffer_views
        .iter()
        .enumerate()
        .map(|(i, v)| match &v.extensions.meshopt {
            Some(m) => {
                if m.buffer != 0 {
                    return Err(GlbError::Unsupported(format!(
                        "view {i} reads external buffer {}",
                        m.buffer
                    )));
                }
                let src = bin
                    .get(m.byte_offset..m.byte_offset + m.byte_length)
                    .ok_or_else(|| corrupt(format!("meshopt view {i} past end of BIN chunk")))?;
                meshopt_decode(src, m).map_err(|e| corrupt(format!("meshopt view {i}: {e}")))
            }
            None => {
                if v.buffer != 0 {
                    return Err(GlbError::Unsupported(format!(
                        "view {i} reads external buffer {}",
                        v.buffer
                    )));
                }
                bin.get(v.byte_offset..v.byte_offset + v.byte_length)
                    .map(|s| s.to_vec())
                    .ok_or_else(|| corrupt(format!("view {i} past end of BIN chunk")))
            }
        })
        .collect()
}

fn meshopt_decode(src: &[u8], m: &JMeshopt) -> Result<Vec<u8>, String> {
    let n = m.count * m.byte_stride;
    let mut out = vec![0u8; n];
    match m.mode.as_str() {
        "ATTRIBUTES" => {
            // SAFETY: `out` holds exactly count * stride bytes, which is what the decoder writes.
            let rc = unsafe {
                meshopt::ffi::meshopt_decodeVertexBuffer(
                    out.as_mut_ptr().cast(),
                    m.count,
                    m.byte_stride,
                    src.as_ptr(),
                    src.len(),
                )
            };
            if rc != 0 {
                return Err(format!("vertex decode failed ({rc})"));
            }
        }
        "TRIANGLES" | "INDICES" => {
            if m.byte_stride != 2 && m.byte_stride != 4 {
                return Err(format!("index stride {}", m.byte_stride));
            }
            // SAFETY: as above; stride is 2 or 4 as the decoder requires.
            let rc = unsafe {
                if m.mode == "TRIANGLES" {
                    meshopt::ffi::meshopt_decodeIndexBuffer(
                        out.as_mut_ptr().cast(),
                        m.count,
                        m.byte_stride,
                        src.as_ptr(),
                        src.len(),
                    )
                } else {
                    meshopt::ffi::meshopt_decodeIndexSequence(
                        out.as_mut_ptr().cast(),
                        m.count,
                        m.byte_stride,
                        src.as_ptr(),
                        src.len(),
                    )
                }
            };
            if rc != 0 {
                return Err(format!("index decode failed ({rc})"));
            }
        }
        other => return Err(format!("mode {other}")),
    }
    // SAFETY: filters run in place over `count` elements of `stride` bytes inside `out`.
    unsafe {
        match m.filter.as_deref() {
            None | Some("NONE") => {}
            Some("OCTAHEDRAL") => meshopt::ffi::meshopt_decodeFilterOct(
                out.as_mut_ptr().cast(),
                m.count,
                m.byte_stride,
            ),
            Some("QUATERNION") => meshopt::ffi::meshopt_decodeFilterQuat(
                out.as_mut_ptr().cast(),
                m.count,
                m.byte_stride,
            ),
            Some("EXPONENTIAL") => meshopt::ffi::meshopt_decodeFilterExp(
                out.as_mut_ptr().cast(),
                m.count,
                m.byte_stride,
            ),
            Some(f) => return Err(format!("filter {f}")),
        }
    }
    Ok(out)
}

struct Accessors<'a> {
    j: &'a Json,
    views: &'a [Vec<u8>],
}

impl Accessors<'_> {
    /// Accessor `i` as Vec4s (missing components 0, w 1), normalized ints mapped to floats.
    fn read(&self, i: usize) -> Result<Vec<Vec4>, GlbError> {
        let a = self
            .j
            .accessors
            .get(i)
            .ok_or_else(|| corrupt(format!("accessor {i}")))?;
        let comps = match a.kind.as_str() {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            k => return Err(GlbError::Unsupported(format!("accessor {i} type {k}"))),
        };
        self.read_raw(i, comps).map(|v| {
            v.chunks_exact(comps)
                .map(|c| {
                    let g = |k: usize| c.get(k).copied().unwrap_or(if k == 3 { 1.0 } else { 0.0 });
                    Vec4::new(g(0), g(1), g(2), g(3))
                })
                .collect()
        })
    }

    fn read_mat4(&self, i: usize) -> Result<Vec<Mat4>, GlbError> {
        Ok(self
            .read_raw(i, 16)?
            .chunks_exact(16)
            .map(|c| {
                let mut a = [0.0f32; 16];
                a.copy_from_slice(c);
                Mat4::from_cols_array(&a)
            })
            .collect())
    }

    fn read_raw(&self, i: usize, comps: usize) -> Result<Vec<f32>, GlbError> {
        let a = &self.j.accessors[i];
        let vi = a
            .buffer_view
            .ok_or_else(|| GlbError::Unsupported(format!("accessor {i} without a buffer view")))?;
        let data = self
            .views
            .get(vi)
            .ok_or_else(|| corrupt(format!("accessor {i} view")))?;
        let size = match a.component_type {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            t => return Err(GlbError::Unsupported(format!("component type {t}"))),
        };
        // Matrices of 1- and 2-byte components carry column padding; none of ours do.
        let elem = size * comps;
        let stride = self.j.buffer_views[vi].byte_stride.unwrap_or(elem);
        let need = a.byte_offset + stride * a.count.saturating_sub(1) + elem;
        if a.count > 0 && need > data.len() {
            return Err(corrupt(format!("accessor {i} reads past its view")));
        }
        let mut out = Vec::with_capacity(a.count * comps);
        for e in 0..a.count {
            let base = a.byte_offset + e * stride;
            for c in 0..comps {
                let o = base + c * size;
                let b = &data[o..o + size];
                let v = match a.component_type {
                    5120 => {
                        let x = b[0] as i8 as f32;
                        if a.normalized {
                            (x / 127.0).max(-1.0)
                        } else {
                            x
                        }
                    }
                    5121 => {
                        let x = b[0] as f32;
                        if a.normalized { x / 255.0 } else { x }
                    }
                    5122 => {
                        let x = i16::from_le_bytes([b[0], b[1]]) as f32;
                        if a.normalized {
                            (x / 32767.0).max(-1.0)
                        } else {
                            x
                        }
                    }
                    5123 => {
                        let x = u16::from_le_bytes([b[0], b[1]]) as f32;
                        if a.normalized { x / 65535.0 } else { x }
                    }
                    5125 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
                    _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                };
                out.push(v);
            }
        }
        Ok(out)
    }
}
