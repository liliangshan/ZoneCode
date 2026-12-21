//! A probe follows just one native stop, including its independent input worker.
use super::*;
use std::sync::{
    atomic::{AtomicUsize, Ordering::SeqCst},
    mpsc,
};

tokio::task_local! {
    pub(crate) static ACTIVE: Arc<Probe>;
}

#[test]
fn z61_between_samples_preemption_only_shortens_the_account_window() {
    use std::{cell::Cell, time::Duration};
    let start = Instant::now();
    let ms = Duration::from_millis;
    let at = |n| start + ms(n);
    let sample = |delay, request, registration| {
        let elapsed = Cell::new(0);
        let deadline = authorization_deadline_with(
            at(request),
            at(registration),
            10_500,
            || {
                let now = at(elapsed.get());
                elapsed.set(delay);
                now
            },
            || UNIX_EPOCH + ms(10_000 + elapsed.get()),
        );
        assert_eq!(elapsed.get(), delay);
        deadline
    };
    for delay in [0, 1, 17, 499] {
        let frozen = sample(delay, 900, 800).unwrap();
        assert_eq!(frozen, at(500 - delay));
        assert!(frozen <= at(500));
        assert_eq!(sample(delay, 90, 100), Some(at(90).min(frozen)));
        assert_eq!(sample(delay, 100, 90), Some(at(90).min(frozen)));
    }
    assert_eq!(sample(500, 800, 900), None);
    assert_eq!(sample(501, 800, 900), None);
    assert_eq!(sample(0, 0, 900), None);
    assert_eq!(sample(0, 900, 0), None);
}

#[derive(Default)]
pub(crate) struct Probe {
    pub admission_busy: bool,
    pub attempts: AtomicUsize,
    pub registry_denials: AtomicUsize,
    pub session_denials: AtomicUsize,
    pub skipped: AtomicUsize,
    pub terminal: AtomicUsize,
    pub final_registry: std::sync::OnceLock<mpsc::Sender<()>>,
    pub final_busy: AtomicUsize,
}

impl Probe {
    pub(super) fn attempt(&self) {
        self.attempts.fetch_add(1, SeqCst);
    }
    pub(super) fn registry_busy(&self) {
        self.registry_denials.fetch_add(1, SeqCst);
    }
}

pub(in crate::runtime) fn lagged(count: u64) {
    let _ = ACTIVE.try_with(|p| p.skipped.fetch_add(count as usize, SeqCst));
}

pub(in crate::runtime) fn terminal() {
    let _ = ACTIVE.try_with(|p| p.terminal.fetch_add(1, SeqCst));
}

impl Runtimes {
    // Acquire on a separate thread before taking any slot. The caller drops the
    // sender to release it; the time bound is only a fail-safe for a broken test.
    pub(crate) fn hold_registry(&self) -> mpsc::Sender<()> {
        let registry = self.registry.clone();
        let (release, wait) = mpsc::channel();
        let (entered, ready) = mpsc::channel();
        std::thread::spawn(move || {
            let _guard = registry.lock().unwrap();
            entered.send(()).unwrap();
            let _ = wait.recv_timeout(std::time::Duration::from_secs(3));
        });
        ready
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        release
    }

    // Demonstrate contention before with_queue takes the ordinary forward lock,
    // not while holding a slot. Only signal the holder after try_lock observed it.
    pub(super) fn final_registry(&self) {
        let _ = ACTIVE.try_with(|p| {
            if let Some(release) = p.final_registry.get() {
                assert!(matches!(
                    self.registry.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                ));
                p.final_busy.fetch_add(1, SeqCst);
                release.send(()).unwrap();
            }
        });
    }

    pub(in crate::runtime) fn contend_at_admission(&self) -> Option<mpsc::Sender<()>> {
        ACTIVE
            .try_with(|p| p.admission_busy.then(|| self.hold_registry()))
            .ok()
            .flatten()
    }
}
