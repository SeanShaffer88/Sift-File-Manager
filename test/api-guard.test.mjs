// Who the server answers, over a real socket.
//
// The API can delete files and start a program, and it has no password. Until
// 1.7.0 it also listened on every network interface and answered anyone: a web
// page could post to it, and so could another machine. These tests are the
// rules in server/lib/guard.mjs, asked the way a browser, a hostile page and a
// script would ask.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { makeGuard, splitHost, parseAllowedHosts, isExposed } from '../server/lib/guard.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const SERVER = path.join(HERE, '..', 'server', 'index.mjs');

let base;
let root;
let server;
let port;
let db;

/**
 * One request, with exactly the headers given, and the token (auth.mjs):
 * these tests are about the host and origin checks, which come first.
 */
function ask(method, target, { headers = {}, body } = {}) {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port, path: target, method, headers: { 'x-sift-token': process.env.SIFT_TOKEN, ...headers } }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => {
        const text = Buffer.concat(chunks).toString('utf8');
        let parsed = null;
        try {
          parsed = JSON.parse(text);
        } catch {
          /* not JSON: a static file */
        }
        resolve({ status: res.statusCode, headers: res.headers, text, json: parsed });
      });
    });
    req.on('error', reject);
    if (body !== undefined) req.end(typeof body === 'string' ? body : JSON.stringify(body));
    else req.end();
  });
}

before(async () => {
  base = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-guard-'));
  root = path.join(base, 'root');
  await fsp.mkdir(path.join(root, 'inner'), { recursive: true });
  await fsp.writeFile(path.join(root, 'picture.svg'), '<svg xmlns="http://www.w3.org/2000/svg"><script>1</script></svg>');
  // The server reads these when it is loaded, so they are set before it is.
  process.env.SIFT_ROOT = root;
  process.env.SIFT_DATA = path.join(base, 'data');
  process.env.PORT = '0';
  delete process.env.HOST;
  delete process.env.SIFT_ALLOWED_HOSTS;
  process.env.SIFT_TOKEN = 'a-token-for-the-tests-only';
  const mod = await import('../server/index.mjs');
  db = mod.db;
  server = await mod.startServer();
  port = server.address().port;
});

after(async () => {
  await server?.shutdown?.();
  try {
    db?.close();
  } catch {
    /* already closed */
  }
  await fsp.rm(base, { recursive: true, force: true });
});

// ----------------------------------------------------------- the rules alone
test('a host header is read as a name and a port', () => {
  assert.deepEqual(splitHost('LocalHost:5173'), { host: 'localhost', port: '5173' });
  assert.deepEqual(splitHost('127.0.0.1'), { host: '127.0.0.1', port: '' });
  assert.deepEqual(splitHost('[::1]:5173'), { host: '::1', port: '5173' });
  assert.deepEqual(splitHost('::1'), { host: '::1', port: '' });
  assert.equal(splitHost(''), null);
  assert.equal(splitHost(undefined), null);
  assert.equal(splitHost('localhost:port'), null, 'a port is digits');
  assert.equal(splitHost('[::1'), null);
});

test('only this machine is known by default, and what is added is added exactly', () => {
  const plain = makeGuard();
  const host = (h) => plain({ headers: { host: h } }, '/');
  assert.equal(host('localhost:5173'), null);
  assert.equal(host('127.0.0.1:5173'), null);
  assert.equal(host('[::1]:5173'), null);
  assert.equal(host('evil.example:5173')?.status, 403);
  assert.equal(host('localhost.evil.example')?.status, 403, 'a name that only begins like this one');
  assert.equal(host('192.168.1.20:5173')?.status, 403, 'this machine by its network address');
  assert.equal(plain({ headers: {} }, '/')?.status, 403, 'no host named at all');

  const more = makeGuard({ bind: '0.0.0.0', extraHosts: parseAllowedHosts(' Sift.Lan , .preview.example ') });
  const named = (h) => more({ headers: { host: h } }, '/');
  assert.equal(named('sift.lan:5173'), null);
  assert.equal(named('5173-abc.preview.example'), null, 'a leading dot is a suffix');
  assert.equal(named('preview.example'), null);
  assert.equal(named('notpreview.example')?.status, 403);
  assert.equal(named('192.168.1.20:5173')?.status, 403, 'listening everywhere is not answering to everything');

  const bound = makeGuard({ bind: '192.168.1.20' });
  assert.equal(bound({ headers: { host: '192.168.1.20:5173' } }, '/'), null, 'the address it was told to listen on');

  const open = makeGuard({ extraHosts: ['*'] });
  assert.equal(open({ headers: { host: 'anything.example', origin: 'http://elsewhere.example' } }, '/api/x'), null);
});

test('the API is answered to its own page and to no other', () => {
  const guard = makeGuard();
  const api = (headers) => guard({ headers: { host: 'localhost:5173', ...headers } }, '/api/ops');
  assert.equal(api({}), null, 'no browser headers: a script');
  assert.equal(api({ 'sec-fetch-site': 'same-origin', origin: 'http://localhost:5173' }), null);
  assert.equal(api({ 'sec-fetch-site': 'none' }), null, 'typed into the address bar');
  assert.equal(api({ 'sec-fetch-site': 'cross-site' })?.status, 403);
  assert.equal(api({ 'sec-fetch-site': 'same-site' })?.status, 403, 'another port of localhost is another origin');
  assert.equal(api({ origin: 'http://evil.example' })?.status, 403);
  assert.equal(api({ origin: 'http://localhost:3000' })?.status, 403, 'the same name on another port');
  assert.equal(api({ origin: 'null' })?.status, 403, 'a sandboxed frame or a file');
  assert.equal(api({ origin: 'not a url' })?.status, 403);

  // The page itself may be opened from anywhere; only the API is kept.
  assert.equal(guard({ headers: { host: 'localhost:5173', 'sec-fetch-site': 'cross-site' } }, '/'), null);
  assert.equal(guard({ headers: { host: 'localhost:5173', 'sec-fetch-site': 'cross-site' } }, '/js/app.js'), null);
});

test('which addresses reach past this machine', () => {
  assert.equal(isExposed('127.0.0.1'), false);
  assert.equal(isExposed('::1'), false);
  assert.equal(isExposed('localhost'), false);
  assert.equal(isExposed('0.0.0.0'), true);
  assert.equal(isExposed('192.168.1.20'), true);
});

// -------------------------------------------------------- over a real socket
test('it listens on this machine only', () => {
  assert.equal(server.address().address, '127.0.0.1');
});

test('a script on this machine is answered', async () => {
  const r = await ask('GET', '/api/health', { headers: { Host: `127.0.0.1:${port}` } });
  assert.equal(r.status, 200);
  assert.equal(r.json.ok, true);
});

test('a request under another name is refused, for the page and for the API', async () => {
  for (const target of ['/', '/api/health', '/api/list?path=/']) {
    const r = await ask('GET', target, { headers: { Host: `evil.example:${port}` } });
    assert.equal(r.status, 403, `${target} under another host name`);
    assert.ok(!r.text.includes('inner'), 'nothing of the folder is in the refusal');
  }
});

test('another site cannot make a folder, read a listing, or start a program', async () => {
  const own = { Host: `localhost:${port}` };
  const made = path.join(root, 'made-by-another-site');

  const post = await ask('POST', '/api/mkdir', {
    headers: { ...own, Origin: 'http://evil.example', 'Content-Type': 'text/plain' },
    body: { parent: '/', name: 'made-by-another-site' },
  });
  assert.equal(post.status, 403);
  assert.equal(fs.existsSync(made), false, 'the folder was not made');

  const fetched = await ask('POST', '/api/mkdir', {
    headers: { ...own, 'Sec-Fetch-Site': 'cross-site' },
    body: { parent: '/', name: 'made-by-another-site' },
  });
  assert.equal(fetched.status, 403);
  assert.equal(fs.existsSync(made), false);

  const listing = await ask('GET', '/api/list?path=/', { headers: { ...own, 'Sec-Fetch-Site': 'cross-site' } });
  assert.equal(listing.status, 403);

  // The route that starts programs. It is refused before it is read.
  const run = await ask('POST', '/api/address', {
    headers: { ...own, Origin: 'http://evil.example' },
    body: { text: 'cmd /c echo refused' },
  });
  assert.equal(run.status, 403);
  assert.match(run.json.error, /across origins/);

  const settings = await ask('POST', '/api/settings', {
    headers: { ...own, Origin: `http://localhost:${port + 1}` },
    body: { address_commands: true },
  });
  assert.equal(settings.status, 403, 'another port of localhost is another origin');
});

test('its own page can', async () => {
  const own = { Host: `localhost:${port}`, Origin: `http://localhost:${port}`, 'Sec-Fetch-Site': 'same-origin' };
  const r = await ask('POST', '/api/mkdir', { headers: own, body: { parent: '/', name: 'made-by-its-own-page' } });
  assert.equal(r.status, 200, r.text);
  assert.equal(fs.existsSync(path.join(root, 'made-by-its-own-page')), true);

  const listing = await ask('GET', '/api/list?path=/', { headers: own });
  assert.equal(listing.status, 200);
});

test('a new folder is one name, and is made inside the root', async () => {
  const own = { Host: `localhost:${port}` };
  for (const name of ['../escaped', '../../escaped', 'a/b', 'a\\b', '..', '.']) {
    const r = await ask('POST', '/api/mkdir', { headers: own, body: { parent: '/inner', name } });
    assert.equal(r.status, 400, `${JSON.stringify(name)} should be refused: ${r.text}`);
  }
  assert.equal(fs.existsSync(path.join(base, 'escaped')), false, 'nothing was made outside the root');
  assert.equal(fs.existsSync(path.join(root, 'escaped')), false, 'nor beside the folder asked for');
});

test("a file's own bytes are sent as something that cannot run", async () => {
  const r = await ask('GET', '/api/raw?path=/picture.svg', { headers: { Host: `localhost:${port}` } });
  assert.equal(r.status, 200);
  assert.equal(r.headers['content-type'], 'image/svg+xml');
  assert.equal(r.headers['content-security-policy'], 'sandbox');
  assert.equal(r.headers['x-content-type-options'], 'nosniff');
});

test('a second Sift on the same data, or the same port, stops before it touches anything', async () => {
  // What a second instance used to do first: call every operation that was
  // running "interrupted by restart". One is planted to see that it is left.
  const id = Number(
    db
      .prepare("INSERT INTO op(ts,kind,status,source,dest) VALUES(?, 'copy', 'running', '/a', '/b')")
      .run(Date.now()).lastInsertRowid
  );
  const second = async (dataDir) => {
    const child = spawn(process.execPath, ['--no-warnings=ExperimentalWarning', SERVER], {
      env: { ...process.env, PORT: String(port), SIFT_ROOT: root, SIFT_DATA: dataDir },
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    let said = '';
    child.stdout.on('data', (d) => (said += d));
    child.stderr.on('data', (d) => (said += d));
    const code = await new Promise((resolve) => child.on('close', resolve));
    return { code, said };
  };
  // On the same data folder the lock refuses it, and names the first.
  const same = await second(path.join(base, 'data'));
  assert.equal(same.code, 1, same.said);
  assert.ok(same.said.includes(`Another Sift (process ${process.pid}, port ${port}) is using this data folder`), same.said);
  assert.match(same.said, /Nothing was started or changed/);
  // On a data folder of its own, the port is what stops it.
  const own = await second(path.join(base, 'data-2'));
  assert.equal(own.code, 1, own.said);
  assert.match(own.said, new RegExp(`Port ${port} is in use`));
  assert.match(own.said, /Nothing was started or changed/);
  const row = db.prepare('SELECT status, error FROM op WHERE id=?').get(id);
  assert.equal(row.status, 'running', 'the first one\'s operation was left as it was');
  assert.equal(row.error, null);
  db.prepare('DELETE FROM op WHERE id=?').run(id);

  // And the first is still answering.
  const r = await ask('GET', '/api/health', { headers: { Host: `localhost:${port}` } });
  assert.equal(r.status, 200);
});
