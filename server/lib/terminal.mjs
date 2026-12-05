// The terminal panel's engine: one command at a time, run where Sift points.
//
// There is no pseudo-terminal here — that takes a native helper, and this
// project has no dependencies. So this is not an interactive terminal: a
// command is typed whole, run, and its output read back. A program that waits
// for keystrokes, asks a question or draws a full screen (an editor, top)
// will sit there until it is stopped. The panel says so, in those words.
//
// Two confinements, both deliberate:
//  - The working folder starts at the root and can only move inside it. `cd`
//    is answered here, not by a shell, and a move that would leave the root —
//    by spelling or by following a link — is refused.
//  - One command at a time. A second is refused while the first runs, so Stop
//    always names the one process it will stop.
//
// Commands themselves are run by the machine's shell, as the person running
// Sift: there is no list of allowed ones. That is what a terminal is. What it
// means for the API is written in docs/OPERATING.md, under Local API security.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { isInside } from './util.mjs';

/** The argument of a `cd` line, or null when the line is not one. Quotes come off. */
export function parseCd(line) {
  const m = /^cd(?:\s+(.*))?$/.exec(String(line).trim());
  if (!m) return null;
  let arg = (m[1] || '').trim();
  if ((arg.startsWith('"') && arg.endsWith('"')) || (arg.startsWith("'") && arg.endsWith("'"))) arg = arg.slice(1, -1);
  return arg;
}

const refused = (message) => Object.assign(new Error(message), { status: 400 });

export class Terminal {
  constructor({ root }) {
    this.root = path.resolve(root);
    this.cwdAbs = this.root;
    this.child = null;
  }

  get cwd() {
    return this.cwdAbs;
  }

  realRoot() {
    try {
      return fs.realpathSync.native(this.root);
    } catch {
      return this.root;
    }
  }

  /** Move the working folder. `arg` empty means the root. Refuses to leave it. */
  cdTo(arg) {
    const target = !arg || arg === '~' ? this.root : path.resolve(this.cwdAbs, arg);
    let real;
    try {
      real = fs.realpathSync.native(target);
    } catch {
      throw refused(`there is no folder there: ${arg}`);
    }
    if (!isInside(this.realRoot(), real)) {
      throw refused('the terminal stays inside the folder Sift manages');
    }
    if (!fs.statSync(real).isDirectory()) throw refused(`that is not a folder: ${arg}`);
    this.cwdAbs = target;
    return this.cwdAbs;
  }

  get running() {
    return this.child !== null;
  }

  /** Stop the running command, if there is one. True when there was. */
  kill() {
    if (!this.child) return false;
    const child = this.child;
    try {
      // The command runs under a shell, so the process to stop is the group
      // the shell leads: stopping the shell alone would leave the command
      // itself running, holding the output open, until it finished anyway.
      // On Windows there are no process groups: taskkill stops the tree.
      if (process.platform === 'win32') spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { windowsHide: true, stdio: 'ignore' }).on('error', () => child.kill());
      else {
        try {
          process.kill(-child.pid, 'SIGTERM');
        } catch {
          child.kill('SIGTERM');
        }
      }
    } catch {
      /* already gone */
    }
    return true;
  }

  /**
   * Run one line. Output arrives through onChunk('out' | 'err', text) as it
   * comes; the promise settles with the exit code when the command ends.
   * A `cd` line is answered here and runs nothing.
   */
  async exec(line, onChunk = () => {}) {
    const text = String(line ?? '');
    if (this.child) throw refused('a command is already running; stop it first');
    const cd = parseCd(text);
    if (cd !== null) {
      this.cdTo(cd);
      return { code: 0, cwd: this.cwdAbs, cd: true };
    }
    if (!text.trim()) return { code: 0, cwd: this.cwdAbs };
    return new Promise((resolve, reject) => {
      let child;
      try {
        // Sift's own token stays out of what a command can read.
        const { SIFT_TOKEN: _token, ...env } = process.env;
        child = spawn(text, { cwd: this.cwdAbs, shell: true, env, windowsHide: true, detached: process.platform !== 'win32' });
      } catch (e) {
        reject(e);
        return;
      }
      this.child = child;
      child.stdout?.on('data', (d) => onChunk('out', d.toString('utf8')));
      child.stderr?.on('data', (d) => onChunk('err', d.toString('utf8')));
      child.on('error', (e) => {
        if (this.child === child) this.child = null;
        reject(Object.assign(new Error(`the command could not be started: ${e.message}`), { status: 400 }));
      });
      child.on('close', (code) => {
        if (this.child === child) this.child = null;
        resolve({ code: code ?? -1, cwd: this.cwdAbs });
      });
    });
  }
}
