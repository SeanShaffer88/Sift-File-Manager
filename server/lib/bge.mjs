// The bge-small encoder: BAAI/bge-small-en-v1.5, quantized ONNX, on the CPU.
//
// 384 dimensions, the same as the vectors the index already holds, so the
// `vec` table, the cosine scan and the sqlite-vec index do not change. The
// model and its vocabulary are read from a cache folder that travels with
// Sift (see modelsDir); nothing here contacts the network. The files get
// there by `npm run fetch-model`, which a person runs once, and which checks
// each one against the sums pinned below.
//
// It is an optional add-on: `onnxruntime-node` is imported only when this
// encoder is used, and when it or the model is missing Sift goes on with its
// built-in encoder. The default install stays without dependencies.
//
// Faithful to how the model was trained, because a near miss here is a quiet
// loss of quality:
//  - BERT's own basic tokeniser (lowercase, accents stripped, punctuation and
//    CJK characters split off), then WordPiece, at most 512 tokens;
//  - the [CLS] token's state is the sentence (bge is CLS-pooled, not
//    mean-pooled), L2-normalised;
//  - a query, not a passage, is prefixed with the instruction bge-v1.5 was
//    trained with for retrieval.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { readVocab } from './minilm.mjs';

export const BGE_ENCODER_ID = 'bge-small-en-v1.5';
export const BGE_DIM = 384;
export const MAX_TOKENS = 512;
export const QUERY_PREFIX = 'Represent this sentence for searching relevant passages: ';

/**
 * The files, pinned. The revision is a commit of Xenova/bge-small-en-v1.5 on
 * Hugging Face (the ONNX export of BAAI/bge-small-en-v1.5); the model's
 * SHA-256 is the one Hugging Face publishes for it, and the vocabulary,
 * which is not stored as a large file there, is pinned by its git blob id.
 */
export const BGE_FILES = {
  repo: 'Xenova/bge-small-en-v1.5',
  revision: 'ea104dacec62c0de699686887e3f920caeb4f3e3',
  files: [
    { name: 'model_quantized.onnx', remote: 'onnx/model_quantized.onnx', size: 34014426, sha256: '6c9c6101a956d62dfb5e7190c538226c0c5bb9cb27b651234b6df063ee7dbfe4' },
    { name: 'vocab.txt', remote: 'vocab.txt', size: 231508, gitBlobSha1: 'fb140275c155a9c7c5a3b3e0e77a9e839594a938' },
  ],
};

const APP_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');

/**
 * The cache folder: SIFT_MODELS when set, else `models/` beside Sift itself,
 * so that a portable copy carries its model with it.
 */
export function modelsDir(env = process.env) {
  return env.SIFT_MODELS ? path.resolve(env.SIFT_MODELS) : path.join(APP_ROOT, 'models');
}

/** Where this model's files are. */
export function bgeDir(env = process.env) {
  return path.join(modelsDir(env), BGE_ENCODER_ID);
}

/** Whether every file is there, at its pinned size. Quick: no hashing. */
export function bgePresent(dir = bgeDir()) {
  return BGE_FILES.files.every((f) => {
    try {
      return fs.statSync(path.join(dir, f.name)).size === f.size;
    } catch {
      return false;
    }
  });
}

/** Whether onnxruntime-node can be loaded here, without loading it. */
export function ortAvailable() {
  try {
    createRequire(import.meta.url).resolve('onnxruntime-node');
    return true;
  } catch {
    return false;
  }
}

/** A file's SHA-256, hex. */
export function sha256File(p) {
  return crypto.createHash('sha256').update(fs.readFileSync(p)).digest('hex');
}

/** A file's git blob id, as git and Hugging Face name a small file. */
export function gitBlobSha1(buf) {
  return crypto.createHash('sha1').update(Buffer.concat([Buffer.from(`blob ${buf.length}\0`), buf])).digest('hex');
}

/** Check one downloaded file against its pin. Returns null when it matches, else why not. */
export function checkFile(buf, f) {
  if (buf.length !== f.size) return `${f.name}: ${buf.length} bytes, expected ${f.size}`;
  if (f.sha256 && crypto.createHash('sha256').update(buf).digest('hex') !== f.sha256) return `${f.name}: SHA-256 does not match the pinned one`;
  if (f.gitBlobSha1 && gitBlobSha1(buf) !== f.gitBlobSha1) return `${f.name}: checksum does not match the pinned one`;
  return null;
}

// ---------------------------------------------------------------- tokenise

const isControl = (ch) => {
  if (ch === '\t' || ch === '\n' || ch === '\r') return false;
  return /\p{Cc}|\p{Cf}/u.test(ch);
};
const isWhitespace = (ch) => /\s/u.test(ch);
// BERT counts every ASCII non-letter, non-digit printable as punctuation, and
// every Unicode P* character.
const isPunct = (ch) => {
  const c = ch.codePointAt(0);
  if ((c >= 33 && c <= 47) || (c >= 58 && c <= 64) || (c >= 91 && c <= 96) || (c >= 123 && c <= 126)) return true;
  return /\p{P}/u.test(ch);
};
const isCjk = (c) =>
  (c >= 0x4e00 && c <= 0x9fff) || (c >= 0x3400 && c <= 0x4dbf) || (c >= 0x20000 && c <= 0x2a6df) || (c >= 0x2a700 && c <= 0x2b73f) ||
  (c >= 0x2b740 && c <= 0x2b81f) || (c >= 0x2b820 && c <= 0x2ceaf) || (c >= 0xf900 && c <= 0xfaff) || (c >= 0x2f800 && c <= 0x2fa1f);

/**
 * BERT's basic tokeniser for an uncased model: drop control characters, split
 * CJK characters and punctuation into their own tokens, lowercase, and strip
 * accents.
 */
export function basicTokenise(text) {
  let clean = '';
  for (const ch of String(text ?? '')) {
    const c = ch.codePointAt(0);
    if (c === 0 || c === 0xfffd || isControl(ch)) continue;
    if (isCjk(c)) clean += ` ${ch} `;
    else clean += isWhitespace(ch) ? ' ' : ch;
  }
  const out = [];
  for (const word of clean.split(' ')) {
    if (!word) continue;
    const plain = word.toLowerCase().normalize('NFD').replace(/\p{Mn}/gu, '');
    let cur = '';
    for (const ch of plain) {
      if (isPunct(ch)) {
        if (cur) out.push(cur);
        out.push(ch);
        cur = '';
      } else cur += ch;
    }
    if (cur) out.push(cur);
  }
  return out;
}

/** WordPiece ids: [CLS] … [SEP], at most `max` tokens in all. */
export function tokenIds(vocab, text, max = MAX_TOKENS) {
  const cls = vocab.get('[CLS]');
  const sep = vocab.get('[SEP]');
  const unk = vocab.get('[UNK]');
  const ids = [cls];
  const room = max - 2;
  for (const word of basicTokenise(text)) {
    if (ids.length - 1 >= room) break;
    if (word.length > 100) {
      ids.push(unk);
      continue;
    }
    const pieces = [];
    let start = 0;
    let bad = false;
    while (start < word.length) {
      let end = word.length;
      let found = null;
      while (start < end) {
        const sub = (start > 0 ? '##' : '') + word.slice(start, end);
        if (vocab.has(sub)) {
          found = vocab.get(sub);
          break;
        }
        end--;
      }
      if (found == null) {
        bad = true;
        break;
      }
      pieces.push(found);
      start = end;
    }
    for (const id of bad ? [unk] : pieces) {
      if (ids.length - 1 >= room) break;
      ids.push(id);
    }
  }
  ids.push(sep);
  return ids;
}

/** The [CLS] state (position 0) of a [1, seq, dim] output, L2-normalised. */
export function clsPool(hidden, dim) {
  const out = new Float32Array(dim);
  let norm = 0;
  for (let d = 0; d < dim; d++) {
    out[d] = hidden[d];
    norm += out[d] * out[d];
  }
  norm = Math.sqrt(norm);
  if (norm > 0) for (let d = 0; d < dim; d++) out[d] /= norm;
  return out;
}

/**
 * Load the encoder: `{ id, dim, floor, encode(passage), encodeQuery(query) }`.
 * `ort` may be given (the tests give a stub); otherwise onnxruntime-node is
 * imported, and its absence is said in words.
 */
export async function loadBge(dir = bgeDir(), { ort = null } = {}) {
  if (!bgePresent(dir)) {
    throw new Error(`${dir}: the bge-small model is not there, or not whole. Run: npm run fetch-model`);
  }
  const vocab = readVocab(fs.readFileSync(path.join(dir, 'vocab.txt'), 'utf8'));
  let rt = ort;
  if (!rt) {
    try {
      rt = await import('onnxruntime-node');
    } catch {
      throw new Error('the bge-small encoder needs onnxruntime-node: npm install onnxruntime-node');
    }
  }
  // A few threads, not all: indexing runs beside a person using the machine.
  const threads = Math.max(1, Math.min(4, Math.floor(os.cpus().length / 2)));
  const session = await rt.InferenceSession.create(path.join(dir, 'model_quantized.onnx'), {
    intraOpNumThreads: threads,
    interOpNumThreads: 1,
    graphOptimizationLevel: 'all',
  });
  const wantsTypes = (session.inputNames || []).includes('token_type_ids');
  const run = async (text) => {
    const ids = tokenIds(vocab, text || ' ');
    const n = ids.length;
    const t = (arr) => new rt.Tensor('int64', BigInt64Array.from(arr, (x) => BigInt(x)), [1, n]);
    const feeds = { input_ids: t(ids), attention_mask: t(new Array(n).fill(1)) };
    if (wantsTypes) feeds.token_type_ids = t(new Array(n).fill(0));
    const out = await session.run(feeds);
    const hidden = out.last_hidden_state || out[session.outputNames?.[0]];
    return clsPool(hidden.data, hidden.dims[hidden.dims.length - 1]);
  };
  return {
    id: BGE_ENCODER_ID,
    dim: BGE_DIM,
    floor: null,
    description: 'BAAI/bge-small-en-v1.5, quantized ONNX (bge.mjs)',
    encode: (text) => run(text),
    encodeQuery: (text) => run(`${QUERY_PREFIX}${text}`),
  };
}
