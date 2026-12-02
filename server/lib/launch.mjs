// Address-bar commands and the launcher behind them.
//
// The rule, taken from Explorer's address bar: the text is a *place* first.
// A path, a drive, a %VAR% expansion or a shell: name that exists always
// wins. Only when no such place exists is the first word looked up as a
// program — and only from a short known list, never an arbitrary string
// through a shell. Spawning uses an argument array with no shell, so text
// typed in the omnibar can never become shell syntax.
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';

/** Programs the address bar may start, by the word a person types. */
export const KNOWN_PROGRAMS = {
  cmd: { win32: 'cmd.exe' },
  powershell: { win32: 'powershell.exe' },
  pwsh: { win32: 'pwsh.exe', default: 'pwsh' },
  wt: { win32: 'wt.exe' },
  code: { win32: 'code.cmd', default: 'code' },
  explorer: { win32: 'explorer.exe' },
  terminal: { darwin: 'Terminal', linux: 'x-terminal-emulator' },
};

/** Expand %VAR% (Windows style) and a leading ~ using the given env/home. */
export function expandPlace(text, { env = process.env, home = '' } = {}) {
  let out = String(text).replace(/%([^%]+)%/g, (m, name) => (env[name] != null ? env[name] : m));
  if (out === '~' || out.startsWith('~/') || out.startsWith('~\\')) out = home + out.slice(1);
  return out;
}

/**
 * Decide what an address-bar entry means.
 * Returns one of:
 *   { kind: 'place', path }            — an existing file or folder
 *   { kind: 'shell', target }          — a shell: name (Windows only)
 *   { kind: 'program', program, args } — a known program, args split on spaces
 *   { kind: 'none' }
 * `cwd` is the folder the program should start in (the open folder).
 */
export async function planAddress(text, { root, cwd, platform = process.platform, env = process.env, home = '' } = {}) {
  const raw = String(text || '').trim();
  if (!raw) return { kind: 'none' };
  // shell: names are places Windows resolves itself; they never reach a shell.
  if (platform === 'win32' && /^shell:/i.test(raw)) return { kind: 'shell', target: raw };

  const expanded = expandPlace(raw, { env, home });
  // Place first: absolute, root-relative, or relative to the open folder.
  // A leading-slash path in Sift is root-relative ("/Clients/Acme"), so an
  // absolute-looking text is tried against the root as well as the host.
  const candidates = [];
  if (path.isAbsolute(expanded)) {
    candidates.push(path.normalize(expanded));
    if (root) candidates.push(path.join(root, expanded.replace(/^[/\\]+/, '')));
  } else {
    if (root) candidates.push(path.join(root, expanded));
    if (cwd) candidates.push(path.join(cwd, expanded));
  }
  // The bare first word can also be a file sitting in the open folder.
  const firstWord = expanded.split(/\s+/)[0];
  if (cwd && firstWord !== expanded) candidates.push(path.join(cwd, firstWord));
  for (const c of candidates) {
    try {
      const st = await fs.promises.stat(c);
      return { kind: 'place', path: c, is_dir: st.isDirectory() };
    } catch { /* not this candidate */ }
  }

  // No place matched: the first word may be a known program.
  const entry = KNOWN_PROGRAMS[firstWord.toLowerCase()];
  if (entry) {
    const program = entry[platform] || entry.default;
    if (program) {
      const rest = expanded.slice(firstWord.length).trim();
      return { kind: 'program', program, args: rest ? rest.split(/\s+/) : [], cwd: cwd || root || null };
    }
  }
  return { kind: 'none' };
}

/**
 * Start a planned program. Argument array, no shell, detached so the server
 * never waits on an interactive program. `spawnImpl` exists for tests.
 */
export function launchProgram(plan, { spawnImpl = spawn } = {}) {
  if (plan.kind !== 'program') throw new Error('only a program plan can be launched');
  const child = spawnImpl(plan.program, plan.args, {
    cwd: plan.cwd || undefined,
    detached: true,
    shell: false,
    stdio: 'ignore',
  });
  child.unref?.();
  return { launched: plan.program, args: plan.args, cwd: plan.cwd };
}
