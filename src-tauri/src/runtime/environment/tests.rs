//! Synthetic failures use empty, private roots. No shared preferences, network, or real projects.
use super::*;
use crate::storage::{Area, ProjectAction};
use std::fs;

#[test]
fn only_a_verified_recent_cli_supports_third_party_tools() {
    assert!(!Program::default().supports_mcp());
    for (version, supported) in [
        ("2.1.141", false),
        ("2.1.351", false),
        ("2.1.352", true),
        ("2.1.360", true),
        ("2.2.0", true),
        ("2.1.352-beta.1", false),
        ("unknown", false),
    ] {
        let program = Program::default().with_cli(version);
        assert_eq!(program.supports_mcp(), supported, "{version}");
    }
    let pinned = Package::current(Component::Cli).unwrap().version;
    assert!(Program::default().with_cli(&pinned).supports_mcp());
}

#[test]
fn normal_and_resumed_chats_use_cli_defaults_with_isolated_settings() {
    use crate::runtime::{Launch, launch};
    use crate::storage::Permission::{AcceptEdits, BypassPermissions};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let dir = root.join("private");
    let cwd = root.join("project");
    let profile = root.join("profile");
    for folder in [&dir, &cwd, &profile] {
        fs::create_dir(folder).unwrap();
    }
    let program = Program {
        cli_version: None,
        cli: dir.join("cli"),
        node: dir.join("node"),
        npx: dir.join("npx"),
    };
    for file in [&program.cli, &program.node, &program.npx] {
        fs::write(file, []).unwrap();
    }
    for permission in [AcceptEdits, BypassPermissions] {
        for resume in [false, true] {
            let plan = Launch {
                program: Some(&program),
                key: (Uuid::new_v4(), Area::Main),
                cwd: &cwd,
                profile: &profile,
                session: Uuid::new_v4(),
                resume,
                permission,
            };
            let command = launch::command(&plan).unwrap();
            assert_eq!(command.get_program(), program.cli);
            let args = command
                .get_args()
                .map(|s| s.to_str().unwrap())
                .collect::<Vec<_>>();
            assert!(
                !args
                    .iter()
                    .any(|a| *a == "--bare" || a.starts_with("--tools"))
            );
            assert!(args.contains(&"--strict-mcp-config"));
            assert!(
                args.windows(2)
                    .any(|a| a == ["--permission-prompt-tool", "stdio"])
            );
            assert!(args.contains(&if resume { "--resume" } else { "--session-id" }));
            assert_eq!(
                args.contains(&"--dangerously-skip-permissions"),
                permission == BypassPermissions
            );
            let vars = command
                .get_envs()
                .collect::<std::collections::HashMap<_, _>>();
            for name in [
                "CLAUDE_CODE_ATTRIBUTION_HEADER",
                "ANTHROPIC_MAX_RETRIES",
                "CLAUDE_CODE_MAX_RETRIES",
            ] {
                assert!(
                    vars.get(std::ffi::OsStr::new(name)) == Some(&Some(std::ffi::OsStr::new("0")))
                );
            }
            for name in ["HOME", "USERPROFILE", "CLAUDE_CONFIG_DIR"] {
                assert_eq!(vars[std::ffi::OsStr::new(name)], Some(profile.as_os_str()));
            }
            for name in [
                "ANTHROPIC_AUTH_TOKEN",
                "ANTHROPIC_API_KEY",
                "NPM_TOKEN",
                "BASH_ENV",
                "NODE_OPTIONS",
                "CARGO_HOME",
            ] {
                assert!(!vars.contains_key(std::ffi::OsStr::new(name)));
            }
        }
    }
}

#[test]
fn empty_private_directory_never_uses_global_tools_or_downloads() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path()).unwrap();
    let root = store.runtime_root();
    let plan = Inspection::discover(&store, &[]).unwrap();
    assert!(plan.program.is_none() && plan.tools.iter().all(|t| !t.installed && !t.ready));
    assert_eq!(
        plan.install_missing(&store, &[], Uuid::new_v4(), &|| false, &|_| {})
            .unwrap_err(),
        Issue::Stale
    );
    assert_eq!(
        plan.install_missing(&store, &[], plan.token, &|| true, &|_| {})
            .unwrap_err(),
        Issue::Stale
    );
    let cn = Inspection::review(&store, &[], Region::China).unwrap();
    assert_ne!(cn.token, plan.token);
    assert!(
        cn.tools
            .iter()
            .all(|t| t.package.source == "cdn.npmmirror.com")
    );
    assert_eq!(
        cn.install_missing(&store, &[], plan.token, &|| false, &|_| {})
            .unwrap_err(),
        Issue::Stale
    );
    assert!(!root.exists());
    assert!(Inspection::discover(&store, &[root.parent().unwrap().to_owned()]).is_err());
}

#[test]
fn invalid_or_linked_tools_cannot_be_probed() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path()).unwrap();
    assert_eq!(store.unlock_vault(false), "ready");
    let root = store.runtime_root();
    fs::create_dir(&root).unwrap();
    for kind in [Component::Cli, Component::Node, Component::Npx] {
        let path = Package::current(kind).unwrap().path(&root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"unverified").unwrap();
    }
    assert!(
        Inspection::discover(&store, &[])
            .unwrap()
            .tools
            .iter()
            .all(|t| !t.ready)
    );
    #[cfg(unix)]
    {
        let linked = Store::open(&temp.path().join("linked")).unwrap();
        assert_eq!(linked.unlock_vault(false), "ready");
        std::os::unix::fs::symlink(root, linked.runtime_root()).unwrap();
        assert_eq!(
            Inspection::discover(&linked, &[]).unwrap_err(),
            Issue::Storage
        );
    }
}

#[test]
#[ignore = "requires the pinned mirror CLI, Node and npm archives; no network"]
fn fresh_profile_ignores_verified_tools_in_old_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let legacy = home.join("Library/Application Support/dev.zonecode.desktop");
    let old = Store::open(&legacy).unwrap();
    for (component, key) in [
        (Component::Cli, "ZONECODE_TEST_MIRROR_CLI"),
        (Component::Node, "ZONECODE_TEST_NODE_ARCHIVE"),
        (Component::Npx, "ZONECODE_TEST_NPM_ARCHIVE"),
    ] {
        let archive = PathBuf::from(env::var_os(key).unwrap());
        Package::for_region(component, Region::China)
            .unwrap()
            .replay(&old.runtime_root(), &archive)
            .unwrap();
    }
    assert_eq!(old.unlock_vault(false), "ready");
    assert!(Inspection::present(&old, &[]));
    let profile = Store::open_profile(&home).unwrap();
    let root = home.join(".zonecode/.runtime");
    assert_eq!(profile.runtime_root(), root);
    let plan = Inspection::discover(&profile, &[]).unwrap();
    assert!(plan.program.is_none() && plan.tools.iter().all(|t| !t.installed));
    assert!(!root.exists());
    assert!(Inspection::present(&old, &[]));
}

#[test]
#[ignore = "requires three pinned local release files; no network"]
fn private_toolchain_rechecks_all_three_and_reuses_valid_files() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let root = store.runtime_root();
    let plan = stage_fixture(&store).unwrap();
    let active = plan.program.unwrap();
    assert!(plan.tools.iter().all(|tool| tool.ready));
    assert!(Inspection::present(&store, &[]));
    let outside = tmp.path().join("example");
    assert_eq!(
        active.node_tools(&outside),
        Some((active.node.as_path(), active.npx.as_path()))
    );
    let command = active
        .command(tmp.path().join("example").as_path())
        .unwrap();
    assert_eq!(command.get_program(), active.cli);
    assert!(
        active.cli.starts_with(&root)
            && active.node.starts_with(&root)
            && active.npx.starts_with(&root)
    );
    let node = fs::read(&active.node).unwrap();
    fs::remove_file(&active.node).unwrap();
    let partial = Inspection::discover(&store, &[]).unwrap();
    assert!(
        partial.program.is_none()
            && partial.tools[0].ready
            && !partial.tools[1].ready
            && partial.tools[2].installed
            && !partial.tools[2].ready
    );
    assert!(active.command(&tmp.path().join("site")).is_none());
    let source = PathBuf::from(env::var_os("ZONECODE_TEST_NODE_ARCHIVE").unwrap());
    Package::current(Component::Node)
        .unwrap()
        .replay(&root, &source)
        .unwrap();
    assert_eq!(fs::read(&active.node).unwrap(), node);
    let dep = active.npx.parent().unwrap().join("npm-cli.js");
    fs::write(&dep, b"invalid").unwrap();
    let damaged = Inspection::discover(&store, &[]).unwrap();
    assert!(
        damaged.program.is_none()
            && damaged.tools[0].ready
            && damaged.tools[1].ready
            && !damaged.tools[2].ready
    );
    assert!(!Inspection::present(&store, &[]));
    let source = PathBuf::from(env::var_os("ZONECODE_TEST_NPM_ARCHIVE").unwrap());
    Package::current(Component::Npx)
        .unwrap()
        .replay(&root, &source)
        .unwrap();
    assert_eq!(
        Inspection::discover(&store, &[]).unwrap().program,
        Some(active.clone())
    );
    // A selected set that is gone or damaged no longer blocks the verified files of this build.
    store
        .save_runtime_seal(None, Uuid::new_v4(), &[1; 32])
        .unwrap();
    assert!(Inspection::present(&store, &[]));
    assert_eq!(
        Inspection::discover(&store, &[]).unwrap().program,
        Some(active)
    );
    println!(
        "private CLI, Node.js and npx: verified; missing Node and corrupt npm blocked; individual repairs passed"
    );
}

#[test]
#[ignore = "requires three pinned local release files; no network"]
fn verified_repair_only_opens_eligible_areas() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let [a, b, c] = ["active", "archive", "closed"].map(|name| {
        let folder = tmp.path().join(name);
        fs::create_dir(&folder).unwrap();
        store.register(&folder).unwrap().project_id
    });
    let mut startup = store.recover_open().unwrap();
    let runtimes = Runtimes::default();
    runtimes.restore(&store, &startup);
    assert_eq!(runtimes.states().len(), 6);
    assert!(
        runtimes
            .states()
            .iter()
            .all(|s| s.status == Status::Missing && s.pid.is_none())
    );
    for (id, action) in [(b, ProjectAction::Archive), (c, ProjectAction::Close)] {
        runtimes
            .project_action(&store, &mut startup, id, ProjectState::Open, action)
            .unwrap();
    }
    let previous_path = env::var_os("PATH");
    let program = stage_fixture(&store).unwrap().program.unwrap();
    let rows = runtimes
        .activate(&store, &startup, program.clone())
        .unwrap();
    assert!(rows.iter().all(|s| s.project_id == a));
    assert_eq!(rows.len(), 2);
    let deadline = Instant::now() + Duration::from_secs(24);
    while !runtimes.states().iter().all(|s| s.status == Status::Idle) {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(25));
    }
    let after = runtimes.activate(&store, &startup, program).unwrap();
    let ids = [Area::Main, Area::Parallel].map(|area| {
        let row = after.iter().find(|s| s.chat_area == area).unwrap();
        assert!(
            rows.iter()
                .any(|s| s.pid == row.pid && s.generation == row.generation)
        );
        assert!(
            store
                .session(a, area)
                .unwrap()
                .queue()
                .unwrap()
                .items
                .is_empty()
        );
        row.pid.unwrap()
    });
    assert_ne!(ids[0], ids[1]);
    assert_eq!(env::var_os("PATH"), previous_path);
    println!("all three verified; active={ids:?}, archived=0, closed=0, PATH unchanged");
}
