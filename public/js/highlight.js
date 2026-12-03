// Syntax colouring for the preview, written here: no library, nothing fetched.
//
// It is a scanner, not a parser: comments, strings, numbers, keywords, and a
// few language-specific marks (a Markdown heading, an HTML tag, a TOML key).
// It reads each character once and never backtracks, so a file of any shape
// costs time in proportion to its length, and the page caps how much of a
// file it colours (MAX_CHARS) and colours the rest as plain text.
//
// The output is tokens, [{ t: text, c: class | '' }], not HTML: the preview's
// find marks its matches across them (renderTokens), and every piece of text
// is escaped once, there.

export const MAX_CHARS = 400_000;

const C_LIKE_KW = 'break case catch class const continue default do else enum export extends false finally for function if import in instanceof new null return static super switch this throw true try typeof var void while';
const LANGS = {
  js: {
    line: '//', block: ['/*', '*/'], quotes: '\'"`',
    kw: `${C_LIKE_KW} async await yield let of from as undefined get set delete with`,
    types: 'Array Object String Number Boolean Promise Map Set Date Error JSON Math RegExp Symbol BigInt',
  },
  ts: {
    line: '//', block: ['/*', '*/'], quotes: '\'"`',
    kw: `${C_LIKE_KW} async await yield let of from as undefined interface type implements private public protected readonly declare namespace abstract keyof infer is never unknown any`,
    types: 'string number boolean void object Array Promise Record Partial Map Set',
  },
  json: { quotes: '"', kw: 'true false null', keyBeforeColon: true },
  py: {
    line: '#', quotes: '\'"', triple: true,
    kw: 'and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return True try while with yield match case self',
    types: 'int float str bool list dict set tuple bytes object type Exception',
  },
  rs: {
    line: '//', block: ['/*', '*/'], quotes: '"',
    kw: 'as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while',
    types: 'i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64 bool char str String Vec Option Result Box Some None Ok Err',
  },
  c: {
    line: '//', block: ['/*', '*/'], quotes: '\'"', preprocessor: true,
    kw: `${C_LIKE_KW} auto char double extern float goto inline int long register short signed sizeof struct typedef union unsigned volatile namespace template typename using public private protected virtual override nullptr bool`,
    types: 'size_t uint8_t uint16_t uint32_t uint64_t int8_t int16_t int32_t int64_t std string vector',
  },
  java: {
    line: '//', block: ['/*', '*/'], quotes: '\'"',
    kw: `${C_LIKE_KW} abstract assert boolean byte char double final float goto implements int interface long native package private protected public short synchronized throws transient volatile var record sealed permits`,
    types: 'String Integer Long Double Object List Map Set Optional',
  },
  cs: {
    line: '//', block: ['/*', '*/'], quotes: '\'"',
    kw: `${C_LIKE_KW} abstract as base bool byte char checked decimal delegate double event explicit extern fixed float foreach goto implicit int interface internal is lock long namespace object operator out override params private protected public readonly ref sbyte sealed short sizeof stackalloc string struct uint ulong unchecked unsafe ushort using virtual async await var record`,
    types: 'String Task List Dictionary',
  },
  go: {
    line: '//', block: ['/*', '*/'], quotes: '\'"`',
    kw: 'break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var true false nil iota',
    types: 'int int8 int16 int32 int64 uint uint8 uint16 uint32 uint64 float32 float64 string bool byte rune error any',
  },
  kt: { line: '//', block: ['/*', '*/'], quotes: '\'"', kw: `${C_LIKE_KW} fun val var when object companion data sealed open override private internal is as null`, types: 'Int Long String Boolean List Map Unit Any' },
  swift: { line: '//', block: ['/*', '*/'], quotes: '"', kw: `${C_LIKE_KW} func let var guard struct protocol extension init deinit self Self nil in where inout`, types: 'Int String Bool Double Array Dictionary Optional' },
  php: { line: '//', block: ['/*', '*/'], quotes: '\'"', kw: `${C_LIKE_KW} echo function public private protected namespace use require include array fn match`, types: '' },
  rb: { line: '#', quotes: '\'"', kw: 'alias and begin break case class def defined do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true undef unless until when while yield require attr_accessor', types: '' },
  lua: { line: '--', block: ['--[[', ']]'], quotes: '\'"', kw: 'and break do else elseif end false for function goto if in local nil not or repeat return then true until while self', types: '' },
  sh: { line: '#', quotes: '\'"', kw: 'if then else elif fi for while until do done case esac function in return local export echo exit set unset source read shift', types: '' },
  ps1: { line: '#', block: ['<#', '#>'], quotes: '\'"', ci: true, kw: 'begin break catch class continue data do dynamicparam else elseif end exit filter finally for foreach from function if in param process return switch throw trap try until using var while', types: '' },
  sql: { line: '--', block: ['/*', '*/'], quotes: '\'"', ci: true, kw: 'select from where and or not insert into values update set delete create table index view drop alter add primary key foreign references join left right inner outer on group by order having limit offset as distinct union all null is in like between case when then else end begin commit rollback transaction pragma integer text real blob default unique', types: '' },
  css: { block: ['/*', '*/'], quotes: '\'"', css: true, kw: 'important media supports keyframes import from to and not only', types: '' },
  toml: { line: '#', quotes: '\'"', kw: 'true false', keyBeforeEquals: true, sections: true },
  ini: { line: ';', quotes: '"', kw: 'true false yes no on off', keyBeforeEquals: true, sections: true, hashComments: true },
  yaml: { line: '#', quotes: '\'"', kw: 'true false null yes no on off', keyBeforeColon: true },
  md: { markdown: true },
  html: { markup: true },
  diff: { diff: true },
  text: {},
};

const BY_EXT = {
  js: 'js', mjs: 'js', cjs: 'js', jsx: 'js',
  ts: 'ts', tsx: 'ts', mts: 'ts', cts: 'ts',
  json: 'json', jsonl: 'json', ndjson: 'json', webmanifest: 'json', ipynb: 'json',
  py: 'py', pyw: 'py',
  rs: 'rs',
  c: 'c', h: 'c', cpp: 'c', cc: 'c', cxx: 'c', hpp: 'c', hh: 'c',
  java: 'java', cs: 'cs', go: 'go', kt: 'kt', kts: 'kt', swift: 'swift', php: 'php', rb: 'rb', lua: 'lua',
  sh: 'sh', bash: 'sh', zsh: 'sh',
  ps1: 'ps1', psm1: 'ps1', psd1: 'ps1',
  sql: 'sql', css: 'css', scss: 'css', less: 'css',
  toml: 'toml', ini: 'ini', cfg: 'ini', conf: 'ini', properties: 'ini', reg: 'ini',
  yml: 'yaml', yaml: 'yaml',
  md: 'md', markdown: 'md',
  html: 'html', htm: 'html', xml: 'html', svg: 'html', xaml: 'html', vue: 'html',
  diff: 'diff', patch: 'diff',
};

/** The language for a file name, or 'text'. */
export function languageFor(name) {
  const n = String(name || '').toLowerCase();
  if (n === 'dockerfile' || n === 'makefile') return 'sh';
  const ext = n.includes('.') ? n.slice(n.lastIndexOf('.') + 1) : '';
  return BY_EXT[ext] || 'text';
}

/** The language names this module knows, for tests and a picker. */
export const LANGUAGES = Object.keys(LANGS);

const sets = new Map();
function wordSet(lang, which) {
  const key = `${lang}:${which}`;
  if (!sets.has(key)) {
    const words = (LANGS[lang]?.[which] || '').split(/\s+/).filter(Boolean);
    sets.set(key, new Set(LANGS[lang]?.ci ? words.map((w) => w.toLowerCase()) : words));
  }
  return sets.get(key);
}

const isIdStart = (ch) => /[A-Za-z_$\u00C0-\uFFFF]/.test(ch);
const isId = (ch) => /[\w$\u00C0-\uFFFF]/.test(ch);
const isDigit = (ch) => ch >= '0' && ch <= '9';

/**
 * Tokens for `text` in `lang`. Text past MAX_CHARS is one plain token.
 * Concatenating every token's `t` gives back `text` exactly.
 */
export function tokenize(text, lang = 'text') {
  const src = String(text ?? '');
  const head = src.length > MAX_CHARS ? src.slice(0, MAX_CHARS) : src;
  const spec = LANGS[lang] || LANGS.text;
  let out;
  if (spec.markdown) out = tokenizeMarkdown(head);
  else if (spec.markup) out = tokenizeMarkup(head);
  else if (spec.diff) out = tokenizeDiff(head);
  else if (lang === 'text') out = head ? [{ t: head, c: '' }] : [];
  else out = tokenizeCode(head, lang, spec);
  if (head.length < src.length) out.push({ t: src.slice(MAX_CHARS), c: '' });
  return merge(out);
}

// Joins neighbours of the same class, so the page makes fewer elements.
function merge(tokens) {
  const out = [];
  for (const tk of tokens) {
    if (!tk.t) continue;
    const last = out[out.length - 1];
    if (last && last.c === tk.c) last.t += tk.t;
    else out.push({ t: tk.t, c: tk.c });
  }
  return out;
}

function tokenizeCode(s, lang, spec) {
  const out = [];
  const kw = wordSet(lang, 'kw');
  const types = wordSet(lang, 'types');
  const n = s.length;
  let i = 0;
  let plain = 0;
  let lineStart = true;
  const flush = (to) => {
    if (to > plain) out.push({ t: s.slice(plain, to), c: '' });
  };
  const emit = (from, to, c) => {
    flush(from);
    out.push({ t: s.slice(from, to), c });
    plain = to;
    i = to;
  };
  const untilEol = (from) => {
    const e = s.indexOf('\n', from);
    return e < 0 ? n : e;
  };
  while (i < n) {
    const ch = s[i];
    if (ch === '\n') {
      lineStart = true;
      i++;
      continue;
    }
    const startOfLine = lineStart;
    if (ch !== ' ' && ch !== '\t') lineStart = false;
    // Block comments first: Lua's "--[[" begins with its line comment.
    if (spec.block && s.startsWith(spec.block[0], i)) {
      const e = s.indexOf(spec.block[1], i + spec.block[0].length);
      emit(i, e < 0 ? n : e + spec.block[1].length, 'cm');
      continue;
    }
    if (spec.line && s.startsWith(spec.line, i)) {
      emit(i, untilEol(i), 'cm');
      continue;
    }
    if (spec.hashComments && ch === '#' && startOfLine) {
      emit(i, untilEol(i), 'cm');
      continue;
    }
    if (spec.preprocessor && ch === '#' && startOfLine) {
      emit(i, untilEol(i), 'pp');
      continue;
    }
    if (spec.sections && ch === '[' && startOfLine) {
      const e = s.indexOf(']', i);
      const eol = untilEol(i);
      if (e > 0 && e < eol) {
        emit(i, e + 1, 'sec');
        continue;
      }
    }
    if (spec.quotes && spec.quotes.includes(ch)) {
      // Python's triple quotes run over lines.
      if (spec.triple && s.startsWith(ch.repeat(3), i)) {
        const e = s.indexOf(ch.repeat(3), i + 3);
        emit(i, e < 0 ? n : e + 3, 'str');
        continue;
      }
      let j = i + 1;
      const multiline = ch === '`';
      while (j < n && s[j] !== ch && (multiline || s[j] !== '\n')) j += s[j] === '\\' ? 2 : 1;
      const end = Math.min(n, j + (s[j] === ch ? 1 : 0));
      // A quoted key: "name": in JSON and YAML.
      let c = 'str';
      if (spec.keyBeforeColon) {
        let k = end;
        while (k < n && (s[k] === ' ' || s[k] === '\t')) k++;
        if (s[k] === ':') c = 'key';
      }
      emit(i, end, c);
      continue;
    }
    if (isDigit(ch) || (ch === '.' && isDigit(s[i + 1] || ''))) {
      if (i > 0 && isId(s[i - 1])) {
        i++;
        continue;
      }
      let j = i + 1;
      while (j < n && /[\w.]/.test(s[j])) j++;
      emit(i, j, 'num');
      continue;
    }
    if (spec.css && (ch === '#' || ch === '.') && startOfLine) {
      let j = i + 1;
      while (j < n && /[\w-]/.test(s[j])) j++;
      if (j > i + 1) {
        emit(i, j, 'fn');
        continue;
      }
    }
    if (isIdStart(ch)) {
      let j = i + 1;
      while (j < n && (isId(s[j]) || (spec.css && s[j] === '-'))) j++;
      const word = s.slice(i, j);
      const look = spec.ci ? word.toLowerCase() : word;
      let k = j;
      while (k < n && (s[k] === ' ' || s[k] === '\t')) k++;
      if (spec.keyBeforeEquals && startOfLine && (s[k] === '=' || s[k] === ':')) emit(i, j, 'key');
      else if (spec.keyBeforeColon && startOfLine && s[k] === ':') emit(i, j, 'key');
      else if (spec.css && s[k] === ':' && !startOfLine) emit(i, j, 'key');
      else if (kw.has(look)) emit(i, j, 'kw');
      else if (types.has(look)) emit(i, j, 'ty');
      else if (s[k] === '(') emit(i, j, 'fn');
      else i = j;
      continue;
    }
    i++;
  }
  flush(n);
  return out;
}

function tokenizeMarkdown(s) {
  const out = [];
  let inFence = false;
  for (const line of s.split(/(?<=\n)/)) {
    const bare = line.replace(/\r?\n$/, '');
    if (/^\s*(```|~~~)/.test(bare)) {
      inFence = !inFence;
      out.push({ t: line, c: 'cm' });
    } else if (inFence) out.push({ t: line, c: 'str' });
    else if (/^#{1,6}\s/.test(bare)) out.push({ t: line, c: 'kw' });
    else if (/^\s*>/.test(bare)) out.push({ t: line, c: 'cm' });
    else if (/^\s*([-*+]|\d+[.)])\s/.test(bare)) {
      const m = bare.match(/^\s*([-*+]|\d+[.)])\s/)[0];
      out.push({ t: m, c: 'num' }, ...inlineMarkdown(line.slice(m.length)));
    } else out.push(...inlineMarkdown(line));
  }
  return out;
}

function inlineMarkdown(s) {
  const out = [];
  let plain = 0;
  const re = /`[^`\n]+`|\[[^\]\n]*\]\([^)\n]*\)|\*\*[^*\n]+\*\*|https?:\/\/[^\s)]+/g;
  let m;
  while ((m = re.exec(s))) {
    if (m.index > plain) out.push({ t: s.slice(plain, m.index), c: '' });
    const c = m[0][0] === '`' ? 'str' : m[0][0] === '*' ? 'kw' : 'fn';
    out.push({ t: m[0], c });
    plain = m.index + m[0].length;
  }
  if (plain < s.length) out.push({ t: s.slice(plain), c: '' });
  return out;
}

function tokenizeMarkup(s) {
  const out = [];
  const n = s.length;
  let i = 0;
  let plain = 0;
  const push = (from, to, c) => {
    if (from > plain) out.push({ t: s.slice(plain, from), c: '' });
    out.push({ t: s.slice(from, to), c });
    plain = to;
  };
  while (i < n) {
    if (s.startsWith('<!--', i)) {
      const e = s.indexOf('-->', i + 4);
      const end = e < 0 ? n : e + 3;
      push(i, end, 'cm');
      i = end;
      continue;
    }
    if (s[i] === '<' && /[A-Za-z/!?]/.test(s[i + 1] || '')) {
      // The tag's name, then its attributes and their values, to the '>'.
      let j = i + 1;
      while (j < n && /[\w:/!?.-]/.test(s[j])) j++;
      push(i, j, 'kw');
      while (j < n && s[j] !== '>') {
        if (s[j] === '"' || s[j] === "'") {
          const q = s[j];
          const e = s.indexOf(q, j + 1);
          const end = e < 0 ? n : e + 1;
          push(j, end, 'str');
          j = end;
        } else if (/[\w:-]/.test(s[j])) {
          let k = j;
          while (k < n && /[\w:.-]/.test(s[k])) k++;
          push(j, k, 'key');
          j = k;
        } else j++;
      }
      if (j < n) {
        push(j, j + 1, 'kw');
        j++;
      }
      i = j;
      continue;
    }
    if (s[i] === '&') {
      const m = /^&#?\w{1,10};/.exec(s.slice(i, i + 12));
      if (m) {
        push(i, i + m[0].length, 'num');
        i += m[0].length;
        continue;
      }
    }
    i++;
  }
  if (plain < n) out.push({ t: s.slice(plain), c: '' });
  return out;
}

function tokenizeDiff(s) {
  return s.split(/(?<=\n)/).map((line) => ({
    t: line,
    c: line.startsWith('+++') || line.startsWith('---') ? 'kw' : line.startsWith('+') ? 'add' : line.startsWith('-') ? 'del' : line.startsWith('@@') ? 'fn' : '',
  }));
}

const ESC = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
export const escapeText = (s) => String(s).replace(/[&<>"']/g, (c) => ESC[c]);

/**
 * HTML for tokens, with the ranges in `marks` ([start, end) in the text)
 * wrapped in <mark>, the `current` one marked as such. Every character of
 * text is escaped here and nowhere else.
 */
export function renderTokens(tokens, marks = [], current = -1) {
  let html = '';
  let pos = 0;
  let m = 0; // the first mark that has not ended before this token
  for (const tk of tokens) {
    const start = pos;
    const end = pos + tk.t.length;
    while (m < marks.length && marks[m][1] <= start) m++;
    let at = start;
    let piece = '';
    // A mark may run over several tokens: each gets its own part of it.
    for (let k = m; k < marks.length && marks[k][0] < end; k++) {
      const a = Math.max(marks[k][0], at);
      const b = Math.min(marks[k][1], end);
      piece += escapeText(tk.t.slice(at - start, a - start));
      piece += `<mark data-m="${k}"${k === current ? ' class="cur"' : ''}>${escapeText(tk.t.slice(a - start, b - start))}</mark>`;
      at = b;
      if (marks[k][1] > end) break;
    }
    piece += escapeText(tk.t.slice(at - start));
    html += tk.c ? `<span class="hl-${tk.c}">${piece}</span>` : piece;
    pos = end;
  }
  return html;
}

/**
 * Where `query` is found in `text`: [start, end) pairs, at most `limit`.
 * Plain text unless `regex`; case ignored unless `caseSensitive`. A pattern
 * that does not compile is { error }.
 */
export function findInText(text, query, { regex = false, caseSensitive = false, limit = 5000 } = {}) {
  const out = [];
  if (!query) return { ranges: out };
  if (regex) {
    let rx;
    try {
      rx = new RegExp(query, caseSensitive ? 'g' : 'gi');
    } catch (e) {
      return { ranges: out, error: String(e.message).split(': ').pop() };
    }
    let m;
    while ((m = rx.exec(text)) && out.length < limit) {
      if (m[0] === '') {
        rx.lastIndex++;
        continue;
      }
      out.push([m.index, m.index + m[0].length]);
    }
    return { ranges: out, more: out.length >= limit };
  }
  const hay = caseSensitive ? text : text.toLowerCase();
  const needle = caseSensitive ? query : query.toLowerCase();
  let at = hay.indexOf(needle);
  while (at >= 0 && out.length < limit) {
    out.push([at, at + needle.length]);
    at = hay.indexOf(needle, at + needle.length);
  }
  return { ranges: out, more: out.length >= limit };
}
