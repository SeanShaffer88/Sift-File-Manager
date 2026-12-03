// The Text Lab: small text transforms, written down as data.
//
// Every transform is a pure function of a string and its parameters. They are
// gathered in one registry — name, group, the parameters each takes and what
// they are for — and everything else is built on that list: the panel renders
// its controls from it, the pipeline runs it in order, and the tests run every
// entry on a sample so that a transform nobody wired up cannot sit in the list
// looking finished.
//
// A transform either returns the new text or throws an Error whose message is
// fit to show the person: a pattern that does not parse says so, here, rather
// than in the route. Random transforms take their randomness from the caller
// (ctx.random), so a test can seed them and a shuffle can be checked.
//
// Nothing here touches a file. The routes decide where text comes from and
// where it may go; a transform only changes the text it is given.

const lines = (t) => (t === '' ? [] : String(t).split('\n'));
const join = (ls) => ls.join('\n');
const pick = (arr, rnd) => arr[Math.floor(rnd() * arr.length) % arr.length];

/** Words, for counting and frequency: letters and numbers, with ' or - inside. */
export function wordsOf(text) {
  return String(text).match(/[\p{L}\p{N}]+(?:['’-][\p{L}\p{N}]+)*/gu) || [];
}

function regexOf(pattern, flags = 'g') {
  try {
    return new RegExp(pattern, flags);
  } catch (e) {
    throw new Error(`the pattern does not parse: ${e.message}`);
  }
}

const OPS = [];
function op(id, group, name, blurb, params, run, sample) {
  // `sample`, where given, is an input the transform can honestly work on —
  // a decoder fed prose refuses it, by design, so its sample is code. The
  // tests run every transform on its sample, or on a general one.
  OPS.push({ id, group, name, blurb, params: params || [], run, sample });
}
const T = (key, label, def) => ({ key, label, type: 'text', def });
const LT = (key, label, def) => ({ key, label, type: 'longtext', def });
const N = (key, label, def) => ({ key, label, type: 'number', def });
const S = (key, label, options, def) => ({ key, label, type: 'select', options, def });

// ------------------------------------------------------------- split & join
op('split-delimiter', 'Split & join', 'Split by delimiter', 'Cut the text at every delimiter and put each piece on its own line.', [T('delimiter', 'Delimiter', ',')], (t, p) =>
  join(String(t).split(p.delimiter))
);
op('split-length', 'Split & join', 'Split by length', 'Cut the text into pieces of at most this many characters, one piece per line.', [N('length', 'Characters per piece', 80)], (t, p) => {
  const n = Math.max(1, Math.floor(p.length) || 1);
  const out = [];
  for (let i = 0; i < t.length; i += n) out.push(t.slice(i, i + n));
  return join(out);
});
op('split-pieces', 'Split & join', 'Split into pieces', 'Cut the text into this many pieces of near-equal length, one per line.', [N('pieces', 'Pieces', 4)], (t, p) => {
  const n = Math.max(1, Math.floor(p.pieces) || 1);
  const size = Math.ceil(t.length / n);
  const out = [];
  for (let i = 0; i < t.length; i += size) out.push(t.slice(i, i + size));
  return join(out);
});
op('join-lines', 'Split & join', 'Join lines', 'Put the lines together with a delimiter between them.', [T('delimiter', 'Delimiter', ', ')], (t, p) => lines(t).join(p.delimiter));
op('spaces-to-newlines', 'Split & join', 'Spaces to newlines', 'Every run of spaces becomes a line break.', [], (t) => t.replace(/[ \t]+/g, '\n'));
op('newlines-to-spaces', 'Split & join', 'Newlines to spaces', 'Every line break becomes the separator, so the text is one line.', [T('separator', 'Separator', ' ')], (t, p) => lines(t).join(p.separator));
op('tabs-to-spaces', 'Split & join', 'Tabs to spaces', 'Every tab becomes this many spaces.', [N('width', 'Spaces per tab', 4)], (t, p) => t.replace(/\t/g, ' '.repeat(Math.max(0, Math.floor(p.width) || 0))));
op('spaces-to-tabs', 'Split & join', 'Spaces to tabs', 'Every run of this many spaces becomes one tab. A shorter run is left alone.', [N('width', 'Spaces per tab', 4)], (t, p) => {
  const n = Math.max(1, Math.floor(p.width) || 1);
  return t.replace(new RegExp(` {${n}}`, 'g'), '\t');
});

// ------------------------------------------------------------ sort & order
const byText = (a, b) => {
  const x = a.toLowerCase();
  const y = b.toLowerCase();
  return x < y ? -1 : x > y ? 1 : a < b ? -1 : a > b ? 1 : 0;
};
op('sort-alpha', 'Sort & order', 'Sort lines A–Z', 'Alphabetical, ignoring case. Lines that differ only in case keep their order.', [S('order', 'Order', ['A to Z', 'Z to A'], 'A to Z')], (t, p) => {
  const out = lines(t).sort(byText);
  if (p.order === 'Z to A') out.reverse();
  return join(out);
});
op('sort-natural', 'Sort & order', 'Sort lines, numbers in order', 'Natural order: file2 before file10, because the numbers are compared as numbers.', [S('order', 'Order', ['Ascending', 'Descending'], 'Ascending')], (t, p) => {
  const coll = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
  const out = lines(t).sort((a, b) => coll.compare(a, b));
  if (p.order === 'Descending') out.reverse();
  return join(out);
});
op('sort-date', 'Sort & order', 'Sort lines by date', 'Each line is read as a date. A line that is not a date goes last, in the order it came.', [S('order', 'Order', ['Oldest first', 'Newest first'], 'Oldest first')], (t, p) => {
  const dated = lines(t).map((line, i) => ({ line, i, when: Date.parse(line.trim()) }));
  dated.sort((a, b) => {
    const aBad = Number.isNaN(a.when);
    const bBad = Number.isNaN(b.when);
    if (aBad || bBad) return aBad === bBad ? a.i - b.i : aBad ? 1 : -1;
    return (p.order === 'Newest first' ? b.when - a.when : a.when - b.when) || a.i - b.i;
  });
  return join(dated.map((d) => d.line));
});
op('sort-length', 'Sort & order', 'Sort lines by length', 'Shortest first, or longest first.', [S('order', 'Order', ['Shortest first', 'Longest first'], 'Shortest first')], (t, p) =>
  join(lines(t).sort((a, b) => (p.order === 'Longest first' ? b.length - a.length : a.length - b.length)))
);
op('reverse-lines', 'Sort & order', 'Reverse lines', 'The last line becomes the first.', [], (t) => join(lines(t).reverse()));
op('reverse-words', 'Sort & order', 'Reverse words in each line', 'The words of every line change places; the lines stay where they are.', [], (t) =>
  join(lines(t).map((l) => l.split(/\s+/).filter(Boolean).reverse().join(' ')))
);
op('reverse-chars', 'Sort & order', 'Reverse characters', 'The whole text backwards, character by character.', [], (t) => [...t].reverse().join(''));
op('shuffle-lines', 'Sort & order', 'Shuffle lines', 'The lines in a random order.', [], (t, p, ctx) => {
  const out = lines(t);
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(ctx.random() * (i + 1));
    [out[i], out[j]] = [out[j], out[i]];
  }
  return join(out);
});
op('shuffle-words', 'Sort & order', 'Shuffle words in each line', 'The words of every line in a random order.', [], (t, p, ctx) =>
  join(
    lines(t).map((l) => {
      const ws = l.split(/\s+/).filter(Boolean);
      for (let i = ws.length - 1; i > 0; i--) {
        const j = Math.floor(ctx.random() * (i + 1));
        [ws[i], ws[j]] = [ws[j], ws[i]];
      }
      return ws.join(' ');
    })
  )
);
op('shuffle-sentences', 'Sort & order', 'Shuffle sentences', 'The sentences of the text in a random order. A sentence ends at . ! or ?', [], (t, p, ctx) => {
  const parts = String(t).match(/[^.!?]+[.!?]+["')\]]*\s*|[^.!?]+$/g) || [];
  const out = parts.map((s) => s.trim()).filter(Boolean);
  for (let i = out.length - 1; i > 0; i--) {
    const j = Math.floor(ctx.random() * (i + 1));
    [out[i], out[j]] = [out[j], out[i]];
  }
  return out.join(' ');
});
op('dedupe-lines', 'Sort & order', 'Remove duplicate lines', 'A line that has been seen is dropped.', [S('keep', 'Keep', ['First occurrence', 'Last occurrence', 'First, ignoring case'], 'First occurrence')], (t, p) => {
  const ls = lines(t);
  if (p.keep === 'Last occurrence') {
    const seen = new Set();
    const out = [];
    for (let i = ls.length - 1; i >= 0; i--) {
      if (!seen.has(ls[i])) {
        seen.add(ls[i]);
        out.push(ls[i]);
      }
    }
    return join(out.reverse());
  }
  const seen = new Set();
  return join(
    ls.filter((l) => {
      const key = p.keep === 'First, ignoring case' ? l.toLowerCase() : l;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    })
  );
});
op('swap-columns', 'Sort & order', 'Swap two columns', 'In every line, the two columns change places. A line with too few columns is left alone.', [N('first', 'First column', 1), N('second', 'Second column', 2), T('delimiter', 'Delimiter', ',')], (t, p) => {
  const a = Math.max(1, Math.floor(p.first) || 1) - 1;
  const b = Math.max(1, Math.floor(p.second) || 1) - 1;
  return join(
    lines(t).map((l) => {
      const cols = l.split(p.delimiter);
      if (a >= cols.length || b >= cols.length) return l;
      [cols[a], cols[b]] = [cols[b], cols[a]];
      return cols.join(p.delimiter);
    })
  );
});
op('transpose', 'Sort & order', 'Transpose rows and columns', 'Rows become columns and columns become rows. A short row is padded with empty cells.', [T('delimiter', 'Delimiter', ',')], (t, p) => {
  const rows = lines(t).map((l) => l.split(p.delimiter));
  const width = Math.max(0, ...rows.map((r) => r.length));
  const out = [];
  for (let c = 0; c < width; c++) out.push(rows.map((r) => r[c] ?? '').join(p.delimiter));
  return join(out);
});

// -------------------------------------------------------- pad, trim & align
op('trim', 'Pad, trim & align', 'Trim both ends of each line', 'Spaces and tabs off the start and the end of every line.', [], (t) => join(lines(t).map((l) => l.trim())));
op('trim-left', 'Pad, trim & align', 'Trim the start of each line', 'Spaces and tabs off the start of every line.', [], (t) => join(lines(t).map((l) => l.trimStart())));
op('trim-right', 'Pad, trim & align', 'Trim the end of each line', 'Spaces and tabs off the end of every line.', [], (t) => join(lines(t).map((l) => l.trimEnd())));
op('strip-empty-lines', 'Pad, trim & align', 'Remove empty lines', 'Lines that are empty, or hold only spaces and tabs, go.', [], (t) => join(lines(t).filter((l) => l.trim() !== '')));
op('strip-all-whitespace', 'Pad, trim & align', 'Remove all whitespace', 'Every space, tab and line break goes. What is left is one unbroken run of characters.', [], (t) => t.replace(/\s+/g, ''));
op('pad-left', 'Pad, trim & align', 'Pad the start of each line', 'Each line is made at least this wide by adding a character at its start.', [N('width', 'Width', 20), T('with', 'Pad with', ' ')], (t, p) =>
  join(lines(t).map((l) => l.padStart(Math.max(0, Math.floor(p.width) || 0), (p.with || ' ').slice(0, 1) || ' ')))
);
op('pad-right', 'Pad, trim & align', 'Pad the end of each line', 'Each line is made at least this wide by adding a character at its end.', [N('width', 'Width', 20), T('with', 'Pad with', ' ')], (t, p) =>
  join(lines(t).map((l) => l.padEnd(Math.max(0, Math.floor(p.width) || 0), (p.with || ' ').slice(0, 1) || ' ')))
);
op('align-left', 'Pad, trim & align', 'Align left', 'Every line is padded at its end to the width of the longest line.', [], (t) => {
  const ls = lines(t);
  const w = Math.max(0, ...ls.map((l) => l.length));
  return join(ls.map((l) => l.padEnd(w)));
});
op('align-right', 'Pad, trim & align', 'Align right', 'Every line is padded at its start to the width of the longest line.', [], (t) => {
  const ls = lines(t);
  const w = Math.max(0, ...ls.map((l) => l.length));
  return join(ls.map((l) => l.padStart(w)));
});
op('align-center', 'Pad, trim & align', 'Align centre', 'Every line is padded on both sides to the width of the longest line.', [], (t) => {
  const ls = lines(t);
  const w = Math.max(0, ...ls.map((l) => l.length));
  return join(
    ls.map((l) => {
      const gap = w - l.length;
      const left = Math.floor(gap / 2);
      return ' '.repeat(left) + l + ' '.repeat(gap - left);
    })
  );
});
op('justify', 'Pad, trim & align', 'Justify paragraphs', 'Each paragraph is wrapped to the width and its spaces stretched so both edges line up. The last line of a paragraph is left as it is.', [N('width', 'Width', 72)], (t, p) => {
  const width = Math.max(10, Math.floor(p.width) || 72);
  const paras = String(t).split(/\n\s*\n/);
  const out = paras.map((para) => {
    const ws = para.split(/\s+/).filter(Boolean);
    const wrapped = [];
    let cur = [];
    let len = 0;
    for (const w of ws) {
      if (cur.length && len + 1 + w.length > width) {
        wrapped.push(cur);
        cur = [];
        len = 0;
      }
      cur.push(w);
      len += (cur.length > 1 ? 1 : 0) + w.length;
    }
    if (cur.length) wrapped.push(cur);
    return wrapped
      .map((lineWords, i) => {
        if (i === wrapped.length - 1 || lineWords.length < 2) return lineWords.join(' ');
        const gaps = lineWords.length - 1;
        const bare = lineWords.join('').length;
        let spaces = width - bare;
        const parts = [lineWords[0]];
        for (let g = 0; g < gaps; g++) {
          const each = Math.max(1, Math.round(spaces / (gaps - g)));
          parts.push(' '.repeat(each), lineWords[g + 1]);
          spaces -= each;
        }
        return parts.join('');
      })
      .join('\n');
  });
  return out.join('\n\n');
});
op('indent', 'Pad, trim & align', 'Indent each line', 'The text is added at the start of every line that is not empty.', [T('with', 'Indent with', '  ')], (t, p) => join(lines(t).map((l) => (l === '' ? l : p.with + l))));
op('unindent', 'Pad, trim & align', 'Unindent each line', 'One tab, or up to this many spaces, comes off the start of every line.', [N('spaces', 'Spaces to remove', 2)], (t, p) => {
  const n = Math.max(1, Math.floor(p.spaces) || 1);
  return join(
    lines(t).map((l) => {
      if (l.startsWith('\t')) return l.slice(1);
      let i = 0;
      while (i < n && l[i] === ' ') i++;
      return l.slice(i);
    })
  );
});
op('add-prefix', 'Pad, trim & align', 'Add a prefix to each line', 'The text goes at the start of every line.', [T('text', 'Prefix', '> ')], (t, p) => join(lines(t).map((l) => p.text + l)));
op('add-suffix', 'Pad, trim & align', 'Add a suffix to each line', 'The text goes at the end of every line.', [T('text', 'Suffix', ' ;')], (t, p) => join(lines(t).map((l) => l + p.text)));

// -------------------------------------------------------------------- slice
op('cut-length', 'Slice', 'Cut to a length', 'Keep the first so many characters and drop the rest.', [N('length', 'Characters to keep', 100)], (t, p) => t.slice(0, Math.max(0, Math.floor(p.length) || 0)));
op('extract-slice', 'Slice', 'Take a slice', 'Keep the characters from the start offset up to the end offset. Counting starts at 0.', [N('start', 'Start', 0), N('end', 'End', 10)], (t, p) => t.slice(Math.max(0, Math.floor(p.start) || 0), Math.max(0, Math.floor(p.end) || 0)));
op('head-lines', 'Slice', 'First lines', 'Keep the first so many lines.', [N('count', 'Lines', 10)], (t, p) => join(lines(t).slice(0, Math.max(0, Math.floor(p.count) || 0))));
op('tail-lines', 'Slice', 'Last lines', 'Keep the last so many lines.', [N('count', 'Lines', 10)], (t, p) => {
  const n = Math.max(0, Math.floor(p.count) || 0);
  return join(n === 0 ? [] : lines(t).slice(-n));
});
op('truncate-start', 'Slice', 'Drop from the start', 'The first so many characters go.', [N('count', 'Characters to drop', 10)], (t, p) => t.slice(Math.max(0, Math.floor(p.count) || 0)));
op('truncate-end', 'Slice', 'Drop from the end', 'The last so many characters go.', [N('count', 'Characters to drop', 10)], (t, p) => {
  const n = Math.max(0, Math.floor(p.count) || 0);
  return n === 0 ? t : t.slice(0, -n);
});

// --------------------------------------------------------------------- case
op('case-upper', 'Case', 'UPPERCASE', 'Every letter a capital.', [], (t) => t.toUpperCase());
op('case-lower', 'Case', 'lowercase', 'Every letter small.', [], (t) => t.toLowerCase());
op('case-title', 'Case', 'Title Case', 'The first letter of every word a capital, the rest small.', [], (t) => t.replace(/[\p{L}][\p{L}\p{N}'’-]*/gu, (w) => w.charAt(0).toUpperCase() + w.slice(1).toLowerCase()));
op('case-invert', 'Case', 'Invert case', 'Capitals become small and small letters become capitals.', [], (t) => [...t].map((c) => (c === c.toUpperCase() ? c.toLowerCase() : c.toUpperCase())).join(''));
op('case-alternating', 'Case', 'aLtErNaTiNg case', 'Letters take turns: small, capital, small, capital. Spaces and punctuation do not take a turn.', [], (t) => {
  let up = false;
  return [...t]
    .map((c) => {
      if (!/\p{L}/u.test(c)) return c;
      const out = up ? c.toUpperCase() : c.toLowerCase();
      up = !up;
      return out;
    })
    .join('');
});
op('case-random', 'Case', 'Random case', 'Each letter is a capital or not, by chance.', [], (t, p, ctx) => [...t].map((c) => (/\p{L}/u.test(c) ? (ctx.random() < 0.5 ? c.toUpperCase() : c.toLowerCase()) : c)).join(''));

// ---------------------------------------------------------- escape & encode
op('url-encode', 'Escape & encode', 'URL encode', 'Percent-encode the text, so it can ride in a web address.', [], (t) => encodeURIComponent(t));
op('url-decode', 'Escape & encode', 'URL decode', 'Turn percent-escapes back into characters. A bad escape is named, not swallowed.', [], (t) => {
  try {
    return decodeURIComponent(t);
  } catch {
    throw new Error('the text holds a percent-escape that does not decode');
  }
});
const HTML_ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
op('html-encode', 'Escape & encode', 'HTML encode', 'The five characters HTML treats specially become their entities.', [], (t) => t.replace(/[&<>"']/g, (c) => HTML_ESCAPES[c]));
op('html-decode', 'Escape & encode', 'HTML decode', 'Named and numbered entities become the characters they stand for.', [], (t) =>
  t
    .replace(/&#x([0-9a-fA-F]+);/g, (_, h) => String.fromCodePoint(parseInt(h, 16)))
    .replace(/&#(\d+);/g, (_, d) => String.fromCodePoint(Number(d)))
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&amp;/g, '&')
);
op('html-strip-tags', 'Escape & encode', 'Strip HTML tags', 'Tags go; the text between them stays.', [], (t) => t.replace(/<[^>]*>/g, ''));
op('xml-strip-tags', 'Escape & encode', 'Strip XML tags', 'Tags go; the text between them stays, and the XML declaration with them.', [], (t) => t.replace(/<\?[\s\S]*?\?>/g, '').replace(/<[^>]*>/g, ''));
op('slash-escape', 'Escape & encode', 'Slash escape', 'Backslashes, quotes and line breaks become their two-character escapes.', [], (t) =>
  t.replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/'/g, "\\'").replace(/\n/g, '\\n').replace(/\t/g, '\\t').replace(/\r/g, '\\r')
);
op('slash-unescape', 'Escape & encode', 'Slash unescape', 'Two-character escapes become what they stand for. An escape that is not known keeps its character and drops the slash.', [], (t) =>
  t.replace(/\\(.)/g, (_, c) => ({ n: '\n', t: '\t', r: '\r', '\\': '\\', '"': '"', "'": "'" })[c] ?? c)
);

const MORSE = {
  A: '.-', B: '-...', C: '-.-.', D: '-..', E: '.', F: '..-.', G: '--.', H: '....', I: '..', J: '.---', K: '-.-', L: '.-..', M: '--', N: '-.', O: '---', P: '.--.', Q: '--.-', R: '.-.', S: '...', T: '-', U: '..-', V: '...-', W: '.--', X: '-..-', Y: '-.--', Z: '--..',
  0: '-----', 1: '.----', 2: '..---', 3: '...--', 4: '....-', 5: '.....', 6: '-....', 7: '--...', 8: '---..', 9: '----.',
  '.': '.-.-.-', ',': '--..--', '?': '..--..', "'": '.----.', '!': '-.-.--', '/': '-..-.', '(': '-.--.', ')': '-.--.-', '&': '.-...', ':': '---...', ';': '-.-.-.', '=': '-...-', '+': '.-.-.', '-': '-....-', _: '..--.-', '"': '.-..-.', $: '...-..-', '@': '.--.-.',
};
const MORSE_BACK = Object.fromEntries(Object.entries(MORSE).map(([k, v]) => [v, k]));
export { MORSE };
op('morse-encode', 'Escape & encode', 'Morse encode', 'Letters and numbers become dots and dashes, letters apart by a space and words by a slash. A character with no Morse is dropped.', [], (t) =>
  t
    .toUpperCase()
    .split(/\s+/)
    .filter(Boolean)
    .map((word) => [...word].map((c) => MORSE[c]).filter(Boolean).join(' '))
    .join(' / ')
);
op('morse-decode', 'Escape & encode', 'Morse decode', 'Dots and dashes become letters. Words are apart by a slash. A group that is not Morse is named.', [], (t) =>
  t
    .split('/')
    .map((word) =>
      word
        .trim()
        .split(/\s+/)
        .filter(Boolean)
        .map((code) => {
          const c = MORSE_BACK[code];
          if (c === undefined) throw new Error(`"${code}" is not Morse code`);
          return c;
        })
        .join('')
    )
    .join(' ')
    .toLowerCase(),
  '... --- ...'
);
op('rot13', 'Escape & encode', 'ROT13', 'Every letter moves thirteen places through the alphabet. Running it again undoes it.', [], (t) =>
  t.replace(/[a-zA-Z]/g, (c) => String.fromCharCode((c <= 'Z' ? 65 : 97) + ((c.charCodeAt(0) - (c <= 'Z' ? 65 : 97) + 13) % 26)))
);
op('rot47', 'Escape & encode', 'ROT47', 'Every printable character moves 47 places through the 94 printable ones. Running it again undoes it.', [], (t) =>
  [...t].map((c) => {
    const code = c.codePointAt(0);
    return code >= 33 && code <= 126 ? String.fromCharCode(33 + ((code - 33 + 47) % 94)) : c;
  }).join('')
);
op('unicode-encode', 'Escape & encode', 'Text to code points', 'Each character written as its escape or its U+ number.', [S('style', 'Style', ['\\u escapes', 'U+ numbers'], '\\u escapes')], (t, p) =>
  [...t]
    .map((c) => {
      const cp = c.codePointAt(0);
      if (p.style === 'U+ numbers') return 'U+' + cp.toString(16).toUpperCase().padStart(4, '0');
      return cp <= 0xffff ? '\\u' + cp.toString(16).toUpperCase().padStart(4, '0') : '\\u{' + cp.toString(16).toUpperCase() + '}';
    })
    .join(p.style === 'U+ numbers' ? ' ' : '')
);
op('unicode-decode', 'Escape & encode', 'Code points to text', 'Escapes like \\u0041, \\u{1F600} and U+0041 become the characters they name.', [], (t) =>
  t
    .replace(/\\u\{([0-9a-fA-F]+)\}/g, (_, h) => String.fromCodePoint(parseInt(h, 16)))
    .replace(/\\u([0-9a-fA-F]{4})/g, (_, h) => String.fromCharCode(parseInt(h, 16)))
    .replace(/\bU\+([0-9a-fA-F]{4,6})\b/g, (_, h) => String.fromCodePoint(parseInt(h, 16)))
);

// --------------------------------------------------------- cleanup & extract
op('remove-punctuation', 'Cleanup & extract', 'Remove punctuation', 'Punctuation goes; letters, numbers, spaces and line breaks stay.', [], (t) => t.replace(/[\p{P}]+/gu, ''));
op('remove-diacritics', 'Cleanup & extract', 'Remove accents', 'é becomes e, ü becomes u: the marks that sit on letters are taken off them.', [], (t) => t.normalize('NFD').replace(/[\u0300-\u036f]/g, ''));
op('normalize-spacing', 'Cleanup & extract', 'Normalise spacing', 'Runs of spaces and tabs become one space, and no line ends with a space.', [], (t) => join(lines(t).map((l) => l.replace(/[ \t]+/g, ' ').trimEnd())));
op('grep-lines', 'Cleanup & extract', 'Keep lines that match', 'Only the lines that hold the pattern stay — or, turned round, only the lines that do not.', [T('pattern', 'Pattern', ''), S('mode', 'Pattern is', ['Plain text', 'Regular expression'], 'Plain text'), S('keep', 'Keep', ['Matches', 'Non-matches'], 'Matches')], (t, p) => {
  const test =
    p.mode === 'Regular expression'
      ? (() => {
          const rx = regexOf(p.pattern, '');
          return (l) => rx.test(l);
        })()
      : (l) => l.includes(p.pattern);
  return join(lines(t).filter((l) => (p.keep === 'Non-matches' ? !test(l) : test(l))));
});
op('find-replace', 'Cleanup & extract', 'Find and replace', 'Every occurrence of the text — or of the pattern — becomes the replacement.', [T('find', 'Find', 'the'), T('replace', 'Replace with', 'a'), S('mode', 'Find is', ['Plain text', 'Regular expression'], 'Plain text')], (t, p) => {
  if (p.find === '') throw new Error('there is nothing in Find: say what to look for');
  return p.mode === 'Regular expression' ? t.replace(regexOf(p.find, 'g'), p.replace) : t.split(p.find).join(p.replace);
});
op('extract-regex', 'Cleanup & extract', 'Extract pattern matches', 'Every match of the pattern, one per line. If the pattern has a group, the group is what is taken.', [T('pattern', 'Pattern', '\\d+')], (t, p) => {
  const rx = regexOf(p.pattern, 'g');
  const out = [];
  for (const m of t.matchAll(rx)) out.push(m[1] ?? m[0]);
  return join(out);
});
op('extract-emails', 'Cleanup & extract', 'Extract email addresses', 'Every address in the text, one per line.', [], (t) => join(t.match(/[\p{L}\p{N}._%+-]+@[\p{L}\p{N}.-]+\.[\p{L}]{2,}/gu) || []));
op('extract-urls', 'Cleanup & extract', 'Extract web addresses', 'Every http, https or www. address in the text, one per line.', [], (t) => join(t.match(/(?:https?:\/\/|www\.)[^\s<>"')\]]+/gi) || []));
op('extract-numbers', 'Cleanup & extract', 'Extract numbers', 'Every number in the text, one per line.', [], (t) => join(t.match(/-?\d+(?:\.\d+)?/g) || []));

// ----------------------------------------------------------------- analysis
// Analysis transforms answer a question about the text instead of changing
// it, so what they return is a short report. Put one at the end of a pipeline:
// anything after it would be transforming the report.
function diffLines(a, b) {
  const A = lines(a);
  const B = lines(b);
  if (A.length * B.length > 4_000_000) throw new Error('the two texts are too long to compare line by line here');
  const dp = Array.from({ length: A.length + 1 }, () => new Uint32Array(B.length + 1));
  for (let i = A.length - 1; i >= 0; i--) {
    for (let j = B.length - 1; j >= 0; j--) {
      dp[i][j] = A[i] === B[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }
  const out = [];
  let i = 0;
  let j = 0;
  let added = 0;
  let removed = 0;
  let same = 0;
  while (i < A.length && j < B.length) {
    if (A[i] === B[j]) {
      out.push('  ' + A[i]);
      i++;
      j++;
      same++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      out.push('- ' + A[i]);
      i++;
      removed++;
    } else {
      out.push('+ ' + B[j]);
      j++;
      added++;
    }
  }
  while (i < A.length) {
    out.push('- ' + A[i]);
    i++;
    removed++;
  }
  while (j < B.length) {
    out.push('+ ' + B[j]);
    j++;
    added++;
  }
  return { out, added, removed, same };
}
op('diff', 'Analysis', 'Compare with another text', 'A line-by-line comparison with the other text: - only in this one, + only in the other, two spaces for a line both hold.', [LT('other', 'The other text', '')], (t, p) => {
  const d = diffLines(t, p.other);
  return join([`# ${d.added} line(s) only in the other text, ${d.removed} only in this one, ${d.same} in both`, ...d.out]);
});
op('counts', 'Analysis', 'Count words, lines and time', 'How much text this is, and how long it takes to read or say.', [], (t) => {
  const words = wordsOf(t).length;
  const sentences = (t.match(/[^.!?]+[.!?]+/g) || []).length || (words ? 1 : 0);
  const paras = t.trim() === '' ? 0 : t.split(/\n\s*\n/).filter((x) => x.trim() !== '').length;
  const mins = (w, per) => (w === 0 ? '0 min' : `${Math.max(1, Math.round(w / per))} min`);
  return join([
    `characters: ${[...t].length}`,
    `words: ${words}`,
    `lines: ${lines(t).length}`,
    `sentences: ${sentences}`,
    `paragraphs: ${paras}`,
    `reading time: ${mins(words, 200)} (at 200 words a minute)`,
    `speaking time: ${mins(words, 130)} (at 130 words a minute)`,
  ]);
});
function frequencies(items, limit) {
  const counts = new Map();
  for (const it of items) counts.set(it, (counts.get(it) || 0) + 1);
  return [...counts.entries()]
    .sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1))
    .slice(0, limit)
    .map(([w, n]) => `${w} — ${n}`);
}
op('word-frequency', 'Analysis', 'Word frequency', 'The words that come up most, counted without case.', [N('limit', 'How many', 20)], (t, p) =>
  join(frequencies(wordsOf(t.toLowerCase()), Math.max(1, Math.floor(p.limit) || 20)))
);
op('ngrams', 'Analysis', 'N-grams', 'Runs of 1, 2 or 3 words, and how often each comes up.', [S('n', 'Words per run', ['1', '2', '3'], '2'), N('limit', 'How many', 20)], (t, p) => {
  const n = Number(p.n) || 2;
  const ws = wordsOf(t.toLowerCase());
  const grams = [];
  for (let i = 0; i + n <= ws.length; i++) grams.push(ws.slice(i, i + n).join(' '));
  return join(frequencies(grams, Math.max(1, Math.floor(p.limit) || 20)));
});
op('palindrome', 'Analysis', 'Palindrome check', 'Whether the text reads the same backwards, and which of its words do.', [], (t) => {
  const norm = t.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '');
  const whole = norm.length > 1 && norm === [...norm].reverse().join('');
  const words = [...new Set(wordsOf(t.toLowerCase()))].filter((w) => w.length >= 3 && w === [...w].reverse().join(''));
  return join([`the whole text: ${whole ? 'a palindrome' : 'not a palindrome'}`, `words that are: ${words.length ? words.join(', ') : 'none'}`]);
});
op('entropy', 'Analysis', 'Entropy', 'How unpredictable the characters are, in bits per character. Plain English sits near 4; a password should sit higher per character and be long besides.', [], (t) => {
  if (t === '') return 'characters: 0\nentropy: 0 bits per character';
  const counts = new Map();
  for (const c of t) counts.set(c, (counts.get(c) || 0) + 1);
  let h = 0;
  for (const n of counts.values()) {
    const p = n / t.length;
    h -= p * Math.log2(p);
  }
  return join([`characters: ${t.length}`, `different characters: ${counts.size}`, `entropy: ${h.toFixed(3)} bits per character`, `in all: ${(h * t.length).toFixed(1)} bits`]);
});

// --------------------------------------------------- novelty & generators
const MIRROR = { a: 'ɒ', b: 'd', c: 'ɔ', d: 'b', e: 'ɘ', f: 'ʇ', g: 'ƹ', h: 'h', i: 'i', j: 'ᒐ', k: 'ʞ', l: 'l', m: 'm', n: 'n', o: 'o', p: 'q', q: 'p', r: 'ɿ', s: 'ƨ', t: 'ƚ', u: 'u', v: 'v', w: 'w', x: 'x', y: 'y', z: 'z' };
op('mirror', 'Novelty & generators', 'Mirror text', 'The text as a mirror would show it: backwards, with the letters that have a mirror shape turned round.', [], (t) => [...t].map((c) => MIRROR[c] ?? MIRROR[c.toLowerCase()] ?? c).reverse().join(''));
const FLIP = { a: 'ɐ', b: 'q', c: 'ɔ', d: 'p', e: 'ǝ', f: 'ɟ', g: 'ƃ', h: 'ɥ', i: 'ᴉ', j: 'ɾ', k: 'ʞ', l: 'l', m: 'ɯ', n: 'u', o: 'o', p: 'd', q: 'b', r: 'ɹ', s: 's', t: 'ʇ', u: 'n', v: 'ʌ', w: 'ʍ', x: 'x', y: 'ʎ', z: 'z', '0': '0', '1': 'Ɩ', '2': 'ᄅ', '3': 'Ɛ', '4': 'ㄣ', '5': 'ϛ', '6': '9', '7': 'ㄥ', '8': '8', '9': '6', '.': '˙', ',': "'", '?': '¿', '!': '¡', '(': ')', ')': '(', '[': ']', ']': '[', '{': '}', '}': '{', '<': '>', '>': '<', '&': '⅋', '_': '‾' };
op('upside-down', 'Novelty & generators', 'Upside-down text', 'The text turned over: reversed, with each letter replaced by the one that looks like it upside down.', [], (t) =>
  [...t].map((c) => FLIP[c] ?? FLIP[c.toLowerCase()] ?? c).reverse().join('')
);
const ZALGO_UP = ['\u030d', '\u030e', '\u0304', '\u0305', '\u033f', '\u0311', '\u0306', '\u0310', '\u0352', '\u0357', '\u0351', '\u0307', '\u0308', '\u030a', '\u0342', '\u0343', '\u0344', '\u034a', '\u034b', '\u034c', '\u0303', '\u0302', '\u030c', '\u0350', '\u0300', '\u0301', '\u030b', '\u030f', '\u0312', '\u0313', '\u0314', '\u033d', '\u0309', '\u0363', '\u0364', '\u0365', '\u0366', '\u0367', '\u0368', '\u0369', '\u036a', '\u036b', '\u036c', '\u036d', '\u036e', '\u036f', '\u033e', '\u0353', '\u0354', '\u0355', '\u0356', '\u0359', '\u035a', '\u0323'];
const ZALGO_MID = ['\u0315', '\u031b', '\u0340', '\u0341', '\u0358', '\u0321', '\u0322', '\u0327', '\u0328', '\u0334', '\u0335', '\u0336', '\u034f', '\u035c', '\u035d', '\u035e', '\u035f', '\u0360', '\u0362', '\u0338', '\u0337', '\u0361', '\u0489'];
const ZALGO_DOWN = ['\u0316', '\u0317', '\u0318', '\u0319', '\u031c', '\u031d', '\u031e', '\u031f', '\u0320', '\u0324', '\u0325', '\u0326', '\u0329', '\u032a', '\u032b', '\u032c', '\u032d', '\u032e', '\u032f', '\u0330', '\u0331', '\u0332', '\u0333', '\u0339', '\u033a', '\u033b', '\u033c', '\u0345', '\u0347', '\u0348', '\u0349', '\u034d', '\u034e', '\u0353', '\u0354', '\u0355', '\u0356', '\u0359', '\u035a', '\u0323'];
op('zalgo', 'Novelty & generators', 'Zalgo text', 'Combining marks piled on every letter until it looks corrupted. It is decoration, and screen readers hate it.', [S('amount', 'How much', ['A little', 'A fair amount', 'A lot'], 'A fair amount')], (t, p, ctx) => {
  const per = p.amount === 'A little' ? [1, 2] : p.amount === 'A lot' ? [5, 9] : [2, 5];
  const add = (c, set) => {
    const n = per[0] + Math.floor(ctx.random() * (per[1] - per[0] + 1));
    let out = c;
    for (let i = 0; i < n; i++) out += pick(set, ctx.random);
    return out;
  };
  return [...t].map((c) => (/\s/.test(c) ? c : add(add(add(c, ZALGO_UP), ZALGO_MID), ZALGO_DOWN))).join('');
});
const LEET = { a: '4', b: '8', c: '(', e: '3', g: '9', h: '#', i: '1', l: '1', o: '0', s: '5', t: '7', z: '2' };
op('leetspeak', 'Novelty & generators', 'Leetspeak', 'Letters become the numbers and signs that look like them.', [], (t) => [...t].map((c) => LEET[c.toLowerCase()] ?? c).join(''));
op('typos', 'Novelty & generators', 'Add typos', 'Neighbouring letters swap places here and there, the way typing too fast does it. The text it is given is what gets the typos.', [], (t, p, ctx) => {
  const chars = [...t];
  const swaps = Math.max(1, Math.floor(chars.length / 20));
  for (let s = 0; s < swaps; s++) {
    const i = Math.floor(ctx.random() * Math.max(1, chars.length - 1));
    if (chars[i] && chars[i + 1] && /\p{L}/u.test(chars[i]) && /\p{L}/u.test(chars[i + 1])) {
      [chars[i], chars[i + 1]] = [chars[i + 1], chars[i]];
    }
  }
  return chars.join('');
});
const WORD_BANK = 'time way people world life hand part child eye woman place work week case point government company system son word eye money example family history story fish night day paper water room event idea store field beginning surface door table rock river fire sea wind wood song light garden colour sound note music heart ground line'.split(' ');
op('random-text', 'Novelty & generators', 'Generate random text', 'Sentences of ordinary words in no order that means anything. What it is given is ignored: a generator starts from nothing.', [N('words', 'Words', 20)], (t, p, ctx) => {
  const total = Math.max(1, Math.floor(p.words) || 20);
  const sentences = [];
  let left = total;
  while (left > 0) {
    const n = Math.min(left, 4 + Math.floor(ctx.random() * 7));
    const ws = [];
    for (let i = 0; i < n; i++) ws.push(pick(WORD_BANK, ctx.random));
    ws[0] = ws[0].charAt(0).toUpperCase() + ws[0].slice(1);
    sentences.push(ws.join(' ') + '.');
    left -= n;
  }
  return sentences.join(' ');
});

// A small pattern generator. What it understands, and no more: literal
// characters; . for any letter or digit; \d \w \s; a class in brackets, with
// ranges (a-z) and a leading ^ to leave characters out; (a|b) for a choice
// between literal runs; and the counts ?, *, +, {n} and {n,m} after any of
// those. Anything else — a group inside a group, a back-reference, a look-ahead
// — is refused by name, because a generator that half-understands a pattern
// hands back the wrong thing quietly.
const GEN_POOLS = { d: '0123456789', w: 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_', s: ' ' };
function parseGenPattern(pattern) {
  const atoms = [];
  let i = 0;
  const fail = (why) => {
    throw new Error(`the pattern cannot be generated from: ${why}`);
  };
  const readQuantifier = () => {
    const c = pattern[i];
    if (c === '?') {
      i++;
      return [0, 1];
    }
    if (c === '*') {
      i++;
      return [0, 5];
    }
    if (c === '+') {
      i++;
      return [1, 5];
    }
    if (c === '{') {
      const m = /^\{(\d+)(?:,(\d*))?\}/.exec(pattern.slice(i));
      if (!m) fail('a { count does not parse');
      i += m[0].length;
      const lo = Number(m[1]);
      const hi = m[2] === undefined ? lo : m[2] === '' ? lo + 5 : Number(m[2]);
      if (hi < lo) fail('the second number in a { count is the smaller');
      return [lo, hi];
    }
    return [1, 1];
  };
  while (i < pattern.length) {
    const c = pattern[i];
    let atom;
    if (c === '^' || c === '$') {
      i++;
      continue;
    } else if (c === '.') {
      atom = { pool: GEN_POOLS.w };
      i++;
    } else if (c === '\\') {
      const e = pattern[i + 1];
      if (e === undefined) fail('the pattern ends with a backslash');
      if (GEN_POOLS[e]) atom = { pool: GEN_POOLS[e] };
      else if ('dwsDWS'.includes(e)) fail(`\\${e} is not one of the escapes it knows (\\d, \\w, \\s)`);
      else if (/\d/.test(e)) fail('a back-reference has no text to point back at');
      else atom = { text: e };
      i += 2;
    } else if (c === '[') {
      const end = pattern.indexOf(']', i + 1);
      if (end < 0) fail('a [ class is not closed');
      let body = pattern.slice(i + 1, end);
      const negated = body.startsWith('^');
      if (negated) body = body.slice(1);
      let pool = '';
      for (let k = 0; k < body.length; k++) {
        if (body[k + 1] === '-' && body[k + 2] !== undefined && body[k + 2] !== ']') {
          const lo = body.charCodeAt(k);
          const hi = body.charCodeAt(k + 2);
          if (hi < lo) fail('a range in a [ class runs backwards');
          for (let cc = lo; cc <= hi; cc++) pool += String.fromCharCode(cc);
          k += 2;
        } else pool += body[k];
      }
      if (negated) pool = [...'abcdefghijklmnopqrstuvwxyz0123456789'].filter((ch) => !pool.includes(ch)).join('');
      if (!pool) fail('a [ class holds nothing to choose from');
      atom = { pool };
      i = end + 1;
    } else if (c === '(') {
      if (pattern[i + 1] === '?') fail('a (? group is not a choice it can make');
      const end = pattern.indexOf(')', i + 1);
      if (end < 0) fail('a ( group is not closed');
      const inner = pattern.slice(i + 1, end);
      if (/[()\\[\]]/.test(inner)) fail('a ( group holds plain text and | choices only');
      atom = { choices: inner.split('|') };
      i = end + 1;
    } else if (c === ')' || c === ']' || c === '{' || c === '?' || c === '*' || c === '+') {
      fail(`"${c}" has nothing before it to count`);
    } else {
      atom = { text: c };
      i++;
    }
    const [lo, hi] = readQuantifier();
    atoms.push({ ...atom, lo, hi });
  }
  return atoms;
}
export function generateFromPattern(pattern, random = Math.random) {
  const atoms = parseGenPattern(String(pattern));
  let out = '';
  for (const a of atoms) {
    const n = a.lo + Math.floor(random() * (a.hi - a.lo + 1));
    for (let k = 0; k < n; k++) {
      if (a.text !== undefined) out += a.text;
      else if (a.choices) out += pick(a.choices, random);
      else out += pick([...a.pool], random);
    }
  }
  return out;
}
op('regex-generate', 'Novelty & generators', 'Generate from a pattern', 'Makes text that the pattern would match. It understands literals, \\d \\w \\s, [classes] with ranges, (a|b) choices and the counts ? * + {n} {n,m} — nothing more, and it says so when a pattern asks for more. What it is given is ignored.', [T('pattern', 'Pattern', '\\d{4}')], (t, p, ctx) => generateFromPattern(p.pattern, ctx.random));

// ----------------------------------------------------------------- registry
/** The catalogue the panel renders from: everything but the functions. */
export function textlabCatalog() {
  return OPS.map(({ id, group, name, blurb, params, sample }) => ({ id, group, name, blurb, params, sample }));
}

export function getTextlabOp(id) {
  return OPS.find((o) => o.id === id) || null;
}

function withDefaults(entry, params) {
  const out = {};
  for (const spec of entry.params) {
    let v = params?.[spec.key];
    if (v === undefined || v === null || v === '') v = spec.def;
    if (spec.type === 'number') v = Number(v);
    out[spec.key] = v;
  }
  return out;
}

/** Run one transform. Throws an Error whose message is fit to show. */
export function applyTextlabOp(id, text, params = {}, ctx = {}) {
  const entry = getTextlabOp(id);
  if (!entry) throw new Error(`there is no transform called ${id}`);
  const run = entry.run(String(text ?? ''), withDefaults(entry, params), { random: ctx.random || Math.random });
  return String(run ?? '');
}

/**
 * Run a pipeline: each step's output is the next step's input, in the order
 * given. A step that fails stops the run and is named, with the count of the
 * steps that had already gone through.
 */
export function runTextlabPipeline(text, steps, ctx = {}) {
  let current = String(text ?? '');
  const list = Array.isArray(steps) ? steps : [];
  for (let i = 0; i < list.length; i++) {
    try {
      current = applyTextlabOp(list[i].id, current, list[i].params || {}, ctx);
    } catch (e) {
      return { ok: false, error: e.message, step: i, done: i, text: current };
    }
  }
  return { ok: true, text: current, steps: list.length };
}
