// The icon routes, over a real socket.
//
// This exists because the first version of these routes was *silently broken*:
// the file lookup climbed out of the web root, the containment check rejected it,
// and the catch-all SPA fallback answered with index.html and a 200. Every icon
// request looked successful in a log while the browser showed a blank page icon.
// A status-code assertion would have passed; only checking the content type and
// the actual bytes catches it.
import { test, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs';
import { startServer } from '../server/index.mjs';

let server;
let port;

function get(path) {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port, path, method: 'GET' }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () =>
        resolve({ status: res.statusCode, type: res.headers['content-type'] || '', body: Buffer.concat(chunks) })
      );
    });
    req.on('error', reject);
    req.end();
  });
}

// This starts the server on the demo workspace and its real database, which
// no other test does. It must leave them as they are: the pass that reads tags
// back from files, and writes a file's copy again where it has gone, is off.
process.env.SIFT_TAG_SYNC_MS = '0';

test('the icon routes serve the real files', async () => {
  server = await startServer();
  port = server.address().port;

  const ico = await get('/favicon.ico');
  assert.equal(ico.status, 200);
  assert.equal(ico.type, 'image/x-icon');
  // An .ico starts 00 00 01 00. Serving index.html here would be 3c 21 44 4f.
  assert.deepEqual([...ico.body.subarray(0, 4)], [0, 0, 1, 0], 'favicon.ico is not an icon');

  for (const [path, size] of [
    ['/img/icon-32.png', 32],
    ['/img/icon-256.png', 256],
    ['/img/sift-icon-1024.png', 1024],
  ]) {
    const r = await get(path);
    assert.equal(r.status, 200, `${path} status`);
    assert.equal(r.type, 'image/png', `${path} content type`);
    assert.equal(r.body.subarray(1, 4).toString('ascii'), 'PNG', `${path} is not a PNG`);
    assert.equal(r.body.readUInt32BE(16), size, `${path} width`);
  }

  const manifest = await get('/manifest.webmanifest');
  assert.equal(manifest.status, 200);
  assert.match(manifest.type, /manifest\+json/, 'the manifest needs its own content type');
  const parsed = JSON.parse(manifest.body.toString('utf8'));
  assert.equal(parsed.short_name, 'Sift');
});

test('the icon routes cannot be walked out of the assets directory', async () => {
  server ??= await startServer();
  port = server.address().port;
  for (const path of ['/img/../../server/index.mjs', '/img/../../../etc/passwd', '/img/..%2f..%2fpackage.json']) {
    const r = await get(path);
    const text = r.body.toString('utf8', 0, 200);
    assert.ok(!text.includes('createServer'), `${path} leaked server source`);
    assert.ok(!text.includes('root:x:'), `${path} leaked /etc/passwd`);
  }
});

after(async () => {
  // startServer() boots the watcher and a worker pool; closing the listening
  // socket alone leaves them holding the event loop, so the run passes and then
  // hangs. `shutdown` exists for exactly this.
  await server?.shutdown?.();
});
