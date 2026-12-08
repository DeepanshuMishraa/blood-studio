//! Menu bar (status item) menu. AppKit calls `pick:` on the main thread; the chosen action is
//! queued and drained by the app's poll loop, the same way global hotkeys are.

use crate::settings::{GlobalAction, Settings, Shortcut};
use crate::ui::capture_bar::CaptureMode;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSEventModifierFlags, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength,
};
use objc2_foundation::NSString;
use std::cell::RefCell;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    OpenLibrary,
    /// Open the capture bar in this mode.
    Bar(CaptureMode),
    Global(GlobalAction),
    About,
    Settings,
    Quit,
}

enum Entry {
    Item(&'static str, MenuAction),
    Sep,
}

const ENTRIES: &[Entry] = {
    use Entry::*;
    use GlobalAction as G;
    use MenuAction as M;
    &[
        Item("Open Library", M::OpenLibrary),
        Sep,
        Item("New Capture", M::Global(G::ShowBar)),
        Sep,
        Item("Capture Screenshot", M::Bar(CaptureMode::Screenshot)),
        Item("Capture Recording", M::Bar(CaptureMode::Video)),
        Item("Capture Web Page", M::Bar(CaptureMode::Web)),
        Item("Capture iPhone", M::Bar(CaptureMode::Phone)),
        Sep,
        Item("Capture Area", M::Global(G::ScreenshotArea)),
        Item("Capture Text", M::Global(G::CaptureText)),
        Item("Capture Display", M::Global(G::ScreenshotDisplay)),
        Item("Capture Window", M::Global(G::ScreenshotWindow)),
        Sep,
        Item("Record Area", M::Global(G::RecordArea)),
        Item("Record Display", M::Global(G::RecordDisplay)),
        Item("Stop Recording", M::Global(G::StopRecording)),
        Sep,
        Item("About Cue…", M::About),
        Item("Settings…", M::Settings),
        Sep,
        Item("Quit Cue", M::Quit),
    ]
};

/// Actions picked since the last poll (tags index into `ENTRIES`).
static PICKED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

define_class!(
    // SAFETY: NSObject has no subclassing requirements and MenuTarget has no Drop impl.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RecMenuTarget"]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(pick:))]
        fn pick(&self, sender: &NSMenuItem) {
            if let Ok(mut q) = PICKED.lock() {
                q.push(sender.tag());
            }
        }
    }
);

impl MenuTarget {
    fn new(mtm: MainThreadMarker) -> Retained<MenuTarget> {
        let this = MenuTarget::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// What the menu shows; the menu is rebuilt only when this changes.
#[derive(Clone, PartialEq)]
struct Shown {
    recording: bool,
    shortcuts: Vec<Option<Shortcut>>,
}

struct MenuBar {
    item: Retained<NSStatusItem>,
    target: Retained<MenuTarget>,
    shown: Option<Shown>,
}

thread_local! {
    static BAR: RefCell<Option<MenuBar>> = const { RefCell::new(None) };
}

/// Install the status item. Must run on the main thread; does nothing elsewhere.
pub fn install() {
    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("Menu bar item not installed: install() was called off the main thread.");
        return;
    };
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = item.button(mtm) {
        let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("record.circle"),
            Some(&NSString::from_str("Cue")),
        );
        match img {
            Some(img) => {
                img.setTemplate(true);
                button.setImage(Some(&img));
            }
            None => button.setTitle(&NSString::from_str("Cue")),
        }
    }
    BAR.with(|b| {
        *b.borrow_mut() = Some(MenuBar {
            item,
            target: MenuTarget::new(mtm),
            shown: None,
        })
    });
}

/// Rebuild the menu if the recording state or shortcuts changed, then return picked actions.
pub fn poll(settings: &Settings, recording: bool) -> Vec<MenuAction> {
    let shown = Shown {
        recording,
        shortcuts: ENTRIES
            .iter()
            .map(|e| match e {
                Entry::Item(_, MenuAction::Global(g)) => settings.global.get(g).cloned().flatten(),
                _ => None,
            })
            .collect(),
    };
    BAR.with(|b| {
        if let Some(bar) = b.borrow_mut().as_mut() {
            if bar.shown.as_ref() != Some(&shown) {
                rebuild(bar, &shown);
                bar.shown = Some(shown);
            }
        }
    });
    let tags = PICKED
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();
    tags.into_iter()
        .filter_map(|t| match ENTRIES.get(usize::try_from(t).ok()?) {
            Some(Entry::Item(_, a)) => Some(*a),
            _ => None,
        })
        .collect()
}

fn rebuild(bar: &MenuBar, shown: &Shown) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    for (i, (entry, sc)) in ENTRIES.iter().zip(&shown.shortcuts).enumerate() {
        let (label, action) = match entry {
            Entry::Sep => {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
                continue;
            }
            Entry::Item(l, a) => (*l, *a),
        };
        let (key, mask) = match (action, sc) {
            (MenuAction::Settings, _) => (",".to_string(), NSEventModifierFlags::Command),
            (MenuAction::Quit, _) => ("q".to_string(), NSEventModifierFlags::Command),
            (_, Some(sc)) => key_equivalent(sc),
            _ => (String::new(), NSEventModifierFlags::empty()),
        };
        // SAFETY: `pick:` is defined on MenuTarget with a matching signature.
        let mi = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(label),
                Some(sel!(pick:)),
                &NSString::from_str(&key),
            )
        };
        mi.setKeyEquivalentModifierMask(mask);
        mi.setTag(i as isize);
        // SAFETY: the target is kept alive in BAR for the life of the process.
        unsafe { mi.setTarget(Some(as_any(&bar.target))) };
        let enabled = match action {
            MenuAction::Global(GlobalAction::StopRecording) => shown.recording,
            _ => true,
        };
        mi.setEnabled(enabled);
        menu.addItem(&mi);
    }
    bar.item.setMenu(Some(&menu));
}

fn as_any(t: &MenuTarget) -> &AnyObject {
    t.as_ref()
}

/// Menu key equivalent for a global shortcut. Keys AppKit can't show as one character are left off.
fn key_equivalent(sc: &Shortcut) -> (String, NSEventModifierFlags) {
    let key = match sc.key.as_str() {
        "Space" => " ".to_string(),
        k if k.chars().count() == 1 => k.to_lowercase(),
        _ => return (String::new(), NSEventModifierFlags::empty()),
    };
    let mut mask = NSEventModifierFlags::empty();
    for (on, flag) in [
        (sc.mods.ctrl, NSEventModifierFlags::Control),
        (sc.mods.alt, NSEventModifierFlags::Option),
        (sc.mods.shift, NSEventModifierFlags::Shift),
        (sc.mods.cmd, NSEventModifierFlags::Command),
    ] {
        if on {
            mask |= flag;
        }
    }
    (key, mask)
}

/// Show the standard About panel and bring the app forward.
pub fn show_about() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    app.orderFrontStandardAboutPanel(None);
}

/// Show or hide the Dock icon. Hiding it keeps Cue frontmost so the open window stays put.
pub fn set_dock_icon(visible: bool) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
    let policy = if visible {
        objc2_app_kit::NSApplicationActivationPolicy::Regular
    } else {
        objc2_app_kit::NSApplicationActivationPolicy::Accessory
    };
    if app.activationPolicy() == policy {
        return;
    }
    app.setActivationPolicy(policy);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
}
