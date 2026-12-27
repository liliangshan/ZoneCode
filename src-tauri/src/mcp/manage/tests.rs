//! Real processes and temporary projects. A script stands in for the private Node.js, and no
//! package, database or host is contacted.
use super::super::stdio::tests::members;
use super::*;
use crate::storage::{CloseIntent, CloseKind};
use std::{fs, os::unix::fs::PermissionsExt, sync::Arc, time::Instant};

const NODE: &str = "#!/bin/sh
case \"$1\" in *npx-cli.js) shift
  if [ \"$2\" = missing ]; then echo 'npm error code E404' >&2; exit 1; fi
  if [ \"$2\" = offline ]; then echo 'npm error code ENOTFOUND' >&2; exit 1; fi
  shift;;
esac
exec /usr/bin/python3 -I \"$@\"
";

pub(crate) struct Desk {
    _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub store: Store,
    pub project: Uuid,
    pub setting: Setting,
    pub services: Services,
    steps: Mutex<Vec<Step>>,
}

pub(crate) fn desk() -> Desk {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for dir in ["tools", "work"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    fs::write(root.join("tools/node"), NODE).unwrap();
    fs::set_permissions(root.join("tools/node"), fs::Permissions::from_mode(0o700)).unwrap();
    let store = Store::open(&root.join("data")).unwrap();
    assert_eq!(store.unlock_vault(false), "ready");
    Desk {
        project: store.register(&root.join("work")).unwrap().project_id,
        setting: Setting {
            program: Some(Program::fixture(&root.join("tools"))),
        },
        store,
        root,
        _tmp: tmp,
        services: Services::default(),
        steps: Mutex::default(),
    }
}

impl Desk {
    /// Every start appends its process ID to `starts`.
    pub(crate) fn content(&self, mode: &str, env: Value) -> String {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/fixtures/mcp-service.py"
        );
        let starts = self.root.join("starts");
        json!({"command":"node","args":[script, mode, starts],"env":env}).to_string()
    }
    pub(crate) fn starts(&self) -> Vec<u32> {
        fs::read_to_string(self.root.join("starts"))
            .unwrap_or_default()
            .lines()
            .map(|l| l.parse().unwrap())
            .collect()
    }
    pub(crate) fn revision(&self) -> String {
        self.services
            .list(&self.store, self.project)
            .unwrap()
            .revision
    }
    pub(crate) async fn save(
        &self,
        label: &str,
        content: String,
        preset: Option<Preset>,
        replace: bool,
    ) -> Result<Revision> {
        self.attempt(Uuid::new_v4(), label, content, preset, replace)
            .await
    }
    async fn attempt(
        &self,
        id: Uuid,
        label: &str,
        content: String,
        preset: Option<Preset>,
        replace: bool,
    ) -> Result<Revision> {
        self.steps.lock().unwrap().clear();
        let draft = Draft {
            label: label.into(),
            content,
            preset,
            replace,
        };
        let progress = |step| self.steps.lock().unwrap().push(step);
        self.services
            .save(
                &self.store,
                &self.setting,
                self.project,
                id,
                &self.revision(),
                draft,
                &progress,
            )
            .await
    }
    /// The process group of a started service has the ID of its first process.
    pub(crate) fn gone(&self) -> bool {
        self.starts().iter().all(|pid| members(*pid) == 0)
    }
}

#[tokio::test]
async fn a_service_is_saved_only_after_it_has_stopped() {
    let d = desk();
    let text = d.content("tools", json!({"A_PASSWORD":"fixture-pass"}));
    d.save("db", text.clone(), None, false).await.unwrap();
    assert_eq!(
        *d.steps.lock().unwrap(),
        [
            Step::Check,
            Step::Start,
            Step::List,
            Step::Close,
            Step::Save
        ]
    );
    assert_eq!(d.starts().len(), 1);
    assert!(d.gone());
    let list = d.services.list(&d.store, d.project).unwrap();
    let row = &list.rows[0];
    assert_eq!((&*row.label, row.kind, row.tools), ("db", "node", 4));
    assert!(row.enabled && row.ready && row.failure.is_none());
    assert!(
        !serde_json::to_string(&list)
            .unwrap()
            .contains("fixture-pass")
    );
    assert_eq!(d.services.content(&d.store, d.project, "db").unwrap(), text);

    // Switches, details and opening the list never start anything.
    let at = |on, tool: Option<&str>| {
        d.services
            .switch(&d.store, d.project, &d.revision(), "db", on, tool, false)
    };
    at(false, Some("write")).unwrap();
    at(false, None).unwrap();
    assert!(at(false, Some("unknown")).is_err());
    let detail = d
        .services
        .detail(&d.store, d.project, "db")
        .unwrap()
        .unwrap();
    let on: Vec<_> = detail.tools.iter().map(|t| (&*t.name, t.enabled)).collect();
    assert_eq!(
        on,
        [
            ("read", true),
            ("write", false),
            ("twice", true),
            ("broken", true)
        ]
    );
    at(true, Some("write")).unwrap();
    assert!(!d.services.list(&d.store, d.project).unwrap().rows[0].enabled);
    assert_eq!(d.starts().len(), 1);

    let logs = d.root.join("work/.LLSOAI/zonecode-mcp/logs/db");
    fs::write(logs.join("today.log"), "x").unwrap();
    d.services.clear_logs(&d.store, d.project, "db").unwrap();
    assert!(!logs.exists());
    d.services
        .remove(&d.store, d.project, &d.revision(), "db")
        .unwrap();
    assert!(
        d.services
            .list(&d.store, d.project)
            .unwrap()
            .rows
            .is_empty()
    );
}

#[tokio::test]
async fn a_failure_at_any_step_keeps_the_old_service() {
    let d = desk();
    let good = d.content("tools", json!({}));
    let kept = d.save("db", good.clone(), None, false).await.unwrap();
    let starts = d.starts().len();
    // Refused before anything runs.
    for (label, content, replace, code) in [
        ("db", good.clone(), false, Code::Storage(Fault::Duplicate)),
        ("DB", good.clone(), false, Code::Storage(Fault::Duplicate)),
        ("other", good.clone(), true, Code::Storage(Fault::Missing)),
        ("a__b", good.clone(), false, Code::Storage(Fault::Label)),
        ("x", "{".into(), false, Code::Refusal(Refusal::Json)),
        (
            "x",
            r#"{"command":"docker run","args":["image"]}"#.into(),
            false,
            Code::Refusal(Refusal::Command),
        ),
    ] {
        let failure = d.save(label, content, None, replace).await.unwrap_err();
        assert_eq!((failure.step, failure.code), (Step::Check, code));
    }
    assert_eq!(d.starts().len(), starts);

    let missing = json!({"command":"npx","args":["-y","missing"]}).to_string();
    let offline = json!({"command":"npx","args":["-y","offline"]}).to_string();
    for (content, step, code) in [
        (
            d.content("modern", json!({})),
            Step::Start,
            Code::Transport(Issue::Version),
        ),
        (
            json!({"command":"node","args":["/nowhere.py"]}).to_string(),
            Step::Start,
            Code::Transport(Issue::Exited),
        ),
        (
            json!({"command":"missing-fixture-mcp","env":{"PATH":"/no-such-directory"}})
                .to_string(),
            Step::Start,
            Code::Transport(Issue::Executable),
        ),
        (missing, Step::Start, Code::Flow(Problem::Package)),
        (offline, Step::Start, Code::Flow(Problem::Source)),
        (
            json!({"url":"http://localhost:1/"}).to_string(),
            Step::Start,
            Code::Transport(Issue::Invalid),
        ),
        (
            json!({"url":"http://127.0.0.1:1/"}).to_string(),
            Step::Start,
            Code::Transport(Issue::Offline),
        ),
    ] {
        for (label, replace) in [("db", true), ("new", false)] {
            let failure = d
                .save(label, content.clone(), None, replace)
                .await
                .unwrap_err();
            assert_eq!((failure.step, failure.code), (step, code), "{content}");
            assert_eq!(d.revision(), kept);
        }
    }
    assert!(d.gone());
    assert_eq!(d.services.content(&d.store, d.project, "db").unwrap(), good);
    assert!(!d.root.join("work/.LLSOAI/zonecode-mcp/logs/new").exists());

    // The configuration changed in another window while this one was testing.
    let stale = d
        .services
        .save(
            &d.store,
            &d.setting,
            d.project,
            Uuid::new_v4(),
            "old",
            Draft {
                label: "new".into(),
                content: good,
                preset: None,
                replace: false,
            },
            &|_| {},
        )
        .await
        .unwrap_err();
    assert_eq!(stale.code, Code::Storage(Fault::Conflict));
}

#[tokio::test]
async fn templates_must_reach_their_server() {
    let d = desk();
    let ssh = json!({"SSH_HOST":"h","SSH_USERNAME":"u","SSH_PASSWORD":"fixture-pass",
        "SSH_HOST_FINGERPRINT":"SHA256:x"});
    let sql =
        json!({"MSSQL_SERVER":"h","MSSQL_USER":"u","MSSQL_PASSWORD":"p","MSSQL_DATABASE":"d"});
    for (mode, preset, env, reason) in [
        (
            "mysql",
            Preset::Mysql,
            json!({"MYSQL_HOST":"h","MYSQL_USER":"u"}),
            "access denied",
        ),
        ("mssql", Preset::Mssql, sql, "access denied"),
        ("ssh", Preset::Ssh, ssh, "bad login [redacted]"),
        ("redis", Preset::Redis, json!({"HOST":"h"}), "refused"),
    ] {
        let failure = d
            .save(mode, d.content(mode, env.clone()), Some(preset), false)
            .await
            .unwrap_err();
        assert_eq!(
            (failure.step, failure.code),
            (Step::Test, Code::Flow(Problem::Connection)),
            "{mode}"
        );
        assert!(failure.detail.contains(reason), "{}", failure.detail);
        assert!(!failure.detail.contains("fixture-pass"));
        let mut env = env;
        env["REACHABLE"] = json!("true");
        d.save(mode, d.content(mode, env), Some(preset), false)
            .await
            .unwrap();
    }
    assert!(d.gone());
    let rows = d.services.list(&d.store, d.project).unwrap().rows;
    let presets: Vec<_> = rows.iter().map(|r| r.preset.clone().unwrap()).collect();
    assert_eq!(presets, ["mssql", "mysql", "redis", "ssh"]);
}

#[tokio::test]
async fn cancelling_stops_the_process_and_saves_nothing() {
    let d = desk();
    let id = Uuid::new_v4();
    let content = d.content("deaf", json!({}));
    let save = d.attempt(id, "db", content.clone(), None, false);
    let cancel = async {
        while d.starts().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let busy = d
            .services
            .begin(Uuid::new_v4(), d.project, "DB")
            .err()
            .unwrap();
        assert_eq!(busy.code, Code::Flow(Problem::Busy));
        d.services.cancel(Uuid::new_v4());
        d.services.cancel(id);
    };
    let (failure, ()) = tokio::join!(save, cancel);
    assert_eq!(failure.unwrap_err().code, Code::Flow(Problem::Cancelled));
    assert!(d.gone());
    assert!(d.revision().is_empty());
    assert!(d.services.active().running.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_the_project_or_the_app_ends_a_running_test() {
    let d = Arc::new(desk());
    let start = |label: &'static str| {
        let d = d.clone();
        let content = d.content("deaf", json!({}));
        tokio::spawn(async move { d.save(label, content, None, false).await })
    };
    let first = start("one");
    while d.starts().is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let second = start("two");
    while d.starts().len() < 2 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let started = Instant::now();
    d.services.shutdown();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(d.gone());
    for task in [first, second] {
        let failure = task.await.unwrap().unwrap_err();
        assert_eq!(failure.code, Code::Flow(Problem::Cancelled));
    }
    let late = d.save("three", d.content("tools", json!({})), None, false);
    assert_eq!(late.await.unwrap_err().code, Code::Flow(Problem::Busy));

    let d = desk();
    let save = d.save("db", d.content("deaf", json!({})), None, false);
    let close = async {
        while d.starts().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let intent = CloseIntent {
            kind: CloseKind::Close,
            token: Uuid::new_v4(),
        };
        d.store.gate(d.project, intent).unwrap();
    };
    let (failure, ()) = tokio::join!(save, close);
    let failure = failure.unwrap_err();
    assert_eq!(failure.code, Code::Flow(Problem::Cancelled));
    assert!(d.gone());
}

#[tokio::test]
async fn a_retest_updates_the_snapshot_or_reports_why_not() {
    let d = desk();
    let script = d.root.join("work/server.py");
    let source = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/mcp-service.py"
    );
    fs::copy(source, &script).unwrap();
    // A relative path is resolved in the workspace.
    let content = json!({"command":"node","args":["server.py","tools"]}).to_string();
    let first = d.save("db", content, None, false).await.unwrap();
    let retest = async |at: &str| {
        d.services
            .retest(
                &d.store,
                &d.setting,
                d.project,
                Uuid::new_v4(),
                at,
                "db",
                &|_| {},
            )
            .await
    };
    let text = fs::read_to_string(&script).unwrap();
    fs::write(&script, text.replace("'write'", "'store'")).unwrap();
    let second = retest(&first).await.unwrap();
    assert_ne!(first, second);
    let detail = d.services.detail(&d.store, d.project, "db").unwrap();
    assert!(detail.unwrap().tools.iter().any(|t| t.name == "store"));

    fs::write(&script, "raise SystemExit('broken')").unwrap();
    assert!(retest(&second).await.is_err());
    let list = d.services.list(&d.store, d.project).unwrap();
    assert_eq!((list.revision, list.rows[0].tools), (second.clone(), 4));
    let shown = list.rows[0].failure.clone().unwrap();
    assert!(shown.detail.contains("broken"));
    fs::write(&script, text).unwrap();
    retest(&second).await.unwrap();
    assert!(
        d.services.list(&d.store, d.project).unwrap().rows[0]
            .failure
            .is_none()
    );
}

/// The four published packages against a closed local port. Downloads into a temporary cache.
#[tokio::test]
#[ignore = "requires ZONECODE_TEST_SET, an installed private tool set, and network access"]
async fn real_packages_that_cannot_connect_are_not_saved() {
    let mut d = desk();
    let set = super::super::launch::tests::ToolSet::copied();
    let before = set.state();
    d.setting = Setting {
        program: Some(set.program.clone()),
    };
    let host = "127.0.0.1";
    let cases = [
        (
            "ssh",
            "ssh",
            Preset::Ssh,
            json!({"SSH_HOST":host,"SSH_PORT":"1","SSH_USERNAME":"u",
            "SSH_PASSWORD":"fixture-pass","SSH_SKIP_HOST_VERIFICATION":"true"}),
        ),
        (
            "mysql",
            "mysql",
            Preset::Mysql,
            json!({"MYSQL_HOST":host,"MYSQL_PORT":"1",
            "MYSQL_USER":"u","MYSQL_PASSWORD":"fixture-pass"}),
        ),
        (
            "mssql",
            "mssqlserver",
            Preset::Mssql,
            json!({"MSSQL_SERVER":host,"MSSQL_PORT":"1",
            "MSSQL_USER":"u","MSSQL_PASSWORD":"fixture-pass","MSSQL_DATABASE":"d"}),
        ),
        (
            "redis",
            "redis",
            Preset::Redis,
            json!({"HOST":host,"PORT":"1","PASSWORD":"fixture-pass"}),
        ),
    ];
    for (label, package, preset, env) in cases {
        let started = Instant::now();
        let content = json!({"command":"npx",
            "args":["-y", format!("@liangshanli/mcp-server-{package}")],"env":env});
        let failure = d
            .save(label, content.to_string(), Some(preset), false)
            .await
            .unwrap_err();
        println!(
            "{label}: {:?} {:?} after {:?}\n{}\n",
            failure.step,
            failure.code,
            started.elapsed(),
            failure.detail.chars().take(500).collect::<String>()
        );
        assert_eq!(failure.code, Code::Flow(Problem::Connection), "{label}");
        assert!(!failure.detail.contains("fixture-pass"));
        assert!(d.revision().is_empty());
    }
    assert_eq!(set.state(), before);
    let left = std::process::Command::new("/bin/ps")
        .args(["-axo", "command="])
        .output();
    let left = String::from_utf8_lossy(&left.unwrap().stdout).into_owned();
    let cache = d.store.mcp_home().unwrap();
    assert!(!left.contains(cache.to_str().unwrap()));
}

/// Search every file below a directory for one value, whatever the file is called.
fn files_with(dir: &std::path::Path, secret: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_with(&path, secret));
        } else if String::from_utf8_lossy(&fs::read(&path).unwrap()).contains(secret) {
            found.push(path);
        }
    }
    found
}

#[tokio::test]
async fn passwords_never_reach_a_file_and_git_sees_nothing() {
    let d = desk();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("/usr/bin/git")
            .args(args)
            .current_dir(d.root.join("work"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    git(&["init", "-q"]);
    let env = |ok: &str| {
        json!({"SSH_HOST":"h","SSH_USERNAME":"u","SSH_PASSWORD":"fixture-pass-7319",
            "SSH_HOST_FINGERPRINT":"SHA256:x","REACHABLE":ok})
    };
    // The refused login repeats the password in its error text.
    let refused = d.save(
        "ssh",
        d.content("ssh", env("false")),
        Some(Preset::Ssh),
        false,
    );
    assert!(refused.await.is_err());
    d.save(
        "ssh",
        d.content("ssh", env("true")),
        Some(Preset::Ssh),
        false,
    )
    .await
    .unwrap();
    let logs = d.root.join("work/.LLSOAI/zonecode-mcp/logs/ssh/today.log");
    fs::write(logs, "service log").unwrap();
    assert_eq!(
        files_with(&d.root, "fixture-pass-7319"),
        Vec::<PathBuf>::new()
    );
    assert_eq!(git(&["status", "--porcelain", "--untracked-files=all"]), "");
}

#[tokio::test]
async fn a_copy_is_tested_in_the_other_workspace_first() {
    let d = desk();
    let text = d.content("tools", json!({"A_PASSWORD":"fixture-pass"}));
    d.save("db", text.clone(), None, false).await.unwrap();
    fs::create_dir(d.root.join("other")).unwrap();
    let other = d.store.register(&d.root.join("other")).unwrap().project_id;
    let copy = |label: &'static str| {
        let id = Uuid::new_v4();
        d.services
            .copy(&d.store, &d.setting, d.project, label, other, id, &|_| {})
    };
    copy("db").await.unwrap();
    assert_eq!(d.starts().len(), 2);
    assert!(d.gone());
    assert_eq!(d.services.content(&d.store, other, "db").unwrap(), text);
    assert!(files_with(&d.root.join("other"), "fixture-pass").is_empty());
    // An existing service is never replaced, and an unknown one is named.
    for (label, fault) in [("db", Fault::Duplicate), ("none", Fault::Missing)] {
        assert_eq!(copy(label).await.unwrap_err().code, Code::Storage(fault));
    }
    assert_eq!(d.starts().len(), 2);
    assert_eq!(d.services.content(&d.store, d.project, "db").unwrap(), text);
}
