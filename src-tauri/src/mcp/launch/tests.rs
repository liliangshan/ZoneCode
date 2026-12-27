use super::*;
use std::collections::HashMap;

struct Case {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    program: Program,
}

fn case() -> Case {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for dir in ["tools", "project", "home"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    let program = Program::fixture(&root.join("tools"));
    Case {
        _tmp: tmp,
        root,
        program,
    }
}

impl Case {
    fn command(
        &self,
        runner: Runner,
        env: &[(&str, &str)],
        refresh: bool,
    ) -> Result<Command, Issue> {
        let env = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let args = ["-y", "@fixture/server@1.2.3", "$(whoami)"].map(str::to_owned);
        command(
            &Service {
                runner: &runner,
                args: &args,
                env: &env,
                cwd: &self.root.join("project"),
                logs: &self.root.join("project/logs"),
            },
            &Host {
                program: Some(&self.program),
                home: &self.root.join("home"),
                refresh,
            },
        )
    }
}

fn variables(cmd: &Command) -> HashMap<String, String> {
    cmd.get_envs()
        .filter_map(|(k, v)| Some((k.to_str()?.into(), v?.to_str()?.into())))
        .collect()
}

#[test]
fn saved_arguments_run_unchanged_with_private_tools() {
    let case = case();
    let tools = case.root.join("tools");
    for runner in [Runner::Npx, Runner::Node] {
        let cmd = case.command(runner.clone(), &[], false).unwrap();
        assert_eq!(cmd.get_program(), tools.join("node"));
        let mut args: Vec<_> = cmd.get_args().collect();
        if runner == Runner::Npx {
            assert_eq!(args.remove(0), tools.join("npm/bin/npx-cli.js").as_os_str());
        }
        assert_eq!(args, ["-y", "@fixture/server@1.2.3", "$(whoami)"]);
        assert_eq!(cmd.get_current_dir(), Some(&*case.root.join("project")));
    }
    // The same checks as for the CLI: a replaced or missing tool is not started.
    fs::remove_file(tools.join("node")).unwrap();
    assert_eq!(
        case.command(Runner::Node, &[], false).err(),
        Some(Issue::Tools)
    );
}

#[test]
fn environment_is_minimal_and_configured_values_win() {
    let case = case();
    let env = variables(
        &case
            .command(Runner::Npx, &[("DB_HOST", "db")], false)
            .unwrap(),
    );
    let known = [
        "USER",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "TMPDIR",
        "HOME",
        "USERPROFILE",
        "PATH",
        "DB_HOST",
        "MCP_LOG_DIR",
        "PYTHONDONTWRITEBYTECODE",
    ];
    for name in env.keys() {
        assert!(
            cfg!(windows) || known.contains(&&**name) || name.starts_with("NPM_CONFIG_"),
            "{name}"
        );
    }
    assert_eq!(env["NPM_CONFIG_REGISTRY"], "https://registry.npmjs.org/");
    assert_eq!(env["PYTHONDONTWRITEBYTECODE"], "1");
    assert_eq!(env["NPM_CONFIG_PREFER_OFFLINE"], "true");
    assert!(!env.contains_key("NPM_CONFIG_PREFER_ONLINE"));
    assert!(env["NPM_CONFIG_CACHE"].starts_with(case.root.join("home").to_str().unwrap()));
    let path: Vec<_> = env::split_paths(&env["PATH"]).collect();
    assert_eq!(fs::read_dir(&path[0]).unwrap().count(), 1);
    let node = path[0].join(format!("node{}", env::consts::EXE_SUFFIX));
    assert!(same_file::is_same_file(node, case.root.join("tools/node")).unwrap());

    let env = variables(
        &case
            .command(
                Runner::Npx,
                &[
                    ("npm_config_registry", "https://npm.fixture.invalid/"),
                    ("MCP_LOG_DIR", "/custom/logs"),
                    ("PATH", "/custom/bin"),
                ],
                true,
            )
            .unwrap(),
    );
    assert_eq!(env["npm_config_registry"], "https://npm.fixture.invalid/");
    assert!(!env.contains_key("NPM_CONFIG_REGISTRY"));
    assert_eq!(env["MCP_LOG_DIR"], "/custom/logs");
    assert_eq!(env["NPM_CONFIG_PREFER_ONLINE"], "true");
    assert!(!env.contains_key("NPM_CONFIG_PREFER_OFFLINE"));
    // Private Node stays first; npx cannot run a package without it.
    assert_eq!(
        env::split_paths(&env["PATH"]).skip(1).collect::<Vec<_>>(),
        [PathBuf::from("/custom/bin")]
    );
}

#[cfg(unix)]
#[test]
fn external_path_is_explicit_and_arguments_stay_literal() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let case = case();
    let project = case.root.join("project");
    let dir = case.root.join("cli tools");
    fs::create_dir(&dir).unwrap();
    let tool = dir.join("fixture-mcp");
    let local = project.join("fixture-mcp");
    let write = |path: &Path| {
        fs::write(path, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    };
    write(&local);
    let lookup = |name: &str| {
        let path = env::join_paths([Path::new(""), Path::new("."), &project, &dir]).unwrap();
        case.command(
            Runner::parse(name).unwrap(),
            &[("PATH", path.to_str().unwrap()), ("MODE", "abc")],
            false,
        )
    };
    assert_eq!(lookup("fixture-mcp").unwrap_err(), Issue::Executable);
    symlink(&local, &tool).unwrap();
    assert_eq!(lookup("fixture-mcp").unwrap_err(), Issue::Executable);
    fs::remove_file(&tool).unwrap();
    fs::write(&tool, b"not executable").unwrap();
    assert_eq!(lookup("fixture-mcp").unwrap_err(), Issue::Executable);
    write(&tool);
    for name in ["fixture-mcp", tool.to_str().unwrap()] {
        let cmd = lookup(name).unwrap();
        assert_eq!(cmd.get_program(), tool);
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            ["-y", "@fixture/server@1.2.3", "$(whoami)"]
        );
        assert_eq!(cmd.get_current_dir(), Some(project.as_path()));
        let vars = variables(&cmd);
        assert_eq!(vars["PATH"], dir.to_str().unwrap());
        assert_eq!(vars["MODE"], "abc");
        assert!(!vars.contains_key("NPM_CONFIG_CACHE"));
        assert!(!vars.contains_key("CLAUDE_CONFIG_DIR"));
    }
    assert!(!case.root.join("home/bin").exists());
}

#[test]
fn repeated_starts_reuse_one_node_directory() {
    let case = case();
    for _ in 0..5 {
        case.command(Runner::Node, &[], false).unwrap();
    }
    let bin = case.root.join("home/bin");
    let dirs: Vec<_> = fs::read_dir(&bin).unwrap().collect();
    assert_eq!(dirs.len(), 1);
    // A link that points elsewhere is repaired before it is used.
    let link = dirs[0]
        .as_ref()
        .unwrap()
        .path()
        .join(format!("node{}", env::consts::EXE_SUFFIX));
    fs::remove_file(&link).unwrap();
    fs::write(&link, b"other").unwrap();
    case.command(Runner::Node, &[], false).unwrap();
    assert!(same_file::is_same_file(&link, case.root.join("tools/node")).unwrap());
}

#[test]
fn external_startup_errors_hide_values_from_arguments_and_environment() {
    let runner = Runner::External("fixture-mcp".into());
    let args = [
        "--token=fixture-value".to_string(),
        "other-value".to_string(),
    ];
    let env = BTreeMap::from([("API_KEY".into(), "test-value".into())]);
    let values = local_secrets(&runner, &args, &env);
    let diagnostic =
        crate::mcp::stdio::redact("--token=fixture-value other-value test-value", &values);
    assert_eq!(diagnostic, "--token=[redacted] [redacted] [redacted]");
}

#[test]
fn secrets_cover_sensitive_names_and_long_values_only() {
    let key = "-----BEGIN KEY-----\nMIIBOgIBAAJBAKj34GkxFhD9\n-----END KEY-----";
    let fields: Vec<_> = [
        ("DB_PASSWORD", "a\"b"),
        ("Authorization", "Bearer abc"),
        ("SSH_KEY", key),
        ("DB_HOST", "db.example.com"),
        ("ALLOW_DROP", "true"),
        ("PORT", "3306"),
        ("API_TOKEN", " "),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .into();
    let all = secrets(fields.iter().map(|(k, v)| (k, v)));
    for expected in [
        "a\"b",
        "a\\\"b",
        "Bearer abc",
        "abc",
        "MIIBOgIBAAJBAKj34GkxFhD9",
        "db.example.com",
    ] {
        assert!(all.iter().any(|s| s == expected), "{expected}");
    }
    assert!(
        !all.iter()
            .any(|s| s == "true" || s == "3306" || s.trim().is_empty())
    );
    assert!(all.windows(2).all(|w| w[0].len() >= w[1].len()));
}

/// A copy of an installed tool set. The one the user works with is never run or changed.
pub(crate) struct ToolSet {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    pub program: Program,
}

impl ToolSet {
    pub(crate) fn copied() -> Self {
        let source = std::env::var_os("ZONECODE_TEST_SET").expect("ZONECODE_TEST_SET");
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap().join("set");
        let mut copy = Command::new("/bin/cp");
        assert!(
            copy.arg("-Rp")
                .arg(source)
                .arg(&dir)
                .status()
                .unwrap()
                .success()
        );
        Self {
            program: Program::fixture(&dir),
            dir,
            _tmp: tmp,
        }
    }
    /// Every file with its time and size.
    pub(crate) fn state(&self) -> Vec<(PathBuf, std::time::SystemTime, u64)> {
        let mut rows = Vec::new();
        let mut pending = vec![self.dir.clone()];
        while let Some(folder) = pending.pop() {
            for row in fs::read_dir(folder).unwrap().map(Result::unwrap) {
                let meta = row.metadata().unwrap();
                if meta.is_dir() {
                    pending.push(row.path());
                } else {
                    rows.push((row.path(), meta.modified().unwrap(), meta.len()));
                }
            }
        }
        rows.sort();
        rows
    }
}
