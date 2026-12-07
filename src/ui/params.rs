//! Every numeric control in the inspector, as data: label, range, getter, setter.

use crate::project::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Param {
    Padding,
    BgBlur,
    BgNoise,
    Radius,
    BorderThickness,
    ShadowOpacity,
    ShadowBlur,
    ZoomScale,
    PosX,
    PosY,
    RotX,
    RotY,
    RotZ,
    AutoZoomScale,
    BrowserSize,
    SceneShadowOpacity,
    CursorSize,
    CursorRotate,
    MotionBlur,
    ClickVolume,
    Tilt,
    Snappiness,
    Drag,
    Weight,
    ShrinkSize,
    Roundness,
    CamSize,
    CamPadding,
    PopOut,
    CamBgBlur,
    EdgeSoftness,
    EdgeInset,
    CamBorderThickness,
    MasterVolume,
    MicVolume,
    SystemVolume,
    MusicVolume,
    CaptionSize,
    CaptionRest,
    CaptionStroke,
    CaptionBg,
    CaptionShadow,
    KeySize,
    KeyLinger,
    PairGap,
    PairMargin,
    PairBalance,
    PairSize,
    PairX,
    PairY,
}

impl Param {
    pub fn label(self) -> &'static str {
        use Param::*;
        match self {
            Padding => "Padding",
            BgBlur | CamBgBlur => "Background blur",
            BgNoise => "Noise",
            Radius => "Radius",
            BorderThickness | CamBorderThickness => "Thickness",
            ShadowOpacity | SceneShadowOpacity => "Opacity",
            ShadowBlur => "Blur",
            ZoomScale | AutoZoomScale => "Scale",
            PosX | RotX => "X",
            PosY | RotY => "Y",
            RotZ => "Z",
            BrowserSize | CursorSize | CamSize => "Size",
            CursorRotate => "Rotate",
            MotionBlur => "Amount",
            ClickVolume => "Volume",
            Tilt => "Tilt",
            Snappiness => "Snappiness",
            Drag => "Drag",
            Weight => "Weight",
            ShrinkSize => "Shrink size",
            Roundness => "Roundness",
            CamPadding => "Padding",
            PopOut => "Pop-out amount",
            EdgeSoftness => "Edge softness",
            EdgeInset => "Edge inset",
            MasterVolume => "Master volume",
            MicVolume => "Mic volume",
            SystemVolume => "System volume",
            MusicVolume => "Background volume",
            CaptionSize => "Size",
            CaptionRest => "Other words",
            CaptionStroke => "Width",
            CaptionBg => "Opacity",
            CaptionShadow => "Shadow",
            KeySize => "Size",
            KeyLinger => "Stay on screen",
            PairGap => "Gap",
            PairMargin => "Margin",
            PairBalance => "Balance",
            PairSize => "Size",
            PairX => "Across",
            PairY => "Up and down",
        }
    }

    pub fn range(self) -> (f32, f32) {
        use Param::*;
        match self {
            Padding => (0.0, 40.0),
            BgBlur | BgNoise | ShadowOpacity | ShadowBlur | SceneShadowOpacity | ClickVolume
            | PopOut | CamBgBlur | EdgeSoftness | EdgeInset | MotionBlur => (0.0, 100.0),
            Radius => (0.0, 80.0),
            BorderThickness | CamBorderThickness => (0.0, 40.0),
            ZoomScale => (1.0, 4.0),
            AutoZoomScale => (1.1, 4.0),
            PosX | PosY => (-1500.0, 1500.0),
            RotX | RotZ => (-180.0, 180.0),
            RotY => (-360.0, 360.0),
            BrowserSize => (0.6, 1.8),
            CursorSize => (0.5, 3.0),
            CursorRotate => (-180.0, 180.0),
            Tilt => (0.0, 200.0),
            Snappiness => (60.0, 800.0),
            Drag => (4.0, 100.0),
            Weight => (0.2, 4.0),
            ShrinkSize => (30.0, 100.0),
            Roundness => (0.0, 100.0),
            CamSize => (10.0, 90.0),
            CamPadding => (0.0, 100.0),
            MasterVolume | MicVolume | SystemVolume => (0.0, Level::MAX_BOOST),
            MusicVolume | CaptionRest | CaptionBg | CaptionShadow => (0.0, 100.0),
            CaptionSize => (16.0, 120.0),
            CaptionStroke => (0.0, 12.0),
            KeySize => crate::keys::KeyStyle::SIZE,
            KeyLinger => crate::keys::KeyStyle::LINGER,
            PairGap => crate::pair::Pair::GAP,
            PairMargin => crate::pair::Pair::MARGIN,
            PairBalance => crate::pair::Pair::BALANCE,
            PairSize => crate::pair::Pair::SIZE,
            PairX | PairY => (0.0, 100.0),
        }
    }

    pub fn step(self) -> f32 {
        use Param::*;
        match self {
            ZoomScale | AutoZoomScale | CursorSize | BrowserSize | Weight => 0.01,
            KeyLinger => 0.1,
            _ => 1.0,
        }
    }

    pub fn fmt(self, v: f32) -> String {
        use Param::*;
        match self {
            ZoomScale | AutoZoomScale | CursorSize | BrowserSize | Weight => format!("{v:.2}x"),
            Padding | BgBlur | BgNoise | ShadowOpacity | ShadowBlur | SceneShadowOpacity
            | ClickVolume | ShrinkSize | Roundness | CamSize | PopOut | CamBgBlur
            | EdgeSoftness | EdgeInset | MotionBlur | MasterVolume | MicVolume | SystemVolume
            | MusicVolume | CaptionRest | CaptionBg | CaptionShadow => {
                format!("{}%", v.round() as i32)
            }
            Tilt => format!("{}%", v.round() as i32),
            CaptionSize | KeySize => format!("{}px", v.round() as i32),
            KeyLinger => format!("{v:.1}s"),
            PairGap if v < 0.0 => format!("{}% overlap", -v.round() as i32),
            PairGap | PairMargin | PairSize => format!("{}%", v.round() as i32),
            PairBalance => format!("{:+}", v.round() as i32),
            PairX => spot(v, ["Left", "Center", "Right"]),
            PairY => spot(v, ["Top", "Middle", "Bottom"]),
            _ => format!("{}", v.round() as i32),
        }
    }

    pub fn get(self, p: &Project) -> f32 {
        use Param::*;
        let a = &p.appearance;
        let c = &p.camera;
        match self {
            Padding => a.background.padding,
            BgBlur => a.background.blur,
            BgNoise => a.background.noise,
            Radius => a.border.radius,
            BorderThickness => a.border.thickness,
            ShadowOpacity => a.shadow.opacity,
            ShadowBlur => a.shadow.blur,
            ZoomScale => p.zoom.scale,
            PosX => p.zoom.position.0,
            PosY => p.zoom.position.1,
            RotX => p.zoom.rotation.x,
            RotY => p.zoom.rotation.y,
            RotZ => p.zoom.rotation.z,
            AutoZoomScale => p.zoom.auto_scale,
            BrowserSize => a.browser.size,
            SceneShadowOpacity => a.scene_shadow.map(|s| s.opacity).unwrap_or(20.0),
            CursorSize => p.cursor.size,
            CursorRotate => p.cursor.rotate,
            MotionBlur => p.cursor.motion_blur_amount,
            ClickVolume => p.cursor.click_sound.map(|s| s.1).unwrap_or(25.0),
            Tilt => p.cursor.motion.tilt,
            Snappiness => p.cursor.motion.snappiness,
            Drag => p.cursor.motion.drag,
            Weight => p.cursor.motion.weight,
            ShrinkSize => c.shrink_during_zoom.unwrap_or(70.0),
            Roundness => c.roundness,
            CamSize => c.size,
            CamPadding => c.padding,
            PopOut => c.removal.pop_out,
            CamBgBlur => c.removal.replacement_blur,
            EdgeSoftness => c.removal.edge_softness,
            EdgeInset => c.removal.edge_inset,
            CamBorderThickness => c.border.as_ref().map(|b| b.thickness).unwrap_or(6.0),
            MasterVolume => p.audio.master.volume,
            MicVolume => p.audio.mic.volume,
            SystemVolume => p.audio.system.volume,
            MusicVolume => p
                .audio
                .music
                .as_ref()
                .map_or(Music::DEFAULT_VOLUME, |m| m.level.volume),
            CaptionSize => p.captions.style.size,
            CaptionRest => p.captions.style.rest_opacity,
            CaptionStroke => p.captions.style.stroke.map_or(2.0, |s| s.width),
            CaptionBg => p.captions.style.backdrop.map_or(80.0, |b| b.opacity),
            CaptionShadow => p.captions.style.shadow,
            KeySize => p.keys.style.size,
            KeyLinger => p.keys.style.linger,
            PairGap => p.pair.as_ref().map_or(3.0, |x| x.gap),
            PairMargin => p.pair.as_ref().map_or(4.0, |x| x.margin),
            PairBalance => p.pair.as_ref().map_or(0.0, |x| x.balance),
            PairSize => p.pair.as_ref().map_or(62.0, |x| x.size),
            PairX => p.pair.as_ref().map_or(95.0, |x| x.place.0 * 100.0),
            PairY => p.pair.as_ref().map_or(92.0, |x| x.place.1 * 100.0),
        }
    }

    pub fn set(self, p: &mut Project, v: f32) {
        use Param::*;
        let (lo, hi) = self.range();
        let v = v.clamp(lo, hi);
        let a = &mut p.appearance;
        match self {
            Padding => a.background.padding = v,
            BgBlur => a.background.blur = v,
            BgNoise => a.background.noise = v,
            Radius => a.border.radius = v,
            BorderThickness => a.border.thickness = v,
            ShadowOpacity => a.shadow.opacity = v,
            ShadowBlur => a.shadow.blur = v,
            ZoomScale => p.zoom.scale = v,
            PosX => p.zoom.position.0 = v,
            PosY => p.zoom.position.1 = v,
            RotX => p.zoom.rotation.x = v,
            RotY => p.zoom.rotation.y = v,
            RotZ => p.zoom.rotation.z = v,
            AutoZoomScale => p.zoom.auto_scale = v,
            BrowserSize => a.browser.size = v,
            SceneShadowOpacity => {
                if let Some(s) = a.scene_shadow.as_mut() {
                    s.opacity = v;
                }
            }
            CursorSize => p.cursor.size = v,
            CursorRotate => p.cursor.rotate = v,
            MotionBlur => p.cursor.motion_blur_amount = v,
            ClickVolume => {
                if let Some(s) = p.cursor.click_sound.as_mut() {
                    s.1 = v;
                }
            }
            Tilt => p.cursor.motion.tilt = v,
            Snappiness => p.cursor.motion.snappiness = v,
            Drag => p.cursor.motion.drag = v,
            Weight => p.cursor.motion.weight = v,
            ShrinkSize => p.camera.shrink_during_zoom = Some(v),
            Roundness => p.camera.roundness = v,
            CamSize => p.camera.size = v,
            CamPadding => p.camera.padding = v,
            PopOut => p.camera.removal.pop_out = v,
            CamBgBlur => p.camera.removal.replacement_blur = v,
            EdgeSoftness => p.camera.removal.edge_softness = v,
            EdgeInset => p.camera.removal.edge_inset = v,
            CamBorderThickness => {
                if let Some(b) = p.camera.border.as_mut() {
                    b.thickness = v;
                }
            }
            MasterVolume => p.audio.master.volume = v,
            MicVolume => p.audio.mic.volume = v,
            SystemVolume => p.audio.system.volume = v,
            MusicVolume => {
                if let Some(m) = p.audio.music.as_mut() {
                    m.level.volume = v;
                }
            }
            CaptionSize => p.captions.style.size = v,
            CaptionRest => p.captions.style.rest_opacity = v,
            CaptionStroke => {
                if let Some(s) = p.captions.style.stroke.as_mut() {
                    s.width = v;
                }
            }
            CaptionBg => {
                if let Some(b) = p.captions.style.backdrop.as_mut() {
                    b.opacity = v;
                }
            }
            CaptionShadow => p.captions.style.shadow = v,
            KeySize => p.keys.style.size = v,
            KeyLinger => p.keys.style.linger = v,
            PairGap | PairMargin | PairBalance => {
                if let Some(x) = p.pair.as_mut() {
                    match self {
                        PairGap => x.gap = v,
                        PairMargin => x.margin = v,
                        _ => x.balance = v,
                    }
                }
            }
            PairSize => {
                if let Some(x) = p.pair.as_mut() {
                    x.size = v;
                }
            }
            PairX | PairY => {
                if let Some(x) = p.pair.as_mut() {
                    let at = (v / 100.0).clamp(0.0, 1.0);
                    match self {
                        PairX => x.place.0 = at,
                        _ => x.place.1 = at,
                    }
                }
            }
        }
    }

    /// The value on a zoom keyframe, for the controls a motion effect owns. None: not a
    /// keyframe control.
    pub fn get_keyframe(self, b: &Keyframe) -> Option<f32> {
        use Param::*;
        match self {
            ZoomScale => Some(b.scale),
            PosX => Some(b.position.0),
            PosY => Some(b.position.1),
            RotX => Some(b.rotation.x),
            RotY => Some(b.rotation.y),
            RotZ => Some(b.rotation.z),
            _ => None,
        }
    }

    /// Write a keyframe control. Returns false (and changes nothing) for other controls.
    pub fn set_keyframe(self, b: &mut Keyframe, v: f32) -> bool {
        use Param::*;
        let (lo, hi) = self.range();
        let v = v.clamp(lo, hi);
        match self {
            ZoomScale => b.scale = v,
            PosX => b.position.0 = v,
            PosY => b.position.1 = v,
            RotX => b.rotation.x = v,
            RotY => b.rotation.y = v,
            RotZ => b.rotation.z = v,
            _ => return false,
        }
        true
    }

    /// The value on a camera look, for the controls a camera layer can set for its own span.
    /// None: not a look control.
    pub fn get_look(self, l: &CameraLook) -> Option<f32> {
        use Param::*;
        match self {
            Roundness => Some(l.roundness),
            CamSize => Some(l.size),
            CamPadding => Some(l.padding),
            _ => None,
        }
    }

    /// Write a look control. Returns false (and changes nothing) for other controls.
    pub fn set_look(self, l: &mut CameraLook, v: f32) -> bool {
        use Param::*;
        let (lo, hi) = self.range();
        let v = v.clamp(lo, hi);
        match self {
            Roundness => l.roundness = v,
            CamSize => l.size = v,
            CamPadding => l.padding = v,
            _ => return false,
        }
        true
    }

    /// Whether this control belongs to a zoom keyframe rather than the whole project.
    pub fn is_keyframe(self) -> bool {
        self.get_keyframe(&ZoomBlock::default().start_keyframe())
            .is_some()
    }

    /// Whether changing this control changes how the cursor spring behaves (needs a track rebuild).
    pub fn affects_cursor_track(self) -> bool {
        matches!(self, Param::Snappiness | Param::Drag | Param::Weight)
    }

    pub fn affects_masks(self) -> bool {
        matches!(self, Param::PopOut | Param::CamBgBlur)
    }
}

/// A spot along one axis in words: the two edges and the middle by name, anything else as how
/// far it leans from the middle toward an edge.
fn spot(v: f32, [start, middle, end]: [&str; 3]) -> String {
    let lean = (v - 50.0).round() as i32;
    match v.round() as i32 {
        0 => start.into(),
        100 => end.into(),
        50 => middle.into(),
        _ if lean < 0 => format!("{} toward {}", -lean * 2, start.to_lowercase()),
        _ => format!("{} toward {}", lean * 2, end.to_lowercase()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> Project {
        Project::new(
            "t".into(),
            Source {
                kind: SourceKind::Screenshot,
                width: 10,
                height: 10,
                fps: 0.0,
                duration: 0.0,
                has_camera: false,
                camera_offset: 0.0,
                has_system_audio: false,
                has_mic: false,
                points_w: 10.0,
                points_h: 10.0,
            },
        )
    }

    #[test]
    fn set_clamps_and_get_reads_back() {
        let mut pr = p();
        Param::Padding.set(&mut pr, 999.0);
        assert_eq!(Param::Padding.get(&pr), 40.0);
        Param::RotY.set(&mut pr, -20.0);
        assert_eq!(pr.zoom.rotation.y, -20.0);
        assert_eq!(Param::RotY.get(&pr), -20.0);
    }

    #[test]
    fn every_param_default_is_inside_its_range() {
        use Param::*;
        let pr = p();
        for param in [
            Padding,
            BgBlur,
            BgNoise,
            Radius,
            BorderThickness,
            ShadowOpacity,
            ShadowBlur,
            ZoomScale,
            PosX,
            PosY,
            RotX,
            RotY,
            RotZ,
            AutoZoomScale,
            BrowserSize,
            SceneShadowOpacity,
            CursorSize,
            CursorRotate,
            MotionBlur,
            ClickVolume,
            Tilt,
            Snappiness,
            Drag,
            Weight,
            ShrinkSize,
            Roundness,
            CamSize,
            CamPadding,
            PopOut,
            CamBgBlur,
            EdgeSoftness,
            EdgeInset,
            CamBorderThickness,
            MasterVolume,
            MicVolume,
            SystemVolume,
            MusicVolume,
            CaptionSize,
            CaptionRest,
            CaptionStroke,
            CaptionBg,
            CaptionShadow,
            KeySize,
            KeyLinger,
            PairGap,
            PairMargin,
            PairBalance,
            PairSize,
            PairX,
            PairY,
        ] {
            let (lo, hi) = param.range();
            let v = param.get(&pr);
            assert!(
                v >= lo && v <= hi,
                "{param:?} default {v} outside {lo}..{hi}"
            );
        }
    }

    #[test]
    fn keyframe_controls_write_the_keyframe_only() {
        let mut b = ZoomBlock::default().start_keyframe();
        assert!(Param::RotY.set_keyframe(&mut b, 25.0));
        assert!(Param::PosX.set_keyframe(&mut b, 9999.0));
        assert_eq!(b.rotation.y, 25.0);
        assert_eq!(b.position.0, 1500.0);
        assert_eq!(Param::PosX.get_keyframe(&b), Some(1500.0));
        assert!(!Param::Padding.set_keyframe(&mut b, 10.0));
        assert_eq!(Param::Padding.get_keyframe(&b), None);
    }

    #[test]
    fn format_matches_reference_style() {
        assert_eq!(Param::ZoomScale.fmt(1.0), "1.00x");
        assert_eq!(Param::Padding.fmt(10.0), "10%");
        assert_eq!(Param::PosX.fmt(-533.0), "-533");
        assert_eq!(Param::PairX.fmt(0.0), "Left");
        assert_eq!(Param::PairX.fmt(50.0), "Center");
        assert_eq!(Param::PairY.fmt(100.0), "Bottom");
        assert_eq!(Param::PairY.fmt(25.0), "50 toward top");
    }
}
