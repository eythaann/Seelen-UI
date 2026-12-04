//! Tracks system tray icons that blink to request attention (e.g. WeChat, WeCom
//! alternating `hIcon` between a real icon and `0`, or rapidly toggling two icon handles).

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::utils::spawn_named_thread;

use super::TrayState;

/// Silence after which a blinking tray icon is considered no longer blinking.
const BLINK_END_GRACE: Duration = Duration::from_millis(1800);
/// Maximum gap between two handle swaps to treat them as part of an active blink cycle.
const TOGGLE_MAX_GAP: Duration = Duration::from_millis(1200);

pub(super) enum BlinkMsg {
    Cleared(String),
    Handle(String, isize),
    Stop(String),
}

/// Pure state machine tracking tray icon blinking over time.
#[derive(Default)]
struct TrayBlinkTracker {
    entries: HashMap<String, BlinkEntry>,
}

impl TrayBlinkTracker {
    fn on_cleared(&mut self, id: String, now: Instant) -> Option<(String, bool)> {
        let entry = self.entries.entry(id.clone()).or_insert(BlinkEntry {
            blinking: false,
            last_activity: now,
            prev_handle: None,
            last_handle: None,
            last_handle_change: None,
        });
        entry.last_activity = now;
        entry.prev_handle = entry.last_handle;
        entry.last_handle = None;
        entry.last_handle_change = Some(now);
        if !entry.blinking {
            entry.blinking = true;
            Some((id, true))
        } else {
            None
        }
    }

    fn on_handle(&mut self, id: String, handle: isize, now: Instant) -> Option<(String, bool)> {
        let Some(entry) = self.entries.get_mut(&id) else {
            self.entries.insert(
                id,
                BlinkEntry {
                    blinking: false,
                    last_activity: now,
                    prev_handle: None,
                    last_handle: Some(handle),
                    last_handle_change: None,
                },
            );
            return None;
        };

        if entry.last_handle == Some(handle) {
            return None;
        }

        let returning_from_clear = entry.last_handle.is_none();
        let within_gap = entry
            .last_handle_change
            .is_some_and(|prev| now.saturating_duration_since(prev) <= TOGGLE_MAX_GAP);
        let is_alternation = within_gap && entry.prev_handle == Some(handle);

        entry.prev_handle = entry.last_handle;
        entry.last_handle = Some(handle);
        entry.last_handle_change = Some(now);

        if entry.blinking {
            if (returning_from_clear && within_gap) || is_alternation {
                entry.last_activity = now;
            }
            return None;
        }

        if is_alternation {
            entry.blinking = true;
            entry.last_activity = now;
            return Some((id, true));
        }

        None
    }

    fn on_stop(&mut self, id: &str) -> Option<(String, bool)> {
        self.entries
            .remove(id)
            .filter(|entry| entry.blinking)
            .map(|_| (id.to_string(), false))
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.entries
            .values()
            .filter(|entry| entry.blinking)
            .map(BlinkEntry::ends_at)
            .min()
    }

    fn on_timeout(&mut self, now: Instant) -> Vec<(String, bool)> {
        let mut stopped = Vec::new();
        self.entries.retain(|id, entry| {
            if entry.blinking && entry.ends_at() <= now {
                stopped.push((id.clone(), false));
                false
            } else {
                true
            }
        });
        stopped
    }
}

struct BlinkEntry {
    blinking: bool,
    last_activity: Instant,
    prev_handle: Option<isize>,
    last_handle: Option<isize>,
    last_handle_change: Option<Instant>,
}

impl BlinkEntry {
    fn ends_at(&self) -> Instant {
        self.last_activity + BLINK_END_GRACE
    }
}

/// Spawns the background deadline thread that updates `is_blinking` on tray icons.
pub(super) fn spawn_blink_tracking(state: Arc<TrayState>) -> crossbeam_channel::Sender<BlinkMsg> {
    let (tx, rx) = crossbeam_channel::unbounded::<BlinkMsg>();

    spawn_named_thread("TrayBlinkTracker", move || {
        let mut tracker = TrayBlinkTracker::default();
        loop {
            let received = match tracker.next_deadline() {
                Some(deadline) => rx.recv_deadline(deadline),
                None => rx.recv().map_err(Into::into),
            };

            let now = Instant::now();
            match received {
                Ok(BlinkMsg::Cleared(id)) => {
                    if let Some((session_id, blinking)) = tracker.on_cleared(id, now) {
                        state.set_icon_blinking(&session_id, blinking);
                    }
                }
                Ok(BlinkMsg::Handle(id, handle)) => {
                    if let Some((session_id, blinking)) = tracker.on_handle(id, handle, now) {
                        state.set_icon_blinking(&session_id, blinking);
                    }
                }
                Ok(BlinkMsg::Stop(id)) => {
                    if let Some((session_id, blinking)) = tracker.on_stop(&id) {
                        state.set_icon_blinking(&session_id, blinking);
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    for (session_id, blinking) in tracker.on_timeout(now) {
                        state.set_icon_blinking(&session_id, blinking);
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
        }
    });

    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> String {
        "1234_1".to_string()
    }

    #[test]
    fn cleared_starts_and_times_out() {
        let mut tracker = TrayBlinkTracker::default();
        let t0 = Instant::now();

        assert_eq!(tracker.on_cleared(id(), t0), Some((id(), true)));
        assert_eq!(
            tracker.on_cleared(id(), t0 + Duration::from_millis(500)),
            None
        );
        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_millis(2000)),
            Vec::<(String, bool)>::new()
        );
        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_millis(500) + BLINK_END_GRACE),
            vec![(id(), false)]
        );
        assert_eq!(tracker.next_deadline(), None);
    }

    #[test]
    fn alternating_cleared_and_handle_stays_blinking() {
        let mut tracker = TrayBlinkTracker::default();
        let t0 = Instant::now();

        assert_eq!(tracker.on_handle(id(), 100, t0), None);
        assert_eq!(
            tracker.on_cleared(id(), t0 + Duration::from_millis(500)),
            Some((id(), true))
        );
        assert_eq!(
            tracker.on_handle(id(), 100, t0 + Duration::from_millis(1000)),
            None
        );
        // Handle returning after a clear extends the deadline without resetting it.
        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_millis(2400)),
            Vec::<(String, bool)>::new()
        );
        // Repeated identical handle does not keep extending once stable.
        assert_eq!(
            tracker.on_handle(id(), 100, t0 + Duration::from_millis(2500)),
            None
        );
        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_millis(1000) + BLINK_END_GRACE),
            vec![(id(), false)]
        );
    }

    #[test]
    fn two_handle_alternation_triggers_blinking() {
        let mut tracker = TrayBlinkTracker::default();
        let t0 = Instant::now();

        assert_eq!(tracker.on_handle(id(), 10, t0), None);
        assert_eq!(
            tracker.on_handle(id(), 20, t0 + Duration::from_millis(500)),
            None
        );
        assert_eq!(
            tracker.on_handle(id(), 10, t0 + Duration::from_millis(1000)),
            Some((id(), true))
        );
    }

    #[test]
    fn single_handle_change_does_not_blink() {
        let mut tracker = TrayBlinkTracker::default();
        let t0 = Instant::now();

        assert_eq!(tracker.on_handle(id(), 10, t0), None);
        assert_eq!(
            tracker.on_handle(id(), 20, t0 + Duration::from_millis(500)),
            None
        );
        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_millis(5000)),
            Vec::<(String, bool)>::new()
        );
    }

    #[test]
    fn slow_handle_changes_do_not_blink() {
        let mut tracker = TrayBlinkTracker::default();
        let t0 = Instant::now();

        assert_eq!(tracker.on_handle(id(), 10, t0), None);
        assert_eq!(
            tracker.on_handle(id(), 20, t0 + Duration::from_millis(500)),
            None
        );
        assert_eq!(
            tracker.on_handle(id(), 10, t0 + Duration::from_millis(2000)),
            None
        );
    }

    #[test]
    fn distinct_handle_updates_do_not_blink_or_extend() {
        let mut tracker = TrayBlinkTracker::default();
        let t0 = Instant::now();

        // Three+ distinct handles at 500ms intervals (routine status icon refreshes) must not blink.
        assert_eq!(tracker.on_handle(id(), 10, t0), None);
        assert_eq!(
            tracker.on_handle(id(), 20, t0 + Duration::from_millis(500)),
            None
        );
        assert_eq!(
            tracker.on_handle(id(), 30, t0 + Duration::from_millis(1000)),
            None
        );
        assert_eq!(
            tracker.on_handle(id(), 40, t0 + Duration::from_millis(1500)),
            None
        );
        assert_eq!(tracker.next_deadline(), None);

        // Once blinking via a real alternation (40 -> 50 -> 40), subsequent distinct handles
        // must not keep extending the blink deadline indefinitely.
        assert_eq!(
            tracker.on_handle(id(), 50, t0 + Duration::from_millis(2000)),
            None
        );
        assert_eq!(
            tracker.on_handle(id(), 40, t0 + Duration::from_millis(2500)),
            Some((id(), true))
        );
        assert_eq!(
            tracker.on_handle(id(), 60, t0 + Duration::from_millis(3000)),
            None
        );
        assert_eq!(
            tracker.on_handle(id(), 70, t0 + Duration::from_millis(3500)),
            None
        );
        assert_eq!(
            tracker.on_timeout(t0 + Duration::from_millis(2500) + BLINK_END_GRACE),
            vec![(id(), false)]
        );
    }

    #[test]
    fn stop_clears_blinking() {
        let mut tracker = TrayBlinkTracker::default();
        let t0 = Instant::now();

        assert_eq!(tracker.on_cleared(id(), t0), Some((id(), true)));
        assert_eq!(tracker.on_stop(&id()), Some((id(), false)));
        assert_eq!(tracker.on_stop(&id()), None);
        assert_eq!(tracker.next_deadline(), None);
    }
}
