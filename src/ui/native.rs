//! AppKit details GPUI doesn't expose: frameless floating windows and the system save panel.

use block2::RcBlock;
use futures_channel::oneshot;
use gpui_kit::Window;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, msg_send};
use objc2_app_kit::{NSModalResponse, NSModalResponseOK, NSSavePanel};
use objc2_foundation::{NSArray, NSString, NSURL};
use objc2_uniform_type_identifiers::UTType;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::Cell;
use std::path::{Path, PathBuf};

/// NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel.
const BORDERLESS_PANEL: usize = 1 << 7;

/// Make a GPUI popup truly frameless and keep it out of screen captures. GPUI builds popups as titled panels, so macOS draws a
/// rectangular frame shadow and rim around the whole window, which shows up as a box behind
/// rounded bars, HUDs and cards. The views draw their own rounded shadows instead.
pub fn frameless(window: &Window) {
    super::theme::watch(window);
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: `view` is GPUI's live content view for this window; we only message its NSWindow
    // on the main thread (window callbacks run there).
    unsafe {
        let win: *mut AnyObject = msg_send![view, window];
        if win.is_null() {
            return;
        }
        // Changing the style mask makes AppKit drop key status and first responder, so typed
        // keys stop reaching GPUI's view (text inputs go dead). Restore both afterwards.
        let was_key: bool = msg_send![win, isKeyWindow];
        let _: () = msg_send![win, setStyleMask: BORDERLESS_PANEL];
        let _: bool = msg_send![win, makeFirstResponder: view];
        if was_key {
            let _: () = msg_send![win, makeKeyWindow];
        }
        let _: () = msg_send![win, setHasShadow: false];
        // NSWindowSharingNone: overlays (HUD, camera bubble, countdown, toasts) stay out of
        // screen captures. Recordings also exclude Cue's app as a whole; this is the backstop.
        let _: () = msg_send![win, setSharingType: 0usize];
    }
}

/// Stretch the window over its whole screen, menu bar included. AppKit pushes a newly created
/// titled window below the menu bar, which shifts a full-screen overlay down by the menu bar's
/// height; once `frameless` has made it borderless, setting the frame again sticks.
pub fn cover_screen(window: &Window) {
    use objc2_foundation::NSRect;
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: as in `frameless`; geometry messages on the main thread.
    unsafe {
        let win: *mut AnyObject = msg_send![view, window];
        if win.is_null() {
            return;
        }
        let screen: *mut AnyObject = msg_send![win, screen];
        if screen.is_null() {
            return;
        }
        let frame: NSRect = msg_send![screen, frame];
        let _: () = msg_send![win, setFrame: frame, display: true];
    }
}

/// The camera housing at the top of a built-in display, in points.
#[derive(Clone, Copy, Debug)]
pub struct Notch {
    /// CGDirectDisplayID of the screen it is on.
    pub display: u32,
    pub width: f32,
    pub height: f32,
}

/// The notch of the first screen that has one.
pub fn notch() -> Option<Notch> {
    use objc2::runtime::AnyClass;
    use objc2_foundation::{NSEdgeInsets, NSRect};
    let cls = AnyClass::get(c"NSScreen")?;
    // SAFETY: plain AppKit queries; called on the main thread from window setup.
    unsafe {
        let screens: *mut AnyObject = msg_send![cls, screens];
        if screens.is_null() {
            return None;
        }
        let n: usize = msg_send![screens, count];
        for i in 0..n {
            let s: *mut AnyObject = msg_send![screens, objectAtIndex: i];
            let insets: NSEdgeInsets = msg_send![s, safeAreaInsets];
            if insets.top <= 0.0 {
                continue;
            }
            let frame: NSRect = msg_send![s, frame];
            let left: NSRect = msg_send![s, auxiliaryTopLeftArea];
            let right: NSRect = msg_send![s, auxiliaryTopRightArea];
            let width = frame.size.width - left.size.width - right.size.width;
            let desc: *mut AnyObject = msg_send![s, deviceDescription];
            let key = NSString::from_str("NSScreenNumber");
            let num: *mut AnyObject = msg_send![desc, objectForKey: &*key];
            if num.is_null() || width <= 0.0 {
                continue;
            }
            let display: u32 = msg_send![num, unsignedIntValue];
            return Some(Notch {
                display,
                width: width as f32,
                height: insets.top as f32,
            });
        }
    }
    None
}

/// Pin the window to the top centre of its screen, over the menu bar and on every Space
/// (full-screen apps included). Call after `frameless`.
pub fn pin_top_center(window: &Window) {
    use objc2_foundation::NSRect;
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: as in `frameless`; geometry and behaviour messages on the main thread.
    unsafe {
        let win: *mut AnyObject = msg_send![view, window];
        if win.is_null() {
            return;
        }
        let screen: *mut AnyObject = msg_send![win, screen];
        if screen.is_null() {
            return;
        }
        let sf: NSRect = msg_send![screen, frame];
        let mut f: NSRect = msg_send![win, frame];
        f.origin.x = sf.origin.x + ((sf.size.width - f.size.width) / 2.0).round();
        f.origin.y = sf.origin.y + sf.size.height - f.size.height;
        // canJoinAllSpaces | stationary | ignoresCycle | fullScreenAuxiliary
        let _: () =
            msg_send![win, setCollectionBehavior: (1usize << 0) | (1 << 4) | (1 << 6) | (1 << 8)];
        // Above the menu bar (NSMainMenuWindowLevel is 24).
        let level: isize = msg_send![win, level];
        if level < 26 {
            let _: () = msg_send![win, setLevel: 26isize];
        }
        let _: () = msg_send![win, setFrame: f, display: true];
    }
}

/// Whether the pointer is over the window right now, asked of AppKit directly. Non-key panels
/// don't always get the mouse-exit event GPUI's hover tracking relies on.
pub fn pointer_inside(window: &Window) -> bool {
    use objc2_foundation::{NSPoint, NSRect};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return false;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: as in `frameless`; plain geometry queries on the main thread.
    unsafe {
        let win: *mut AnyObject = msg_send![view, window];
        if win.is_null() {
            return false;
        }
        let p: NSPoint = msg_send![win, mouseLocationOutsideOfEventStream];
        let local: NSPoint =
            msg_send![view, convertPoint: p, fromView: std::ptr::null::<AnyObject>()];
        let b: NSRect = msg_send![view, bounds];
        local.x >= b.origin.x
            && local.y >= b.origin.y
            && local.x < b.origin.x + b.size.width
            && local.y < b.origin.y + b.size.height
    }
}

/// Let clicks pass through the window to whatever is below (toasts).
pub fn click_through(window: &Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: as in `frameless`.
    unsafe {
        let win: *mut AnyObject = msg_send![view, window];
        if !win.is_null() {
            let _: () = msg_send![win, setIgnoresMouseEvents: true];
        }
    }
}

/// One step of a shape outline, in view points with the origin at the top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    /// Quadratic curve to `to` bending towards `ctrl`.
    Quad {
        to: (f32, f32),
        ctrl: (f32, f32),
    },
}

/// CoreGraphics path, only ever passed between AppKit and Core Animation.
#[repr(C)]
struct CGPath {
    _private: [u8; 0],
}
// SAFETY: CGPathRef is a pointer to the opaque `struct CGPath`.
unsafe impl objc2::RefEncode for CGPath {
    const ENCODING_REF: objc2::Encoding =
        objc2::Encoding::Pointer(&objc2::Encoding::Struct("CGPath", &[]));
}

/// System glass behind a GPUI window's content, cut to a shape. Liquid glass
/// (NSGlassEffectView) on macOS 26 and later, the HUD blur (NSVisualEffectView) before it.
pub struct Glass {
    view: Retained<AnyObject>,
    mask: Retained<AnyObject>,
    /// View height, to flip top-left shape coordinates into AppKit's bottom-left ones.
    height: f64,
}

impl Glass {
    /// Put glass under `window`'s content, tinted towards black. Shows nothing until `shape`.
    pub fn behind(window: &Window) -> Option<Glass> {
        use objc2::runtime::AnyClass;
        use objc2_foundation::NSRect;
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return None;
        };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        let content = appkit.ns_view.as_ptr().cast::<AnyObject>();
        let color = AnyClass::get(c"NSColor")?;
        let shape_cls = AnyClass::get(c"CAShapeLayer")?;
        // SAFETY: as in `frameless`; view setup on the main thread. Every object made here is
        // retained by `Retained` or by the view hierarchy it joins.
        unsafe {
            let parent: *mut AnyObject = msg_send![content, superview];
            if parent.is_null() {
                return None;
            }
            let frame: NSRect = msg_send![content, frame];
            let view: Retained<AnyObject> = match AnyClass::get(c"NSGlassEffectView") {
                Some(cls) => {
                    let a: Allocated<AnyObject> = msg_send![cls, alloc];
                    let v: Option<Retained<AnyObject>> = msg_send![a, initWithFrame: frame];
                    let v = v?;
                    let tint: *mut AnyObject =
                        msg_send![color, colorWithWhite: 0.0f64, alpha: 0.55f64];
                    let _: () = msg_send![&*v, setTintColor: tint];
                    v
                }
                None => {
                    let cls = AnyClass::get(c"NSVisualEffectView")?;
                    let a: Allocated<AnyObject> = msg_send![cls, alloc];
                    let v: Option<Retained<AnyObject>> = msg_send![a, initWithFrame: frame];
                    let v = v?;
                    // HUD window material, blending with what's behind the window, always on.
                    let _: () = msg_send![&*v, setMaterial: 13isize];
                    let _: () = msg_send![&*v, setBlendingMode: 0isize];
                    let _: () = msg_send![&*v, setState: 1isize];
                    v
                }
            };
            let dark = NSString::from_str("NSAppearanceNameDarkAqua");
            if let Some(cls) = AnyClass::get(c"NSAppearance") {
                let a: *mut AnyObject = msg_send![cls, appearanceNamed: &*dark];
                let _: () = msg_send![&*view, setAppearance: a];
            }
            let _: () = msg_send![&*view, setWantsLayer: true];
            // NSViewWidthSizable | NSViewHeightSizable
            let _: () = msg_send![&*view, setAutoresizingMask: 18usize];
            let mask: Option<Retained<AnyObject>> = msg_send![shape_cls, layer];
            let mask = mask?;
            let layer: *mut AnyObject = msg_send![&*view, layer];
            if layer.is_null() {
                return None;
            }
            let bounds: NSRect = msg_send![layer, bounds];
            let _: () = msg_send![&*mask, setFrame: bounds];
            let _: () = msg_send![layer, setMask: &*mask];
            // NSWindowBelow
            let _: () =
                msg_send![parent, addSubview: &*view, positioned: -1isize, relativeTo: content];
            Some(Glass {
                view,
                mask,
                height: frame.size.height,
            })
        }
    }

    /// Show the glass only inside the closed outline `segs`.
    pub fn shape(&self, segs: &[Seg]) {
        use objc2::runtime::AnyClass;
        use objc2_foundation::NSPoint;
        let (Some(bezier), Some(tx)) = (
            AnyClass::get(c"NSBezierPath"),
            AnyClass::get(c"CATransaction"),
        ) else {
            return;
        };
        let at = |(x, y): (f32, f32)| NSPoint::new(f64::from(x), self.height - f64::from(y));
        // SAFETY: main-thread AppKit and Core Animation calls on objects this struct retains.
        // NSBezierPath's CGPath (macOS 14+) is valid for the path's lifetime, and the mask
        // retains it.
        unsafe {
            let p: Option<Retained<AnyObject>> = msg_send![bezier, bezierPath];
            let Some(p) = p else { return };
            let p = &*p;
            for s in segs {
                match *s {
                    Seg::Move(x, y) => {
                        let _: () = msg_send![p, moveToPoint: at((x, y))];
                    }
                    Seg::Line(x, y) => {
                        let _: () = msg_send![p, lineToPoint: at((x, y))];
                    }
                    Seg::Quad { to, ctrl } => {
                        let _: () = msg_send![p, curveToPoint: at(to), controlPoint: at(ctrl)];
                    }
                }
            }
            let _: () = msg_send![p, closePath];
            let cg: *const CGPath = msg_send![p, CGPath];
            // Follow the island frame by frame, without Core Animation's implicit fade.
            let _: () = msg_send![tx, begin];
            let _: () = msg_send![tx, setDisableActions: true];
            let _: () = msg_send![&*self.mask, setPath: cg];
            let _: () = msg_send![tx, commit];
        }
    }
}

impl Drop for Glass {
    fn drop(&mut self) {
        // SAFETY: main thread; detaching a view we added.
        unsafe {
            let _: () = msg_send![&*self.view, removeFromSuperview];
        }
    }
}

/// What the save panel asks for.
pub struct SaveRequest<'a> {
    pub title: &'a str,
    pub name: &'a str,
    pub dir: Option<&'a Path>,
    /// File extensions offered in the panel's Format menu, first is the default.
    pub extensions: &'a [&'a str],
}

/// Show the system save panel (Save As, Tags, Where, Format). Resolves to the chosen path, or
/// None when cancelled. Must be called on the main thread.
pub fn save_panel(req: SaveRequest<'_>) -> oneshot::Receiver<Option<PathBuf>> {
    let (tx, rx) = oneshot::channel();
    let Some(mtm) = MainThreadMarker::new() else {
        let _ = tx.send(None);
        return rx;
    };
    let panel = NSSavePanel::savePanel(mtm);
    panel.setTitle(Some(&NSString::from_str(req.title)));
    panel.setNameFieldStringValue(&NSString::from_str(req.name));
    panel.setCanCreateDirectories(true);
    if let Some(dir) = req.dir {
        let url =
            NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&dir.to_string_lossy()), true);
        panel.setDirectoryURL(Some(&url));
    }
    let types: Vec<Retained<UTType>> = req
        .extensions
        .iter()
        .filter_map(|e| UTType::typeWithFilenameExtension(&NSString::from_str(e)))
        .collect();
    if !types.is_empty() {
        panel.setAllowedContentTypes(&NSArray::from_retained_slice(&types));
        if types.len() > 1 {
            panel.setShowsContentTypes(true);
        }
    }
    let tx = Cell::new(Some(tx));
    let p2 = panel.clone();
    let done = RcBlock::new(move |resp: NSModalResponse| {
        let path = (resp == NSModalResponseOK)
            .then(|| p2.URL())
            .flatten()
            .and_then(|u| u.path())
            .map(|p| PathBuf::from(p.to_string()));
        if let Some(tx) = tx.take() {
            let _ = tx.send(path);
        }
    });
    panel.beginWithCompletionHandler(&done);
    rx
}

/// Match AppKit chrome (traffic lights, save panel, menus) to the theme. System follows macOS.
pub fn set_app_appearance(pref: crate::settings::ThemePref) {
    use crate::settings::ThemePref;
    use objc2::runtime::AnyClass;
    let name = match pref {
        ThemePref::System => None,
        ThemePref::Light => Some("NSAppearanceNameAqua"),
        ThemePref::Dark => Some("NSAppearanceNameDarkAqua"),
    };
    let (Some(app_cls), Some(appearance_cls)) = (
        AnyClass::get(c"NSApplication"),
        AnyClass::get(c"NSAppearance"),
    ) else {
        return;
    };
    // SAFETY: called on the main thread from the app's poll loop; plain AppKit messages.
    unsafe {
        let app: *mut AnyObject = msg_send![app_cls, sharedApplication];
        if app.is_null() {
            return;
        }
        let appearance: *mut AnyObject = match name {
            Some(n) => {
                let n = NSString::from_str(n);
                msg_send![appearance_cls, appearanceNamed: &*n]
            }
            None => std::ptr::null_mut(),
        };
        let _: () = msg_send![app, setAppearance: appearance];
    }
}
