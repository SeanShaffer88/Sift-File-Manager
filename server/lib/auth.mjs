// Who may use the API: whoever has Sift's token.
//
// The host and origin checks (guard.mjs) keep other machines and other web
// sites out. They could not tell one program on this machine from another,
// or one user of it from another: anything that could reach the port could
// move files, delete them and, through the terminal, run programs as the
// person who started Sift. Now every request to /api/ must carry the token.
//
// The token is made once, kept in the data folder (`token`, readable by its
// owner only where the system allows), and printed in the link Sift shows
// when it starts. Opening that link swaps the token for a cookie that only
// this server's own page can send (HttpOnly, SameSite=Strict), and takes it
// out of the address. A script sends it in the X-Sift-Token header.
//
// The page's own files (scripts, styles, icons) need no token: they are the
// same for everyone and say nothing about the files Sift manages.
import fs from 'node:fs';
import path from 'node:path';
import { randomBytes, timingSafeEqual } from 'node:crypto';

export const HEADER = 'x-sift-token';
export const MIN_LENGTH = 16;

/** The cookie's name: one per port, so two Sifts on one machine do not share one. */
export const cookieName = (port) => `sift_token_${port}`;

/**
 * The token: SIFT_TOKEN when it is set, else the one kept in the data
 * folder, else a new one, kept there.
 */
export function loadToken(dataDir, env = process.env) {
  if (env.SIFT_TOKEN) {
    if (String(env.SIFT_TOKEN).length < MIN_LENGTH) throw new Error(`SIFT_TOKEN must be at least ${MIN_LENGTH} characters`);
    return { token: String(env.SIFT_TOKEN), from: 'SIFT_TOKEN' };
  }
  const file = path.join(dataDir, 'token');
  try {
    const t = fs.readFileSync(file, 'utf8').trim();
    if (t.length >= MIN_LENGTH) return { token: t, from: file };
  } catch {
    /* none yet */
  }
  const token = randomBytes(24).toString('base64url');
  fs.writeFileSync(file, `${token}\n`, { mode: 0o600 });
  try {
    fs.chmodSync(file, 0o600);
  } catch {
    /* Windows keeps it to the user's own profile instead */
  }
  return { token, from: file };
}

/** Equal, in time that does not say how much of it was right. */
export function sameToken(given, token) {
  const a = Buffer.from(String(given ?? ''));
  const b = Buffer.from(String(token));
  return a.length === b.length && timingSafeEqual(a, b);
}

/** The cookies of a request, as a map. */
export function cookies(header) {
  const out = new Map();
  for (const part of String(header ?? '').split(';')) {
    const i = part.indexOf('=');
    if (i > 0) out.set(part.slice(0, i).trim(), decodeURIComponent(part.slice(i + 1).trim()));
  }
  return out;
}

/** Whether a request carries the token, in the header or the cookie. */
export function hasToken(req, token, port) {
  const h = req.headers?.[HEADER];
  if (h !== undefined) return sameToken(h, token);
  return sameToken(cookies(req.headers?.cookie).get(cookieName(port)), token);
}

/** The Set-Cookie value that lets this server's own page in. */
export function tokenCookie(token, port) {
  return `${cookieName(port)}=${encodeURIComponent(token)}; Path=/; HttpOnly; SameSite=Strict`;
}

/** The page shown to a browser that has no token yet. */
export function signInPage({ wrong = false, tokenFile = '' } = {}) {
  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
  return `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Sift — open with its link</title>
<style>body{font:15px/1.5 system-ui,sans-serif;background:#12151b;color:#e6e9ef;display:grid;place-items:center;min-height:100vh;margin:0}
main{max-width:520px;padding:28px;border:1px solid #2a303b;border-radius:14px;background:#181c24}h1{font-size:19px;margin:0 0 10px}
code{background:#232833;padding:1px 5px;border-radius:4px}input{width:100%;box-sizing:border-box;padding:9px 11px;border-radius:8px;border:1px solid #3a4252;background:#11141a;color:inherit;font:inherit;margin:10px 0}
button{padding:8px 16px;border-radius:8px;border:0;background:#7c8cff;color:#0b0d12;font-weight:600}.err{color:#ff6b81}</style></head>
<body><main><h1>Sift needs its link</h1>
<p>Sift answers only whoever started it. Open the link it printed when it started — it ends in <code>?token=…</code> — or paste the token from <code>${esc(tokenFile || 'the token file in its data folder')}</code>.</p>
${wrong ? '<p class="err">That token is not this Sift\'s.</p>' : ''}
<form method="get" action="/"><input name="token" type="password" autocomplete="off" placeholder="Token" aria-label="Token" autofocus><button>Open Sift</button></form></main></body></html>`;
}

// ----------------------------------------------------------------- the lock

/** Whether a process with this id is running. */
function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e.code === 'EPERM';
  }
}

/**
 * Take the data folder for this process: a second Sift on the same data is
 * refused rather than run, since two would write the same database and the
 * same recycle area. A lock left by a Sift that is not running is taken over.
 * @returns {() => void} lets the lock go
 */
export function takeLock(dataDir, { port, pid = process.pid } = {}) {
  const file = path.join(dataDir, 'sift.lock');
  try {
    const held = JSON.parse(fs.readFileSync(file, 'utf8'));
    if (held?.pid && held.pid !== pid && alive(held.pid)) {
      throw Object.assign(new Error(`another Sift (process ${held.pid}, port ${held.port}) is using this data folder: ${dataDir}. Stop it, or give this one its own SIFT_DATA.`), { code: 'SIFT_LOCKED' });
    }
  } catch (e) {
    if (e.code === 'SIFT_LOCKED') throw e;
    /* no lock, or one that cannot be read: take it */
  }
  fs.writeFileSync(file, JSON.stringify({ pid, port, started: Date.now() }));
  return () => {
    try {
      const held = JSON.parse(fs.readFileSync(file, 'utf8'));
      if (held.pid === pid) fs.unlinkSync(file);
    } catch {
      /* already gone */
    }
  };
}
