use std::collections::VecDeque;

/// One sender per widget instance. Keep the latest trigger during startup and
/// preserve every trigger once the listener is ready.
pub(super) struct TriggerQueue<T> {
    waiting: Option<T>,
    ready: VecDeque<T>,
    sending: bool,
}

impl<T> TriggerQueue<T> {
    pub(super) fn new() -> Self {
        Self {
            waiting: None,
            ready: VecDeque::new(),
            sending: false,
        }
    }

    pub(super) fn submit(&mut self, ready: bool, incoming: Option<T>) -> Option<T> {
        if !ready {
            if incoming.is_some() {
                self.waiting = incoming;
            }
            return None;
        }
        self.ready.extend(self.waiting.take());
        self.ready.extend(incoming);
        if self.sending { None } else { self.next() }
    }

    pub(super) fn next(&mut self) -> Option<T> {
        let next = self.ready.pop_front();
        self.sending = next.is_some();
        next
    }

    pub(super) fn is_idle(&self) -> bool {
        !self.sending && self.waiting.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_hover_overtaking_the_ready_notification_still_displays_last() {
        let mut queue = TriggerQueue::new();
        assert_eq!(queue.submit(false, Some("first")), None);
        assert_eq!(queue.submit(false, Some("older")), None);
        assert_eq!(queue.submit(true, Some("newer")), Some("older"));
        assert_eq!(queue.submit(true, None), None);
        assert_eq!(queue.next(), Some("newer"));
        assert_eq!(queue.next(), None);
        assert!(queue.is_idle());
    }

    #[test]
    fn hovers_arriving_during_delivery_wait_for_the_active_sender() {
        let mut queue = TriggerQueue::new();
        queue.submit(false, Some(1));
        assert_eq!(queue.submit(true, None), Some(1));
        assert_eq!(queue.submit(true, Some(2)), None);
        assert_eq!(queue.submit(true, Some(3)), None);
        assert_eq!(queue.next(), Some(2));
        assert_eq!(queue.next(), Some(3));
        assert_eq!(queue.submit(false, Some(4)), None);
        assert_eq!(queue.next(), None);
        assert!(!queue.is_idle());
        assert_eq!(queue.submit(true, None), Some(4));
        assert_eq!(queue.next(), None);
        assert!(queue.is_idle());
    }
}
