//! AppKit details GPUI doesn't expose: frameless floating windows and the system save panel.

use block2::RcBlock;
use futures_channel::oneshot;
use gpui_kit::Window;
use objc2::rc::Retained;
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
        // screen captures. Recordings also exclude Rec's app as a whole; this is the backstop.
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
