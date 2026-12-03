// Keeping the index in step with the file system.
//
// Two mechanisms, both off the UI thread:
//
//  1. **Incremental differ (always on).** An mtime/size diff against the index,
//     every few seconds, in the indexer worker. Measured at ~40–80 ms for this
//     tree. It needs no events, so it works where native events are silently
//     dropped. What it cannot see is a change that leaves both the modified
//     time and the size as they were: a tool that puts the old time back, or
//     two writes inside one tick of a coarse clock (two seconds on FAT). And on
//     a network share it sees a change when the share's client stops answering
//     from its cache, which can be seconds later. Nothing here has been run
//     against a share. docs/OPERATING.md says this where a user will find it.
//
//  2. **Native watch of the folder you are looking at (best effort).** One
//     non-recursive watcher, moved as you navigate, so the listing you are
//     staring at updates instantly instead of on the next poll tick.
//
// What this deliberately does *not* do is a recursive native watch of the whole
// workspace. On Linux, recursive watching allocates one inotify watch per
// directory, and pointing it at a 100k-file tree exhausts
// /proc/sys/fs/inotify/max_user_watches and throws ENOSPC from inside the
// watcher — which in Node surfaces as an unhandled 'error' event. A file manager
// must never take itself down because a folder was big; the production Windows
// build uses ReadDirectoryChangesW on a single root handle, which has no such
// per-directory cost.
import fs from 'node:fs';
import path from 'node:path';
import { EventEmitter } from 'node:events';

export class Watcher extends EventEmitter {
  /**
   * @param {object} o
   * @param {string} o.root
   * @param {number} [o.pollMs] base interval for the incremental diff
   */
  constructor({ root, pollMs = 5000 } = {}) {
    super();
    this.root = root;
    this.pollMs = pollMs;
    this.burstMs = 1200;
    this.timer = null;
    this.dirWatcher = null;
    this.dirWatchPath = null;
    this.pollCount = 0;
    this.started = false;
    this.error = null;
    this.dirError = null;
    this.events = 0;
  }

  start() {
    if (this.started) return this;
    this.started = true;
    this._schedule(this.pollMs);
    this.emit('mode', {
      mode: 'diff',
      detail: `incremental mtime/size diff every ${Math.round(this.pollMs / 1000)} s, plus a live watch on the folder you are viewing`,
    });
    return this;
  }

  _schedule(ms) {
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = null;
      this.pollCount++;
      this.emit('poll', { at: Date.now(), n: this.pollCount });
      // A change usually arrives in a burst (an unzip, a rename, a save-all);
      // tighten the interval briefly rather than waiting a full cycle.
      this._schedule(this.pendingBurst ? this.burstMs : this.pollMs);
      this.pendingBurst = false;
    }, ms);
    this.timer.unref?.();
  }

  /** Called when a sync found changes, so the next tick is quick. */
  noteChangesFound() {
    this.pendingBurst = true;
  }

  /**
   * Move the single live directory watch. Failure is informational only: some
   * volumes (network shares, some FUSE mounts) do not support watching.
   */
  watchDir(dir) {
    if (this.dirWatchPath === dir) return { watching: !!this.dirWatcher, dir };
    try {
      this.dirWatcher?.close();
    } catch {
      /* noop */
    }
    this.dirWatcher = null;
    this.dirWatchPath = null;
    try {
      const w = fs.watch(dir, { persistent: false }, (type, file) => {
        if (!file) return;
        this.events++;
        this.emit('dirchange', { dir, file, type });
      });
      w.on('error', (e) => {
        this.dirError = `${e.code || 'ERR'}: ${e.message}`;
        try {
          w.close();
        } catch {
          /* noop */
        }
        this.dirWatcher = null;
      });
      this.dirWatcher = w;
      this.dirWatchPath = dir;
      this.dirError = null;
      return { watching: true, dir };
    } catch (e) {
      this.dirError = `${e.code || 'ERR'}: ${e.message}`;
      return { watching: false, dir, error: this.dirError };
    }
  }

  status() {
    return {
      started: this.started,
      mode: 'diff + browsing-folder watch',
      poll_ms: this.pollMs,
      polls: this.pollCount,
      dir_watch: this.dirWatchPath,
      dir_events: this.events,
      dir_error: this.dirError,
      error: this.error,
    };
  }

  stopAll() {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    try {
      this.dirWatcher?.close();
    } catch {
      /* noop */
    }
    this.dirWatcher = null;
    this.started = false;
  }
}
