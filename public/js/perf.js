// Client-side performance instrumentation.
//
// The product's headline claim is a *frame budget*, and a budget is only real if
// it is measured. Two distinct numbers matter and are often confused:
//
//   frame interval  — time between vsyncs. At 60 Hz this is ~16.7 ms no matter
//                     what we do, so it says nothing about our cost.
//   frame work      — time spent producing a frame. This is the number the
//                     8 ms p99 budget refers to.
//
// `frame work` comes from the Long Animation Frame API where available (it
// includes style, layout and paint), falling back to timing our own render path.

// Below this many paint samples, percentiles are reported but not trusted.
const MIN_SAMPLES = 20;

class Ring {
  constructor(size = 900) {
    this.size = size;
    this.buf = new Float32Array(size);
    this.i = 0;
    this.n = 0;
  }
  push(v) {
    this.buf[this.i] = v;
    this.i = (this.i + 1) % this.size;
    if (this.n < this.size) this.n++;
  }
  sorted() {
    return Array.from(this.buf.subarray(0, this.n)).sort((a, b) => a - b);
  }
  pct(q) {
    const v = this.sorted();
    if (!v.length) return 0;
    const idx = Math.min(v.length - 1, Math.max(0, Math.ceil((q / 100) * v.length) - 1));
    return v[idx];
  }
}

export const perf = {
  intervals: new Ring(900),
  work: new Ring(900),
  longTasks: [],
  loaf: [],
  ops: { listing: [], menu: [], tab: [], search: [] },
  recording: true,
  lastFrame: 0,
  _rafId: null,
  _hasLoaf: false,

  start() {
    if (this._rafId) return;
    const tick = (t) => {
      if (this.lastFrame && this.recording) {
        const dt = t - this.lastFrame;
        if (dt < 500) this.intervals.push(dt);
      }
      this.lastFrame = t;
      this._rafId = requestAnimationFrame(tick);
    };
    this._rafId = requestAnimationFrame(tick);

    if (typeof PerformanceObserver !== 'undefined') {
      try {
        new PerformanceObserver((list) => {
          for (const e of list.getEntries()) {
            this.longTasks.push({ start: e.startTime, dur: e.duration });
            if (this.longTasks.length > 200) this.longTasks.shift();
          }
        }).observe({ entryTypes: ['longtask'] });
      } catch {
        /* not supported */
      }
      // LoAF gives the real cost of producing frames, including style, layout
      // and paint. Not every engine exposes it, so both observe() forms are tried
      // and the fallback is our own render timing.
      const onLoaf = (list) => {
        this._hasLoaf = true;
        for (const e of list.getEntries()) {
          this.loaf.push({ start: e.startTime, dur: e.duration, blocking: e.blockingDuration || 0 });
          if (this.loaf.length > 400) this.loaf.shift();
        }
      };
      try {
        new PerformanceObserver(onLoaf).observe({ entryTypes: ['long-animation-frame'] });
      } catch {
        try {
          new PerformanceObserver(onLoaf).observe({ type: 'long-animation-frame', buffered: true });
        } catch {
          /* fall back to manual timing */
        }
      }
    }
  },

  /** Record the cost of one unit of work we produced (render, request, etc). */
  work_(ms) {
    if (this.recording) this.work.push(ms);
  },

  mark(kind, ms, meta) {
    const list = this.ops[kind];
    if (!list) return;
    list.push({ ms, at: Date.now(), ...meta });
    if (list.length > 200) list.shift();
  },

  stats(kind) {
    const list = (this.ops[kind] || []).map((o) => o.ms);
    if (!list.length) return { n: 0, median: 0, max: 0, p99: 0 };
    const s = [...list].sort((a, b) => a - b);
    return {
      n: s.length,
      median: +s[Math.floor(s.length / 2)].toFixed(2),
      max: +s[s.length - 1].toFixed(2),
      p99: +s[Math.min(s.length - 1, Math.floor(s.length * 0.99))].toFixed(2),
    };
  },

  /**
   * Frame work percentiles.
   *
   * Primary source is our own instrumented render path: every list paint records
   * how long it took, which is the work we are responsible for. The Long
   * Animation Frame API is the independent cross-check, but note that it only
   * reports frames exceeding 50 ms — it cannot see a 3 ms frame — so it is used
   * for the long-frame count (and, if our own sample is empty, as a fallback).
   */
  frameWork() {
    const own = {
      p50: +this.work.pct(50).toFixed(2),
      p99: +this.work.pct(99).toFixed(2),
      max: +this.work.pct(100).toFixed(2),
      n: this.work.n,
    };
    // A percentile over a handful of samples is not a percentile. Rather than
    // quietly swapping in a differently-defined number when the sample is thin —
    // which once turned "p99" into "the single long frame we happened to record" —
    // the sample is reported as sample-limited and the caller says so.
    if (own.n >= MIN_SAMPLES) return { source: 'instrumented render path', confident: true, ...own };
    return { source: 'instrumented render path', confident: false, ...own };
  },

  /**
   * Long animation frames, as a separate fact rather than a substitute for the
   * budget number. LoAF only reports frames over 50 ms, so it cannot verify an
   * 8 ms budget — but it is exactly the right tool for "did any frame stall", and
   * that is what it is used for.
   */
  longFrames() {
    const now = performance.now();
    const recent = this.loaf.filter((e) => e.start > now - 20000);
    return { count: recent.length, max_ms: recent.length ? +Math.max(...recent.map((e) => e.dur)).toFixed(1) : 0 };
  },

  snapshot() {
    const intervalP50 = this.intervals.pct(50);
    const fw = this.frameWork();
    const lt = this.longTasks.filter((t) => t.start > performance.now() - 15000);
    return {
      frame_interval_p50: +intervalP50.toFixed(2),
      fps: intervalP50 ? Math.round(1000 / intervalP50) : 0,
      frame_p50: fw.p50,
      frame_p99: fw.p99,
      frame_max: fw.max,
      frame_source: fw.source,
      frame_confident: fw.confident,
      frame_samples_wanted: MIN_SAMPLES,
      frames: fw.n,
      long_tasks_15s: lt.length,
      long_task_ms_15s: Math.round(lt.reduce((a, b) => a + b.dur, 0)),
      long_frames: this.longFrames().count,
      long_frame_max_ms: this.longFrames().max_ms,
      frame_interval_p95: +this.intervals.pct(95).toFixed(2),
      heap_mb: performance.memory ? +(performance.memory.usedJSHeapSize / 1048576).toFixed(1) : null,
      heap_limit_mb: performance.memory ? +(performance.memory.jsHeapSizeLimit / 1048576).toFixed(0) : null,
      ops: {
        listing: this.stats('listing'),
        menu: this.stats('menu'),
        tab: this.stats('tab'),
        search: this.stats('search'),
      },
    };
  },

  reset() {
    this.intervals = new Ring(900);
    this.work = new Ring(900);
    this.longTasks = [];
    this.loaf = [];
    this.ops = { listing: [], menu: [], tab: [], search: [] };
  },
};
