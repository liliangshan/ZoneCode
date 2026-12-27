//! One tray/menu-bar owner. Window dismissal never initiates project retirement.
use super::{Owner, Recovery};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::{
    AppHandle, Manager, RunEvent, WindowEvent, Wry,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use zonecode::{
    runtime::{ExitPrompt, Runtimes, WaitKind},
    storage::{Area, Result},
};

/// Stable commands and fixed localized strings. No menu item is derived from a project or CLI event.
struct Background {
    show: MenuItem<Wry>,
    quit: MenuItem<Wry>,
    language: Mutex<usize>,
    exit: ExitGate,
}

#[derive(Default)]
struct ExitGate {
    deciding: AtomicBool,
    approved: AtomicBool,
}

impl ExitGate {
    fn prevent_exit(&self) -> bool {
        !self.approved.load(Ordering::Acquire)
    }

    fn begin(&self) -> bool {
        self.prevent_exit() && !self.deciding.swap(true, Ordering::AcqRel)
    }

    /// Keep the gate during cleanup and error reporting. Only a successful
    /// native settlement can approve the next OS exit event.
    fn finish(
        &self,
        result: Result<bool>,
        cleanup: impl FnOnce(),
        cancel: impl FnOnce(bool),
    ) -> bool {
        if result == Ok(true) {
            cleanup();
            self.approved.store(true, Ordering::Release);
            true
        } else {
            cancel(result.is_err());
            self.deciding.store(false, Ordering::Release);
            false
        }
    }
}

/// Show, quit, stop confirmation, cancel, main, parallel, running, question, permission, unknown, error.
const COPY: [[&str; 11]; 7] = [
    [
        "Show main window",
        "Quit ZoneCode",
        "Stop tasks and quit",
        "Back",
        "Main workspace",
        "Parallel tasks",
        "Running",
        "Needs reply",
        "Needs approval",
        "Pending review",
        "Could not quit safely. Check the pending tasks and storage, then retry.",
    ],
    [
        "显示主窗口",
        "退出 ZoneCode",
        "停止任务并退出",
        "返回",
        "主工作区",
        "并行任务区",
        "运行中",
        "待回答",
        "待授权",
        "待核对",
        "尚未退出。请核对未完成的操作和磁盘状态后重试。",
    ],
    [
        "顯示主視窗",
        "結束 ZoneCode",
        "停止工作並結束",
        "返回",
        "主工作區",
        "並行任務區",
        "執行中",
        "待回答",
        "待授權",
        "待核對",
        "尚未結束。請核對未完成的操作和磁碟狀態後重試。",
    ],
    [
        "メインウィンドウを表示",
        "ZoneCode を終了",
        "タスクを停止して終了",
        "戻る",
        "メイン領域",
        "並列タスク",
        "実行中",
        "回答待ち",
        "承認待ち",
        "要確認",
        "終了できません。タスクとディスクの状態を確認して再試行してください。",
    ],
    [
        "기본 창 표시",
        "ZoneCode 종료",
        "작업 중지 후 종료",
        "뒤로",
        "기본 작업 공간",
        "병렬 작업",
        "실행 중",
        "응답 대기",
        "승인 대기",
        "확인 필요",
        "종료하지 못했습니다. 작업과 디스크 상태를 확인하고 다시 시도하세요.",
    ],
    [
        "Afficher la fenêtre principale",
        "Quitter ZoneCode",
        "Arrêter les tâches et quitter",
        "Retour",
        "Espace principal",
        "Tâches parallèles",
        "En cours",
        "Réponse attendue",
        "Autorisation requise",
        "À vérifier",
        "Fermeture impossible. Vérifiez les tâches et le disque avant de réessayer.",
    ],
    [
        "Hauptfenster anzeigen",
        "ZoneCode beenden",
        "Aufgaben stoppen und beenden",
        "Zurück",
        "Hauptbereich",
        "Parallele Aufgaben",
        "Läuft",
        "Antwort erforderlich",
        "Freigabe ausstehend",
        "Zu prüfen",
        "Beenden fehlgeschlagen. Aufgaben und Speicherplatz prüfen und erneut versuchen.",
    ],
];

/// Keep the system's original two-button dialog. Cleanup is never a normal stop.
const CLEANUP: [[&str; 2]; 7] = [
    [
        "Clean up and quit",
        "Normal shutdown is unavailable. Stop local processes and quit? You may need to review unfinished tasks next time.",
    ],
    [
        "清理并退出",
        "无法正常退出。要停止本机进程并退出吗？下次打开时，可能需要核对未完成的任务。",
    ],
    [
        "清理並結束",
        "無法正常結束。要停止本機程序並結束嗎？下次開啟時，可能需要核對未完成的工作。",
    ],
    [
        "クリーンアップして終了",
        "通常の終了処理ができません。ローカルプロセスを停止して終了しますか？ 次回起動時に未完了のタスクの確認が必要になる場合があります。",
    ],
    [
        "정리 후 종료",
        "정상적으로 종료할 수 없습니다. 로컬 프로세스를 중지하고 종료할까요? 다음에 열 때 미완료 작업을 확인해야 할 수 있습니다.",
    ],
    [
        "Nettoyer et quitter",
        "La fermeture normale est indisponible. Arrêter les processus locaux et quitter ? Vous devrez peut-être vérifier les tâches inachevées au prochain démarrage.",
    ],
    [
        "Aufräumen und beenden",
        "Normales Beenden ist nicht möglich. Lokale Prozesse stoppen und beenden? Beim nächsten Start müssen Sie eventuell offene Aufgaben prüfen.",
    ],
];

/// Update the existing system menu in place, without changing the window or any running process.
pub(super) fn set_language(app: &AppHandle, language: &str) -> tauri::Result<()> {
    let index = ["en", "zh-cn", "zh-tw", "ja", "ko", "fr", "de"]
        .iter()
        .position(|v| *v == language)
        .unwrap_or(0);
    let tray = app.state::<Background>();
    tray.show.set_text(COPY[index][0])?;
    tray.quit.set_text(COPY[index][1])?;
    *tray.language.lock().unwrap_or_else(|e| e.into_inner()) = index;
    Ok(())
}

/// Position in the list above. English until the page has told its language.
pub(super) fn language(app: &AppHandle) -> usize {
    let tray = app.state::<Background>();
    *tray.language.lock().unwrap_or_else(|e| e.into_inner())
}

/// Bring the very same webview back, including its draft, selection, subscriptions and scroll position.
pub(super) fn show(app: &AppHandle) {
    if let Some(window) = app.get_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Require a working tray before accepting hide-on-close. Probes with other entry points never install it.
pub(super) fn install(app: &mut tauri::App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let show_item = MenuItem::with_id(app, "zonecode-show", COPY[0][0], true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "zonecode-quit", COPY[0][1], true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &quit])?;
    let icon = app
        .default_window_icon()
        .ok_or("missing tray icon")?
        .clone();
    TrayIconBuilder::with_id("zonecode-tray")
        .icon(icon)
        .tooltip("ZoneCode")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "zonecode-show" => show(app),
            "zonecode-quit" => request_quit(app),
            _ => {}
        })
        .build(app)?;
    app.manage(Background {
        show: show_item,
        quit,
        language: Mutex::new(0),
        exit: ExitGate::default(),
    });
    Ok(())
}

/// The emergency prompt never enumerates a compromised inventory.
fn prompt_text(index: usize, prompt: ExitPrompt<'_>) -> (&'static str, String) {
    let copy = &COPY[index];
    let ExitPrompt::Stop(plans) = prompt else {
        return (CLEANUP[index][0], CLEANUP[index][1].into());
    };
    let mut rows = Vec::new();
    for plan in plans {
        for turn in &plan.affected {
            let area = if turn.area == Area::Main { 4 } else { 5 };
            let kind = match turn.kind {
                WaitKind::Running => 6,
                WaitKind::Question => 7,
                WaitKind::Permission => 8,
                WaitKind::Unknown => 9,
            };
            rows.push(format!("{} · {} · {}", plan.name, copy[area], copy[kind]));
        }
    }
    (copy[2], format!("{}?\n\n{}", copy[2], rows.join("\n")))
}

fn settle(app: &AppHandle, index: usize) -> Result<bool> {
    let owner = app.state::<Owner>();
    let runtimes = app.state::<Runtimes>();
    let recovery = app.state::<Recovery>();
    runtimes.settle_exit(owner.inner(), recovery.inner(), |prompt| {
        // No directory takes anything new while the user decides, and the phone hears that at once.
        app.state::<zonecode::remote::Office>().recheck();
        let (action, description) = prompt_text(index, prompt);
        #[cfg(any(target_os = "macos", windows))]
        {
            let copy = &COPY[index];
            show(app);
            let reply = rfd::MessageDialog::new()
                .set_title(copy[1])
                .set_description(description)
                .set_buttons(rfd::MessageButtons::OkCancelCustom(
                    action.into(),
                    copy[3].into(),
                ))
                .show();
            reply == rfd::MessageDialogResult::Ok
                || reply == rfd::MessageDialogResult::Custom(action.into())
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            let _ = (action, description);
            false
        }
    })
}

/// Keep the event loop responsive while waiting for CLI terminal events. Repeated quit requests coalesce.
fn request_quit(app: &AppHandle) {
    let bg = app.state::<Background>();
    if !bg.exit.begin() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let bg = app.state::<Background>();
        let index = *bg.language.lock().unwrap_or_else(|e| e.into_inner());
        if bg.exit.finish(
            settle(&app, index),
            || {
                // Only a confirmed exit ends the remote connection. A hidden window or a cancelled exit keeps it.
                let office = app.state::<zonecode::remote::Office>();
                tauri::async_runtime::block_on(office.close_hub());
                if let Ok(store) = app.state::<Owner>().inner() {
                    zonecode::providers::images::shutdown(store);
                }
                app.state::<zonecode::mcp::manage::Services>().shutdown();
            },
            |failed| {
                // The exit was called off, so what is open is offered again.
                app.state::<zonecode::remote::Office>().recheck();
                show(&app);
                if failed {
                    #[cfg(any(target_os = "macos", windows))]
                    rfd::MessageDialog::new()
                        .set_title(COPY[index][1])
                        .set_description(COPY[index][10])
                        .set_level(rfd::MessageLevel::Error)
                        .show();
                }
            },
        ) {
            app.exit(0);
        }
    });
}

/// Route OS close, menu-bar reopen and explicit quit separately. Never hide a window without a tray.
pub fn handle_event(app: &AppHandle, event: RunEvent) {
    match event {
        #[cfg(feature = "lifecycle-probe")]
        RunEvent::Ready
            if std::env::var_os("ZONECODE_PROJECT_PREVIEW").as_deref()
                == Some(std::ffi::OsStr::new("1")) =>
        {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                match super::preview::project::verify(&app) {
                    Ok(()) => println!("ZC_SITE PASS"),
                    Err(error) => println!("ZC_SITE FAILED {error:?}"),
                }
                request_quit(&app);
            });
        }
        #[cfg(all(feature = "lifecycle-probe", target_os = "macos"))]
        RunEvent::Ready
            if std::env::var_os("ZONECODE_PROBE_MCP_EXIT").as_deref()
                == Some(std::ffi::OsStr::new("1")) =>
        {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                match super::probe::mcp_exit(&app).await {
                    Ok(pid) => println!("MCP_READY {pid}"),
                    Err(reason) => println!("MCP_ERROR {reason}"),
                }
                // The test harness checks the child's parent before asking for the normal quit path.
                let _ = tauri::async_runtime::spawn_blocking(|| {
                    let mut command = String::new();
                    let _ = std::io::stdin().read_line(&mut command);
                })
                .await;
                request_quit(&app);
            });
        }
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } if label == "main" && app.tray_by_id("zonecode-tray").is_some() => {
            api.prevent_close();
            if let Some(window) = app.get_window("main") {
                let _ = window.hide();
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show(app),
        RunEvent::ExitRequested { api, .. } => {
            if let Some(bg) = app.try_state::<Background>()
                && bg.exit.prevent_exit()
            {
                api.prevent_exit();
                request_quit(app);
            }
        }
        RunEvent::Exit => {
            if let Some(services) = app.try_state::<zonecode::mcp::manage::Services>() {
                services.shutdown();
            }
            if let Some(r) = app.try_state::<Runtimes>() {
                r.shutdown();
            }
            if let Some(state) = app.try_state::<Owner>()
                && let Ok(store) = state.inner()
            {
                zonecode::providers::images::shutdown(store);
                store.close_vault();
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zonecode::storage::Error;

    #[test]
    fn z41_exit_requested_is_coalesced_and_only_approved_after_cleanup() {
        let gate = ExitGate::default();
        let mut errors = 0;
        let mut cleanups = 0;
        for result in [
            Err(Error::Io),
            Err(Error::Io),
            Ok(false),
            Err(Error::ProjectBusy),
            Ok(true),
        ] {
            assert!(gate.prevent_exit() && gate.begin());
            assert!(gate.prevent_exit() && !gate.begin());
            let exit = gate.finish(
                result,
                || {
                    assert!(gate.prevent_exit() && !gate.begin());
                    cleanups += 1;
                },
                |failed| {
                    assert!(gate.prevent_exit() && !gate.begin());
                    errors += usize::from(failed);
                },
            );
            assert_eq!(exit, result == Ok(true));
            assert_eq!(gate.prevent_exit(), !exit);
            assert_eq!(cleanups, usize::from(exit));
        }
        assert_eq!(errors, 3);
        assert!(!gate.prevent_exit() && !gate.begin());
    }

    /// The exit is settled on a blocking thread of the runtime that also drives the connection. Waiting for the goodbye there
    /// must not count as starting a runtime within a runtime.
    #[test]
    fn the_exit_may_wait_for_the_goodbye_of_the_connection() {
        let exit = tauri::async_runtime::spawn_blocking(|| {
            let office = zonecode::remote::Office::new(true);
            tauri::async_runtime::block_on(office.close_hub());
        });
        tauri::async_runtime::block_on(exit).unwrap();
    }

    #[test]
    fn z41_cleanup_prompt_never_uses_a_project_or_a_normal_stop_label() {
        for (index, copy) in COPY.iter().enumerate() {
            let (action, body) = prompt_text(index, ExitPrompt::LocalCleanup);
            assert!(!action.is_empty() && action != copy[2] && action != copy[3]);
            assert!(!body.is_empty() && !body.contains('·'));
            assert_eq!(prompt_text(index, ExitPrompt::Stop(&[])).0, copy[2]);
        }
        assert!(CLEANUP[1][1].contains("核对未完成的任务"));
    }
}
