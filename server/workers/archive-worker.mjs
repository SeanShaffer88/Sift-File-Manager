// Archive worker: parsing an archive reads the whole file, so it runs here,
// not on the request thread. One-shot: the route posts a job and reads one
// reply. Listing only — extraction and creation go through the ops queue.
import { parentPort, workerData } from 'node:worker_threads';
import { listArchive } from '../lib/archive.mjs';

try {
  if (workerData.job === 'list') {
    parentPort.postMessage({ ok: true, ...listArchive(workerData.path) });
  } else {
    parentPort.postMessage({ ok: false, error: `unknown archive job ${workerData.job}` });
  }
} catch (e) {
  parentPort.postMessage({ ok: false, error: String(e?.message || e) });
}
