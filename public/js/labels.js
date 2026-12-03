// The words the search results use for where a hit came from.
//
// The engine has two retrievers and calls the second one `semantic`: that is
// its name in the API (`matched_by`, `semantic_confidence`), from when a
// sentence model was the plan. What ships is a vector of hashed pieces of
// words (server/lib/chunk.mjs). It finds a different word order and a part of
// a word. It does not know that "cheap" and "inexpensive" mean the same, and a
// badge that says "semantic" promises that it does. So the screen says "fuzzy",
// and says what that is to anyone who points at it.
//
// If the encoder is ever a real sentence model, DENSE_LABEL is the one word to
// change back. No DOM in here, so a test can read it (test/labels.test.mjs).

/** What the second retriever is called on screen. */
export const DENSE_LABEL = 'fuzzy';

export const DENSE_TITLE =
  'Fuzzy match: found by pieces of words it shares with what you typed, weighed and compared as vectors. ' +
  'It finds another word order, or part of a word. It does not know synonyms.';

export const WEAK_TITLE =
  'Weak match: nothing in the index is close to this. It is the least distant thing there is, shown so that you know.';

export const KEYWORD_TITLE = 'Keyword match: the words themselves are in the text (BM25).';

export const BOTH_TITLE = 'Found both ways: the words themselves are in the text, and it is close as a fuzzy match.';

/** A retriever's name as the API gives it, as the screen says it. */
export function retrieverLabel(name) {
  return name === 'semantic' ? DENSE_LABEL : String(name);
}

/** The badge on one hit: `{ text, title, kind, weak }`. */
export function hitBadge(hit) {
  const by = hit?.matched_by || [];
  const weak = hit?.semantic_confidence === 'weak' && !by.includes('keyword');
  if (by.length === 2) return { text: `keyword + ${DENSE_LABEL}`, title: BOTH_TITLE, kind: 'both', weak: false };
  if (by[0] === 'keyword') return { text: 'keyword', title: KEYWORD_TITLE, kind: 'kw', weak: false };
  return {
    text: weak ? `${DENSE_LABEL} · weak match` : DENSE_LABEL,
    title: weak ? `${WEAK_TITLE} ${DENSE_TITLE}` : DENSE_TITLE,
    kind: 'sem',
    weak,
  };
}
