"""Drive only the disposable macOS lifecycle build, with no desktop clicks or user profile access."""
import os
from pathlib import Path
import plistlib
import select
import subprocess
import sys
import time


def ready_pid(app):
    """Read the fixture's own PID from the probe and verify the live child belongs to this process."""
    deadline = time.monotonic() + 35
    data = b''
    while time.monotonic() < deadline:
        if not select.select([app.stdout], [], [], max(0, deadline - time.monotonic()))[0]:
            break
        chunk = os.read(app.stdout.fileno(), 4096)
        if not chunk:
            break
        data += chunk
        while b'\n' in data:
            line, data = data.split(b'\n', 1)
            if line.startswith(b'MCP_ERROR '):
                raise RuntimeError(line.decode('ascii', 'replace'))
            if not line.startswith(b'MCP_READY '):
                continue
            pid = int(line.split()[1])
            if pid <= 1:
                raise RuntimeError('invalid child PID')
            parent = subprocess.check_output(['/bin/ps', '-p', str(pid), '-o', 'ppid='], text=True)
            if int(parent.strip()) != app.pid:
                raise RuntimeError('MCP service is not a child of the isolated probe')
            return pid
    raise RuntimeError('no live MCP read receipt from the lifecycle probe')


def verify():
    """Exercise normal application quit, not a direct registry shutdown or an external kill."""
    root = Path(__file__).resolve().parents[2]
    bundle = root / 'src-tauri/target/release/bundle/macos/ZoneCode Lifecycle Probe.app/Contents'
    with (bundle / 'Info.plist').open('rb') as stream:
        info = plistlib.load(stream)
    if sys.platform != 'darwin' or info.get('CFBundleIdentifier') != 'dev.zonecode.lifecycleprobe':
        raise RuntimeError('refusing to start a non-probe application')
    executable = bundle / 'MacOS/zonecode'
    if executable.is_symlink() or info.get('CFBundleExecutable') != executable.name:
        raise RuntimeError('unexpected probe executable')
    env = {key: os.environ[key] for key in ('HOME', 'TMPDIR', 'LANG') if key in os.environ}
    env.update(PATH='/usr/bin:/bin', ZONECODE_PROBE_MCP_EXIT='1')
    with subprocess.Popen([str(executable)], cwd=root, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as app:
        try:
            child = ready_pid(app)
            print(f'Connected: probe={app.pid}, MCP child={child}, parent verified')
            app.stdin.write(b'quit\n')
            app.stdin.flush()
            if app.wait(timeout=35) != 0:
                raise RuntimeError('probe quit returned a nonzero status')
            try:
                os.kill(child, 0)
            except ProcessLookupError:
                print('Normal app quit: MCP child absent (ESRCH)')
                return
            raise RuntimeError('MCP child still present after application quit')
        finally:
            if app.poll() is None:
                app.stdin.close()
                try:
                    app.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    app.kill()
                    app.wait()


if __name__ == '__main__':
    verify()
