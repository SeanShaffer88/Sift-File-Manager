// Find by name below a folder, without ever blocking the server's thread.
//
// The walk and the matching run in a worker of their own (find-worker.mjs).
// A pattern such as "(a+)+$" can take longer on one name than the whole walk
// should; nothing inside the worker can stop a test that is running, so it is
// terminated from here when it is past its deadline, and that is said.
import { Worker } from 'node:worker_threads';
import { toSpec, validateSpec } from '../../public/js/namefilter.js';

const WORKER = new URL('../workers/find-worker.mjs', import.meta.url);

/**
 * @param {object} o
 * @param {string} o.dir           an absolute folder, already checked to be inside the root
 * @param {object} o.spec          { text, regex, caseSensitive }
 * @param {number} [o.limit]       most hits returned
 * @param {number} [o.deadlineMs]  time for the walk; the worker is ended a little after it
 * @param {boolean} [o.showHidden]
 * @param {string[]} [o.skip]      absolute folders not to walk into (the recycle area)
 * @param {AbortSignal} [o.signal] ends the find, and its worker, when the asker has gone
 * @returns {Promise<{hits, truncated, timedOut, scanned, took_ms} | never>} rejects with status 400 for a bad pattern
 */
export function findNames({ dir, spec, limit = 1000, deadlineMs = 4000, showHidden = false, skip = [], signal = null }) {
  const s = toSpec(spec);
  const v = validateSpec(s);
  if (!v.ok) return Promise.reject(Object.assign(new Error(v.error), { status: 400 }));
  const t0 = Date.now();
  const aborted = () => Object.assign(new Error('the find was stopped'), { status: 499, aborted: true });
  if (signal?.aborted) return Promise.reject(aborted());
  return new Promise((resolve, reject) => {
    const w = new Worker(WORKER, { workerData: { dir, spec: s, limit, deadlineMs, showHidden, skip } });
    let settled = false;
    const finish = (fn, value) => {
      if (settled) return;
      settled = true;
      clearTimeout(kill);
      signal?.removeEventListener('abort', onAbort);
      w.terminate().catch(() => {});
      fn(value);
    };
    // Typing on in the filter asks again: the find before is not wanted, and
    // its worker should not go on walking (or matching) to its deadline.
    const onAbort = () => finish(reject, aborted());
    signal?.addEventListener('abort', onAbort, { once: true });
    // The walk checks its own deadline between folders. Past it by this much,
    // the worker is stuck inside one test of the pattern.
    const kill = setTimeout(() => {
      finish(resolve, { hits: [], truncated: false, timedOut: true, stuck: true, scanned: 0, took_ms: Date.now() - t0 });
    }, deadlineMs + 1000);
    w.once('message', (out) => {
      if (out.error) finish(reject, Object.assign(new Error(out.error), { status: 400 }));
      else finish(resolve, { ...out, took_ms: Date.now() - t0 });
    });
    w.once('error', (e) => finish(reject, e));
    w.once('exit', (code) => finish(reject, new Error(`the find stopped early (exit ${code})`)));
  });
}
