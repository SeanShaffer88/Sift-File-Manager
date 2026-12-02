// Builds the demo workspace: a plausible small business/engineering drive with
// markdown, code, CSV, PDF, DOCX, notebooks, HTML and a large flat folder for
// the 100k-entry benchmark. Deterministic, so screenshots and benchmarks agree.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const WORKSPACE = path.resolve(HERE, '..', 'workspace');

const now = Date.now();
let rngState = 1337;
function rnd() {
  rngState = (rngState * 1103515245 + 12345) & 0x7fffffff;
  return rngState / 0x7fffffff;
}
function pick(a) {
  return a[Math.floor(rnd() * a.length)];
}
function daysAgo(d) {
  return new Date(now - d * 86400000);
}
async function write(rel, body, opts = {}) {
  const full = path.join(WORKSPACE, rel);
  await fsp.mkdir(path.dirname(full), { recursive: true });
  await fsp.writeFile(full, body, opts.encoding || 'utf8');
  if (opts.mtime) await fsp.utimes(full, opts.mtime, opts.mtime);
  return full;
}

// ---------------------------------------------------------------- documents
const NOTES = [
  [`Projects/Orbital/meeting-notes-2026-11-24.md`, `# Orbital sync — 2026-11-24

## Attendees
Priya Raman (PM), Tom Okafor (eng lead), Dana Whitfield (design), me.

## Decisions
The onboarding rewrite is deferred to Q1. The sparse-attention prototype stays
on the critical path because it cut inference latency by 38% on the long-document
benchmark. Tom owns the migration plan; Dana will redo the empty-state art once
the navigation change lands.

## Risks
Our retrieval evaluation set is still hand-labelled and only covers English
support tickets. If we ship the semantic search preview without a multilingual
slice, the German pilot customers will see worse results than keyword search,
which is the exact failure mode we got burned on last spring.

## Action items
- [ ] Tom: write up the sparse attention kernel notes before Friday
- [ ] Dana: prune the icon set down to 120 glyphs
- [ ] Me: instrument the indexing pipeline so p99 extract time is visible
`],
  [`Projects/Orbital/retrieval-evaluation.md`, `# Retrieval evaluation notes

We compare three pipelines on the same 412 queries: BM25 alone, dense vectors
alone, and a reciprocal rank fusion of the two with a late cross-encoder rerank.

## Results

| Pipeline | Recall@10 | MRR | Median latency |
|---|---|---|---|
| BM25 only | 0.61 | 0.44 | 4 ms |
| Dense only | 0.74 | 0.58 | 11 ms |
| RRF fusion | 0.83 | 0.67 | 15 ms |
| RRF + rerank | 0.86 | 0.72 | 24 ms |

The fusion consistently beats either retriever alone, which matches the
literature. Keyword search wins on exact identifiers (error codes, invoice
numbers, function names) while the dense retriever wins on paraphrases such as
"the paper about sparse attention".

## Chunking
Heading-aware chunking beat fixed 512-token windows by 6 points of recall. The
failure cases for fixed windows were tables that got cut in half.
`],
  [`Projects/Orbital/sparse-attention-paper-notes.md`, `# Sparse attention: reading notes

Reference: "Efficient Attention with Learned Sparsity" (internal preprint).

## Core claim
Instead of attending to every token, the model learns a per-head routing mask so
each query only attends to a small set of key blocks. The reported win is a 3.4x
reduction in FLOPs at equal perplexity on long contexts.

## What I distrust
The ablation keeps sequence length fixed at 8k. Real documents arrive at 40k+,
and the routing overhead grows with block count. Also, no wall-clock numbers on
consumer CPUs, only on A100s.

## Why it matters for us
If the routing mask can be computed cheaply on CPU, the local-first indexer could
use it for passage scoring without a GPU. That would keep the whole semantic
search pipeline on the user's machine, which is the privacy promise.

## Quotable
"Learned sparsity is a scheduling problem, not an approximation problem."
`],
  [`Projects/Orbital/design-review-notes.md`, `# Design review — navigation and colour

Dana walked through the new tab strip and the folder colour picker.

## Feedback
The colour inheritance rule needs to be visible. Users set a colour on a project
folder and then navigate six levels down; if the tint disappears they assume the
feature is broken. Keep a subtle tint on the breadcrumb and the row background so
the inherited context is always legible.

Tag nesting: "Project/Client A/Urgent" must be a single first-class tag, not
three labels stacked. Filtering on the parent should include all descendants.

## Open questions
Should a locked tab ignore navigation or warn? Decision: it warns once per
session, then silently holds.
`],
  [`Clients/Acme/statement-of-work.md`, `# Statement of work — Acme Industrial

## Scope
Sift is deployed to 240 seats across two sites. Deliverables: the desktop file
manager, the local index, and a one-time migration of the legacy tag spreadsheets.

## Commercials
Fixed fee, paid in three milestones. No subscription. Support is included for
twelve months; after that a one-time renewal at 20% of the original fee.

## Acceptance criteria
1. A folder with 100,000 entries opens in under 200 milliseconds on reference hardware.
2. Tagging a folder applies the colour to every descendant path.
3. No file content leaves the local machine — verify with a network capture.
4. Undo of a destructive operation is blocked when the target changed afterwards.

## Contacts
Billing: accounts@acme.example. Technical: platform-team@acme.example.
`],
  [`Clients/Acme/invoice-2026-11.md`, `invoice_number,client,issued,amount,currency,status
INV-2026-0412,Acme Industrial,2026-11-01,48000.00,USD,paid
INV-2026-0413,Northwind Traders,2026-11-03,12500.00,USD,overdue
INV-2026-0414,Berlin Robotics GmbH,2026-11-09,31500.00,EUR,pending
INV-2026-0415,Acme Industrial,2026-11-15,16000.00,USD,pending
`],
  [`Clients/Northwind/onboarding-checklist.md`, `# Northwind onboarding

- [x] Kickoff call with operations
- [x] Import 14,000 historical invoices
- [ ] Configure folder colours for the four business units
- [ ] Train the two power users on the operation queue
- [ ] Schedule the six week review

## Notes
Northwind keeps the archive on a network share that is often slow. This is the
freeze case: listing must stream and stay cancellable, and the folder colour
cache has to render before the share responds.
`],
  [`Research/local-first-search.md`, `# Local-first semantic search

## Constraints
Zero network calls. The threat model is a regulated customer who will run a
packet capture during the pilot. Any request to a cloud embedding API is a
disqualifying event, regardless of accuracy gains.

## Pipeline
Watch folders with a native directory watcher, extract text, chunk on heading
boundaries, embed with a small sentence model, persist vectors next to keyword
indexes, and fuse the two rankings with RRF.

## Sizing
A 384 dimensional model at roughly 4 ms per chunk means a 20,000 document corpus
indexes in about the time it takes to make coffee. Memory: 1.5 KB per vector, so
100,000 chunks is 150 MB on disk and far less in the page cache.

## The privacy argument
Local execution is not a marketing line here. It is the only version of the
feature that the target customer will accept.
`],
  [`Research/benchmark-methodology.md`, `# Benchmark methodology

We measure five numbers, and we publish the code that produces them.

1. Time to enumerate a 100,000 entry folder.
2. Time to open a new tab in an existing window.
3. Time to build a context menu (must not touch disk on the UI thread).
4. Resident memory after listing 10,000 entries.
5. Frame cost while the file system is changing underneath us.

Every measurement uses five warm runs and reports the median, because the first
run pays for cold caches and inflating it makes the other numbers unreliable.
`],
  [`Engineering/architecture-decisions.md`, `# Architecture decisions

## ADR-001: no web runtime on the hot path
We rejected an Electron shell. The startup and memory costs are exactly what
this product exists to avoid. The renderer is hand written and adopts a frame
budget; only changed nodes are touched.

## ADR-002: strict thread isolation
Everything that touches disk or network runs off the UI thread. The UI receives
pre-computed batches. This is the single rule that prevents the "spinning
cursor" class of bug.

## ADR-003: tags in the file, index in the database
Tag assignments are durable metadata and are written to the file (NTFS ADS).
Keyword and vector indexes are rebuildable caches. Corrupt the index and the
user loses nothing but time.
`],
  [`Engineering/perf-budget.md`, `# Performance budget

| Operation | Budget |
|---|---|
| Enumerate 100k folder | 200 ms |
| New tab | 150 ms |
| Context menu | 50 ms |
| Memory after 10k listing | 80 MB |
| Frame during background churn | 8 ms p99 |

Anything over budget blocks the release. The budget is a product constraint, not
an aspiration: it is the reason the file engine is written before the features.
`],
  [`Engineering/incident-2026-10-04.md`, `# Incident: undo deleted a folder

## What happened
A user created a folder, added 40 files over two hours, then pressed undo three
times to reverse a rename. The third undo reversed the folder *creation* and the
folder was removed with all 40 files in it.

## Root cause
Undo replayed the inverse of the create without checking whether the folder had
been modified since. This is the classic guard bug.

## Fix
Every reversible step now records the fingerprint of what it expects to find
(mtime, size, emptiness for directories). Reversal is refused, with a reason
shown to the user, when the fingerprint no longer matches. The operation becomes
partially undone and says so, rather than destroying data.
`],
];

const CODE = [
  ['Engineering/sift/engine/scan.rs', `use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use crossbeam_channel::Sender;

/// Streams directory entries as they arrive. The caller receives batches, never
/// a fully materialised vector, so a slow network share cannot hold the UI.
pub struct Scanner {
    cancel: AtomicBool,
    batch: usize,
}

impl Scanner {
    pub fn new(batch: usize) -> Self {
        Self { cancel: AtomicBool::new(false), batch }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn walk(&self, root: &Path, tx: Sender<Batch>) -> std::io::Result<()> {
        let mut buf: Vec<Entry> = Vec::with_capacity(self.batch);
        for entry in std::fs::read_dir(root)? {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let entry = entry?;
            let meta = entry.metadata()?;
            buf.push(Entry::from(meta));
            if buf.len() == self.batch {
                tx.send(Batch::drain(&mut buf)).ok();
            }
        }
        if !buf.is_empty() {
            tx.send(Batch::drain(&mut buf)).ok();
        }
        Ok(())
    }
}
`],
  ['Engineering/sift/engine/tags.rs', `//! Tag portability: durable metadata lives with the file.
use std::io::Write;

pub const ADS_NAME: &str = "sift.tags";

/// Write tag ids to an NTFS alternate data stream so they survive rename/move.
pub fn write_stream(path: &Path, tags: &[TagId]) -> std::io::Result<()> {
    let mut stream = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .open(ads_path(path))?;
    let payload = serde_json::to_vec(&TagsPayload::new(tags))?;
    stream.write_all(&payload)?;
    Ok(())
}

fn ads_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(format!(":{ADS_NAME}"));
    PathBuf::from(s)
}
`],
  ['Engineering/sift/engine/undo.rs', `//! Transactional undo with guards.
pub struct Step {
    pub kind: StepKind,
    pub payload: Payload,
    pub guard: Option<Guard>,
}

pub enum StepKind {
    Remove,
    MoveBack,
    RenameBack,
    Rmdir,
    Restore,
}

impl Guard {
    /// Refuse the reversal if the world moved on underneath us.
    pub fn check(&self) -> Result<(), Blocked> {
        let now = fingerprint(&self.path)?;
        if self.require_empty && !is_empty_dir(&self.path)? {
            return Err(Blocked::NotEmpty(self.path.clone()));
        }
        if now.mtime != self.expect.mtime || now.size != self.expect.size {
            return Err(Blocked::Modified(self.path.clone()));
        }
        Ok(())
    }
}
`],
  ['Engineering/sift/ui/virtual_list.rs', `//! Virtualised list: only visible rows are laid out.
const OVERSCAN: usize = 8;

pub fn visible_range(scroll: f32, viewport: f32, row_h: f32, count: usize) -> Range<usize> {
    let first = (scroll / row_h).floor() as usize;
    let visible = (viewport / row_h).ceil() as usize + 1;
    let start = first.saturating_sub(OVERSCAN);
    let end = (first + visible + OVERSCAN).min(count);
    start..end
}
`],
  ['Engineering/sift/ui/tabs.js', `// Browser-grade tabs: closing one tab never closes the window.
export class Tabs {
  constructor(store) {
    this.store = store;
    this.items = [];
    this.activeId = null;
    this.seq = 0;
  }

  open(location, { activate = true, pinned = false } = {}) {
    const tab = {
      id: ++this.seq,
      location,
      history: [location],
      historyIndex: 0,
      layout: 'list',
      pinned,
      locked: false,
    };
    this.items.push(tab);
    if (activate) this.activate(tab.id);
    return tab;
  }

  close(id) {
    const i = this.items.findIndex((t) => t.id === id);
    if (i < 0) return { closed: false };
    if (this.items[i].locked && this.items.length > 1) return { closed: false, reason: 'locked' };
    this.items.splice(i, 1);
    if (this.activeId === id) {
      const next = this.items[Math.min(i, this.items.length - 1)];
      this.activeId = next ? next.id : null;
    }
    return { closed: true, remaining: this.items.length };
  }

  move(from, to) {
    const [tab] = this.items.splice(from, 1);
    this.items.splice(to, 0, tab);
  }

  activate(id) {
    this.activeId = id;
    return this.items.find((t) => t.id === id) || null;
  }
}
`],
  ['Engineering/sift/engine/pipeline.py', `"""Hybrid retrieval evaluation harness."""


def reciprocal_rank_fusion(rankings, k=60):
    """Fuse ranked id lists without comparing incomparable score scales."""
    scores = {}
    for ranking in rankings:
        for rank, doc_id in enumerate(ranking, start=1):
            scores[doc_id] = scores.get(doc_id, 0.0) + 1.0 / (k + rank)
    return sorted(scores.items(), key=lambda kv: kv[1], reverse=True)


def recall_at_k(results, relevant, k=10):
    top = {doc for doc, _ in results[:k]}
    return len(top & set(relevant)) / max(1, len(relevant))
`],
  ['Finance/quarterly-model.csv', `quarter,revenue,headcount,churn,pipeline
2026-Q1,412000,18,0.021,1900000
2026-Q2,486000,21,0.019,2140000
2026-Q3,551000,24,0.017,2480000
2026-Q4,640000,27,0.015,2910000
`],
  ['Finance/budget-2027.md', `# Budget 2027 (draft)

## Headcount
Engineering 14, design 3, support 4, go to market 6. Two open requisitions are
frozen until the Acme pilot closes.

## Spend
Code signing certificates, an EV certificate for SmartScreen reputation, and a
one-off legal review of the licence terms. No cloud spend: the product runs
entirely on customer hardware, so our marginal cost per seat is zero.

## Contingency
Ten percent held back in case the installer work slips and we need to buy a
commercial MSIX packaging toolchain.
`],
];

const NOTEBOOK = {
  cells: [
    { cell_type: 'markdown', source: ['# Prototype: heading-aware chunking\n', '\n', 'Compare fixed windows against heading boundaries.'] },
    { cell_type: 'code', source: ['import re\n', 'HEADING = re.compile(r"^(#{1,6})\\s+(.+)$")\n', 'def chunks(text): ...\n'], outputs: [{ text: ['ready\n'] }] },
    { cell_type: 'markdown', source: ['## Observation\n', '\n', 'Heading chunks hold tables together, which recovers six points of recall on the invoice corpus.'] },
  ],
  metadata: { kernelspec: { name: 'python3' } },
  nbformat: 4,
  nbformat_minor: 5,
};

// ---------------------------------------------------------------- generators
function makePdf(title, paragraphs) {
  // A genuinely valid single-page PDF with a Flate-compressed text stream, so
  // our own extractor is exercised (not a fake .pdf-named text file).
  const lines = [];
  let y = 720;
  lines.push('BT /F1 14 Tf 60 ' + y + ' Td (' + esc(title) + ') Tj ET');
  y -= 26;
  for (const p of paragraphs) {
    for (const line of wrap(p, 88)) {
      if (y < 60) break;
      lines.push(`BT /F1 10 Tf 60 ${y} Td (${esc(line)}) Tj ET`);
      y -= 14;
    }
    y -= 6;
  }
  const content = lines.join('\n');
  const compressed = zlib.deflateSync(Buffer.from(content, 'latin1'));
  const objs = [];
  objs[1] = '<< /Type /Catalog /Pages 2 0 R >>';
  objs[2] = '<< /Type /Pages /Kids [3 0 R] /Count 1 >>';
  objs[3] = '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>';
  objs[4] = `<< /Length ${compressed.length} /Filter /FlateDecode >>\nstream\n${compressed.toString('latin1')}\nendstream`;
  objs[5] = '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>';
  let out = '%PDF-1.4\n';
  const offsets = [];
  for (let i = 1; i < objs.length; i++) {
    offsets[i] = out.length;
    out += `${i} 0 obj\n${objs[i]}\nendobj\n`;
  }
  const xref = out.length;
  out += `xref\n0 ${objs.length}\n0000000000 65535 f \n`;
  for (let i = 1; i < objs.length; i++) out += `${String(offsets[i]).padStart(10, '0')} 00000 n \n`;
  out += `trailer\n<< /Size ${objs.length} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(out, 'latin1');
}
function esc(s) {
  return s.replace(/([()\\])/g, '\\$1');
}
function wrap(s, n) {
  const words = s.split(' ');
  const out = [];
  let cur = '';
  for (const w of words) {
    if ((cur + ' ' + w).trim().length > n) {
      out.push(cur.trim());
      cur = w;
    } else cur += ' ' + w;
  }
  if (cur.trim()) out.push(cur.trim());
  return out;
}

function makeDocx(title, paragraphs) {
  const document = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>${title}</w:t></w:r></w:p>
${paragraphs.map((p) => `<w:p><w:r><w:t xml:space="preserve">${escapeXml(p)}</w:t></w:r></w:p>`).join('\n')}
</w:body></w:document>`;
  const files = [
    ['[Content_Types].xml', `<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>`],
    ['_rels/.rels', `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>`],
    ['word/document.xml', document],
  ];
  return makeZip(files);
}

function escapeXml(s) {
  return s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
}

/** Minimal store-only zip writer (no compression needed for a fixture). */
function makeZip(files) {
  const chunks = [];
  const central = [];
  let offset = 0;
  for (const [name, content] of files) {
    const nameBuf = Buffer.from(name, 'utf8');
    const data = Buffer.from(content, 'utf8');
    const crc = crc32(data);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0, 6);
    local.writeUInt16LE(0, 8); // stored
    local.writeUInt16LE(0, 10);
    local.writeUInt16LE(0, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    local.writeUInt16LE(0, 28);
    chunks.push(local, nameBuf, data);
    const cen = Buffer.alloc(46);
    cen.writeUInt32LE(0x02014b50, 0);
    cen.writeUInt16LE(20, 4);
    cen.writeUInt16LE(20, 6);
    cen.writeUInt16LE(0, 8);
    cen.writeUInt16LE(0, 10);
    cen.writeUInt16LE(0, 12);
    cen.writeUInt16LE(0, 14);
    cen.writeUInt32LE(crc, 16);
    cen.writeUInt32LE(data.length, 20);
    cen.writeUInt32LE(data.length, 24);
    cen.writeUInt16LE(nameBuf.length, 28);
    cen.writeUInt32LE(offset, 42);
    central.push(Buffer.concat([cen, nameBuf]));
    offset += local.length + nameBuf.length + data.length;
  }
  const centralBuf = Buffer.concat(central);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(files.length, 8);
  eocd.writeUInt16LE(files.length, 10);
  eocd.writeUInt32LE(centralBuf.length, 12);
  eocd.writeUInt32LE(offset, 16);
  return Buffer.concat([...chunks, centralBuf, eocd]);
}

const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();
function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

// -------------------------------------------------------------------- build
export async function buildFixture({ big = 100_000, verbose = true } = {}) {
  const log = verbose ? (...a) => console.log(...a) : () => {};
  await fsp.rm(WORKSPACE, { recursive: true, force: true });
  await fsp.mkdir(WORKSPACE, { recursive: true });

  let n = 0;
  for (const [rel, body] of NOTES) {
    await write(rel, body, { mtime: daysAgo(rnd() * 60) });
    n++;
  }
  for (const [rel, body] of CODE) {
    await write(rel, body, { mtime: daysAgo(rnd() * 90) });
    n++;
  }
  await write('Research/prototype-chunking.ipynb', JSON.stringify(NOTEBOOK, null, 1));
  n++;

  await write(
    'Clients/Acme/acme-sow.pdf',
    makePdf('Statement of Work - Acme Industrial', [
      'Scope. Sift is deployed to 240 seats across two sites. Deliverables include the desktop file manager, the local semantic index, and a one-time migration of legacy tag spreadsheets.',
      'Acceptance criteria. A folder containing one hundred thousand entries must open in under two hundred milliseconds on reference hardware. Tagging a folder must apply its colour to every descendant path.',
      'Privacy. No file content leaves the local machine. The customer will verify this with a packet capture during the pilot, so any network dependency in the indexing pipeline is a blocking defect.',
      'Commercials. Fixed fee paid across three milestones. There is no subscription. Support is included for twelve months, renewable once at twenty percent of the original fee.',
    ])
  );
  n++;
  await write(
    'Research/sparse-attention-preprint.pdf',
    makePdf('Efficient Attention with Learned Sparsity', [
      'We introduce a per-head routing mask that restricts each query to a small set of key blocks, reducing attention FLOPs by a factor of three point four at equal perplexity on long contexts.',
      'The routing mask is computed from a low rank projection of the block summaries, which allows it to be evaluated on commodity CPUs without a GPU.',
      'Ablations keep sequence length fixed at eight thousand tokens. Scaling behaviour beyond forty thousand tokens remains unmeasured and is the main threat to validity.',
      'We report wall clock latency on accelerator hardware only. Consumer CPU latency is left as future work but is essential for local-first deployment.',
    ])
  );
  n++;
  await write(
    'Clients/Acme/kickoff-minutes.docx',
    makeDocx('Kickoff minutes - Acme Industrial', [
      'Present: Priya Raman, Tom Okafor, the Acme platform team, and two operations leads.',
      'Acme runs the archive on a slow network share. The single most important requirement is that navigation never freezes, even when the share stops responding.',
      'Second priority is colour. Each business unit gets a colour, applied to the top level folder, and every subfolder underneath inherits it so operators can tell at a glance which unit they are in.',
      'Third priority is undo. Acme lost data last year to a file manager that reversed a folder creation without checking whether the folder had since been modified. Undo must be inspectable and must refuse dangerous reversals.',
      'Next steps: reference hardware specification, pilot date, and a security questionnaire from Acme procurement.',
    ])
  );
  n++;

  // photo/asset folders, exercising image handling and many small files
  for (let i = 0; i < 40; i++) {
    const png = makePng(8 + (i % 5) * 3);
    await write(`Design/assets/icon-${String(i + 1).padStart(2, '0')}.png`, png, { mtime: daysAgo(rnd() * 200) });
    n++;
  }

  // a folder with a deliberately broken file, to prove per-file failure isolation
  await write('Clients/Northwind/corrupt-scan.pdf', Buffer.from('%PDF-1.4\nthis is not really a pdf\n%%EOF'), {
    mtime: daysAgo(3),
  });
  n++;

  log(`wrote ${n} documents`);
  if (big > 0) {
    const dir = path.join(WORKSPACE, 'Archive/bulk-100k');
    await fsp.mkdir(dir, { recursive: true });
    log(`generating ${big.toLocaleString()} files in Archive/bulk-100k …`);
    const BATCH = 2000;
    for (let start = 0; start < big; start += BATCH) {
      const jobs = [];
      for (let i = start; i < Math.min(big, start + BATCH); i++) {
        const name = `doc-${String(i).padStart(6, '0')}-${pick(['report', 'memo', 'scan', 'note', 'log'])}.${pick(['txt', 'md', 'csv'])}`;
        jobs.push(
          fsp.writeFile(path.join(dir, name), `# ${name}\n\nGenerated fixture entry ${i}. Reference code ${pick(['AX', 'BX', 'CX'])}-${i % 977}.\n`)
        );
      }
      await Promise.all(jobs);
    }
    log('bulk folder ready');
  }
  return WORKSPACE;
}

/**
 * First-run seeding.
 *
 *  - The ~65 hand-written documents are committed to the repo, so a clone is
 *    immediately useful and small.
 *  - The 100,000-file benchmark folder is generated on demand: it is 100k
 *    inodes of noise that has no business in a git history.
 */
export async function seed({ bulk = 100_000, verbose = true } = {}) {
  const log = verbose ? (...a) => console.log(...a) : () => {};
  await fsp.mkdir(WORKSPACE, { recursive: true });
  let created = 0;
  for (const [rel, body] of [...NOTES, ...CODE]) {
    const full = path.join(WORKSPACE, rel);
    if (fs.existsSync(full)) continue;
    await write(rel, body, { mtime: daysAgo(rnd() * 60) });
    created++;
  }
  const extras = [
    ['Research/prototype-chunking.ipynb', Buffer.from(JSON.stringify(NOTEBOOK, null, 1))],
    [
      'Clients/Acme/acme-sow.pdf',
      makePdf('Statement of Work - Acme Industrial', [
        'Scope. Sift is deployed to 240 seats across two sites. Deliverables include the desktop file manager, the local semantic index, and a one-time migration of legacy tag spreadsheets.',
        'Acceptance criteria. A folder containing one hundred thousand entries must open in under two hundred milliseconds on reference hardware. Tagging a folder must apply its colour to every descendant path.',
        'Privacy. No file content leaves the local machine. The customer will verify this with a packet capture during the pilot, so any network dependency in the indexing pipeline is a blocking defect.',
        'Commercials. Fixed fee paid across three milestones. There is no subscription. Support is included for twelve months, renewable once at twenty percent of the original fee.',
      ]),
    ],
    [
      'Research/sparse-attention-preprint.pdf',
      makePdf('Efficient Attention with Learned Sparsity', [
        'We introduce a per-head routing mask that restricts each query to a small set of key blocks, reducing attention FLOPs by a factor of three point four at equal perplexity on long contexts.',
        'The routing mask is computed from a low rank projection of the block summaries, which allows it to be evaluated on commodity CPUs without a GPU.',
        'Ablations keep sequence length fixed at eight thousand tokens. Scaling behaviour beyond forty thousand tokens remains unmeasured and is the main threat to validity.',
        'We report wall clock latency on accelerator hardware only. Consumer CPU latency is left as future work but is essential for local-first deployment.',
      ]),
    ],
    [
      'Clients/Acme/kickoff-minutes.docx',
      makeDocx('Kickoff minutes - Acme Industrial', [
        'Present: Priya Raman, Tom Okafor, the Acme platform team, and two operations leads.',
        'Acme runs the archive on a slow network share. The single most important requirement is that navigation never freezes, even when the share stops responding.',
        'Second priority is colour. Each business unit gets a colour, applied to the top level folder, and every subfolder underneath inherits it so operators can tell at a glance which unit they are in.',
        'Third priority is undo. Acme lost data last year to a file manager that reversed a folder creation without checking whether the folder had since been modified. Undo must be inspectable and must refuse dangerous reversals.',
        'Next steps: reference hardware specification, pilot date, and a security questionnaire from Acme procurement.',
      ]),
    ],
    ['Clients/Northwind/corrupt-scan.pdf', Buffer.from('%PDF-1.4\nthis is not really a pdf\n%%EOF')],
  ];
  for (const [rel, body] of extras) {
    const full = path.join(WORKSPACE, rel);
    if (fs.existsSync(full)) continue;
    await write(rel, body);
    created++;
  }
  const assetDir = path.join(WORKSPACE, 'Design/assets');
  await fsp.mkdir(assetDir, { recursive: true });
  for (let i = 0; i < 40; i++) {
    const full = path.join(assetDir, `icon-${String(i + 1).padStart(2, '0')}.png`);
    if (fs.existsSync(full)) continue;
    await write(`Design/assets/icon-${String(i + 1).padStart(2, '0')}.png`, makePng(8 + (i % 5) * 3));
    created++;
  }
  if (created) log(`seeded ${created} documents`);

  const bulkDir = path.join(WORKSPACE, 'Archive/bulk-100k');
  const have = fs.existsSync(bulkDir) ? (await fsp.readdir(bulkDir)).length : 0;
  if (bulk > 0 && have < bulk) {
    await fsp.mkdir(bulkDir, { recursive: true });
    log(`generating ${(bulk - have).toLocaleString()} files in Archive/bulk-100k (benchmark fixture)…`);
    const BATCH = 2000;
    for (let start = have; start < bulk; start += BATCH) {
      const jobs = [];
      for (let i = start; i < Math.min(bulk, start + BATCH); i++) {
        const name = `doc-${String(i).padStart(6, '0')}-${pick(['report', 'memo', 'scan', 'note', 'log'])}.${pick(['txt', 'md', 'csv'])}`;
        jobs.push(
          fsp.writeFile(
            path.join(bulkDir, name),
            `# ${name}\n\nGenerated fixture entry ${i}. Reference code ${pick(['AX', 'BX', 'CX'])}-${i % 977}.\n`
          )
        );
      }
      await Promise.all(jobs);
    }
  }
  return WORKSPACE;
}

// `npm run seed` adds what is missing and deletes nothing: the demo's files,
// and the 100,000-file folder the benchmarks open. Until 1.6.1 it called
// buildFixture, which begins by deleting the whole of workspace/, and so took
// with it anything a person had put there. That is now `--reset`, and says so.
if (process.argv[1] && process.argv[1].endsWith('mkfixture.mjs')) {
  const args = process.argv.slice(2);
  const count = args.find((a) => /^\d+$/.test(a));
  const big = Number(count ?? 100_000);
  if (args.includes('--reset')) {
    console.log(`--reset: deleting ${WORKSPACE} and everything in it, then building the demo again`);
    buildFixture({ big }).then((p) => console.log('workspace:', p));
  } else {
    seed({ bulk: big }).then((p) => {
      console.log('workspace:', p);
      console.log('nothing was deleted. `npm run seed -- --reset` deletes the folder and builds the demo again.');
    });
  }
}

function makePng(size) {
  // Valid PNG: IHDR + IDAT of a flat colour + IEND.
  const raw = Buffer.alloc((size * 3 + 1) * size, 0);
  for (let y = 0; y < size; y++) {
    raw[y * (size * 3 + 1)] = 0;
    for (let x = 0; x < size; x++) {
      const o = y * (size * 3 + 1) + 1 + x * 3;
      raw[o] = 120 + ((x * 3) % 100);
      raw[o + 1] = 93;
      raw[o + 2] = 255 - ((y * 2) % 80);
    }
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  const idat = zlib.deflateSync(raw);
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', ihdr), chunk('IDAT', idat), chunk('IEND', Buffer.alloc(0))]);
}
function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const td = Buffer.concat([Buffer.from(type, 'ascii'), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(td), 0);
  return Buffer.concat([len, td, crc]);
}
