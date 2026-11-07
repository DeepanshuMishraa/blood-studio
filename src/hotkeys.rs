//! System-wide shortcuts (Carbon hot keys via the global-hotkey crate), driven by user settings.

use crate::settings::{GlobalAction, Settings};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::str::FromStr;

pub type Action = GlobalAction;

pub struct Hotkeys {
    manager: GlobalHotKeyManager,
    registered: Vec<(HotKey, Action)>,
    /// Shortcuts that could not be registered (taken by another app or invalid), with the reason.
    pub failed: Vec<(Action, String)>,
}

impl gpui_kit::Global for Hotkeys {}

impl Hotkeys {
    /// Must be called on the main thread.
    pub fn register(settings: &Settings) -> Result<Hotkeys, String> {
        let manager = GlobalHotKeyManager::new()
            .map_err(|e| format!("Global shortcuts are unavailable: {e}"))?;
        let mut h = Hotkeys {
            manager,
            registered: vec![],
            failed: vec![],
        };
        h.apply(settings);
        Ok(h)
    }

    /// Replace every registration with the shortcuts in `settings`.
    pub fn apply(&mut self, settings: &Settings) {
        for (hk, _) in self.registered.drain(..) {
            let _ = self.manager.unregister(hk);
        }
        self.failed.clear();
        for (action, sc) in &settings.global {
            let Some(sc) = sc else { continue };
            let hk = match HotKey::from_str(&sc.hotkey_string()) {
                Ok(hk) => hk,
                Err(e) => {
                    self.failed.push((
                        *action,
                        format!("{} is not a valid shortcut ({e})", sc.display()),
                    ));
                    continue;
                }
            };
            match self.manager.register(hk) {
                Ok(()) => self.registered.push((hk, *action)),
                Err(_) => self.failed.push((
                    *action,
                    format!("{} is already used by another app", sc.display()),
                )),
            }
        }
    }

    /// Next pressed action, if any.
    pub fn poll(&self) -> Option<Action> {
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state == HotKeyState::Pressed {
                if let Some((_, a)) = self.registered.iter().find(|(hk, _)| hk.id() == ev.id) {
                    return Some(*a);
                }
            }
        }
        None
    }

    pub fn failure_for(&self, a: Action) -> Option<&str> {
        self.failed
            .iter()
            .find(|(x, _)| *x == a)
            .map(|(_, m)| m.as_str())
    }
}
