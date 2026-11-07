//! Trackpad haptics (Force Touch trackpads; silently does nothing elsewhere).

use objc2_app_kit::{
    NSHapticFeedbackManager, NSHapticFeedbackPattern, NSHapticFeedbackPerformanceTime,
    NSHapticFeedbackPerformer,
};
use std::cell::Cell;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Haptic {
    /// Buttons, toggles, menu picks.
    Tap,
    /// A slider moving one step, a value snapping into place.
    Tick,
    /// Reaching a hard edge: slider ends, drag limits.
    Edge,
}

thread_local! {
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Ticks closer than this merge into one, so fast drags feel like a ratchet, not a buzz.
const MIN_GAP: Duration = Duration::from_millis(18);

pub fn play(h: Haptic) {
    let now = Instant::now();
    let too_soon = LAST.with(|l| l.get().is_some_and(|t| now - t < MIN_GAP));
    if too_soon && h == Haptic::Tick {
        return;
    }
    LAST.with(|l| l.set(Some(now)));
    let pattern = match h {
        Haptic::Tap => NSHapticFeedbackPattern::Generic,
        Haptic::Tick => NSHapticFeedbackPattern::Alignment,
        Haptic::Edge => NSHapticFeedbackPattern::LevelChange,
    };
    NSHapticFeedbackManager::defaultPerformer()
        .performFeedbackPattern_performanceTime(pattern, NSHapticFeedbackPerformanceTime::Now);
}

pub fn tap() {
    play(Haptic::Tap)
}
