//! Native Windows only: real suspended children and private Jobs. The fixture
//! writes a single marker when user code starts, then waits on its private pipe.
use super::*;
use crate::runtime::launch::{suspended::start, wait_for_exit};
use std::{
    cell::Cell,
    os::windows::io::AsHandle,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{STATUS_UNSUCCESSFUL, WAIT_OBJECT_0},
    System::{JobObjects::IsProcessInJob, Threading::WaitForSingleObject},
};

fn fixture(dir: &Path) -> Command {
    let mut cmd = Command::new("node");
    cmd.env_clear()
        .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
        .env("PATH", std::env::var_os("PATH").unwrap())
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["-e", "require('node:fs').writeFileSync('started','1',{flag:'wx'});process.stdin.resume();setTimeout(()=>process.exit(2),10000).unref()"]);
    cmd
}

fn member(job: &Job, child: &Child) -> io::Result<bool> {
    let mut inside = 0;
    // SAFETY: these borrows hold both handles until the output has been written.
    if unsafe { IsProcessInJob(child.as_raw_handle(), job.0.as_raw_handle(), &mut inside) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(inside != 0)
}

#[test]
fn rh1_windows_private_job_runs_only_after_binding() {
    fn owned<T: Send + Sync>() {}
    owned::<Job>();
    let dir = tempfile::tempdir().unwrap();
    let (mut child, job) = spawn(fixture(dir.path())).unwrap();
    assert!(member(&job, &child).unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !dir.path().join("started").exists() {
        assert!(Instant::now() < deadline && child.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(5));
    }
    // Closing this job's only handle must suffice, independent of the pipe.
    drop(job);
    wait_for_exit(&mut child, Instant::now() + Duration::from_secs(2)).unwrap();
}

#[test]
fn rh1_windows_failed_start_keeps_peer_alive() {
    let control = tempfile::tempdir().unwrap();
    let (mut peer, peer_job) = spawn(fixture(control.path())).unwrap();
    for bind in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut witness = None;
        let mut bound = false;
        let attempted = Cell::new(false);
        let result = start(
            || {
                Ok(|_: &Child| {
                    attempted.set(true);
                    STATUS_UNSUCCESSFUL
                })
            },
            || create_suspended(fixture(dir.path())),
            |job, child| {
                // Observe only the original process handle, never a PID. Do
                // not duplicate the job: cleanup relies on last-handle close.
                witness = Some(child.as_handle().try_clone_to_owned()?);
                if !bind {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                assign(job, child)?;
                bound = member(job, child)?;
                Ok(())
            },
        );
        let error = result.err().unwrap();
        let expected = if bind {
            io::ErrorKind::Other
        } else {
            io::ErrorKind::PermissionDenied
        };
        assert_eq!(error.kind(), expected);
        assert_eq!((bound, attempted.get()), (bind, bind));
        let handle = witness.unwrap();
        // SAFETY: this is the duplicate of our own process handle, still live.
        assert_eq!(
            unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) },
            WAIT_OBJECT_0
        );
        assert!(!dir.path().join("started").exists());
        assert!(member(&peer_job, &peer).unwrap() && peer.try_wait().unwrap().is_none());
    }
    peer_job.terminate().unwrap();
    wait_for_exit(&mut peer, Instant::now() + Duration::from_secs(2)).unwrap();
}
