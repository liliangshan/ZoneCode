import { cp, mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const cli = fileURLToPath(new URL('controlled-cli.mjs', import.meta.url));

/** Create a private user profile, two independent website copies and a per-process trace area. */
export async function createSandbox() {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'zonecode-fixture-')));
  const home = join(root, 'home');
  const userData = join(home, 'ZoneCode');
  const temp = join(root, 'tmp');
  const projects = ['first', 'second'].map(name => join(root, name, 'website'));

  /** Delete only this invocation's temporary tree, after its children have closed. */
  const dispose = () => rm(root, { recursive: true, force: true, maxRetries: 3 });
  try {
    await mkdir(temp);
    await mkdir(userData, { recursive: true });
    for (const project of projects) {
      await cp(new URL('website/', import.meta.url), project, { recursive: true });
    }
  } catch (error) {
    await dispose();
    throw error;
  }

  // Never spread process.env: a test process needs no provider, queue or CLI settings.
  const env = {
    HOME: home, USERPROFILE: home, APPDATA: userData, LOCALAPPDATA: userData,
    XDG_CONFIG_HOME: userData, XDG_DATA_HOME: userData, XDG_CACHE_HOME: temp,
    TMPDIR: temp, TMP: temp, TEMP: temp,
  };
  if (process.platform === 'win32') env.SystemRoot = process.env.SystemRoot;

  /** Prepare a fresh scenario and input log for an actual child, even in the same project. */
  async function prepareCli(cwd, steps) {
    if (!projects.includes(cwd)) throw new Error('Expected a sandbox project');
    const run = await mkdtemp(join(root, 'run-'));
    const script = join(run, 'steps.json');
    await writeFile(script, JSON.stringify(steps), 'utf8');
    return {
      command: process.execPath,
      args: [cli, script],
      options: { cwd, env: { ...env }, windowsHide: true },
      trace: join(run, 'inputs.jsonl'),
    };
  }

  return { root, home, userData, temp, projects, env, prepareCli, dispose };
}
