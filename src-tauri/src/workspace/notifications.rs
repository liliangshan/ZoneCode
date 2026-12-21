//! A native click is a one-shot navigation hint. It cannot open a directory, restart a CLI or approve a request.
use super::{Owner, Reply, background, owner};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, sync::Mutex};
use tauri::{AppHandle, Manager, State, Webview, ipc::Channel};
use uuid::Uuid;
use zonecode::storage::{
    Area,
    activity::{Entry, Kind, Notice},
    system::Preferences,
};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Signal {
    Open {
        notice: Notice,
    },
    Image {
        scope: zonecode::providers::images::Scope,
        id: Uuid,
    },
    ImageDeliveryFailed,
    Unavailable,
}

#[derive(Default)]
struct Routes {
    pending: VecDeque<(Uuid, Notice)>,
    queue: VecDeque<Signal>,
    channel: Option<Channel<Signal>>,
    language: usize,
    warned: bool,
    #[cfg(target_os = "windows")]
    toasts: VecDeque<(Uuid, ::windows::UI::Notifications::ToastNotification)>,
}
impl Routes {
    /// Queue clicks while the main document loads. Never replace a destination with the current area.
    fn publish(&mut self, signal: Signal) {
        if self
            .channel
            .as_ref()
            .is_some_and(|c| c.send(signal).is_ok())
        {
            return;
        }
        self.channel = None;
        self.queue.push_back(signal);
    }
    fn take(&mut self, id: Uuid) -> Option<Notice> {
        let index = self.pending.iter().position(|(key, _)| *key == id)?;
        #[cfg(target_os = "windows")]
        self.toasts.retain(|(key, _)| *key != id);
        self.pending.remove(index).map(|(_, n)| n)
    }
}

type Router = Mutex<Routes>;

/// One warning per continuous delivery failure, but one independent activation per task or control.
fn resolve(app: &AppHandle, id: Uuid, clicked: bool) {
    let state = app.state::<Router>();
    let mut routes = state.lock().unwrap_or_else(|e| e.into_inner());
    let Some(notice) = routes.take(id) else {
        return;
    };
    if clicked {
        routes.warned = false;
        routes.publish(Signal::Open { notice });
        drop(routes);
        background::show(app);
    } else {
        if let Ok(store) = app.state::<Owner>().inner() {
            store.activity.record(
                notice.project_id,
                notice.chat_area,
                None,
                Kind::NotificationError,
            );
        }
        if !routes.warned {
            routes.warned = true;
            routes.publish(Signal::Unavailable);
        }
    }
}

const WORDS: [[&str; 8]; 7] = [
    [
        "Main workspace",
        "Parallel tasks",
        "Task completed",
        "Task failed",
        "Task cancelled",
        "Check task result",
        "Answer needed",
        "Approval needed",
    ],
    [
        "主工作区",
        "并行任务区",
        "任务完成",
        "任务失败",
        "任务已取消",
        "请核对任务结果",
        "等待回答",
        "等待授权",
    ],
    [
        "主工作區",
        "並行任務區",
        "任務完成",
        "任務失敗",
        "任務已取消",
        "請核對任務結果",
        "等待回答",
        "等待授權",
    ],
    [
        "メイン作業領域",
        "並列タスク領域",
        "タスク完了",
        "タスク失敗",
        "タスク中止",
        "結果を確認してください",
        "回答待ち",
        "承認待ち",
    ],
    [
        "기본 작업 영역",
        "병렬 작업 영역",
        "작업 완료",
        "작업 실패",
        "작업 취소됨",
        "결과 확인 필요",
        "응답 대기",
        "승인 대기",
    ],
    [
        "Espace principal",
        "Tâches parallèles",
        "Tâche terminée",
        "Échec de la tâche",
        "Tâche annulée",
        "Résultat à vérifier",
        "Réponse requise",
        "Autorisation requise",
    ],
    [
        "Hauptbereich",
        "Parallele Aufgaben",
        "Aufgabe abgeschlossen",
        "Aufgabe fehlgeschlagen",
        "Aufgabe abgebrochen",
        "Ergebnis prüfen",
        "Antwort erforderlich",
        "Freigabe erforderlich",
    ],
];

pub(super) fn configure(app: &AppHandle, prefs: Option<&Preferences>, language: Option<&str>) {
    let state = app.state::<Router>();
    let mut r = state.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(code) = language {
        r.language = ["en", "zh-cn", "zh-tw", "ja", "ko", "fr", "de"]
            .iter()
            .position(|&v| v == code)
            .unwrap_or(0);
    }
    if let Ok(store) = app.state::<Owner>().inner() {
        let flags = prefs
            .map(|p| (p.finished, p.question, p.authorization))
            .unwrap_or_default();
        store.activity.configure(flags.0, flags.1, flags.2);
        if flags == (false, false, false) {
            r.warned = false;
        }
    }
}

/// Read project metadata off the task writer's thread. Native banners never include task text or a path.
fn post(app: &AppHandle, notice: Notice) {
    let state = app.state::<Owner>();
    let Ok(store) = state.inner() else { return };
    let label = store
        .list_projects()
        .ok()
        .and_then(|rows| {
            rows.into_iter()
                .find(|row| row.project_id == notice.project_id && !row.removed)
        })
        .map(|row| row.display_name)
        .filter(|s| !s.contains(['/', '\\', '\n', '\r', '\0']))
        .unwrap_or_else(|| "ZoneCode".into());
    let id = Uuid::new_v4();
    let words = {
        let state = app.state::<Router>();
        let mut routes = state.lock().unwrap_or_else(|e| e.into_inner());
        if routes.pending.len() >= 1024
            && let Some((old, _)) = routes.pending.front().copied()
        {
            routes.take(old);
        }
        routes.pending.push_back((id, notice));
        &WORDS[routes.language]
    };
    let title = words[match notice.kind {
        Kind::Succeeded => 2,
        Kind::Failed => 3,
        Kind::Cancelled => 4,
        Kind::Unknown => 5,
        Kind::Question => 6,
        Kind::Authorization => 7,
        _ => return,
    }];
    let body = format!(
        "{} · {}",
        label,
        words[usize::from(notice.chat_area == Area::Parallel)]
    );
    #[cfg(target_os = "macos")]
    let sent = macos::send(id, title, &body);
    #[cfg(target_os = "windows")]
    let sent = windows::send(app, id, title, &body).is_ok();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let sent = {
        let _ = (title, body);
        false
    };
    if !sent {
        resolve(app, id, false);
    }
}

/// Only a destination which has not yet been tried can stay in the live backlog.
fn keep_image(result: zonecode::storage::Result<bool>, publish: impl FnOnce(Signal)) -> bool {
    zonecode::runtime::keep_image(result, || publish(Signal::ImageDeliveryFailed))
}

pub(super) fn install(app: &tauri::App) {
    app.manage(Router::default());
    let state = app.state::<Owner>();
    let Ok(store) = state.inner() else { return };
    let rx = store.activity.subscribe();
    let images = zonecode::providers::images::subscribe(store);
    let handle = app.handle().clone();
    let store = store.clone();
    std::thread::spawn(move || {
        use std::{sync::mpsc::RecvTimeoutError, time::Duration};
        let publish = |signal| {
            let state = handle.state::<Router>();
            if let Ok(mut routes) = state.lock() {
                routes.publish(signal);
            }
        };
        let mut pending = VecDeque::new();
        loop {
            // Sleep indefinitely when empty. Only unclaimed live events can wait
            // for an idle slot; never rescan project files or replay after restart.
            let event = if pending.is_empty() {
                let Ok(event) = images.recv() else { break };
                Some(event)
            } else {
                match images.recv_timeout(Duration::from_millis(400)) {
                    Ok(event) => Some(event),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            };
            if let Some(event) = event {
                let (scope, id) = event.identity();
                publish(Signal::Image { scope, id });
                if pending.len() >= 256 {
                    publish(Signal::ImageDeliveryFailed);
                } else {
                    pending.push_back(event);
                }
            }
            let runtime = handle.state::<super::Runtimes>();
            pending.retain(|event| keep_image(runtime.deliver_image(&store, event), publish));
        }
    });
    let handle = app.handle().clone();
    #[cfg(target_os = "macos")]
    macos::install(&handle);
    std::thread::spawn(move || {
        #[cfg(target_os = "windows")]
        use ::windows::Win32::System::WinRT::{
            RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
        };
        #[cfg(target_os = "windows")]
        // SAFETY: this dedicated worker owns and balances its WinRT apartment.
        let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED).is_ok() };
        for event in rx {
            post(&handle, event);
        }
        #[cfg(target_os = "windows")]
        if initialized {
            unsafe {
                RoUninitialize();
            }
        }
    });
}

#[tauri::command]
pub async fn watch_system(
    webview: Webview,
    state: State<'_, Owner>,
    events: Channel<Signal>,
) -> Reply<()> {
    owner(&webview, &state)?;
    let router = webview.state::<Router>();
    let mut r = router.lock().map_err(|_| "watch")?;
    while let Some(&event) = r.queue.front() {
        events.send(event).map_err(|_| "watch")?;
        r.queue.pop_front();
    }
    r.channel = Some(events);
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    Read,
    Clear,
    Export,
}

/// Only the OS picker chooses a destination. None means cancelled, never an export confirmation.
#[tauri::command]
pub async fn diagnostics(
    webview: Webview,
    state: State<'_, Owner>,
    operation: Operation,
) -> Reply<Option<Vec<Entry>>> {
    let journal = &owner(&webview, &state)?.activity;
    match operation {
        Operation::Clear => journal.clear(),
        Operation::Read => {}
        Operation::Export => {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            {
                let Some(file) = rfd::AsyncFileDialog::new()
                    .set_parent(&webview.window())
                    .set_file_name("ZoneCode-log.txt")
                    .add_filter("Text", &["txt"])
                    .save_file()
                    .await
                else {
                    return Ok(None);
                };
                journal.export(file.path()).map_err(|_| "export")?;
            }
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            return Err("export");
        }
    }
    Ok(Some(journal.rows()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn z38_only_unattempted_images_stay_in_backlog() {
        use zonecode::storage::Error;
        for error in [Error::Io, Error::StaleRevision, Error::DurabilityUncertain] {
            let mut backlog = VecDeque::from([Ok(false), Ok(true), Err(error)]);
            let mut failures = 0;
            for _ in 0..2 {
                backlog.retain(|outcome| {
                    keep_image(*outcome, |signal| {
                        assert!(matches!(signal, Signal::ImageDeliveryFailed));
                        failures += 1;
                    })
                });
            }
            assert_eq!(failures, 1);
            assert_eq!(backlog, [Ok(false)]);
        }
    }

    #[test]
    fn z55_waiting_image_reports_only_a_terminal_delivery_error() {
        use zonecode::storage::Error;
        for last in [
            Ok(true),
            Err(Error::ProjectBusy),
            Err(Error::UnknownProject),
            Err(Error::StaleRevision),
        ] {
            let mut routes = Routes::default();
            let mut pending = VecDeque::from([()]);
            for result in [Ok(false), Ok(false), last, Ok(false)] {
                pending.retain(|_| keep_image(result, |signal| routes.publish(signal)));
                if !pending.is_empty() {
                    assert!(routes.queue.is_empty());
                }
            }
            assert!(pending.is_empty());
            if last.is_err() {
                assert!(matches!(
                    routes.queue.pop_front(),
                    Some(Signal::ImageDeliveryFailed)
                ));
            }
            assert!(routes.queue.is_empty());
        }
    }

    #[test]
    fn activations_are_one_shot_and_never_target_a_successor() {
        let mut r = Routes::default();
        let project_id = Uuid::new_v4();
        let mut expected = vec![];
        for kind in [
            Kind::Question,
            Kind::Authorization,
            Kind::Succeeded,
            Kind::Failed,
            Kind::Cancelled,
            Kind::Unknown,
        ] {
            let id = Uuid::new_v4();
            let n = Notice {
                project_id,
                chat_area: Area::Parallel,
                execution_id: Uuid::new_v4(),
                kind,
            };
            r.pending.push_back((id, n));
            expected.push((id, n));
        }
        for (id, n) in expected.into_iter().rev() {
            let got = r.take(id).unwrap();
            assert_eq!(
                (got.project_id, got.chat_area, got.execution_id, got.kind),
                (project_id, Area::Parallel, n.execution_id, n.kind)
            );
            assert!(r.take(id).is_none());
        }
    }
}
