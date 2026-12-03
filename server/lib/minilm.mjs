// The MiniLM encoder: all-MiniLM-L6-v2, ONNX runtime, WordPiece tokenised by
// hand. The one place text becomes a real-model vector.
//
// Chosen to keep the promise SEARCH.md makes: the swap is one function, the
// output stays 384-dimensional so the `vec` table and `dot()` do not change,
// and nothing here touches the network — the model and vocabulary are read
// from a directory on disk that whoever enables this provides:
//
//   model.onnx   the quantised or fp32 MiniLM export (~23-90 MB)
//   vocab.txt    the WordPiece vocabulary, one token per line, index = line
//
// Only `onnxruntime-node` is needed, and only when this encoder is asked for:
// it is imported dynamically, so the zero-dependency default install never
// loads it.
//
// Honesty note, in the project's own register: this file's tokeniser and its
// pooling are tested against a stub session (test/embed.test.mjs), but as of
// this checkout the encoder has not yet been run against the real weights —
// the sandbox that wrote it has no network to fetch a model with. Until a run
// with real weights has happened, treat this encoder as landed but not yet
// verified, and re-measure the floor before trusting its weak-match badges.

const MAX_TOKENS = 256;
const CLS = '[CLS]';
const SEP = '[SEP]';
const UNK = '[UNK]';

/**
 * Read a vocabulary file into a token -> id map. One token per line, the line
 * number (0-based) is the id, exactly as BERT-family vocab.txt is written.
 */
export function readVocab(text) {
  const vocab = new Map();
  String(text).split(/\r?\n/).forEach((line, i) => {
    const tok = line.trim();
    if (tok && !vocab.has(tok)) vocab.set(tok, i);
  });
  return vocab;
}

/**
 * The pre-tokeniser: lowercase, and split on anything that is not a letter,
 * digit or one of the characters file names and code actually carry. WordPiece
 * then works over these pieces.
 */
export function preTokenise(text) {
  return String(text)
    .toLowerCase()
    .replace(/[^a-z0-9_+\-#./]+/g, ' ')
    .split(/\s+/)
    .filter(Boolean);
}

/**
 * WordPiece: greedy longest-match first, continuations carried by the `##`
 * prefix, anything unmatched becoming [UNK]. Output is truncated to
 * [CLS] pieces [SEP] with at most MAX_TOKENS pieces between them — MiniLM's
 * own limit.
 */
export function wordPiece(vocab, text) {
  const out = [CLS];
  outer: for (const word of preTokenise(text)) {
    if (out.length - 1 >= MAX_TOKENS) break;
    let rest = word;
    let first = true;
    while (rest.length > 0) {
      if (out.length - 1 >= MAX_TOKENS) break outer;
      let matched = null;
      for (let end = rest.length; end > 0; end--) {
        const cand = first ? rest.slice(0, end) : '##' + rest.slice(0, end);
        if (vocab.has(cand)) {
          matched = cand;
          break;
        }
      }
      if (matched === null) {
        out.push(UNK);
        break;
      }
      out.push(matched);
      rest = rest.slice(matched.replace(/^##/, '').length);
      first = false;
    }
  }
  if (out.length - 1 < MAX_TOKENS) out.push(SEP);
  return out.slice(0, MAX_TOKENS + 2);
}

/** Token ids, [CLS]-wrapped and truncated, ready for the model. */
export function encodeIds(vocab, text) {
  return wordPiece(vocab, text).map((t) => vocab.get(t));
}

/**
 * Mean-pool the last hidden state over the attended positions, then L2
 * normalise — the pooling MiniLM was trained for. `hidden` is the flat
 * Float32Array of shape [1, seq, dim]; `mask` the attention mask, 1 where a
 * position is real.
 */
export function meanPool(hidden, mask, dim) {
  const seq = mask.length;
  const out = new Float32Array(dim);
  let n = 0;
  for (let s = 0; s < seq; s++) {
    if (!mask[s]) continue;
    n++;
    const base = s * dim;
    for (let d = 0; d < dim; d++) out[d] += hidden[base + d];
  }
  if (n > 0) for (let d = 0; d < dim; d++) out[d] /= n;
  let norm = 0;
  for (let d = 0; d < dim; d++) norm += out[d] * out[d];
  norm = Math.sqrt(norm);
  if (norm > 0) for (let d = 0; d < dim; d++) out[d] /= norm;
  return out;
}

/**
 * Run one text through a loaded session. `session` is anything with
 * `run(feeds)` returning a map holding `last_hidden_state` — an
 * onnxruntime-node InferenceSession, or the stub the tests use.
 */
/**
 * Run one text through a stub session — the shape the tests use. `session.run`
 * takes plain id arrays and returns `{ last_hidden_state: { data, dims } }`;
 * the real path in `loadMinilm` builds ort.Tensors instead.
 */
export async function encodeWith(session, vocab, text) {
  const ids = encodeIds(vocab, text);
  const mask = new Array(ids.length).fill(1);
  const out = await session.run({ input_ids: ids, attention_mask: mask });
  const hidden = out.last_hidden_state;
  const dims = hidden.dims || [1, ids.length, hidden.data.length / ids.length];
  const dim = dims[dims.length - 1];
  return meanPool(hidden.data, mask, dim);
}

/**
 * Load the encoder from `dir`, which must hold `model.onnx` and `vocab.txt`.
 * Returns the same shape `embed.mjs` hands out: `{ id, dim, floor, encode }`.
 */
export async function loadMinilm(dir) {
  const fsp = await import('node:fs/promises');
  const path = await import('node:path');
  let vocabText;
  try {
    vocabText = await fsp.readFile(path.join(dir, 'vocab.txt'), 'utf8');
  } catch {
    throw new Error(`SIFT_EMBED_MODEL=${dir}: vocab.txt not found — the directory must hold model.onnx and vocab.txt`);
  }
  const vocab = readVocab(vocabText);
  let ort;
  try {
    ort = await import('onnxruntime-node');
  } catch {
    throw new Error('SIFT_EMBED=minilm needs the onnxruntime-node package installed: npm i onnxruntime-node');
  }
  let session;
  try {
    session = await ort.InferenceSession.create(path.join(dir, 'model.onnx'));
  } catch (e) {
    throw new Error(`SIFT_EMBED_MODEL=${dir}: model.onnx could not be loaded: ${e.message}`);
  }
  const fromIds = (ids) => new ort.Tensor('int64', BigInt64Array.from(ids.map(BigInt)), [1, ids.length]);
  return {
    id: 'minilm-l6-v2',
    dim: 384,
    floor: null,
    description: 'all-MiniLM-L6-v2 via ONNX',
    encode: async (text) => {
      const ids = encodeIds(vocab, text || ' ');
      const mask = new Array(ids.length).fill(1);
      const out = await session.run({
        input_ids: fromIds(ids),
        attention_mask: new ort.Tensor('int64', BigInt64Array.from(mask.map(BigInt)), [1, mask.length]),
        token_type_ids: new ort.Tensor('int64', BigInt64Array.from(new Array(ids.length).fill(0n)), [1, ids.length]),
      });
      const hidden = out.last_hidden_state;
      const dim = hidden.dims[hidden.dims.length - 1];
      return meanPool(hidden.data, mask, dim);
    },
  };
}
