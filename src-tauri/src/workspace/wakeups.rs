//! One thread that sends the wake-ups. It starts after the projects are open and ends with the application.
use super::{Owner, Runtimes};
use tauri::{AppHandle, Manager};

pub(super) fn install(app: &AppHandle) {
    let handle = app.clone();
    let Ok(store) = app.state::<Owner>().inner().clone() else {
        return;
    };
    std::thread::spawn(move || {
        loop {
            let language = super::background::language(&handle);
            let wait = handle.state::<Runtimes>().fire_wakeups(&store, language);
            store.await_wakeup(wait);
        }
    });
}
