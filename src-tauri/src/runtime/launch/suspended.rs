//! Order the Windows startup boundary independently of the native bindings.
//! Only the launcher supplies these operations, never the caller of a desktop command.
use std::{io, process::Child, time::Instant};

/// Resolve before creating anything. Until assignment succeeds the child is
/// suspended but NOT protected by kill-on-close: retain its original handle.
pub(super) fn start<J, R>(
    resolve: impl FnOnce() -> io::Result<R>,
    create_suspended: impl FnOnce() -> io::Result<(Child, J)>,
    assign: impl FnOnce(&J, &Child) -> io::Result<()>,
) -> io::Result<(Child, J)>
where
    R: FnOnce(&Child) -> i32,
{
    let resume = resolve()?;
    let (mut child, job) = create_suspended()?;
    let started = assign(&job, &child).and_then(|()| {
        // NT_SUCCESS uses the signed NTSTATUS, not a Win32 BOOL or last error.
        if resume(&child) < 0 {
            return Err(io::Error::other("CLI resume failed"));
        }
        Ok(())
    });
    if let Err(error) = started {
        // Kill by the creation handle even if assignment failed. Closing our
        // private job also covers a partial resume. Never retry the launch.
        let _ = child.kill();
        drop(job);
        super::wait_for_exit(
            &mut child,
            Instant::now() + super::super::process::REAP_LIMIT,
        )?;
        return Err(error);
    }
    Ok((child, job))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::Cell,
        process::{Command, Stdio},
    };

    #[test]
    fn rh1_missing_export_never_creates_a_child() {
        let result = start(
            || Err::<fn(&Child) -> i32, _>(io::ErrorKind::NotFound.into()),
            || -> io::Result<(Child, ())> { panic!("spawned before resolving") },
            |_, _| panic!("assigned without a child"),
        );
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::NotFound);
    }

    // This portable fixture tests ordering and cleanup with real, separate
    // child handles. Only the Windows tests exercise OS-level suspension.
    fn idle(cwd: &std::path::Path) -> Child {
        let mut cmd = Command::new("node");
        cmd.current_dir(cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap());
        #[cfg(windows)]
        cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
        cmd.args([
            "-e",
            "process.stdin.resume();setTimeout(()=>process.exit(2),10000).unref()",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
    }

    struct PrivateJob<'a>(&'a Cell<usize>);
    impl Drop for PrivateJob<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn rh1_success_transfers_both_owners_after_assignment() {
        let dir = tempfile::tempdir().unwrap();
        for status in [0, 1] {
            let closes = Cell::new(0);
            let assigned = Cell::new(None);
            let resumed = Cell::new(false);
            let (mut child, job) = start(
                || {
                    Ok(|child: &Child| {
                        assert_eq!(assigned.get(), Some(child.id()));
                        resumed.set(true);
                        status
                    })
                },
                || Ok((idle(dir.path()), PrivateJob(&closes))),
                |_, child| {
                    assigned.set(Some(child.id()));
                    Ok(())
                },
            )
            .unwrap();
            assert!(resumed.get() && child.try_wait().unwrap().is_none());
            assert_eq!(closes.get(), 0);
            child.kill().unwrap();
            child.wait().unwrap();
            drop(job);
            assert_eq!(closes.get(), 1);
        }
    }

    #[test]
    fn rh1_assignment_and_resume_errors_retire_only_the_original_child() {
        let dir = tempfile::tempdir().unwrap();
        let mut peer = idle(dir.path());
        for bound in [false, true] {
            let closes = Cell::new(0);
            let assigned = Cell::new(None);
            let resumed = Cell::new(false);
            let result = start(
                || {
                    Ok(|child: &Child| {
                        assert_eq!(assigned.get(), Some(child.id()));
                        resumed.set(true);
                        i32::MIN
                    })
                },
                || Ok((idle(dir.path()), PrivateJob(&closes))),
                |_, child| {
                    assert_ne!(child.id(), peer.id());
                    if !bound {
                        return Err(io::ErrorKind::PermissionDenied.into());
                    }
                    assigned.set(Some(child.id()));
                    Ok(())
                },
            );
            let expected = if bound {
                io::ErrorKind::Other
            } else {
                io::ErrorKind::PermissionDenied
            };
            assert_eq!(result.err().unwrap().kind(), expected);
            assert_eq!(resumed.get(), bound);
            assert_eq!(closes.get(), 1);
            assert!(peer.try_wait().unwrap().is_none());
        }
        peer.kill().unwrap();
        peer.wait().unwrap();
    }
}
