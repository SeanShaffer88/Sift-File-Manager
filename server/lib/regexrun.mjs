// A regular expression over many names, with a deadline the server can keep.
//
// The name filter's regex mode tested every name on the server's own thread,
// so one pattern that backtracks without end ("(a+)+$") stopped the server
// answering anyone, this page and every other. Now the test runs in a worker
// of its own and the worker is ended when it is past its deadline, or when the
// asker has gone. Plain text is still matched in place: it cannot run away.
import { Worker } from 'node:worker_threads';

const WORKER = new URL('../workers/regex-worker.mjs', import.meta.url);

/** Time a pattern has over the names before it is stopped. */
export const REGEX_DEADLINE_MS = 1500;

/**
 * Which of `names` match `pattern`.
 * @returns {Promise<{ matches: Set<number> } | { timedOut: true } | { error: string } | { aborted: true }>}
 */
export function regexMatches(names, pattern, { caseSensitive = false, deadlineMs = REGEX_DEADLINE_MS, signal = null } = {}) {
  if (signal?.aborted) return Promise.resolve({ aborted: true });
  return new Promise((resolve) => {
    const w = new Worker(WORKER, { workerData: { names, pattern, caseSensitive } });
    let done = false;
    const finish = (value) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      signal?.removeEventListener('abort', onAbort);
      w.terminate().catch(() => {});
      resolve(value);
    };
    const onAbort = () => finish({ aborted: true });
    signal?.addEventListener('abort', onAbort, { once: true });
    const timer = setTimeout(() => finish({ timedOut: true }), deadlineMs);
    w.once('message', (m) => finish(m.error ? { error: m.error } : { matches: new Set(m.matches) }));
    w.once('error', (e) => finish({ error: String(e?.message || e) }));
    w.once('exit', () => finish({ error: 'the match stopped early' }));
  });
}
