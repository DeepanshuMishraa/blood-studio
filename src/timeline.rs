//! Evaluates the project at a point in time into a compositor `Scene`.

use crate::cursor::CursorTrack;
use crate::project::*;
use crate::render::{Aim, CursorDraw, CursorPose, Ripple, Scene};

/// Everything time-varying that is derived from the recording rather than stored in the project.
#[derive(Default)]
pub struct Tracks {
    pub cursor: Option<CursorTrack>,
    pub text: std::sync::Arc<crate::render::TextTracks>,
    /// Silent spans of the mic, in source time.
    pub silence: Vec<(f64, f64)>,
}

/// Seconds a zoom takes to ease in (and out).
const ZOOM_EASE: f64 = 0.8;

/// What the zoom blocks contribute at one instant. Everything is zero/identity outside blocks.
struct BlockEffect {
    /// Zoom factor multiplied onto the base scale.
    zoom: f32,
    focus: Option<(f32, f32)>,
    /// How `focus` is framed: placed by hand, or followed (the cursor).
    aim: Aim,
    /// 0..1: how far into the block's ease we are.
    amount: f32,
    /// Pan added to the base position, in reference pixels.
    offset: (f32, f32),
    /// Tilt added to the base rotation, in degrees.
    rotation: Rotation3d,
}

impl BlockEffect {
    const NONE: BlockEffect = BlockEffect {
        zoom: 1.0,
        focus: None,
        aim: Aim::Centre,
        amount: 0.0,
        offset: (0.0, 0.0),
        rotation: Rotation3d::ZERO,
    };

    /// `a` blended toward `b` by `k`. A focus only one side has is kept, so the zoom eases
    /// in or out around it instead of jumping to the centre.
    fn lerp(a: BlockEffect, b: BlockEffect, k: f32) -> BlockEffect {
        let l = |x: f32, y: f32| x + (y - x) * k;
        BlockEffect {
            zoom: a.zoom.max(1e-3) * (b.zoom.max(1e-3) / a.zoom.max(1e-3)).powf(k),
            focus: match (a.focus, b.focus) {
                (Some(fa), Some(fb)) => Some((l(fa.0, fb.0), l(fa.1, fb.1))),
                (f, None) | (None, f) => f,
            },
            // The side whose focus carries (or the nearer side when both have one).
            aim: match (a.focus, b.focus) {
                (Some(_), None) => a.aim,
                (None, Some(_)) => b.aim,
                _ if k < 0.5 => a.aim,
                _ => b.aim,
            },
            amount: l(a.amount, b.amount),
            offset: (l(a.offset.0, b.offset.0), l(a.offset.1, b.offset.1)),
            rotation: Rotation3d {
                x: l(a.rotation.x, b.rotation.x),
                y: l(a.rotation.y, b.rotation.y),
                z: l(a.rotation.z, b.rotation.z),
            },
        }
    }
}

/// Block effect at output time `out_t`, blended across a join so the framing glides over the
/// cut instead of snapping.
fn effect_at(p: &Project, tracks: &Tracks, out_t: f64, src_t: f64) -> BlockEffect {
    match p.join_at(out_t) {
        Some(j) => BlockEffect::lerp(
            block_effect(p, tracks, j.a),
            block_effect(p, tracks, j.b),
            j.mix,
        ),
        None => block_effect(p, tracks, src_t),
    }
}

/// Seconds the block takes to ease in (and out). Shrinks for short blocks so every block
/// reaches its full values for at least the middle third.
fn ramp(b: &ZoomBlock) -> f64 {
    ZOOM_EASE.min((b.end - b.start) / 3.0).max(1e-6)
}

/// Source time at which block `b` shows its `side` keyframe in full: where the ease-in ends
/// for the start, where the ease-out begins for the end.
pub fn keyframe_time(b: &ZoomBlock, side: KeyframeSide) -> f64 {
    match side {
        KeyframeSide::Start => b.start + ramp(b),
        KeyframeSide::End => b.end - ramp(b),
    }
}

/// Weight of a block at `t` on its easing curve: 0 outside it, 1 on its plateau (springs pass
/// above 1 while settling). The exit mirrors the entry.
fn block_weight(b: &ZoomBlock, t: f64) -> f32 {
    if t <= b.start || t >= b.end {
        return 0.0;
    }
    let ramp = ramp(b);
    let (rise, fall) = ((t - b.start) / ramp, (b.end - t) / ramp);
    // On the plateau both are past 1, so a spring's overshoot never shows mid-block.
    if rise >= 1.0 && fall >= 1.0 {
        return 1.0;
    }
    if rise < fall {
        b.easing.apply(rise)
    } else {
        b.easing.apply(fall)
    }
}

/// Framing of block `b` at `t`: its start keyframe until the ease-in completes, travelling
/// along its easing to the end keyframe by the time the ease-out begins. A keyframe that
/// follows the cursor is resolved first, so a pinned focus glides toward the cursor.
fn block_pose(b: &ZoomBlock, t: f64, follow: impl Fn() -> Option<(f32, f32)>) -> Keyframe {
    let resolve = |mut k: Keyframe| {
        k.focus = k.focus.or_else(&follow);
        k
    };
    let start = resolve(b.start_keyframe());
    let Some(end) = b.to else { return start };
    let (a, z) = (
        keyframe_time(b, KeyframeSide::Start),
        keyframe_time(b, KeyframeSide::End),
    );
    let u = ((t - a) / (z - a).max(1e-6)).clamp(0.0, 1.0);
    start.lerp(resolve(end), b.easing.apply(u))
}

/// Zoom block contribution at source time `t`. Overlapping ramps of neighbouring blocks blend
/// their values instead of snapping between them.
fn block_effect(p: &Project, tracks: &Tracks, t: f64) -> BlockEffect {
    if p.zoom.mode == ZoomMode::None {
        return BlockEffect::NONE;
    }
    let follow = || tracks.cursor.as_ref().and_then(|c| c.follow_at(t));
    let (mut wsum, mut amount, mut scale, mut fx, mut fy, mut has_focus) =
        (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, false);
    let (mut ox, mut oy) = (0.0f32, 0.0f32);
    // Weight of blocks whose focus someone placed, against all blocks with a focus.
    let (mut placed_w, mut focus_w) = (0.0f32, 0.0f32);
    let mut rot = Rotation3d::ZERO;
    for b in p.zoom.blocks.iter().filter(|b| !b.disabled) {
        let a = block_weight(b, t);
        if a <= 0.0 {
            continue;
        }
        let placed = b.start_keyframe().focus.is_some() || b.to.is_some_and(|k| k.focus.is_some());
        let k = block_pose(b, t, follow);
        if k.focus.is_some() {
            focus_w += a;
            if placed {
                placed_w += a;
            }
        }
        wsum += a;
        amount = amount.max(a);
        scale += k.scale * a;
        ox += k.position.0 * a;
        oy += k.position.1 * a;
        rot.x += k.rotation.x * a;
        rot.y += k.rotation.y * a;
        rot.z += k.rotation.z * a;
        if let Some((x, y)) = k.focus {
            fx += x * a;
            fy += y * a;
            has_focus = true;
        }
    }
    if wsum <= 0.0 {
        return BlockEffect::NONE;
    }
    // Weighted average across overlapping blocks, then faded in by the ease amount.
    let k = amount / wsum;
    BlockEffect {
        // Geometric, so the zoom moves at an even pace to the eye: halfway to 2x is 1.41x,
        // not 1.5x. A linear blend rushes the start of a zoom in and the end of a zoom out.
        zoom: (scale / wsum).max(1e-3).powf(amount),
        focus: has_focus.then(|| (fx / wsum, fy / wsum)),
        aim: if placed_w * 2.0 > focus_w {
            Aim::Place
        } else {
            Aim::Centre
        },
        amount,
        offset: (ox * k, oy * k),
        rotation: Rotation3d {
            x: rot.x * k,
            y: rot.y * k,
            z: rot.z * k,
        },
    }
}

/// Poses sampled evenly across a shutter centred on `t`, oldest first. The renderer picks how
/// many to draw from the distance they cover, so this is dense enough for fast flicks. Empty
/// when the shutter is closed or the cursor didn't move.
const BLUR_POSES: usize = 32;

fn blur_poses(shutter: f64, t: f64, pose: impl Fn(f64) -> Option<CursorPose>) -> Vec<CursorPose> {
    if shutter <= 0.0 {
        return vec![];
    }
    let poses: Vec<CursorPose> = (0..BLUR_POSES)
        .filter_map(|i| pose(t - shutter / 2.0 + shutter * i as f64 / (BLUR_POSES - 1) as f64))
        .collect();
    let still = poses
        .windows(2)
        .all(|w| w[0].x == w[1].x && w[0].y == w[1].y && w[0].angle == w[1].angle);
    if still { vec![] } else { poses }
}

/// The Duo's hinge or the MacBook's lid (0 open .. 1 shut) at source time `t`.
/// None when the device has no hinge.
///
/// Outside effects it rests in the device's chosen state. An effect with a hinge keyframe
/// moves to its start state over its first `FOLD_SECS`, holds, reaches its end state by its
/// end, and returns to rest after it if the end state differs.
pub fn device_fold(p: &Project, t: f64) -> Option<f32> {
    use crate::device::{FOLD_SECS, ease};
    let base = match p.appearance.device {
        Some(Device::IPhoneDuo(rest)) => rest.amount(),
        Some(Device::MacBookPro14M4(rest)) => rest.amount(),
        _ => return None,
    };
    if p.zoom.mode == ZoomMode::None {
        return Some(base);
    }
    let pose = |fold: Option<DuoFold>, lid: Option<Lid>| match p.appearance.device {
        Some(Device::MacBookPro14M4(_)) => lid.map_or(base, Lid::amount),
        _ => fold.map_or(base, DuoFold::amount),
    };
    let lerp = |a: f32, b: f32, k: f64| a + (b - a) * ease(k as f32);
    let mut v = base;
    for b in p.zoom.blocks.iter().filter(|b| !b.disabled) {
        let s = pose(b.fold, b.lid);
        let e = match b.to {
            Some(k) => pose(k.fold, k.lid),
            None => s,
        };
        if s == base && e == base {
            continue;
        }
        let r = FOLD_SECS.min((b.end - b.start) / 2.0).max(1e-3);
        if t >= b.start && t < b.end {
            v = if t < b.start + r {
                lerp(base, s, (t - b.start) / r)
            } else if t >= b.end - r {
                lerp(s, e, (t - (b.end - r)) / r)
            } else {
                s
            };
        } else if t >= b.end && t < b.end + r && e != base {
            v = lerp(e, base, (t - b.end) / r);
        }
    }
    Some(v)
}

/// Camera layout and variant at `out_t`: a timeline clip's when one covers it, else the global one.
pub fn layout_at(p: &Project, out_t: f64) -> (CameraLayout, u8) {
    p.camera
        .clips
        .iter()
        .find(|c| out_t >= c.start && out_t < c.end)
        .map(|c| (c.layout, c.variant))
        .unwrap_or((p.camera.layout, p.camera.layout_variant))
}

/// Whether the camera shows at source time `src_t`, given the look in effect then.
pub fn camera_visible(p: &Project, tracks: &Tracks, src_t: f64, look: &CameraLook) -> bool {
    if !look.visible {
        return false;
    }
    if p.camera.hide_during_silence {
        return !tracks
            .silence
            .iter()
            .any(|(s, e)| src_t >= *s && src_t <= *e);
    }
    true
}

/// Compositor scene at output time `out_t`. Returns the scene and the source time to decode.
pub fn scene_at(p: &Project, tracks: &Tracks, out_t: f64) -> (Scene, f64) {
    let (src_t, seg_idx) = p.source_time(out_t).unwrap_or((out_t, 0));
    let hide_cursor = p
        .segments
        .get(seg_idx)
        .map(|s| s.hide_cursor)
        .unwrap_or(false);

    let fx = effect_at(p, tracks, out_t, src_t);
    let zoom = p.zoom.scale * fx.zoom;
    let focus = fx.focus;
    let amount = fx.amount;
    // A focus point replaces the base pan; the block's own pan still applies on top.
    let base = if focus.is_some() {
        (0.0, 0.0)
    } else {
        p.zoom.position
    };
    let offset = (base.0 + fx.offset.0, base.1 + fx.offset.1);
    let rotation = (!fx.rotation.is_zero()).then(|| {
        let r = p.zoom.rotation;
        Rotation3d {
            x: r.x + fx.rotation.x,
            y: r.y + fx.rotation.y,
            z: r.z + fx.rotation.z,
        }
    });

    // The shutter is sampled in output time, so a sped-up segment streaks further and a join's
    // glide streaks along the glide.
    let shutter = p.cursor.shutter_secs();
    let cursor = tracks
        .cursor
        .as_ref()
        .filter(|_| p.cursor.visible && !hide_cursor)
        .and_then(|c| {
            let pose = |t: f64| {
                c.at(t).map(|(x, y, vx, _)| CursorPose {
                    x,
                    y,
                    angle: (vx * 6.0).clamp(-25.0, 25.0),
                })
            };
            // Across a join the cursor glides from where it left off to where it picks up.
            let pose_out = |t: f64| match p.join_at(t) {
                Some(j) => {
                    let (a, b) = (pose(j.a)?, pose(j.b)?);
                    let l = |x: f32, y: f32| x + (y - x) * j.mix;
                    Some(CursorPose {
                        x: l(a.x, b.x),
                        y: l(a.y, b.y),
                        angle: l(a.angle, b.angle),
                    })
                }
                None => pose(p.source_time(t).map_or(t, |(s, _)| s)),
            };
            let opacity = if p.cursor.hide_idle {
                c.idle_visibility(src_t)
            } else {
                1.0
            };
            if opacity <= 0.0 {
                return None;
            }
            let now = pose_out(out_t)?;
            Some(CursorDraw {
                opacity,
                x: now.x,
                y: now.y,
                angle: now.angle,
                pressed: c.pressed(src_t),
                ripples: c
                    .ripples(src_t)
                    .into_iter()
                    .map(|(x, y, age)| Ripple { x, y, age })
                    .collect(),
                blur: blur_poses(shutter, out_t, pose_out),
            })
        });

    let (camera_layout, camera_variant) = layout_at(p, out_t);
    let camera_look = p.camera.look_at(out_t);
    (
        Scene {
            time: out_t,
            text: tracks.text.clone(),
            zoom,
            focus,
            aim: fx.aim,
            offset,
            zoom_amount: amount,
            rotation,
            cursor,
            camera_visible: camera_visible(p, tracks, src_t, &camera_look),
            camera_look,
            camera_layout,
            camera_variant,
            fold: device_fold(p, src_t),
        },
        src_t,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec() -> Project {
        let mut p = Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Recording,
                width: 100,
                height: 100,
                fps: 30.0,
                duration: 10.0,
                has_camera: true,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: true,
                points_w: 100.0,
                points_h: 100.0,
            },
        );
        p.zoom.blocks = vec![ZoomBlock {
            start: 2.0,
            end: 6.0,
            scale: 2.0,
            focus: Some((0.3, 0.3)),
            ..ZoomBlock::default()
        }];
        p
    }

    #[test]
    fn placed_focus_is_framed_in_place_and_followed_focus_centred() {
        let t = Tracks::default();
        let mut p = rec();
        assert_eq!(scene_at(&p, &t, 4.0).0.aim, Aim::Place);
        // Without a cursor track a following block has no focus; the aim only matters with one.
        p.zoom.blocks[0].focus = None;
        let s = scene_at(&p, &t, 4.0).0;
        assert_eq!((s.focus, s.aim), (None, Aim::Centre));
    }

    #[test]
    fn zoom_eases_in_and_out() {
        let p = rec();
        let t = Tracks::default();
        assert_eq!(scene_at(&p, &t, 1.0).0.zoom, 1.0);
        let mid = scene_at(&p, &t, 4.0).0;
        assert!((mid.zoom - 2.0).abs() < 1e-4);
        assert_eq!(mid.focus, Some((0.3, 0.3)));
        let ramp = scene_at(&p, &t, 2.2).0.zoom;
        assert!(ramp > 1.0 && ramp < 2.0, "ramp {ramp}");
    }

    #[test]
    fn block_position_and_rotation_apply_only_inside_the_block() {
        let mut p = rec();
        p.zoom.blocks[0].focus = None;
        p.zoom.blocks[0].position = (300.0, -120.0);
        p.zoom.blocks[0].rotation = Rotation3d {
            x: 20.0,
            y: 25.0,
            z: 0.0,
        };
        let t = Tracks::default();
        for outside in [0.5, 1.9, 6.1, 9.0] {
            let s = scene_at(&p, &t, outside).0;
            assert_eq!(s.zoom, 1.0, "zoom leaked at {outside}");
            assert_eq!(s.offset, (0.0, 0.0), "position leaked at {outside}");
            assert_eq!(s.rotation, None, "rotation leaked at {outside}");
        }
        let mid = scene_at(&p, &t, 4.0).0;
        assert!((mid.zoom - 2.0).abs() < 1e-4);
        assert_eq!(mid.offset, (300.0, -120.0));
        assert_eq!(
            mid.rotation,
            Some(Rotation3d {
                x: 20.0,
                y: 25.0,
                z: 0.0
            })
        );
    }

    #[test]
    fn block_travels_from_its_start_keyframe_to_its_end_keyframe() {
        let mut p = rec();
        p.zoom.blocks[0].easing = Easing::Linear;
        p.zoom.blocks[0].to = Some(Keyframe {
            scale: 3.0,
            focus: Some((0.7, 0.5)),
            position: (100.0, 0.0),
            rotation: Rotation3d {
                x: 0.0,
                y: 20.0,
                z: 0.0,
            },
            fold: None,
            lid: None,
        });
        let t = Tracks::default();
        let b = p.zoom.blocks[0];
        // Block 2..6 with a 0.8s ramp: start keyframe in full at 2.8, end keyframe at 5.2.
        assert_eq!(keyframe_time(&b, KeyframeSide::Start), 2.8);
        assert_eq!(keyframe_time(&b, KeyframeSide::End), 5.2);
        let at_start = scene_at(&p, &t, 2.8).0;
        assert!((at_start.zoom - 2.0).abs() < 1e-4, "{}", at_start.zoom);
        assert_eq!(at_start.focus, Some((0.3, 0.3)));
        let mid = scene_at(&p, &t, 4.0).0;
        assert!((mid.zoom - 2.5).abs() < 1e-4, "{}", mid.zoom);
        assert_eq!(mid.offset, (50.0, 0.0));
        let at_end = scene_at(&p, &t, 5.2).0;
        assert!((at_end.zoom - 3.0).abs() < 1e-4, "{}", at_end.zoom);
        let f = at_end.focus.expect("focus");
        assert!(
            (f.0 - 0.7).abs() < 1e-5 && (f.1 - 0.5).abs() < 1e-5,
            "{f:?}"
        );
        assert_eq!(at_end.rotation.map(|r| r.y), Some(20.0));
        // It still eases out to nothing after the block.
        assert_eq!(scene_at(&p, &t, 6.5).0.zoom, 1.0);
    }

    #[test]
    fn end_keyframe_that_follows_the_cursor_glides_toward_it() {
        let mut p = rec();
        p.zoom.blocks[0].easing = Easing::Linear;
        p.zoom.blocks[0].focus = Some((0.0, 0.5));
        p.zoom.blocks[0].to = Some(Keyframe {
            focus: None,
            ..p.zoom.blocks[0].start_keyframe()
        });
        // The cursor rests at x = 100 of 100.
        let mut c = CursorTrack::from_events(vec![(0.0, 100.0, 50.0, "move".into())], &p.source);
        c.rebuild(CursorMotion::DEFAULT);
        let t = Tracks {
            cursor: Some(c),
            ..Tracks::default()
        };
        let fx = |o: f64| scene_at(&p, &t, o).0.focus.expect("focus").0;
        assert!(fx(2.8) < 0.05, "{}", fx(2.8));
        assert!(fx(4.0) > 0.4 && fx(4.0) < 0.6, "{}", fx(4.0));
        assert!(fx(5.2) > 0.95, "{}", fx(5.2));
    }

    #[test]
    fn short_block_reaches_its_full_values() {
        let mut p = rec();
        p.zoom.blocks[0].start = 1.0;
        p.zoom.blocks[0].end = 2.0;
        let mid = scene_at(&p, &Tracks::default(), 1.5).0;
        assert!((mid.zoom - 2.0).abs() < 1e-4, "zoom {}", mid.zoom);
    }

    #[test]
    fn spring_easing_overshoots_then_settles_on_the_value() {
        let mut p = rec();
        p.zoom.blocks[0].easing = Easing::Bouncy;
        let t = Tracks::default();
        // Ramp-in is 0.8s from 2.0; sample it finely.
        let peak = (0..80)
            .map(|i| scene_at(&p, &t, 2.0 + i as f64 * 0.01).0.zoom)
            .fold(0.0f32, f32::max);
        assert!(peak > 2.05, "peak {peak}");
        assert!((scene_at(&p, &t, 4.0).0.zoom - 2.0).abs() < 1e-4);
        assert_eq!(scene_at(&p, &t, 6.5).0.zoom, 1.0);
    }

    #[test]
    fn linear_easing_is_halfway_halfway_through_the_ramp() {
        // Halfway in magnification: 1x to 2x passes √2, where each step looks the same size.
        let mut p = rec();
        p.zoom.blocks[0].easing = Easing::Linear;
        let z = scene_at(&p, &Tracks::default(), 2.4).0.zoom;
        assert!((z - 2f32.sqrt()).abs() < 1e-3, "zoom {z}");
    }

    #[test]
    fn zoom_in_and_out_move_at_the_same_pace() {
        // Each frame's step in magnification ratio mirrors between the ease in and the ease out.
        let mut p = rec();
        p.zoom.blocks[0].easing = Easing::Linear;
        let t = Tracks::default();
        let z = |s: f64| scene_at(&p, &t, s).0.zoom;
        let (into, out) = (z(2.2) / z(2.1), z(5.8) / z(5.9));
        assert!((into - out).abs() < 1e-4, "in {into} out {out}");
        let (early, late) = (z(2.1) / z(2.0), z(2.7) / z(2.6));
        assert!((early - late).abs() < 1e-4, "early {early} late {late}");
    }

    #[test]
    fn disabled_block_is_not_applied() {
        let mut p = rec();
        p.zoom.blocks[0].disabled = true;
        assert_eq!(scene_at(&p, &Tracks::default(), 4.0).0.zoom, 1.0);
    }

    #[test]
    fn zoom_none_ignores_blocks() {
        let mut p = rec();
        p.zoom.mode = ZoomMode::None;
        assert_eq!(scene_at(&p, &Tracks::default(), 4.0).0.zoom, 1.0);
    }

    #[test]
    fn camera_hides_during_silence() {
        let mut p = rec();
        p.camera.hide_during_silence = true;
        let t = Tracks {
            silence: vec![(3.0, 5.0)],
            ..Tracks::default()
        };
        assert!(scene_at(&p, &t, 1.0).0.camera_visible);
        assert!(!scene_at(&p, &t, 4.0).0.camera_visible);
    }

    #[test]
    fn camera_clip_overrides_layout() {
        let mut p = rec();
        p.camera.clips.push(CameraClip {
            start: 2.0,
            end: 3.0,
            layout: CameraLayout::Fullscreen,
            variant: 0,
            look: None,
        });
        assert_eq!(
            scene_at(&p, &Tracks::default(), 2.5).0.camera_layout,
            CameraLayout::Fullscreen
        );
        assert_eq!(
            scene_at(&p, &Tracks::default(), 5.0).0.camera_layout,
            CameraLayout::Default
        );
    }

    #[test]
    fn camera_layer_look_applies_to_its_span_only() {
        let mut p = rec();
        let mut look = p.camera.look();
        look.size = 70.0;
        look.anchor = (0.0, 0.0);
        p.camera.clips.push(CameraClip {
            start: 2.0,
            end: 3.0,
            layout: CameraLayout::Default,
            variant: 0,
            look: Some(look),
        });
        p.camera.clips.push(CameraClip {
            start: 6.0,
            end: 7.0,
            layout: CameraLayout::Default,
            variant: 0,
            look: Some(CameraLook {
                visible: false,
                ..p.camera.look()
            }),
        });
        let t = Tracks::default();
        let inside = scene_at(&p, &t, 2.5).0;
        assert_eq!(
            (inside.camera_look.size, inside.camera_look.anchor),
            (70.0, (0.0, 0.0))
        );
        assert_eq!(scene_at(&p, &t, 4.0).0.camera_look, p.camera.look());
        // A layer that hides the camera hides it for its span alone.
        assert!(!scene_at(&p, &t, 6.5).0.camera_visible);
        assert!(scene_at(&p, &t, 8.0).0.camera_visible);
    }

    #[test]
    fn editing_a_layer_look_starts_from_the_video_and_leaves_it_alone() {
        let mut p = rec();
        p.camera.size = 33.0;
        p.camera.clips.push(CameraClip {
            start: 2.0,
            end: 3.0,
            layout: CameraLayout::Default,
            variant: 0,
            look: None,
        });
        p.camera.edit_look(Some(0), |l| l.roundness = 5.0);
        let l = p.camera.clips[0].look.expect("layer has its own look");
        assert_eq!((l.size, l.roundness), (33.0, 5.0));
        assert_eq!(p.camera.roundness, 40.0, "video look untouched");
        p.camera.edit_look(None, |l| l.size = 999.0);
        assert_eq!(p.camera.size, 90.0, "clamped");
    }

    #[test]
    fn camera_clip_carries_its_own_variant() {
        let mut p = rec();
        p.camera.layout = CameraLayout::SplitScreen;
        p.camera.layout_variant = 3;
        p.camera.clips.push(CameraClip {
            start: 2.0,
            end: 3.0,
            layout: CameraLayout::ShortForm,
            variant: 1,
            look: None,
        });
        let inside = scene_at(&p, &Tracks::default(), 2.5).0;
        assert_eq!(
            (inside.camera_layout, inside.camera_variant),
            (CameraLayout::ShortForm, 1)
        );
        let outside = scene_at(&p, &Tracks::default(), 5.0).0;
        assert_eq!(
            (outside.camera_layout, outside.camera_variant),
            (CameraLayout::SplitScreen, 3)
        );
    }

    #[test]
    fn duo_effect_unfolds_at_start_and_folds_at_end() {
        let mut p = rec();
        p.appearance.device = Some(Device::IPhoneDuo(DuoFold::Folded));
        p.zoom.mode = ZoomMode::Manual;
        let mut b = ZoomBlock {
            start: 2.0,
            end: 8.0,
            fold: Some(DuoFold::Open),
            ..ZoomBlock::default()
        };
        b.edit_keyframe(KeyframeSide::End, |k| k.fold = Some(DuoFold::Folded));
        p.zoom.blocks.push(b);
        let at = |t| device_fold(&p, t).expect("duo");
        assert_eq!(at(1.0), 1.0, "rests folded before");
        assert!(at(2.6) > 0.0 && at(2.6) < 1.0, "unfolding");
        assert_eq!(at(5.0), 0.0, "open mid-effect");
        assert!(at(7.5) > 0.0 && at(7.5) < 1.0, "folding");
        assert_eq!(at(9.0), 1.0, "folded after");
        p.appearance.device = Some(Device::IPhone18ProMax);
        assert_eq!(device_fold(&p, 5.0), None);
    }

    #[test]
    fn macbook_effect_opens_at_the_start_and_closes_at_the_end() {
        let mut p = rec();
        p.appearance.device = Some(Device::MacBookPro14M4(Lid::Closed));
        p.zoom.mode = ZoomMode::Manual;
        let mut b = ZoomBlock {
            start: 2.0,
            end: 8.0,
            lid: Some(Lid::Open),
            ..ZoomBlock::default()
        };
        b.edit_keyframe(KeyframeSide::End, |k| k.lid = Some(Lid::Closed));
        p.zoom.blocks.push(b);
        let at = |t| device_fold(&p, t).expect("macbook");
        assert_eq!(at(1.0), 1.0, "rests closed before");
        assert!(at(2.6) > 0.0 && at(2.6) < 1.0, "opening");
        assert_eq!(at(5.0), 0.0, "open mid-effect");
        assert!(at(7.5) > 0.0 && at(7.5) < 1.0, "closing");
        assert_eq!(at(9.0), 1.0, "closed after");
    }

    fn moving_cursor(p: &Project) -> Tracks {
        // Sweeps left to right over two seconds.
        let ev = (0..=40)
            .map(|i| (i as f64 * 0.05, i as f32 * 2.5, 50.0, "move".to_string()))
            .collect();
        let mut c = CursorTrack::from_events(ev, &p.source);
        c.rebuild(CursorMotion::DEFAULT);
        Tracks {
            cursor: Some(c),
            ..Tracks::default()
        }
    }

    #[test]
    fn motion_blur_samples_the_path_around_the_frame() {
        let p = rec();
        let t = moving_cursor(&p);
        let c = scene_at(&p, &t, 1.0).0.cursor.expect("cursor");
        assert!(c.blur.len() >= 2, "{} poses", c.blur.len());
        let (first, last) = (c.blur[0], c.blur[c.blur.len() - 1]);
        // Oldest first, and the frame's own position sits inside the streak.
        assert!(first.x < last.x);
        assert!(first.x <= c.x && c.x <= last.x);
    }

    #[test]
    fn motion_blur_off_draws_a_sharp_cursor() {
        let mut p = rec();
        p.cursor.motion_blur = false;
        let t = moving_cursor(&p);
        assert!(
            scene_at(&p, &t, 1.0)
                .0
                .cursor
                .expect("cursor")
                .blur
                .is_empty()
        );
    }

    /// Keep `0..from` and `to..`: the cut lands at output second `from`.
    fn cut(p: &mut Project, from: f64, to: f64) {
        p.split_at(from);
        p.split_at(to);
        assert!(p.remove_segment(1));
    }

    /// Largest change of `f` between consecutive 60fps frames over `range` (output seconds).
    fn max_step(range: (f64, f64), f: impl Fn(f64) -> f32) -> f32 {
        let n = ((range.1 - range.0) * 60.0) as usize;
        (0..n)
            .map(|i| {
                let t = range.0 + i as f64 / 60.0;
                (f(t + 1.0 / 60.0) - f(t)).abs()
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn zoom_glides_across_a_deleted_span() {
        let mut p = rec();
        // The block is fully zoomed at source 6, the first frame after the cut.
        p.zoom.blocks[0].start = 4.0;
        p.zoom.blocks[0].end = 8.0;
        cut(&mut p, 3.0, 6.0);
        let t = Tracks::default();
        assert_eq!(scene_at(&p, &t, 2.5).0.zoom, 1.0);
        assert!((scene_at(&p, &t, 3.5).0.zoom - 2.0).abs() < 1e-4);
        let at_cut = scene_at(&p, &t, 3.0).0.zoom;
        assert!(at_cut > 1.3 && at_cut < 1.7, "zoom at cut {at_cut}");
        let step = max_step((2.5, 3.5), |o| scene_at(&p, &t, o).0.zoom);
        assert!(step < 0.15, "zoom jumped {step} in one frame");
    }

    #[test]
    fn cursor_glides_across_a_deleted_span() {
        let mut p = rec();
        p.zoom.mode = ZoomMode::None;
        cut(&mut p, 0.6, 1.6);
        let t = moving_cursor(&p);
        let x = |o: f64| scene_at(&p, &t, o).0.cursor.expect("cursor").x;
        let c = t.cursor.as_ref().expect("track");
        let raw_jump = (c.at(1.6).expect("pose").0 - c.at(0.6).expect("pose").0).abs();
        let step = max_step((0.3, 0.9), x);
        assert!(
            step < raw_jump / 4.0,
            "cursor stepped {step} in one frame; the raw cut jumps {raw_jump}"
        );
    }

    #[test]
    fn hidden_cursor_segment_drops_cursor() {
        let mut p = rec();
        p.segments[0].hide_cursor = true;
        let mut c = CursorTrack::from_events(vec![(0.0, 10.0, 10.0, "move".into())], &p.source);
        c.rebuild(CursorMotion::DEFAULT);
        let t = Tracks {
            cursor: Some(c),
            ..Tracks::default()
        };
        assert!(scene_at(&p, &t, 1.0).0.cursor.is_none());
    }
}
