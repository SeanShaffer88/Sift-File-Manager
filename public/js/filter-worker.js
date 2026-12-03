// The page's filter worker: runs regular expressions over a folder's names
// off the page's thread. The page replaces this worker when a pattern takes
// too long, which is the only way to stop a test that is running.
//
// Messages in:  { names, gen }           the names of the listing `gen`
//               { id, gen, order, spec }  filter `order` (indices) with `spec`
// Messages out: { id, gen, matches }      a Uint32Array of matching indices
//               { id, gen, error }
import { matchOrder, validateSpec } from './namefilter.js';

let names = [];
let namesGen = -1;

self.onmessage = (e) => {
  const m = e.data || {};
  if (m.names) {
    names = m.names;
    namesGen = m.gen;
    return;
  }
  if (m.gen !== namesGen) {
    self.postMessage({ id: m.id, gen: m.gen, error: 'stale' });
    return;
  }
  const v = validateSpec(m.spec);
  if (!v.ok) {
    self.postMessage({ id: m.id, gen: m.gen, error: v.error });
    return;
  }
  const found = matchOrder(names, m.order, m.spec);
  const matches = found instanceof Uint32Array ? found : Uint32Array.from(found);
  self.postMessage({ id: m.id, gen: m.gen, matches }, [matches.buffer]);
};
