//! A committed synthetic profile, reopened with the same memory backend. The
//! watchdog releases even a synchronously blocked current-thread runtime.
use super::*;
use std::{
    sync::{
        Condvar,
        atomic::{AtomicBool, AtomicUsize},
        mpsc,
    },
    time::Duration,
};
use tokio::sync::Notify;

#[derive(Default)]
pub(crate) struct Gate {
    pub reads: AtomicUsize,
    pub denied: AtomicBool,
    pub entered: Notify,
    pub returned: Notify,
    pub expired: AtomicBool,
    release: (Mutex<bool>, Condvar),
    memory: Memory,
}
impl Gate {
    pub fn release(&self) {
        *self.release.0.lock().unwrap() = true;
        self.release.1.notify_all();
    }
}
impl Backend for Gate {
    fn read(&self, id: Uuid) -> std::result::Result<Key, Issue> {
        let gated = self.reads.fetch_add(1, SeqCst) == 0;
        if gated {
            self.entered.notify_one();
            let (lock, cv) = &self.release;
            let (released, _) = cv
                .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(2), |v| !*v)
                .unwrap();
            self.expired.store(!*released, SeqCst);
        }
        let result = if self.denied.load(SeqCst) {
            Err(Issue::Denied)
        } else {
            self.memory.read(id)
        };
        if gated {
            self.returned.notify_one();
        }
        result
    }
    fn create(&self, id: Uuid, key: &[u8]) -> std::result::Result<(), Issue> {
        self.memory.create(id, key)
    }
}
impl Store {
    /// Keep a ready session's I/O lock busy, as during a credential rotation.
    pub(crate) fn pause_ready_write(&self) -> (mpsc::Sender<()>, thread::JoinHandle<bool>) {
        let (entered, started) = mpsc::sync_channel(0);
        let (release, gate) = mpsc::channel();
        let store = self.clone();
        let writer = thread::spawn(move || {
            store
                .with_vault(|_, _, _| {
                    entered.send(()).unwrap();
                    Ok(gate.recv_timeout(Duration::from_secs(2)).is_ok())
                })
                .unwrap()
        });
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        (release, writer)
    }

    pub(crate) fn pause_unlock(&mut self, seed: impl FnOnce(&Store)) -> Arc<Gate> {
        let gate = Arc::new(Gate::default());
        // Install the synthetic master before enabling the read barrier.
        gate.reads.store(1, SeqCst);
        self.vault = Arc::new(Vault::new(gate.clone()));
        seed(self);
        self.close_vault();
        gate.reads.store(0, SeqCst);
        self.vault = Arc::new(Vault::new(gate.clone()));
        gate
    }
}

#[tokio::test(flavor = "current_thread")]
async fn z30_vault_late_waiter_keeps_denial_after_explicit_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::open(&tmp.path().join("profile")).unwrap();
    let gate = store.pause_unlock(|s| assert_eq!(s.unlock_vault(false), "ready"));
    gate.denied.store(true, SeqCst);
    let mut old = Box::pin(store.require_vault_async());
    tokio::select! { biased;
        _ = &mut old => panic!("missing unlock barrier"),
        _ = gate.entered.notified() => gate.release(),
    }
    assert_eq!(store.unlock_vault(false), "locked");
    gate.denied.store(false, SeqCst);
    assert_eq!(store.unlock_vault(true), "ready");
    assert_eq!(old.await, Err(Error::KeyStore));
    assert_eq!(gate.reads.load(SeqCst), 2);
}

#[tokio::test(flavor = "current_thread")]
async fn z30_vault_close_releases_startup_and_waiters_before_backend_returns() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::open(&tmp.path().join("profile")).unwrap();
    let gate = store.pause_unlock(|s| assert_eq!(s.unlock_vault(false), "ready"));
    let (tx, rx) = mpsc::channel();
    let launch = || {
        let store = store.clone();
        let tx = tx.clone();
        thread::spawn(move || {
            let _ = tx.send(store.unlock_vault(false));
        })
    };
    let owner = launch();
    tokio::time::timeout(Duration::from_secs(1), gate.entered.notified())
        .await
        .unwrap();
    let other = launch();
    store.close_vault();
    let first = rx.recv_timeout(Duration::from_millis(750));
    let second = rx.recv_timeout(Duration::from_millis(750));
    gate.release();
    owner.join().unwrap();
    other.join().unwrap();
    tokio::time::timeout(Duration::from_secs(1), gate.returned.notified())
        .await
        .unwrap();
    assert_eq!(first, Ok("locked"));
    assert_eq!(second, Ok("locked"));
    assert_eq!(store.unlock_vault(true), "locked");
    assert_eq!(gate.reads.load(SeqCst), 1);
    assert!(!gate.expired.load(SeqCst));
}
