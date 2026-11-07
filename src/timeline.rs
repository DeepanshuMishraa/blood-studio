//! Evaluates the project at a point in time into a compositor `Scene`.

use crate::cursor::CursorTrack;
use crate::project::*;
use crate::render::{CursorDraw, Ripple, Scene};

/// Everything time-varying that is derived from the recording rather than stored in the project.
#[derive(Default)]
pub struct Tracks {
    pub cursor: Option<CursorTrack>,
    /// Silent spans of the mic, in source time.
    pub silence: Vec<(f64, f64)>,
}

/// Smootherstep: zero velocity *and* acceleration at both ends, so zooms glide in and settle.
fn ease(x: f64) -> f32 {
    let t = x.clamp(0.0, 1.0);
    (t * t * t * (t * (t * 6.0 - 15.0) + 10.0)) as f32
}

/// Seconds a zoom takes to ease in (and out).
const ZOOM_EASE: f64 = 0.8;

/// (zoom factor, focus, amount 0..1) from blocks at source time `t`. Overlapping ramps of
/// neighbouring blocks blend their scale and focus instead of snapping between them.
fn block_zoom(p: &Project, tracks: &Tracks, t: f64) -> (f32, Option<(f32, f32)>, f32) {
    if p.zoom.mode == ZoomMode::None {
        return (1.0, None, 0.0);
    }
    let follow = || tracks.cursor.as_ref().and_then(|c| c.follow_at(t));
    let (mut wsum, mut amount, mut scale, mut fx, mut fy, mut has_focus) =
        (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, false);
    for b in p.zoom.blocks.iter().filter(|b| !b.disabled) {
        let a = ease((t - b.start) / ZOOM_EASE).min(ease((b.end - t) / ZOOM_EASE));
        if a <= 0.0 {
            continue;
        }
        wsum += a;
        amount = amount.max(a);
        scale += b.scale * a;
        if let Some((x, y)) = b.focus.or_else(follow) {
            fx += x * a;
            fy += y * a;
            has_focus = true;
        }
    }
    if wsum <= 0.0 {
        return (1.0, None, 0.0);
    }
    let scale = scale / wsum;
    let focus = has_focus.then(|| (fx / wsum, fy / wsum));
    (1.0 + (scale - 1.0) * amount, focus, amount)
}

pub fn layout_at(p: &Project, out_t: f64) -> CameraLayout {
    p.camera
        .clips
        .iter()
        .find(|c| out_t >= c.start && out_t < c.end)
        .map(|c| c.layout)
        .unwrap_or(p.camera.layout)
}

pub fn camera_visible(p: &Project, tracks: &Tracks, src_t: f64) -> bool {
    if !p.camera.visible {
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

    let (bz, focus, amount) = block_zoom(p, tracks, src_t);
    let zoom = p.zoom.scale * bz;
    let (offset, focus) = if focus.is_some() {
        ((0.0, 0.0), focus)
    } else {
        (p.zoom.position, None)
    };

    let cursor = tracks
        .cursor
        .as_ref()
        .filter(|_| !hide_cursor)
        .and_then(|c| {
            let (x, y, vx, _) = c.at(src_t)?;
            let angle = (vx * 6.0).clamp(-25.0, 25.0);
            Some(CursorDraw {
                x,
                y,
                angle,
                pressed: c.pressed(src_t),
                ripples: c
                    .ripples(src_t)
                    .into_iter()
                    .map(|(x, y, age)| Ripple { x, y, age })
                    .collect(),
            })
        });

    (
        Scene {
            time: out_t,
            zoom,
            focus,
            offset,
            zoom_amount: amount,
            cursor,
            camera_visible: camera_visible(p, tracks, src_t),
            camera_layout: layout_at(p, out_t),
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
            disabled: false,
        }];
        p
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
            cursor: None,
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
    fn hidden_cursor_segment_drops_cursor() {
        let mut p = rec();
        p.segments[0].hide_cursor = true;
        let mut c = CursorTrack::from_events(vec![(0.0, 10.0, 10.0, "move".into())], &p.source);
        c.rebuild(CursorMotion::DEFAULT);
        let t = Tracks {
            cursor: Some(c),
            silence: vec![],
        };
        assert!(scene_at(&p, &t, 1.0).0.cursor.is_none());
    }
}
