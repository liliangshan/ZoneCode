//! Compile-time-only native verification. No configurable storage path, production preference or user account.
use super::Owner;
use tauri::Manager;
use zonecode::storage::{Area, Store};

/// Keep the test root alive until teardown. Refuse to run under the production app identifier.
pub(super) fn store(app: &mut tauri::App) -> Result<Owner, Box<dyn std::error::Error>> {
    if app.config().identifier != "dev.zonecode.lifecycleprobe" {
        return Err("use the isolated lifecycle probe configuration".into());
    }
    let root = tempfile::Builder::new()
        .prefix("zonecode-lifecycle-")
        .tempdir()?;
    let store = Store::open_profile(root.path()).map_err(|_| "probe store unavailable")?;
    if std::env::var_os("ZONECODE_PROBE_FRESH").as_deref() == Some(std::ffi::OsStr::new("1")) {
        app.manage(root);
        return Ok(Ok(store));
    }
    if std::env::var_os("ZONECODE_PROBE_MISSING_CLI").is_none()
        && std::env::var_os("ZONECODE_TEST_CLI").is_some()
    {
        zonecode::runtime::environment::stage_fixture(&store)
            .map_err(|_| "private tool fixtures unavailable")?;
        zonecode::runtime::environment::stage_browser_fixture(
            &store,
            &app.path().resource_dir()?.join("playwright-core"),
        )
        .map_err(|_| "private browser fixture unavailable")?;
        // A populated lifecycle fixture represents an already configured user, never a real account.
        store
            .add_provider(zonecode::storage::ProviderInput {
                id: uuid::Uuid::new_v4(),
                name: "Fixture".into(),
                protocol: zonecode::storage::Protocol::Anthropic,
                models: vec!["sample".into()],
            })
            .map_err(|_| "probe provider unavailable")?;
        let mut defaults = store
            .workspace_defaults()
            .map_err(|_| "probe defaults unavailable")?;
        defaults.choices.normal = Some(zonecode::storage::ModelKey {
            provider_id: store
                .provider_rows()
                .map_err(|_| "probe provider unavailable")?[0]
                .id,
            model_id: "sample".into(),
        });
        store
            .save_workspace_defaults(&defaults)
            .map_err(|_| "probe preferences unavailable")?;
    }
    for name in ["Alpha", "Beta"] {
        let folder = root.path().join(name);
        std::fs::create_dir(&folder)?;
        if name == "Alpha"
            && std::env::var_os("ZONECODE_PROJECT_PREVIEW").as_deref()
                == Some(std::ffi::OsStr::new("1"))
        {
            std::fs::write(
                folder.join("index.html"),
                include_bytes!("../../../tests/fixtures/website/index.html"),
            )?;
            std::fs::write(
                folder.join("second.html"),
                "<!doctype html><title>Second</title><p>Second</p>",
            )?;
        }
        let row = store
            .register(&folder)
            .map_err(|_| "probe project unavailable")?;
        let session = store
            .session(row.project_id, Area::Main)
            .map_err(|_| "probe session unavailable")?;
        session
            .save_draft(0, "Window ownership check".into(), vec![])
            .map_err(|_| "probe draft unavailable")?;
    }
    app.manage(root);
    Ok(Ok(store))
}

/// Start testing one bundled MCP service that never answers, and leave the test running for the
/// application quit handler. No path, arguments or credential come from IPC.
#[cfg(target_os = "macos")]
pub(super) async fn mcp_exit(app: &tauri::AppHandle) -> Result<u32, &'static str> {
    use std::{os::unix::fs::PermissionsExt, time::Duration};
    use zonecode::{
        mcp::manage::{Draft, Services, Setting},
        runtime::environment::Program,
    };
    if app.config().identifier != "dev.zonecode.lifecycleprobe" {
        return Err("not the isolated bundle");
    }
    let root = app.state::<tempfile::TempDir>();
    let root = root
        .path()
        .canonicalize()
        .map_err(|_| "fixture unavailable")?;
    let (tools, script, started) = (
        root.join("mcp-tools"),
        root.join("mcp-service.py"),
        root.join("mcp-started"),
    );
    // Stands in for the private Node.js; the rest of the launch path is the real one.
    std::fs::create_dir(&tools)
        .and_then(|()| {
            std::fs::write(
                tools.join("node"),
                "#!/bin/sh\nexec /usr/bin/python3 -I \"$@\"\n",
            )
        })
        .and_then(|()| {
            std::fs::set_permissions(tools.join("node"), std::fs::Permissions::from_mode(0o700))
        })
        .and_then(|()| {
            std::fs::write(
                &script,
                include_bytes!("../../../tests/fixtures/mcp-service.py"),
            )
        })
        .map_err(|_| "fixture unavailable")?;
    let owner = app.state::<Owner>();
    let store = owner.as_ref().map_err(|_| "missing store")?.clone();
    let project = store
        .list_projects()
        .map_err(|_| "missing projects")?
        .into_iter()
        .next()
        .ok_or("no project")?
        .project_id;
    if store.unlock_vault(false) != "ready" {
        return Err("vault unavailable");
    }
    let setting = Setting {
        program: Some(Program::fixture(&tools)),
    };
    let draft = Draft {
        label: "probe".into(),
        content: serde_json::json!({"command":"node","args":[script, "deaf", started]}).to_string(),
        preset: None,
        replace: false,
    };
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = handle
            .state::<Services>()
            .save(
                &store,
                &setting,
                project,
                uuid::Uuid::new_v4(),
                "",
                draft,
                &|_| {},
            )
            .await;
    });
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let text = std::fs::read_to_string(&started).unwrap_or_default();
        if let Some(pid) = text.lines().next().and_then(|l| l.parse().ok()) {
            return Ok(pid);
        }
    }
    Err("missing child PID")
}
