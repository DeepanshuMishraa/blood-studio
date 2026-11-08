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

    /// Deliver presses as they happen instead of through a polled channel. The returned
    /// stream yields each raw event; map it with `action_for`. Call once, on the main thread.
    pub fn listen() -> futures_channel::mpsc::UnboundedReceiver<GlobalHotKeyEvent> {
        let (tx, rx) = futures_channel::mpsc::unbounded();
        GlobalHotKeyEvent::set_event_handler(Some(move |ev: GlobalHotKeyEvent| {
            let _ = tx.unbounded_send(ev);
        }));
        rx
    }

    /// The action a key press triggers, if it is one of ours.
    pub fn action_for(&self, ev: &GlobalHotKeyEvent) -> Option<Action> {
        if ev.state != HotKeyState::Pressed {
            return None;
        }
        self.registered
            .iter()
            .find(|(hk, _)| hk.id() == ev.id)
            .map(|(_, a)| *a)
    }

    pub fn failure_for(&self, a: Action) -> Option<&str> {
        self.failed
            .iter()
            .find(|(x, _)| *x == a)
            .map(|(_, m)| m.as_str())
    }
}
