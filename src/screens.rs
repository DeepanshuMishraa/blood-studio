//! In-process display, pointer and window queries (AppKit / Quartz Window Services).
//! The capture pickers use these instead of the helper so they open without a process launch.
//! Every coordinate here is global points with the origin at the top left of the primary
//! display, y down: the space CGWindowList and ScreenCaptureKit use.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker, msg_send};
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSRunningApplication, NSScreen,
};
use objc2_foundation::{NSArray, NSDictionary, NSPoint, NSRect, NSSize, NSString};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.1 >= self.y && p.0 < self.x + self.w && p.1 < self.y + self.h
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

/// One connected display.
#[derive(Clone, Debug)]
pub struct Screen {
    /// CGDirectDisplayID: the id GPUI and ScreenCaptureKit use too.
    pub id: u32,
    pub name: String,
    pub frame: Rect,
    pub scale: f32,
    /// Height of the menu bar (or notch strip) along the top edge, in points.
    pub top_inset: f32,
}

impl Screen {
    /// Pixel size of the full display.
    pub fn pixels(&self) -> (u32, u32) {
        (
            (self.frame.w * self.scale).round() as u32,
            (self.frame.h * self.scale).round() as u32,
        )
    }

    /// Every display, primary first. Main thread only; empty elsewhere.
    pub fn all() -> Vec<Screen> {
        let Some(mtm) = MainThreadMarker::new() else {
            return vec![];
        };
        let screens = NSScreen::screens(mtm);
        let Some(primary_h) = screens.firstObject().map(|s| s.frame().size.height) else {
            return vec![];
        };
        let key = NSString::from_str("NSScreenNumber");
        screens
            .iter()
            .filter_map(|s| {
                let number = s.deviceDescription().objectForKey(&key)?;
                // SAFETY: NSScreenNumber is an NSNumber holding the CGDirectDisplayID.
                let id: u32 = unsafe { msg_send![&*number, unsignedIntValue] };
                let f = s.frame();
                let v = s.visibleFrame();
                Some(Screen {
                    id,
                    name: s.localizedName().to_string(),
                    frame: flip(f, primary_h),
                    scale: s.backingScaleFactor() as f32,
                    top_inset: ((f.origin.y + f.size.height) - (v.origin.y + v.size.height))
                        .max(0.0) as f32,
                })
            })
            .collect()
    }

    /// The display under the pointer, else the primary one.
    pub fn under_pointer() -> Option<Screen> {
        let all = Screen::all();
        let p = pointer();
        all.iter()
            .find(|s| s.frame.contains(p))
            .or_else(|| all.first())
            .cloned()
    }
}

/// AppKit rect (bottom-left origin) to global top-left points.
fn flip(r: NSRect, primary_h: f64) -> Rect {
    Rect {
        x: r.origin.x as f32,
        y: (primary_h - (r.origin.y + r.size.height)) as f32,
        w: r.size.width as f32,
        h: r.size.height as f32,
    }
}

/// Pointer position in global top-left points, rounded to whole points so labels that follow
/// it sit on the pixel grid instead of shimmering between subpixel offsets.
pub fn pointer() -> (f32, f32) {
    let p = NSEvent::mouseLocation();
    let primary_h = MainThreadMarker::new()
        .and_then(|mtm| NSScreen::screens(mtm).firstObject())
        .map(|s| s.frame().size.height)
        .unwrap_or(0.0);
    (p.x.round() as f32, (primary_h - p.y).round() as f32)
}

/// A normal app window that can be captured.
#[derive(Clone, Debug)]
pub struct WindowInfo {
    /// CGWindowID, which is also ScreenCaptureKit's SCWindow.windowID.
    pub id: u32,
    pub pid: i32,
    pub app: String,
    pub frame: Rect,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *mut AnyObject;
}

const ON_SCREEN_ONLY: u32 = 1 << 0;
const EXCLUDE_DESKTOP: u32 = 1 << 4;

/// On-screen app windows, front to back, excluding Cue's own and tiny or invisible ones.
pub fn windows() -> Vec<WindowInfo> {
    // SAFETY: returns a +1 CFArrayRef of CFDictionaryRefs (or null); CFArray and NSArray are
    // toll-free bridged, and `Retained::from_raw` takes over that +1 reference.
    let list: Option<Retained<NSArray<NSDictionary<NSString, AnyObject>>>> = unsafe {
        Retained::from_raw(CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0).cast())
    };
    let Some(list) = list else { return vec![] };
    let me = std::process::id() as i32;
    let get =
        |d: &NSDictionary<NSString, AnyObject>, k: &str| d.objectForKey(&NSString::from_str(k));
    // SAFETY (all `msg_send!`s below): the window dictionary values for these keys are
    // NSNumbers, and the bounds dictionary holds NSNumbers under X, Y, Width and Height.
    let num = |o: &AnyObject| -> f64 { unsafe { msg_send![o, doubleValue] } };
    list.iter()
        .filter_map(|d| {
            let layer = num(&*get(&d, "kCGWindowLayer")?);
            let pid = num(&*get(&d, "kCGWindowOwnerPID")?) as i32;
            let alpha = get(&d, "kCGWindowAlpha").map(|a| num(&a)).unwrap_or(1.0);
            if layer != 0.0 || pid == me || alpha <= 0.0 {
                return None;
            }
            let b = get(&d, "kCGWindowBounds")?;
            let field = |k: &str| -> Option<f32> {
                let v: *mut AnyObject =
                    unsafe { msg_send![&*b, objectForKey: &*NSString::from_str(k)] };
                // SAFETY: non-null values are NSNumbers (see above).
                (!v.is_null()).then(|| unsafe { num(&*v) } as f32)
            };
            let frame = Rect {
                x: field("X")?,
                y: field("Y")?,
                w: field("Width")?,
                h: field("Height")?,
            };
            if frame.w < 80.0 || frame.h < 60.0 {
                return None;
            }
            let app = get(&d, "kCGWindowOwnerName")
                .and_then(|o| o.downcast::<NSString>().ok())
                .map(|s| s.to_string())
                .unwrap_or_default();
            Some(WindowInfo {
                id: num(&*get(&d, "kCGWindowNumber")?) as u32,
                pid,
                app,
                frame,
            })
        })
        .collect()
}

/// Front-most window containing `p`.
pub fn window_at(list: &[WindowInfo], p: (f32, f32)) -> Option<&WindowInfo> {
    list.iter().find(|w| w.frame.contains(p))
}

/// Bring the app that owns `window_id` to the front, so Cue's own windows do not cover a window
/// about to be recorded. Does nothing when the window is gone. Main thread only.
pub fn raise_owner(window_id: u32) {
    let Some(pid) = windows()
        .into_iter()
        .find(|w| w.id == window_id)
        .map(|w| w.pid)
    else {
        return;
    };
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
        #[allow(deprecated)]
        app.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
    }
}

/// The app's icon as a `side`×`side`-point PNG at 2x. Main thread only.
pub fn app_icon_png(pid: i32, side: f64) -> Option<Vec<u8>> {
    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
    let icon = app.icon()?;
    let mut rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(side * 2.0, side * 2.0));
    // SAFETY: `rect` is a valid pointer for the call; no context or hints are passed.
    let cg = unsafe { icon.CGImageForProposedRect_context_hints(&mut rect, None, None) }?;
    let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &cg);
    // SAFETY: an empty properties dictionary is valid for PNG encoding.
    let data = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    Some(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_contains_is_half_open() {
        let r = Rect {
            x: 10.0,
            y: 20.0,
            w: 100.0,
            h: 50.0,
        };
        assert!(r.contains((10.0, 20.0)));
        assert!(r.contains((109.9, 69.9)));
        assert!(!r.contains((110.0, 30.0)));
        assert!(!r.contains((50.0, 70.0)));
    }

    #[test]
    fn window_at_picks_the_front_most_match() {
        let w = |id, x| WindowInfo {
            id,
            pid: 1,
            app: String::new(),
            frame: Rect {
                x,
                y: 0.0,
                w: 100.0,
                h: 100.0,
            },
        };
        let list = [w(1, 0.0), w(2, 50.0)];
        assert_eq!(window_at(&list, (60.0, 10.0)).map(|w| w.id), Some(1));
        assert_eq!(window_at(&list, (120.0, 10.0)).map(|w| w.id), Some(2));
        assert!(window_at(&list, (200.0, 10.0)).is_none());
    }
}
