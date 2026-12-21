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

/// Start one bundled test-only MCP service in the disposable probe, perform a read, and leave it
/// connected for the application quit handler. No path, arguments or credential come from IPC.
#[cfg(target_os = "macos")]
pub(super) async fn mcp_exit(app: &tauri::AppHandle) -> Result<u32, &'static str> {
    use std::os::unix::fs::PermissionsExt;
    use zonecode::tools::{Connection, Mcp, Receipt, Scope};
    if app.config().identifier != "dev.zonecode.lifecycleprobe" {
        return Err("not the isolated bundle");
    }
    let root = app.state::<tempfile::TempDir>();
    let path = root.path().join("mcp-exit-fixture");
    std::fs::write(
        &path,
        include_bytes!("../../../tests/fixtures/mcp-stdio.py"),
    )
    .map_err(|_| "fixture unavailable")?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
        .map_err(|_| "fixture permissions")?;
    let owner = app.state::<Owner>();
    let store = owner.as_ref().map_err(|_| "missing store")?;
    let project = store
        .list_projects()
        .map_err(|_| "missing projects")?
        .into_iter()
        .next()
        .ok_or("no project")?;
    let scope = Scope {
        project_id: project.project_id,
        chat_area: Area::Main,
        session_id: uuid::Uuid::new_v4(),
    };
    let tools = app.state::<Mcp>();
    tools.reserve(store, scope).map_err(|_| "reserve failed")?;
    tools
        .select(store, scope, &path)
        .map_err(|_| "selection failed")?;
    tools
        .connect(store, scope, Connection::Local { install: false })
        .await
        .map_err(|_| "stdio failed")?;
    let plan = tools
        .prepare(
            store,
            scope,
            "read_note".into(),
            serde_json::json!({"key":"pid"}),
        )
        .map_err(|_| "review failed")?;
    let Receipt::Result { text } = tools
        .decide(store, scope, plan.id, true)
        .await
        .map_err(|_| "call failed")?
    else {
        return Err("not approved");
    };
    text.parse::<u32>()
        .ok()
        .filter(|pid| *pid > 1)
        .ok_or("missing child PID")
}
