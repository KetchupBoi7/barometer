//! Readings that can take a while run on threads of their own, so that they
//! never hold up the others.

use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

/// An answer that is this much older than it should be doesn't count.
const PATIENCE: Duration = Duration::from_secs(45);

pub struct Job<T> {
    ask: SyncSender<()>,
    last: Arc<Mutex<Option<(T, Instant)>>>,
    next: Option<Instant>,
}

impl<T: Clone + Send + 'static> Job<T> {
    /// The thread ends when the job is dropped, after what it is just doing.
    pub fn new(mut work: impl FnMut() -> T + Send + 'static) -> Self {
        let (ask, asked) = sync_channel::<()>(1);
        let last = Arc::new(Mutex::new(None));
        let shared = last.clone();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            while asked.recv().is_ok() {
                let result = work();
                let mut last = shared.lock().unwrap_or_else(PoisonError::into_inner);
                *last = Some((result, Instant::now()));
            }
        });
        Self {
            ask,
            last,
            next: None,
        }
    }

    pub fn has_answered(&self) -> bool {
        let last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        last.is_some()
    }

    /// The last answer, if there is a recent one. Asks again when it is time.
    pub fn get(&mut self, every: Duration, now: Instant) -> Option<T> {
        if self.next.is_none_or(|next| now >= next) {
            self.next = Some(now + every);
            // Full means that it is still busy with the last request.
            let _ = self.ask.try_send(());
        }
        let last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let (answer, time) = last.as_ref()?;
        let age = now.saturating_duration_since(*time);
        (age <= every + PATIENCE).then(|| answer.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_later_and_only_when_asked() {
        let mut count = 0;
        let mut job = Job::new(move || {
            count += 1;
            count
        });
        let start = Instant::now();
        let every = Duration::from_secs(10);
        assert_eq!(job.get(every, start), None);
        let mut wait = || {
            while job.get(every, start).is_none() {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        wait();
        assert_eq!(job.get(every, start + Duration::from_secs(9)), Some(1));
        // Too old, even though it is all there is.
        assert_eq!(job.get(every, start + Duration::from_secs(99)), None);
    }
}
