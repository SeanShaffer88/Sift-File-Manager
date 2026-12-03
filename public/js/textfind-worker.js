// Find in the preview, off the page's thread, for regular expressions: the
// previewer replaces this worker when a pattern takes too long, which is the
// only way to stop a regular expression that is running.
//
// In:  { id, text, query, regex, caseSensitive }
// Out: { id, ranges, more, error }
import { findInText } from './highlight.js';

self.onmessage = (e) => {
  const { id, text, query, regex, caseSensitive } = e.data || {};
  const r = findInText(text, query, { regex, caseSensitive });
  self.postMessage({ id, ...r });
};
