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

export const NAME_TITLE = "Name match: the words are in the file's name, or in the names of the folders it is in.";

export const SEMANTIC_TITLE =
  'Semantic match: close in meaning to what you typed, by a sentence model on this machine (bge-small). ' +
  'It finds other words for the same thing, not only the same words.';

/** Whether an encoder id is a sentence model, whose matches are by meaning. */
export function isModelEncoder(encoder) {
  return /^(bge|minilm)/i.test(String(encoder || ''));
}

/** What the vector retriever is called on screen, for the encoder that made the vectors. */
export function denseLabel(encoder) {
  return isModelEncoder(encoder) ? 'semantic' : DENSE_LABEL;
}

/** A retriever's name as the API gives it, as the screen says it. */
export function retrieverLabel(name, encoder) {
  return name === 'semantic' ? denseLabel(encoder) : String(name);
}

/**
 * The badge on one hit: `{ text, title, kind, weak }`. `encoder` is the
 * search's encoder id; without it, the built-in encoder's words.
 */
export function hitBadge(hit, encoder) {
  const by = hit?.matched_by || [];
  const dense = denseLabel(encoder);
  const denseTitle = isModelEncoder(encoder) ? SEMANTIC_TITLE : DENSE_TITLE;
  const lexical = by.includes('keyword') || by.includes('name');
  const weak = hit?.semantic_confidence === 'weak' && !lexical;
  const words = by.map((b) => (b === 'semantic' ? dense : b));
  if (words.length >= 2) {
    const title = by.length === 2 && by.includes('keyword') && by.includes('semantic') && !isModelEncoder(encoder)
      ? BOTH_TITLE
      : by.map((b) => ({ keyword: KEYWORD_TITLE, name: NAME_TITLE, semantic: denseTitle })[b]).join(' ');
    return { text: words.join(' + '), title, kind: 'both', weak: false };
  }
  if (by[0] === 'keyword') return { text: 'keyword', title: KEYWORD_TITLE, kind: 'kw', weak: false };
  if (by[0] === 'name') return { text: 'name', title: NAME_TITLE, kind: 'kw', weak: false };
  return {
    text: weak ? `${dense} · weak match` : dense,
    title: weak ? `${WEAK_TITLE} ${denseTitle}` : denseTitle,
    kind: 'sem',
    weak,
  };
}
