//! A counter that goes up whenever something a view shows changes, plus a
//! wake-up for anyone waiting on it. `Arc` + atomics because the hotkey and
//! control threads bump it, and JS `changed()` waits on the background executor.

use std::sync::atomic::{AtomicU64, Ordering};

use event_listener::Event;

#[derive(Default)]
pub struct Revision {
    value: AtomicU64,
    event: Event,
}

impl Revision {
    pub fn get(&self) -> u64 {
        self.value.load(Ordering::Acquire)
    }

    pub fn bump(&self) {
        self.value.fetch_add(1, Ordering::AcqRel);
        self.event.notify(usize::MAX);
    }

    /// Resolves once the revision differs from `seen`, returning the new one.
    pub async fn changed(&self, seen: u64) -> u64 {
        loop {
            let current = self.get();
            if current != seen {
                return current;
            }
            // Register first, then re-check, so a bump in between isn't missed.
            let listener = self.event.listen();
            if self.get() != seen {
                continue;
            }
            listener.await;
        }
    }
}
