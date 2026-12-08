use std::{
    collections::HashMap,
    hash::Hash,
    sync::mpsc,
    time::{Duration, Instant},
};

/// Debounces calls per key: the callback runs once for a key after `delay` has passed
/// without a new call for that same key. Each key has its own timer.
///
/// The timers live in a background thread that ends when this struct is dropped
/// (pending keys are discarded).
pub struct KeyedDebounce<K> {
    sender: mpsc::Sender<K>,
}

impl<K> KeyedDebounce<K>
where
    K: Eq + Hash + Clone + Send + 'static,
{
    pub fn new(delay: Duration, callback: impl Fn(K) + Send + 'static) -> Self {
        let (sender, receiver) = mpsc::channel::<K>();
        std::thread::spawn(move || {
            let mut pending: HashMap<K, Instant> = HashMap::new();
            loop {
                let result = match pending.values().min() {
                    None => receiver
                        .recv()
                        .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
                    Some(oldest) => receiver.recv_timeout(delay.saturating_sub(oldest.elapsed())),
                };

                match result {
                    Ok(key) => {
                        pending.insert(key, Instant::now());
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let fired: Vec<K> = pending
                            .iter()
                            .filter(|(_, last_call)| last_call.elapsed() >= delay)
                            .map(|(key, _)| key.clone())
                            .collect();
                        for key in fired {
                            pending.remove(&key);
                            callback(key);
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Self { sender }
    }

    /// Starts or restarts the timer of the key.
    pub fn call(&self, key: K) {
        let _ = self.sender.send(key);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::utils::lock_free::TracedMutex;

    #[test]
    fn fires_once_per_key_after_its_last_call() {
        let fired = Arc::new(TracedMutex::new(Vec::new()));
        let sink = fired.clone();
        let debounce = KeyedDebounce::new(Duration::from_millis(300), move |key: &'static str| {
            sink.lock().push(key);
        });

        debounce.call("a");
        debounce.call("b");
        std::thread::sleep(Duration::from_millis(200));
        // restarts only the timer of "a"
        debounce.call("a");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(*fired.lock(), ["b"]);

        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(*fired.lock(), ["b", "a"]);
    }
}
