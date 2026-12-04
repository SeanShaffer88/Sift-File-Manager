// Tests names against a regular expression, off the server's thread.
//
// A regular expression can take longer on one name than the server can give
// it ("(a+)+$" on a long run of a's), and a test that is running cannot be
// stopped from inside. Run here, the server ends this worker at its deadline
// (server/lib/regexrun.mjs) and goes on answering everyone else.
import { parentPort, workerData } from 'node:worker_threads';

const { names, pattern, caseSensitive } = workerData;
let out;
try {
  const re = new RegExp(pattern, caseSensitive ? '' : 'i');
  const matches = [];
  for (let i = 0; i < names.length; i++) if (re.test(String(names[i]))) matches.push(i);
  out = { matches };
} catch (e) {
  out = { error: String(e?.message || e) };
}
parentPort.postMessage(out);
