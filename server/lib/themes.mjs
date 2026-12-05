// Themes, as a list of variables and nothing more.
//
// A Sift theme is a set of values for the variables in THEME_VARS — the
// colours the whole interface is drawn from, and nothing else: not layout,
// not fonts, not anyone's CSS. A built-in theme is a var set kept here. A
// custom theme is a var set the person pastes into Settings, in the same
// shape: lines of `--name: value;`, as a stylesheet for :root would hold
// them.
//
// The paste is never trusted and never sent to the page as it came. It is
// read here, declaration by declaration: a name that is not in the list, or
// a value that is not a plain colour, refuses the whole paste, by name, so
// the page can say what was wrong and keep the theme it had. What reaches
// the page is the var set this module made, rebuilt as CSS by varsToCss —
// so a stylesheet the person pastes can set the accent colour and cannot
// carry a rule, a url() or a script of any kind into the page.

/** The contract: the variables a theme may set, and what each one colours. */
export const THEME_VARS = [
  { name: '--surf-0', label: 'The window behind everything' },
  { name: '--surf-1', label: 'Panels and the list' },
  { name: '--surf-2', label: 'Cards and sheets' },
  { name: '--surf-3', label: 'Raised controls' },
  { name: '--surf-4', label: 'The most raised surface' },
  { name: '--stroke', label: 'Borders' },
  { name: '--stroke-soft', label: 'Faint borders' },
  { name: '--text-1', label: 'Text' },
  { name: '--text-2', label: 'Text, quieter' },
  { name: '--text-3', label: 'Text, faintest' },
  { name: '--accent', label: 'The accent: selection, links, focus' },
  { name: '--accent-2', label: 'The second accent' },
  { name: '--accent-ink', label: 'Text on the accent' },
  { name: '--accent-soft', label: 'The accent, as a wash' },
  { name: '--danger', label: 'Danger and errors' },
  { name: '--danger-soft', label: 'Danger, as a wash' },
  { name: '--ok', label: 'Done and well' },
  { name: '--ok-soft', label: 'Done, as a wash' },
  { name: '--warn', label: 'Warnings' },
  { name: '--warn-soft', label: 'Warnings, as a wash' },
  { name: '--kw', label: 'A keyword match in search' },
  { name: '--sem', label: 'A fuzzy match in search' },
  { name: '--both', label: 'Both retrievers agreeing' },
  { name: '--mark', label: 'Marked text' },
];

const KNOWN = new Set(THEME_VARS.map((v) => v.name));
// A colour and nothing else: hex, rgb()/rgba()/hsl()/hsla() with numbers, or
// one word of a colour name. No url, no expression, no second declaration.
const VALUE = /^(#[0-9a-fA-F]{3,8}|[a-zA-Z]+|(?:rgb|rgba|hsl|hsla)\([\d\s.,%a-z]+\))$/;

/**
 * Read a pasted theme. Returns { ok, vars, error }: on a refusal, vars is
 * empty and error names the first thing that was wrong, because the page
 * shows it and keeps the theme it had.
 */
export function parseThemeCss(text) {
  const src = String(text ?? '').replace(/\/\*[\s\S]*?\*\//g, '');
  // Only declarations are read out of the paste; anything else in it — a
  // rule, an @-block, markup — never reaches the page, because what the page
  // gets is varsToCss of the var set below, and a value that is not a plain
  // colour refuses the whole paste.
  const vars = {};
  const decl = /(--[a-z0-9-]+)\s*:\s*([^;{}]+);?/gi;
  let m;
  let found = 0;
  while ((m = decl.exec(src)) !== null) {
    found++;
    const name = m[1].toLowerCase();
    const value = m[2].trim();
    if (!KNOWN.has(name)) return { ok: false, vars: {}, error: `${name} is not a variable a theme may set` };
    if (!VALUE.test(value)) return { ok: false, vars: {}, error: `${name}: "${value}" is not a plain colour` };
    vars[name] = value;
  }
  if (!found) return { ok: false, vars: {}, error: 'no variable declarations were found in that text' };
  return { ok: true, vars, error: null };
}

/** A var set as CSS, rebuilt here so nothing pasted reaches the page raw. */
export function varsToCss(vars) {
  const body = Object.entries(vars)
    .filter(([name]) => KNOWN.has(name))
    .map(([name, value]) => `${name}: ${value};`)
    .join(' ');
  return `:root { ${body} }`;
}

/**
 * Two themes beyond the dark and light the stylesheet itself holds, kept as
 * var sets and applied by the same road as a custom one, which is the point:
 * the mechanism is proved by themes that use it. `base` is the built-in the
 * page starts from, for the things a var set does not carry (colour-scheme,
 * the shadows).
 */
export const BUILTIN_THEMES = [
  {
    id: 'midnight',
    name: 'Midnight',
    base: 'dark',
    vars: {
      '--surf-0': '#05070d', '--surf-1': '#090d18', '--surf-2': '#0e1424', '--surf-3': '#141d33', '--surf-4': '#1c2947',
      '--stroke': '#22304f', '--stroke-soft': '#182238',
      '--text-1': '#e8eeff', '--text-2': '#a3b1d4', '--text-3': '#67769c',
      '--accent': '#6ea8ff', '--accent-2': '#b48bff', '--accent-ink': '#060a14', '--accent-soft': 'rgba(110, 168, 255, 0.14)',
      '--danger': '#ff7a8a', '--danger-soft': 'rgba(255, 122, 138, 0.14)',
      '--ok': '#4ade9e', '--ok-soft': 'rgba(74, 222, 158, 0.13)',
      '--warn': '#ffcf7a', '--warn-soft': 'rgba(255, 207, 122, 0.14)',
      '--kw': '#7cc7ff', '--sem': '#c39bff', '--both': '#6ee7b7', '--mark': '#ffe1a8',
    },
  },
  {
    id: 'sepia',
    name: 'Sepia',
    base: 'light',
    vars: {
      '--surf-0': '#e9e0cd', '--surf-1': '#f4ecda', '--surf-2': '#fbf7ec', '--surf-3': '#efe6d0', '--surf-4': '#e6dabd',
      '--stroke': '#d5c6a3', '--stroke-soft': '#e2d7ba',
      '--text-1': '#2e2417', '--text-2': '#5d4f38', '--text-3': '#97835f',
      '--accent': '#9a5b13', '--accent-2': '#b3541e', '--accent-ink': '#fff8ea', '--accent-soft': 'rgba(154, 91, 19, 0.12)',
      '--danger': '#b3372c', '--danger-soft': 'rgba(179, 55, 44, 0.12)',
      '--ok': '#4a7c2f', '--ok-soft': 'rgba(74, 124, 47, 0.12)',
      '--warn': '#a86a00', '--warn-soft': 'rgba(168, 106, 0, 0.13)',
      '--kw': '#0b74c4', '--sem': '#7434c0', '--both': '#2f7a4d', '--mark': '#7a5200',
    },
  },
];

// --------------------------------------------------------------- theme files
// A theme saved and shared as a file: the variables, which built-in theme it
// starts from, and the look around it (density, layout, the preview pane).
// Group 6 of the plan to replace OneCommander offline. A file is checked as
// a paste is: every variable known, every value a plain colour, and what the
// page applies is rebuilt from the checked values.

export const THEME_FILE_EXT = '.sift-theme.json';
const BASES = new Set(['dark', 'light']);
const DENSITIES = new Set(['comfortable', 'compact']);
const LAYOUTS = new Set(['list', 'columns', 'dual']);

/** Read a theme file's text. Returns { ok, theme, error }. */
export function parseThemeFile(text) {
  let j;
  try {
    j = JSON.parse(String(text ?? ''));
  } catch {
    return { ok: false, theme: null, error: 'that is not a theme file: it is not JSON' };
  }
  if (!j || typeof j !== 'object' || j.sift_theme !== 1) return { ok: false, theme: null, error: 'that is not a Sift theme file (it has no "sift_theme": 1)' };
  const name = String(j.name ?? '').trim();
  if (!name || name.length > 60) return { ok: false, theme: null, error: 'a theme needs a name of 1 to 60 characters' };
  if (!BASES.has(j.base)) return { ok: false, theme: null, error: '"base" is "dark" or "light"' };
  if (!j.vars || typeof j.vars !== 'object' || Array.isArray(j.vars)) return { ok: false, theme: null, error: 'a theme needs "vars": the colours it sets' };
  const css = Object.entries(j.vars).map(([k, v]) => `${k}: ${v};`).join('\n');
  const checked = parseThemeCss(css);
  if (!checked.ok) return { ok: false, theme: null, error: checked.error };
  for (const [key, set] of [['density', DENSITIES], ['layout', LAYOUTS]]) {
    if (j[key] != null && !set.has(j[key])) return { ok: false, theme: null, error: `"${key}" is one of ${[...set].join(', ')}` };
  }
  if (j.preview != null && typeof j.preview !== 'boolean') return { ok: false, theme: null, error: '"preview" is true or false' };
  return {
    ok: true,
    error: null,
    theme: { name, base: j.base, vars: checked.vars, density: j.density ?? null, layout: j.layout ?? null, preview: j.preview ?? null },
  };
}

/** A theme as the text of a file. */
export function themeFileText(theme) {
  const out = { sift_theme: 1, name: theme.name, base: theme.base, vars: theme.vars };
  for (const k of ['density', 'layout', 'preview']) if (theme[k] != null) out[k] = theme[k];
  return `${JSON.stringify(out, null, 2)}\n`;
}

/** A file name for a theme: its name, made safe for every system. */
export function themeFileName(name) {
  const safe = String(name).replace(/[<>:"/\\|?*\u0000-\u001f]/g, '-').replace(/[. ]+$/, '').trim() || 'theme';
  return `${safe}${THEME_FILE_EXT}`;
}
