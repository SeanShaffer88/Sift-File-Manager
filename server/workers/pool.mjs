// A tiny, honest worker pool.
//
// This is the mechanism behind the product's first promise: "nothing that
// touches the disk or the network ever runs on the UI thread." Directory
// enumeration, extraction and embedding happen inside worker_threads here; the
// HTTP handler only ever forwards a request and returns a result. The event loop
// that serves the UI stays free to flush frames.
import { Worker } from 'node:worker_threads';
import path from 'node:path';
import os from 'node:os';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));

export class WorkerPool {
  /**
   * @param {object} o
   * @param {string} o.file  worker module (absolute path)
   * @param {number} [o.size] default: cores-1, min 1, max 6
   * @param {object} o.workerData
   */
  constructor({ file, size, workerData = {}, name = 'pool' }) {
    this.file = file;
    this.name = name;
    this.size = size || Math.max(1, Math.min(6, os.cpus().length - 1));
    this.workerData = workerData;
    this.name = name;
    this.workers = [];
    this.idle = [];
    this.queue = [];
    this.seq = 0;
    this.pending = new Map();
    this.stats = { dispatched: 0, completed: 0, queued: 0, maxQueue: 0 };
  }

  start() {
    if (this.workers.length) return this;
    for (let i = 0; i < this.size; i++) this._spawn();
    return this;
  }

  _spawn() {
    const w = new Worker(this.file, { workerData: { ...this.workerData, slot: this.workers.length } });
    w.on('message', (msg) => {
      if (msg && msg.__job === undefined && msg.type) {
        // Fire-and-forget status message (progress reports).
        this.onMessage?.(msg, w);
        return;
      }
      const job = this.pending.get(msg.__job);
      if (!job) return;
      this.pending.delete(msg.__job);
      this.stats.completed++;
      if (msg.error) job.reject(Object.assign(new Error(msg.error.message || String(msg.error)), { workerStack: msg.error.stack }));
      else job.resolve(msg.result);
      this.idle.push(w);
      this._drain();
    });
    w.on('error', (err) => {
      // A worker died: fail everything it had, replace it, keep serving.
      for (const [id, job] of this.pending) {
        if (job.worker === w) {
          this.pending.delete(id);
          job.reject(err);
        }
      }
      this.workers = this.workers.filter((x) => x !== w);
      this.idle = this.idle.filter((x) => x !== w);
      this._spawn();
      this._drain();
    });
    // Deliberately NOT unref'd: a pool must keep the process alive while a job is
    // in flight, otherwise awaiting a result can deadlock because the event loop
    // has nothing left to do. Shutdown terminates the workers explicitly.
    this.workers.push(w);
    this.idle.push(w);
  }

  /** Send a job to a worker; resolves with the worker's result. */
  call(type, payload = {}, { transfer = [] } = {}) {
    const id = ++this.seq;
    return new Promise((resolve, reject) => {
      const job = { id, type, payload, resolve, reject, transfer, worker: null };
      this.queue.push(job);
      this.stats.queued = this.queue.length;
      this.stats.maxQueue = Math.max(this.stats.maxQueue, this.queue.length);
      this._drain();
    });
  }

  _drain() {
    while (this.queue.length && this.idle.length) {
      const w = this.idle.shift();
      const job = this.queue.shift();
      job.worker = w;
      this.pending.set(job.id, job);
      this.stats.dispatched++;
      w.postMessage({ __job: job.id, type: job.type, payload: job.payload }, job.transfer);
    }
    this.stats.queued = this.queue.length;
  }

  async close() {
    const workers = this.workers.slice();
    this.workers = [];
    this.idle = [];
    await Promise.all(workers.map((w) => w.terminate().catch(() => {})));
  }
}

export const WORKERS_DIR = HERE;
export const indexerWorkerPath = path.join(HERE, 'index-worker.mjs');
export const scanWorkerPath = path.join(HERE, 'scan-worker.mjs');
export const searchWorkerPath = path.join(HERE, 'search-worker.mjs');
