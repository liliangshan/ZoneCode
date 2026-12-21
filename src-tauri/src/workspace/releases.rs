//! Manual release discovery and native, review-bound configuration transfers.
use super::{Owner, Reply, authorize, owner, storage_message};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{sync::Mutex, time::Duration};
use tauri::{State, Webview};
use uuid::Uuid;
use zonecode::storage::{Error, ProviderRow, RestorePlan};

const API: &str = "https://api.github.com/repos/liliangshan/ZoneCode/releases/latest";
const RELEASES: &str = "https://github.com/liliangshan/ZoneCode/releases";
const UNAVAILABLE: &str = "检查更新失败。当前版本未变，请稍后重试或查看发行页。";
const INVALID: &str = "无法读取备份。原配置未变，请选择兼容的 ZoneCode 备份。";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}
#[derive(Serialize)]
pub struct Update {
    version: String,
    newer: bool,
}

fn compare(body: &[u8], current: &str) -> Reply<Update> {
    let release: Release = serde_json::from_slice(body).map_err(|_| UNAVAILABLE)?;
    if release.draft || release.prerelease || release.tag_name.len() > 96 {
        return Err(UNAVAILABLE);
    }
    let version = Version::parse(
        release
            .tag_name
            .strip_prefix('v')
            .unwrap_or(&release.tag_name),
    )
    .map_err(|_| UNAVAILABLE)?;
    if !version.pre.is_empty() {
        return Err(UNAVAILABLE);
    }
    let current = Version::parse(current).map_err(|_| UNAVAILABLE)?;
    Ok(Update {
        newer: version.cmp_precedence(&current).is_gt(),
        version: version.to_string(),
    })
}

/// No user token, account, configuration or project data. No fallback source on errors or redirects.
#[tauri::command]
pub async fn check_update(webview: Webview) -> Reply<Update> {
    authorize(&webview)?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .user_agent("desktop-release-check")
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| UNAVAILABLE)?;
    let mut res = client.get(API).send().await.map_err(|_| UNAVAILABLE)?;
    if res.status() != reqwest::StatusCode::OK {
        return Err(UNAVAILABLE);
    }
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| UNAVAILABLE)? {
        if body.len() + chunk.len() > 1024 * 1024 {
            return Err(UNAVAILABLE);
        }
        body.extend_from_slice(&chunk);
    }
    compare(&body, env!("CARGO_PKG_VERSION"))
}

/// No URL, installer path or command line from the renderer or release metadata.
#[tauri::command]
pub async fn open_releases(webview: Webview) -> Reply<()> {
    authorize(&webview)?;
    #[cfg(target_os = "macos")]
    if std::process::Command::new("/usr/bin/open")
        .arg(RELEASES)
        .status()
        .is_ok_and(|v| v.success())
    {
        return Ok(());
    }
    #[cfg(windows)]
    {
        use windows::{
            Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
            core::{HSTRING, PCWSTR, w},
        };
        let page = HSTRING::from(RELEASES);
        // SAFETY: a fixed HTTPS URI and verb, no arguments, handles or renderer-supplied paths.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &page,
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if result.0 as isize > 32 {
            return Ok(());
        }
    }
    Err("open")
}

#[derive(Default)]
pub struct Pending(Mutex<Option<RestorePlan>>);

#[tauri::command]
pub async fn backup_config(webview: Webview, state: State<'_, Owner>) -> Reply<bool> {
    let store = owner(&webview, &state)?;
    #[cfg(any(windows, target_os = "macos"))]
    {
        let Some(file) = rfd::AsyncFileDialog::new()
            .set_parent(&webview.window())
            .set_file_name("ZoneCode.zcbackup")
            .add_filter("ZoneCode", &["zcbackup"])
            .save_file()
            .await
        else {
            return Ok(false);
        };
        authorize(&webview)?;
        store
            .backup_config(file.path())
            .map_err(|e| storage_message(e, "备份失败。原配置未变，请另选新文件。"))?;
        Ok(true)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    Err(INVALID)
}

#[tauri::command]
pub async fn preview_restore(
    webview: Webview,
    state: State<'_, Owner>,
    pending: State<'_, Pending>,
) -> Reply<Option<serde_json::Value>> {
    let store = owner(&webview, &state)?;
    #[cfg(any(windows, target_os = "macos"))]
    {
        pending.0.lock().map_err(|_| INVALID)?.take();
        let mut picker = rfd::AsyncFileDialog::new()
            .set_parent(&webview.window())
            .add_filter("ZoneCode", &["zcbackup"]);
        if let Ok(dir) = store.config_backups() {
            picker = picker.set_directory(dir);
        }
        let Some(file) = picker.pick_file().await else {
            return Ok(None);
        };
        authorize(&webview)?;
        let plan = store
            .preview_restore(file.path())
            .map_err(|e| storage_message(e, INVALID))?;
        let preview = serde_json::to_value(&plan).map_err(|_| INVALID)?;
        *pending.0.lock().map_err(|_| INVALID)? = Some(plan);
        Ok(Some(preview))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    Err(INVALID)
}

#[tauri::command]
pub async fn restore_config(
    webview: Webview,
    state: State<'_, Owner>,
    pending: State<'_, Pending>,
    token: Uuid,
) -> Reply<Vec<ProviderRow>> {
    let store = owner(&webview, &state)?;
    let plan = pending
        .0
        .lock()
        .map_err(|_| INVALID)?
        .take_if(|p| p.token == token)
        .ok_or(INVALID)?;
    store.restore_config(plan, token).map_err(|e| match e {
        Error::StaleRevision => "供应商配置已变化，请重新加载后重试。",
        _ => storage_message(e, "恢复未确认。请核对原配置和自动备份后重试。"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_tags_only_and_semantic_order() {
        let check = |tag: &str| {
            compare(serde_json::json!({"tag_name":tag,"draft":false,"prerelease":false,"html_url":"https://invalid.example"}).to_string().as_bytes(),"0.9.0")
        };
        assert!(check("v0.10.0").unwrap().newer);
        assert!(!check("0.9.0+build.1").unwrap().newer);
        assert!(!check("0.1.1").unwrap().newer);
        for tag in ["v1.0.0-beta", "latest", "https://invalid.example", "v1.0"] {
            assert!(check(tag).is_err());
        }
        assert!(
            compare(
                br#"{"draft":true,"prerelease":false,"tag_name":"v3.0.0"}"#,
                "1.0.0"
            )
            .is_err()
        );
        assert!(compare(br#"{"message":"not found"}"#, "1.0.0").is_err());
    }
}
