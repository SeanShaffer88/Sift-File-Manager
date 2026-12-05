// The encoder seam.
//
// docs/SEARCH.md is explicit that `encode()` was a stand-in and that the seam
// is one function wide. This module is that seam, made concrete: a registry of
// named encoders, each carrying its own dimension and its own cosine floor,
// and one active encoder per process, chosen from the environment:
//
//   SIFT_EMBED=auto    (the default) bge-small when its model and onnxruntime-node
//                      are both there, the hashed encoder when either is not
//   SIFT_EMBED=bge     bge-small, and say so if it cannot be loaded
//   SIFT_EMBED=hashed  the built-in encoder, whatever is installed
//   SIFT_EMBED=minilm  SIFT_EMBED_MODEL=/path/to/dir-with-model.onnx-and-vocab.txt
//
// Nothing else about the pipeline changes — chunking, FTS5, RRF and the UI are
// agnostic to how a vector was made. What must change with the encoder is the
// floor (the number that decides whether a semantic hit is confident or weak),
// because the distributions differ: the hashed encoder puts no-answer queries
// at 0.06–0.12 and paraphrases at 0.20–0.51, so 0.25 splits that gap; MiniLM
// puts unrelated text near 0.0–0.1 and real matches near 0.6–0.9. A floor
// carried over from one encoder to another would be wrong by substitution,
// which is exactly the mistake this project records in SEARCH.md — so each
// profile carries its own, and `tools/measure-floor.mjs` is how the next one
// gets measured rather than guessed.
//
// The index is a cache and not a source of truth: `db.mjs` records the encoder
// id the stored vectors came from, and an index opened under a different
// encoder is emptied and rebuilt from source. Vectors from two encoders are
// not comparable, and mixing them silently would be a quiet corruption.
import { encode as encodeHashed, EMBED_DIM } from './chunk.mjs';
import { BGE_ENCODER_ID, bgeDir, bgePresent, ortAvailable } from './bge.mjs';

export const HASHED_ENCODER_ID = 'hashed-v1';
export const MINILM_ENCODER_ID = 'minilm-l6-v2';
export { BGE_ENCODER_ID };

/**
 * The encoders that exist. `floor` is the cosine above which a semantic hit
 * is called confident; `null` means not yet measured against real weights.
 */
export const ENCODERS = {
  [HASHED_ENCODER_ID]: {
    dim: EMBED_DIM,
    floor: 0.25,
    description: 'feature-hashed unigrams + bigrams + char 3-grams (chunk.mjs)',
  },
  [MINILM_ENCODER_ID]: {
    dim: 384,
    // Provisional, from the documented MiniLM distributions in SEARCH.md
    // (unrelated 0.0-0.1, matches 0.6-0.9). Re-measure with
    // `npm run measure:floor` against a real indexed corpus before trusting
    // the weak-match badges, and correct this number from the table it prints.
    floor: 0.35,
    description: 'all-MiniLM-L6-v2 via ONNX (minilm.mjs)',
  },
  [BGE_ENCODER_ID]: {
    dim: 384,
    // Provisional. bge-v1.5 puts unrelated text higher than MiniLM does (its
    // cosines are compressed toward the top), so MiniLM's floor would call
    // everything confident. Measure it with `npm run measure:floor` on a real
    // corpus and correct this from the table it prints.
    floor: 0.6,
    description: 'BAAI/bge-small-en-v1.5, quantized ONNX, CLS-pooled (bge.mjs)',
  },
};

let cached = null;
let cachedFor = null;

function requested() {
  const name = (process.env.SIFT_EMBED || 'auto').trim().toLowerCase();
  if (name === 'bge') return { id: BGE_ENCODER_ID, model: bgeDir() };
  if (name === 'auto' || name === '') {
    // The test runner sets NODE_TEST_CONTEXT: tests keep the built-in encoder,
    // whatever this machine has installed, unless they ask for another.
    if (!process.env.NODE_TEST_CONTEXT && bgePresent() && ortAvailable()) return { id: BGE_ENCODER_ID, model: bgeDir() };
    return { id: HASHED_ENCODER_ID };
  }
  if (name !== 'minilm') return { id: HASHED_ENCODER_ID };
  const model = (process.env.SIFT_EMBED_MODEL || '').trim();
  if (!model) {
    throw new Error('SIFT_EMBED=minilm needs SIFT_EMBED_MODEL set to the directory holding model.onnx and vocab.txt');
  }
  return { id: MINILM_ENCODER_ID, model };
}

/**
 * The active encoder: `{ id, dim, floor, encode(text) -> Promise<Float32Array> }`.
 * Resolved lazily so that merely importing this module never loads ONNX, and
 * cached per environment so a test can switch encoders by changing it.
 */
export async function activeEncoder() {
  const req = requested();
  const key = `${req.id}|${req.model || ''}`;
  if (cached && cachedFor === key) return cached;
  let enc;
  if (req.id === MINILM_ENCODER_ID) {
    const { loadMinilm } = await import('./minilm.mjs');
    enc = await loadMinilm(req.model);
  } else if (req.id === BGE_ENCODER_ID) {
    const { loadBge } = await import('./bge.mjs');
    enc = await loadBge(req.model);
    enc.floor = ENCODERS[BGE_ENCODER_ID].floor;
  } else {
    enc = {
      id: HASHED_ENCODER_ID,
      ...ENCODERS[HASHED_ENCODER_ID],
      encode: async (text) => encodeHashed(text),
    };
  }
  cached = enc;
  cachedFor = key;
  return enc;
}

/** The active encoder's id, synchronously where possible. */
export function encoderId() {
  const req = requested();
  return req.id;
}

/** The cosine floor of the active encoder. */
export function encoderFloor() {
  const req = requested();
  return ENCODERS[req.id].floor;
}
