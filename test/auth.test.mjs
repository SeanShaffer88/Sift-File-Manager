// The token: the API answers only a request that carries it, the printed
// link becomes a cookie only this server's page can send, and the page's own
// files stay open. And one Sift to a data folder.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import http from 'node:http';
import { loadToken, sameToken, cookies, cookieName, takeLock } from '../server/lib/auth.mjs';

test('a token is made once and kept; SIFT_TOKEN wins, and a short one is refused', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-auth-'));
  try {
    const a = loadToken(dir, {});
    assert.ok(a.token.length >= 30);
    assert.equal(loadToken(dir, {}).token, a.token, 'the same token next time');
    assert.equal(loadToken(dir, { SIFT_TOKEN: 'x'.repeat(20) }).token, 'x'.repeat(20));
    assert.throws(() => loadToken(dir, { SIFT_TOKEN: 'short' }));
    assert.equal(sameToken('abc', 'abc'), true);
    assert.equal(sameToken('abd', 'abc'), false);
    assert.equal(sameToken(undefined, 'abc'), false);
    assert.equal(cookies('a=1; sift_token_5173=t%20k').get('sift_token_5173'), 't k');
    assert.equal(cookieName(5173), 'sift_token_5173');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('a lock left by a Sift that is not running is taken over; a live one is not', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-lock-'));
  try {
    fs.writeFileSync(path.join(dir, 'sift.lock'), JSON.stringify({ pid: 2 ** 22 + 12345, port: 1 }));
    const release = takeLock(dir, { port: 2 });
    assert.equal(JSON.parse(fs.readFileSync(path.join(dir, 'sift.lock'), 'utf8')).pid, process.pid);
    // This very process is "another Sift" to a different pid.
    assert.throws(() => takeLock(dir, { port: 3, pid: process.pid + 1 }), (e) => e.code === 'SIFT_LOCKED');
    release();
    assert.ok(!fs.existsSync(path.join(dir, 'sift.lock')), 'let go when done');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

// ------------------------------------------------------------------ server

const TOKEN = 'a-token-for-the-auth-tests';
let server, port, base, mod;

function ask(method, target, headers = {}) {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port, path: target, method, headers: { host: `localhost:${port}`, ...headers } }, (res) => {
      let text = '';
      res.on('data', (d) => (text += d));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, text }));
    });
    req.on('error', reject);
    req.end();
  });
}

before(async () => {
  base = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-authr-'));
  await fsp.mkdir(path.join(base, 'root'), { recursive: true });
  process.env.SIFT_ROOT = path.join(base, 'root');
  process.env.SIFT_DATA = path.join(base, 'data');
  process.env.PORT = '0';
  process.env.SIFT_TOKEN = TOKEN;
  delete process.env.HOST;
  delete process.env.SIFT_ALLOWED_HOSTS;
  mod = await import('../server/index.mjs');
  server = await mod.startServer();
  port = server.address().port;
});

after(async () => {
  await server?.shutdown?.();
  try {
    mod?.db?.close();
  } catch {
    /* closed */
  }
  await fsp.rm(base, { recursive: true, force: true });
});

test('without the token the API answers nothing, and a wrong one is no better', async () => {
  for (const [method, target] of [['GET', '/api/health'], ['GET', '/api/list?path=/'], ['POST', '/api/ops'], ['POST', '/api/term/run']]) {
    const r = await ask(method, target);
    assert.equal(r.status, 401, `${method} ${target}`);
  }
  assert.equal((await ask('GET', '/api/health', { 'x-sift-token': 'not-the-token-at-all' })).status, 401);
  assert.equal((await ask('GET', '/api/health', { cookie: `${cookieName(port)}=wrong` })).status, 401);
  assert.equal((await ask('GET', '/api/health', { 'x-sift-token': TOKEN })).status, 200, 'a script sends it in the header');
});

test('the printed link becomes a cookie only this page can send, and leaves the address', async () => {
  const page = await ask('GET', '/');
  assert.equal(page.status, 401);
  assert.match(page.text, /Sift needs its link/);
  assert.ok(!page.text.includes(TOKEN), 'the sign-in page does not carry the token');
  const wrong = await ask('GET', '/?token=guess');
  assert.equal(wrong.status, 401);
  assert.match(wrong.text, /not this Sift/);
  const link = await ask('GET', `/?token=${TOKEN}`);
  assert.equal(link.status, 302);
  assert.equal(link.headers.location, '/', 'the token is taken out of the address');
  const cookie = link.headers['set-cookie'][0];
  assert.match(cookie, /HttpOnly/);
  assert.match(cookie, /SameSite=Strict/);
  const jar = cookie.split(';')[0];
  assert.equal((await ask('GET', '/', { cookie: jar })).status, 200, 'the page, with the cookie');
  assert.equal((await ask('GET', '/api/health', { cookie: jar })).status, 200, 'and the API');
});

test("the page's own files need no token", async () => {
  for (const p of ['/js/app.js', '/css/sift.css', '/favicon.ico']) assert.equal((await ask('GET', p)).status, 200, p);
});
