use std::sync::atomic::{AtomicU64, Ordering};

/// Even generations are awake. A resume advances the generation even if the
/// monitoring thread slept through the entire suspend/resume sequence.
#[derive(Default)]
pub(super) struct PowerState(AtomicU64);

impl PowerState {
    pub(super) fn suspend(&self) {
        self.0.fetch_or(1, Ordering::SeqCst);
    }

    pub(super) fn resume(&self) {
        self.0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                Some((n | 1).wrapping_add(1))
            })
            .expect("resume always supplies a new generation");
    }

    pub(super) fn awake_generation(&self) -> Option<u64> {
        let n = self.0.load(Ordering::SeqCst);
        (n % 2 == 0).then_some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspend_invalidates_an_in_flight_health_check() {
        let power = PowerState::default();
        let initial = power.awake_generation().unwrap();
        power.suspend();
        assert_eq!(power.awake_generation(), None);
        power.resume();
        assert_ne!(power.awake_generation(), Some(initial));
    }

    #[test]
    fn a_complete_sleep_cycle_between_polls_advances_the_generation() {
        let power = PowerState::default();
        let before_probe = power.awake_generation().unwrap();
        power.suspend();
        power.resume();
        let after_probe = power.awake_generation().unwrap();
        assert_ne!(before_probe, after_probe);
        assert_eq!(power.awake_generation(), Some(after_probe));
    }
}
