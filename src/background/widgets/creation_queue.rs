use std::{
    collections::{VecDeque, hash_map::Entry},
    sync::{Arc, LazyLock, Weak},
};

use crate::utils::{lock_free::SyncHashMap, spawn_named_thread};
use seelen_core::resource::WidgetId;

type Job = Box<dyn FnOnce() + Send>;

// Eager desktop widgets share the startup order chosen by WidgetManager.
// Each lazy popup type gets its own worker, so a stalled preview cannot
// hold up the tray. Workers exit when their queue is empty.
pub(super) static CREATIONS: LazyLock<CreationQueue> = LazyLock::new(CreationQueue::default);

#[derive(Default)]
pub(super) struct CreationQueue {
    pending: Arc<SyncHashMap<Option<WidgetId>, VecDeque<Job>>>,
}

impl CreationQueue {
    pub(super) fn schedule(
        &self,
        popup: Option<WidgetId>,
        generation: &Arc<()>,
        create: impl FnOnce(Weak<()>) + Send + 'static,
    ) {
        let generation = Arc::downgrade(generation);
        let job: Job = Box::new(move || {
            if generation.strong_count() != 0 {
                create(generation);
            }
        });
        let start_worker = self
            .pending
            .with_lock(|queues| match queues.entry(popup.clone()) {
                Entry::Occupied(mut entry) => {
                    entry.get_mut().push_back(job);
                    false
                }
                Entry::Vacant(entry) => {
                    entry.insert(VecDeque::from([job]));
                    true
                }
            });

        if start_worker {
            let pending = self.pending.clone();
            spawn_named_thread("widget-creation", move || {
                loop {
                    let next = pending.with_lock(|queues| {
                        let job = queues.get_mut(&popup)?.pop_front();
                        if job.is_none() {
                            queues.remove(&popup);
                        }
                        job
                    });
                    let Some(job) = next else { break };
                    // The panic hook logs failures. Always drain the remaining jobs.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc::channel, time::Duration};

    #[test]
    fn stalled_creation_does_not_block_scheduling_and_cancelled_pods_are_skipped() {
        let queue = CreationQueue::default();
        let current = Arc::new(());
        let removed = Arc::new(());
        let (started, started_rx) = channel();
        let (release, release_rx) = channel();
        let (finished, finished_rx) = channel();
        let (events, events_rx) = channel();
        queue.schedule(None, &current, move |_| {
            started.send(()).unwrap();
            finished
                .send(release_rx.recv_timeout(Duration::from_secs(5)).is_ok())
                .unwrap();
        });
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let stale_events = events.clone();
        queue.schedule(None, &removed, move |_| stale_events.send("stale").unwrap());
        drop(removed);
        queue.schedule(None, &current, move |_| events.send("current").unwrap());
        let (tray, tray_rx) = channel();
        queue.schedule(Some("@seelen/system-tray".into()), &current, move |_| {
            tray.send(()).unwrap()
        });
        tray_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        release.send(()).unwrap();
        assert!(finished_rx.recv_timeout(Duration::from_secs(5)).unwrap());
        assert_eq!(
            events_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            "current"
        );
    }
}
