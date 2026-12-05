// Scripts and batches: a command run over a selection, scripts saved by name,
// and scripts run on a schedule. Group 7 of the plan to replace OneCommander
// offline.
//
// A command is run by the machine's shell, as the person running Sift, as the
// terminal's are. A file's name is never pasted into the command: {path},
// {name} and the rest become environment variables, quoted where they are
// used, so a file called `a"; rm -rf ~` is a name and nothing else:
//   Windows (cmd):  {path}  ->  "%SIFT_PATH%"
//   elsewhere (sh): {path}  ->  "$SIFT_PATH"
// A shell expands a variable's value without reading it again as a command.
//
// Commands run in a folder inside Sift's root, one batch at a time, each item
// with a time limit, and without Sift's token in their environment.
import { spawn } from 'node:child_process';
import path from 'node:path';
import { randomUUID } from 'node:crypto';

/** What a template may ask for, and the variable each becomes. */
export const PLACEHOLDERS = {
  path: { env: 'SIFT_PATH', says: 'the full path of the file' },
  name: { env: 'SIFT_NAME', says: 'its name, with the extension' },
  stem: { env: 'SIFT_STEM', says: 'its name, without the extension' },
  ext: { env: 'SIFT_EXT', says: 'its extension, with the dot' },
  dir: { env: 'SIFT_DIR', says: 'the folder it is in' },
  rel: { env: 'SIFT_REL', says: 'its path inside Sift’s root' },
};

const OUTPUT_CAP = 64 * 1024;
export const ITEM_TIMEOUT_MS = 5 * 60 * 1000;
export const MAX_ITEMS = 500;

/**
 * The command a template becomes, for a shell on `platform`.
 * @returns {{ command: string, used: string[] }} throws status 400 on an unknown {placeholder}
 */
export function expandTemplate(template, platform = process.platform) {
  const t = String(template ?? '');
  if (!t.trim()) throw Object.assign(new Error('the command is empty'), { status: 400 });
  const used = new Set();
  const command = t.replace(/\{(\w+)\}/g, (whole, key) => {
    const p = PLACEHOLDERS[key];
    if (!p) throw Object.assign(new Error(`{${key}} is not something a command can ask for: ${Object.keys(PLACEHOLDERS).map((k) => `{${k}}`).join(' ')}`), { status: 400 });
    used.add(key);
    return platform === 'win32' ? `"%${p.env}%"` : `"$${p.env}"`;
  });
  return { command, used: [...used] };
}

/** The variables for one file. */
export function varsFor(abs, root) {
  const name = path.basename(abs);
  const dot = name.lastIndexOf('.');
  return {
    SIFT_PATH: abs,
    SIFT_NAME: name,
    SIFT_STEM: dot > 0 ? name.slice(0, dot) : name,
    SIFT_EXT: dot > 0 ? name.slice(dot) : '',
    SIFT_DIR: path.dirname(abs),
    SIFT_REL: `/${path.relative(root, abs).split(path.sep).join('/')}`,
  };
}

/** Sift's environment without what is Sift's own to keep. */
export function childEnv(extra = {}) {
  const env = { ...process.env, ...extra };
  delete env.SIFT_TOKEN;
  return env;
}

/**
 * Stop a command and everything it started. A command runs under a shell, and
 * stopping the shell alone leaves the program it started running, holding the
 * output open. On Windows there are no process groups: Windows' own taskkill
 * stops the tree. Elsewhere the group the shell leads is stopped.
 */
export function killTree(child) {
  if (!child?.pid) return;
  try {
    if (process.platform === 'win32') {
      spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { windowsHide: true, stdio: 'ignore' }).on('error', () => child.kill());
    } else process.kill(-child.pid, 'SIGTERM');
  } catch {
    try {
      child.kill();
    } catch {
      /* gone */
    }
  }
}

/** Run one command; output capped, a time limit, stoppable. */
function runOne(command, { cwd, env, timeoutMs, onChunk, registerKill }) {
  return new Promise((resolve) => {
    const t0 = Date.now();
    let out = '';
    let err = '';
    let cut = false;
    let timedOut = false;
    const take = (which, d) => {
      const s = d.toString('utf8');
      onChunk?.(which, s);
      if (which === 'out') out.length < OUTPUT_CAP ? (out += s) : (cut = true);
      else err.length < OUTPUT_CAP ? (err += s) : (cut = true);
    };
    let child;
    try {
      child = spawn(command, { cwd, env, shell: true, windowsHide: true, detached: process.platform !== 'win32' });
    } catch (e) {
      resolve({ code: -1, out: '', err: String(e?.message || e), ms: 0, timedOut: false, cut: false });
      return;
    }
    const kill = () => killTree(child);
    registerKill?.(kill);
    const timer = setTimeout(() => {
      timedOut = true;
      kill();
    }, timeoutMs);
    child.stdout?.on('data', (d) => take('out', d));
    child.stderr?.on('data', (d) => take('err', d));
    child.on('error', (e) => {
      err += String(e?.message || e);
    });
    child.on('close', (code) => {
      clearTimeout(timer);
      registerKill?.(null);
      resolve({ code: code ?? -1, out, err, ms: Date.now() - t0, timedOut, cut });
    });
  });
}

/**
 * Batches and their results, one batch running at a time. Runs are kept in
 * memory, the last `keep` of them.
 */
export class ScriptRunner {
  constructor({ root, keep = 20, timeoutMs = ITEM_TIMEOUT_MS, platform = process.platform }) {
    this.root = path.resolve(root);
    this.keep = keep;
    this.timeoutMs = timeoutMs;
    this.platform = platform;
    this.runs = [];
    this.current = null;
    this.killCurrent = null;
  }

  get busy() {
    return this.current !== null;
  }

  /**
   * Start a batch: `template` once for each of `paths` (absolute, inside the
   * root), in each file's own folder; or once in `cwd` when there are no
   * paths. Returns the run at once; it fills in as it goes.
   */
  start({ template, paths = [], cwd = null, label = null, source = 'manual' }) {
    if (this.current) throw Object.assign(new Error('a batch is already running; stop it first'), { status: 409 });
    const { command, used } = expandTemplate(template, this.platform);
    if (!paths.length && used.some((k) => k !== 'dir')) {
      throw Object.assign(new Error(`run once in a folder, a command can use {dir} only, not ${used.filter((k) => k !== 'dir').map((k) => `{${k}}`).join(' ')}`), { status: 400 });
    }
    if (paths.length > MAX_ITEMS) throw Object.assign(new Error(`at most ${MAX_ITEMS} files in one batch`), { status: 400 });
    const run = {
      id: randomUUID(),
      label: label || template,
      template,
      source,
      started: Date.now(),
      ended: null,
      status: 'running',
      stopped: false,
      total: paths.length || 1,
      results: [],
    };
    this.current = run;
    this.runs.unshift(run);
    this.runs = this.runs.slice(0, this.keep);
    (async () => {
      const items = paths.length ? paths : [null];
      for (const abs of items) {
        if (run.stopped) break;
        const vars = abs ? varsFor(abs, this.root) : { SIFT_DIR: cwd || this.root };
        const r = await runOne(command, {
          cwd: abs ? path.dirname(abs) : cwd || this.root,
          env: childEnv(vars),
          timeoutMs: this.timeoutMs,
          registerKill: (k) => (this.killCurrent = k),
        });
        run.results.push({ rel: abs ? vars.SIFT_REL : null, ...r });
      }
      run.ended = Date.now();
      run.status = run.stopped ? 'stopped' : run.results.every((r) => r.code === 0) ? 'done' : 'failed';
      this.current = null;
    })();
    return run;
  }

  /** Stop the batch that is running: the item running now, and the rest. */
  stop() {
    if (!this.current) return false;
    this.current.stopped = true;
    this.killCurrent?.();
    return true;
  }

  get(id) {
    return this.runs.find((r) => r.id === id) || null;
  }
}

// ---------------------------------------------------------------- schedules

/**
 * When a schedule is next due, after `last` (ms, or null when it never ran):
 * every N minutes, or daily at "HH:MM" local time.
 */
export function nextDue(schedule, last, now = Date.now()) {
  if (schedule.every_minutes) {
    const every = Math.max(1, Number(schedule.every_minutes)) * 60000;
    return last ? last + every : now;
  }
  const m = /^(\d{1,2}):(\d{2})$/.exec(String(schedule.daily_at || ''));
  if (!m) return Infinity;
  const at = new Date(now);
  at.setHours(Number(m[1]), Number(m[2]), 0, 0);
  // Today's time, unless it ran at or after it today; then tomorrow's.
  if (last && last >= at.getTime()) at.setDate(at.getDate() + 1);
  else if (!last && at.getTime() < now - 60000) at.setDate(at.getDate() + 1);
  return at.getTime();
}

/** A schedule as a person wrote it, checked. */
export function checkSchedule(s) {
  const every = s.every_minutes != null && s.every_minutes !== '' ? Number(s.every_minutes) : null;
  const daily = s.daily_at ? String(s.daily_at).trim() : null;
  if ((every == null) === (daily == null)) return { ok: false, error: 'a schedule is every so many minutes, or daily at a time: one of the two' };
  if (every != null && !(Number.isInteger(every) && every >= 1 && every <= 7 * 24 * 60)) return { ok: false, error: 'every 1 minute to every 7 days (10080 minutes)' };
  if (daily != null) {
    const m = /^(\d{1,2}):(\d{2})$/.exec(daily);
    if (!m || Number(m[1]) > 23 || Number(m[2]) > 59) return { ok: false, error: 'a time of day like 07:30' };
  }
  return { ok: true, every_minutes: every, daily_at: daily };
}
