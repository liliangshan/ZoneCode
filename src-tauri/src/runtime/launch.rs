//! Start only the verified native executable. Shell commands are CLI tool calls, not launch arguments.
use super::{Failure, Key};
use std::{
    env, io,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// Native launch identity. The profile, checked installation and context never come from the webview.
pub(super) struct Launch<'a> {
    pub program: Option<&'a super::environment::Program>,
    pub key: Key,
    pub cwd: &'a Path,
    pub profile: &'a Path,
    pub session: Uuid,
    pub resume: bool,
    pub permission: crate::storage::Permission,
}

/// Tool discovery and permission are separate. Keep the question pipe in both
/// modes; the ability to switch later is not an initial grant.
pub(super) fn permission_args(mode: crate::storage::Permission) -> &'static [&'static str] {
    match mode {
        crate::storage::Permission::BypassPermissions => &["--dangerously-skip-permissions"],
        crate::storage::Permission::AcceptEdits => &[
            "--permission-mode",
            "acceptEdits",
            "--allow-dangerously-skip-permissions",
        ],
    }
}

#[cfg(test)]
#[test]
fn restricted_launch_can_switch_but_does_not_start_in_bypass() {
    use crate::storage::Permission::{AcceptEdits, BypassPermissions};
    assert_eq!(
        permission_args(AcceptEdits),
        [
            "--permission-mode",
            "acceptEdits",
            "--allow-dangerously-skip-permissions"
        ]
    );
    assert_eq!(
        permission_args(BypassPermissions),
        ["--dangerously-skip-permissions"]
    );
}

/// Use the desktop process's search path for CLI tools, not for resolving the
/// private CLI itself. Empty/relative entries would execute files from the project.
fn tool_dir(path: &Path, excluded: &[&Path]) -> Option<PathBuf> {
    if !path.is_absolute() || excluded.iter().any(|root| path.starts_with(root)) {
        return None;
    }
    let real = path.canonicalize().ok()?;
    (real.is_dir() && !excluded.iter().any(|root| real.starts_with(root))).then_some(real)
}

/// Shared discovery for developer tools and explicitly configured local MCP executables.
pub(crate) fn tool_dirs(
    inherited: &std::ffi::OsStr,
    home: Option<&Path>,
    excluded: &[&Path],
    add_defaults: bool,
) -> Vec<PathBuf> {
    let mut candidates: Vec<_> = env::split_paths(inherited).collect();
    if add_defaults {
        // Finder/LaunchServices commonly supplies only the system directories.
        if let Some(home) = home {
            candidates.push(home.join(".local/bin"));
            candidates.push(home.join(".cargo/bin"));
        }
        if let Some(cargo) = env::var_os("CARGO_HOME") {
            candidates.push(PathBuf::from(cargo).join("bin"));
        }
        #[cfg(unix)]
        candidates.extend(
            [
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/usr/bin",
                "/bin",
                "/usr/sbin",
                "/sbin",
            ]
            .map(PathBuf::from),
        );
        #[cfg(windows)]
        {
            if let Some(root) = env::var_os("SystemRoot").map(PathBuf::from) {
                candidates.extend([root.join("System32"), root]);
            }
            if let Some(root) = env::var_os("ProgramFiles").map(PathBuf::from) {
                candidates.extend([
                    root.join("Git/cmd"),
                    root.join("Git/bin"),
                    root.join("nodejs"),
                ]);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    candidates.retain(|dir| tool_dir(dir, excluded).is_some_and(|real| seen.insert(real)));
    candidates
}

fn development_env(
    cmd: &mut Command,
    plan: &Launch<'_>,
    inherited: &std::ffi::OsStr,
    home: Option<&Path>,
) -> Result<(), Failure> {
    let excluded = [plan.cwd, plan.profile];
    let candidates = tool_dirs(inherited, home, &excluded, true);
    #[cfg(windows)]
    cmd.env("PATHEXT", ".COM;.EXE;.BAT;.CMD");
    if candidates.is_empty() {
        return Err(Failure::Preparation);
    }
    cmd.env(
        "PATH",
        env::join_paths(candidates).map_err(|_| Failure::Preparation)?,
    );
    // Rustup's cargo proxy needs its toolchains even though HOME is isolated.
    // Do not inherit CARGO_HOME, npm auth, shell startup files, or provider keys.
    if let Some(rustup) = env::var_os("RUSTUP_HOME")
        .map(PathBuf::from)
        .or_else(|| home.map(|p| p.join(".rustup")))
        && tool_dir(&rustup, &excluded).is_some()
    {
        cmd.env("RUSTUP_HOME", rustup);
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn shell_search_path_is_child_only_and_not_project_relative() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let cwd = root.join("project");
    let profile = root.join("profile");
    let bin = root.join("developer tools");
    let cargo = root.join(".cargo/bin");
    let project_bin = cwd.join("bin");
    for folder in [&profile, &bin, &cargo, &project_bin] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let plan = Launch {
        program: None,
        key: (Uuid::new_v4(), crate::storage::Area::Main),
        cwd: &cwd,
        profile: &profile,
        session: Uuid::new_v4(),
        resume: false,
        permission: crate::storage::Permission::AcceptEdits,
    };
    let alias = root.join("project-alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&project_bin, &alias).unwrap();
    let inherited = env::join_paths([
        Path::new(""),
        Path::new("."),
        Path::new("relative"),
        &cwd,
        &project_bin,
        &alias,
        &profile,
        &bin,
        &bin,
    ])
    .unwrap();
    let prior = env::var_os("PATH");
    let mut cmd = Command::new("unused");
    cmd.env_clear();
    development_env(&mut cmd, &plan, &inherited, Some(&root)).unwrap();
    let path = cmd
        .get_envs()
        .find_map(|(k, v)| if k == "PATH" { v } else { None })
        .unwrap();
    let entries: Vec<_> = env::split_paths(path).collect();
    assert_eq!(entries[0], bin);
    assert_eq!(entries.iter().filter(|p| *p == &bin).count(), 1);
    assert!(entries.contains(&cargo));
    assert!(entries.iter().all(|p| p.is_absolute()
        && !p.starts_with(&cwd)
        && !p.starts_with(&profile)
        && p != &alias));
    assert_eq!(env::var_os("PATH"), prior);
}

/// Start the isolated stream-json process without inherited credentials, hooks or automatic MCP servers.
pub(super) fn command(plan: &Launch<'_>) -> Result<Command, Failure> {
    let mut cmd = plan
        .program
        .and_then(|program| program.command(plan.cwd))
        .ok_or(Failure::Missing)?;
    cmd.env_clear();
    for key in [
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "TMPDIR",
        "LANG",
        "LC_ALL",
    ] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    development_env(
        &mut cmd,
        plan,
        &env::var_os("PATH").unwrap_or_default(),
        env::home_dir().as_deref(),
    )?;
    cmd.env("HOME", plan.profile)
        .env("USERPROFILE", plan.profile)
        .env("CLAUDE_CONFIG_DIR", plan.profile)
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        // Keep the per-request CLI attribution block out of the cacheable system prefix.
        .env("CLAUDE_CODE_ATTRIBUTION_HEADER", "0")
        .env("DISABLE_AUTOUPDATER", "1")
        // Newer CLIs hide TodoWrite by default. The task list panel is built on it.
        .env("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1")
        .env("CLAUDE_CODE_ENABLE_TASKS", "0")
        // The area scheduler owns automatic compaction; CLI-initiated summaries have no bound route.
        .env("DISABLE_AUTO_COMPACT", "1")
        // The relay owns only the live parent execution. Detached agents cannot
        // safely start new requests after that execution has been settled.
        .env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1")
        .env("ANTHROPIC_MAX_RETRIES", "0")
        .env("CLAUDE_CODE_MAX_RETRIES", "0")
        // Leave built-in tools to the installed CLI, including on resume. Keep
        // stdio questions, private settings, disabled hooks and strict MCP.
        .args([
            "--settings",
            // The CLI skips its question with full access, except for what is listed here.
            r#"{"disableAllHooks":true,"permissions":{"ask":["mcp__llsccaiBrowser__browser_upload"]}}"#,
            "--print",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool",
            "stdio",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--setting-sources",
            "",
            "--strict-mcp-config",
        ])
        .args(permission_args(plan.permission))
        .arg(if plan.resume {
            "--resume"
        } else {
            "--session-id"
        })
        .arg(plan.session.to_string());
    Ok(cmd)
}

/// Keep the group leader unreaped until the last group signal. No caller can
/// take the Child, supply a PID, or try_wait away that ownership proof.
pub(crate) struct Launched {
    child: Child,
    #[cfg(windows)]
    job: job::Job,
    signalled: bool,
    reaped: bool,
}

pub(super) fn spawn(mut cmd: Command, cwd: &Path) -> Result<Launched, Failure> {
    cmd.current_dir(cwd).stderr(Stdio::null());
    spawn_owned(cmd).map_err(|_| Failure::Spawn)
}

/// The CLI and local MCP services share this process tree ownership. The caller has
/// already chosen the working directory and whether errors are discarded or read.
pub(crate) fn spawn_owned(mut cmd: Command) -> io::Result<Launched> {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::CommandExt;
        // setpgid(0, 0) runs before exec. Failure aborts spawn, never fall
        // back to signalling a group inherited from the desktop.
        cmd.process_group(0);
    }
    #[cfg(windows)]
    let (child, job) = job::spawn(cmd)?;
    #[cfg(not(windows))]
    let child = cmd.spawn()?;
    Ok(Launched {
        child,
        #[cfg(windows)]
        job,
        signalled: false,
        reaped: false,
    })
}

impl Launched {
    pub(crate) fn id(&self) -> u32 {
        self.child.id()
    }

    pub(crate) fn stderr(&mut self) -> Option<std::process::ChildStderr> {
        self.child.stderr.take()
    }

    pub(crate) fn pipes(&mut self) -> Result<(ChildStdin, ChildStdout), Failure> {
        Ok((
            self.child.stdin.take().ok_or(Failure::Spawn)?,
            self.child.stdout.take().ok_or(Failure::Spawn)?,
        ))
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn exited(&mut self) -> io::Result<bool> {
        if self.reaped {
            return Ok(true);
        }
        // SAFETY: waitid examines only this direct child. WNOWAIT reserves
        // the original ID even if stdout is still held open by another writer.
        let mut info = unsafe { std::mem::zeroed::<libc::siginfo_t>() };
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        loop {
            if unsafe { libc::waitid(libc::P_PID, self.id(), &mut info, flags) } == 0 {
                return Ok(info.si_pid != 0);
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn exited(&mut self) -> io::Result<bool> {
        self.child.try_wait().map(|status| status.is_some())
    }

    /// True once the leader and every member of its group are gone. Nothing is signalled.
    pub(crate) fn finished(&mut self) -> bool {
        if !self.exited().unwrap_or(false) {
            return false;
        }
        #[cfg(target_os = "macos")]
        if !self.reaped && !self.signalled {
            // The waitable leader reserves the group ID until reap().
            return i32::try_from(self.id())
                .is_ok_and(|group| vacant_group(group, Some(libc::EPERM)));
        }
        true
    }

    /// Ask the whole group to stop. Windows has no equivalent for a process without a
    /// console, so its Job is closed by terminate() instead.
    pub(crate) fn request_stop(&mut self) {
        #[cfg(target_os = "macos")]
        if !self.signalled
            && !self.reaped
            && self.exited().is_ok()
            && let Some(group) = i32::try_from(self.id()).ok().filter(|id| *id > 1)
        {
            // SAFETY: same ownership as terminate(): our own group, whose leader has not
            // been reaped. The final group signal stays with terminate().
            unsafe { libc::kill(-group, libc::SIGTERM) };
        }
    }

    /// Stop every remaining holder of the private pipes before reaping. This
    /// may also be called by the exit observer to allow buffered frames to drain.
    pub(super) fn terminate(&mut self) -> io::Result<()> {
        if self.signalled {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            self.exited()?; // verify this is still our waitable child
            let group = i32::try_from(self.id())
                .ok()
                .filter(|id| *id > 1)
                .ok_or(io::ErrorKind::InvalidInput)?;
            // SAFETY: only spawn constructs Launched, always with its own
            // process group. No wait/reuse before this single group signal.
            if unsafe { libc::kill(-group, libc::SIGKILL) } != 0 {
                let error = io::Error::last_os_error();
                // Darwin can return EPERM when a graceful EOF leaves only the
                // waitable zombie. Never accept a permission error for a live
                // leader, a group with another member, or an ambiguous lookup.
                if !self.exited()? || !vacant_group(group, error.raw_os_error()) {
                    return Err(error);
                }
            }
        }
        #[cfg(windows)]
        self.job.terminate()?;
        #[cfg(not(any(target_os = "macos", windows)))]
        if !self.exited()? {
            self.child.kill()?;
        }
        self.signalled = true;
        Ok(())
    }

    pub(crate) fn reap(&mut self, until: Instant) -> io::Result<()> {
        self.terminate()?;
        if !self.reaped {
            wait_for_exit(&mut self.child, until)?;
            self.reaped = true;
        }
        Ok(())
    }
}

/// `Child` itself does not stop or wait on drop. Cover even an unwind before
/// Process takes ownership. A successful explicit reap is never repeated.
impl Drop for Launched {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.reap(Instant::now() + super::process::REAP_LIMIT);
        }
    }
}

/// Only after WNOWAIT proved the original leader exited. Two entries suffice
/// to reject a second member, including a longer list truncated to our buffer.
#[cfg(target_os = "macos")]
pub(super) fn vacant_group(group: libc::pid_t, error: Option<i32>) -> bool {
    match error {
        Some(libc::ESRCH) => true,
        Some(libc::EPERM) => {
            let mut members = [0 as libc::pid_t; 2];
            // SAFETY: the caller owns this unreaped group. The aligned buffer is
            // writable for the exact byte count supplied. No returned ID is signalled.
            let count = unsafe {
                libc::proc_listpgrppids(
                    group,
                    members.as_mut_ptr().cast(),
                    size_of_val(&members) as i32,
                )
            };
            count == 1 && members[0] == group
        }
        _ => false,
    }
}

fn wait_for_exit(child: &mut Child, until: Instant) -> io::Result<()> {
    while child.try_wait()?.is_none() {
        if Instant::now() >= until {
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

/// Memory of every process in a group, counted like Activity Monitor does.
#[cfg(target_os = "macos")]
pub(crate) fn group_memory(group: u32) -> Option<u64> {
    let mut members = [0 as libc::pid_t; 64];
    // SAFETY: the kernel writes at most the given number of bytes to this buffer.
    let count = unsafe {
        libc::proc_listpgrppids(
            group.try_into().ok()?,
            members.as_mut_ptr().cast(),
            size_of_val(&members) as i32,
        )
    };
    let count = usize::try_from(count).ok()?.min(members.len());
    let mut total = 0;
    for pid in &members[..count] {
        let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
        // SAFETY: the flavor matches the struct that the kernel fills in.
        let failed =
            unsafe { libc::proc_pid_rusage(*pid, libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast()) };
        if failed == 0 {
            // SAFETY: every bit pattern of this plain struct is valid.
            total += unsafe { info.assume_init() }.ri_phys_footprint;
        }
    }
    (total > 0).then_some(total)
}

/// Not measured on other systems yet. The interface says so.
#[cfg(not(target_os = "macos"))]
pub(crate) fn group_memory(_: u32) -> Option<u64> {
    None
}

#[cfg(windows)]
mod job;
#[cfg(any(windows, test))]
mod suspended;

/// Obtain the child's actual cwd from the Darwin kernel before admitting an idle process.
#[cfg(target_os = "macos")]
pub(super) fn observed_cwd(pid: u32, _: &Path) -> Option<PathBuf> {
    use std::{ffi::OsStr, mem::MaybeUninit, os::unix::ffi::OsStrExt};
    let mut info = MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = size_of::<libc::proc_vnodepathinfo>() as i32;
    // SAFETY: proc_pidinfo writes at most `size` bytes to this correctly sized native struct.
    let bytes = unsafe {
        libc::proc_pidinfo(
            pid.try_into().ok()?,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if bytes != size {
        return None;
    }
    // SAFETY: the complete C struct was supplied by the kernel; use only its fixed-size path buffer.
    let raw = unsafe { info.assume_init() }.pvi_cdir.vip_path;
    let path: Vec<_> = raw
        .into_iter()
        .flatten()
        .take_while(|c| *c != 0)
        .map(|c| c as u8)
        .collect();
    Path::new(OsStr::from_bytes(&path)).canonicalize().ok()
}

/// Read the Linux process link, not the parent shell directory.
#[cfg(target_os = "linux")]
pub(super) fn observed_cwd(pid: u32, _: &Path) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// Windows CreateProcess receives the explicit absolute lpCurrentDirectory. Cross-check system/init when available.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn observed_cwd(_: u32, launched: &Path) -> Option<PathBuf> {
    launched.canonicalize().ok()
}
