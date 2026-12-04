// Scripts and batches: a file's name is never read as a command, a batch has
// a time limit and can be stopped, the token stays out of what a command can
// read, and schedules say when they are due.
import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import http from 'node:http';
import { expandTemplate, varsFor, ScriptRunner, nextDue, checkSchedule, childEnv } from '../server/lib/scripts.mjs';

const settle = async (runner, run, ms = 20000) => {
  const until = Date.now() + ms;
  while (run.status === 'running' && Date.now() < until) await new Promise((r) => setTimeout(r, 25));
  return run;
};

test('placeholders become quoted variables, never the name itself', () => {
  assert.deepEqual(expandTemplate('copy {path} "{dir}\\backup"', 'win32'), { command: 'copy "%SIFT_PATH%" ""%SIFT_DIR%"\\backup"', used: ['path', 'dir'] });
  assert.equal(expandTemplate('cp {path} /tmp', 'linux').command, 'cp "$SIFT_PATH" /tmp');
  assert.throws(() => expandTemplate('rm {everything}'), (e) => e.status === 400 && /\{everything\}/.test(e.message));
  assert.throws(() => expandTemplate('   '), (e) => e.status === 400);
  const v = varsFor(path.join(os.tmpdir(), 'r', 'a', 'report.final.pdf'), path.join(os.tmpdir(), 'r'));
  assert.equal(v.SIFT_STEM, 'report.final');
  assert.equal(v.SIFT_EXT, '.pdf');
  assert.equal(v.SIFT_REL, '/a/report.final.pdf');
  assert.equal(childEnv({ X: '1' }).SIFT_TOKEN, undefined);
});

test('a file named to run a second command is only a name', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-scr-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  // Both shells' separators, in a name Windows allows.
  const evil = 'x & echo PWNED; echo PWNED2.txt';
  fs.writeFileSync(path.join(root, evil), '');
  fs.writeFileSync(path.join(root, 'plain.txt'), '');
  const runner = new ScriptRunner({ root });
  const run = runner.start({ template: 'echo [{name}]', paths: [path.join(root, evil), path.join(root, 'plain.txt')] });
  await settle(runner, run);
  assert.equal(run.status, 'done', JSON.stringify(run.results));
  const out = run.results[0].out;
  assert.ok(out.includes(evil), `the whole name came out as text: ${out}`);
  assert.equal(out.trim().split(/\r?\n/).length, 1, 'one line: nothing else ran');
  assert.match(run.results[1].out, /plain\.txt/);
  assert.equal(run.results[1].rel, '/plain.txt');
});

test('a batch item that runs too long is stopped; a batch can be stopped; one at a time', async (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-scr2-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const slow = `"${process.execPath}" -e "setTimeout(() => {}, 20000)"`;
  const runner = new ScriptRunner({ root, timeoutMs: 400 });
  const r1 = runner.start({ template: slow, cwd: root });
  assert.throws(() => runner.start({ template: 'echo hi', cwd: root }), (e) => e.status === 409);
  await settle(runner, r1);
  assert.equal(r1.results[0].timedOut, true);
  assert.equal(r1.status, 'failed');
  const long = new ScriptRunner({ root, timeoutMs: 60000 });
  fs.writeFileSync(path.join(root, 'a'), '');
  fs.writeFileSync(path.join(root, 'b'), '');
  const r2 = long.start({ template: slow, paths: [path.join(root, 'a'), path.join(root, 'b')] });
  await new Promise((r) => setTimeout(r, 300));
  assert.equal(long.stop(), true);
  await settle(long, r2);
  assert.equal(r2.status, 'stopped');
  assert.equal(r2.results.length, 1, 'the second file was never started');
  assert.throws(() => long.start({ template: 'echo {name}', cwd: root }), /\{dir\} only/, 'run once in a folder, a file placeholder means nothing');
});

test('schedules: checked, and due when they should be', () => {
  assert.equal(checkSchedule({ every_minutes: 15 }).ok, true);
  assert.equal(checkSchedule({ daily_at: '07:30' }).ok, true);
  assert.equal(checkSchedule({}).ok, false);
  assert.equal(checkSchedule({ every_minutes: 5, daily_at: '07:30' }).ok, false);
  assert.equal(checkSchedule({ daily_at: '25:00' }).ok, false);
  assert.equal(checkSchedule({ every_minutes: 0 }).ok, false);
  const now = new Date(2026, 11, 4, 10, 0).getTime();
  assert.equal(nextDue({ every_minutes: 15 }, null, now), now, 'never run: now');
  assert.equal(nextDue({ every_minutes: 15 }, now - 5 * 60000, now), now + 10 * 60000);
  assert.equal(nextDue({ daily_at: '11:00' }, null, now), new Date(2026, 11, 4, 11, 0).getTime());
  assert.equal(nextDue({ daily_at: '07:00' }, null, now), new Date(2026, 11, 5, 7, 0).getTime(), 'passed today: tomorrow');
  assert.equal(nextDue({ daily_at: '07:00' }, new Date(2026, 11, 4, 7, 0).getTime(), now), new Date(2026, 11, 5, 7, 0).getTime());
});

// ------------------------------------------------------------------- routes

let server, port, root, base, mod;
function call(method, url, body) {
  return new Promise((resolve, reject) => {
    const req = http.request({ host: '127.0.0.1', port, path: url, method, headers: { host: `localhost:${port}`, 'content-type': 'application/json', 'x-sift-token': process.env.SIFT_TOKEN } }, (res) => {
      let text = '';
      res.on('data', (d) => (text += d));
      res.on('end', () => {
        let json = null;
        try {
          json = JSON.parse(text);
        } catch {
          /* not JSON */
        }
        resolve({ status: res.statusCode, json, text });
      });
    });
    req.on('error', reject);
    req.end(body === undefined ? undefined : JSON.stringify(body));
  });
}
const get = (url) => call('GET', url);
const post = (url, body = {}) => call('POST', url, body);

before(async () => {
  base = await fsp.mkdtemp(path.join(os.tmpdir(), 'sift-scrr-'));
  root = path.join(base, 'root');
  await fsp.mkdir(path.join(root, 'docs'), { recursive: true });
  process.env.SIFT_ROOT = root;
  process.env.SIFT_DATA = path.join(base, 'data');
  process.env.PORT = '0';
  process.env.SIFT_TAG_SYNC_MS = '0';
  process.env.SIFT_TOKEN = 'a-token-for-the-tests-only';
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

test('through the API: save a script, run it over files, read the run, schedule it', async () => {
  await fsp.writeFile(path.join(root, 'docs/one.txt'), '1');
  await fsp.writeFile(path.join(root, 'docs/two.txt'), '2');
  const saved = await post('/api/scripts', { name: 'Say the name', command: 'echo {name}' });
  assert.equal(saved.status, 200, saved.text);
  const id = saved.json.id;
  assert.equal((await post('/api/scripts', { name: 'Bad', command: 'echo {nope}' })).status, 400);
  const started = await post('/api/scripts/run', { script_id: id, paths: ['/docs/one.txt', '/docs/two.txt'] });
  assert.equal(started.status, 200, started.text);
  let run = started.json;
  for (let i = 0; i < 200 && run.status === 'running'; i++) {
    await new Promise((r) => setTimeout(r, 50));
    run = (await get(`/api/scripts/runs/${run.id}`)).json;
  }
  assert.equal(run.status, 'done', JSON.stringify(run));
  // cmd's echo keeps the quotes that keep the name a name.
  assert.deepEqual(run.results.map((r) => r.out.trim().replace(/"/g, '')), ['one.txt', 'two.txt']);
  // The token is not in what a command can read.
  const envRun = (await post('/api/scripts/run', { command: process.platform === 'win32' ? 'echo [%SIFT_TOKEN%]' : 'echo "[$SIFT_TOKEN]"', folder: '/docs' })).json;
  let er = envRun;
  for (let i = 0; i < 200 && er.status === 'running'; i++) {
    await new Promise((r) => setTimeout(r, 50));
    er = (await get(`/api/scripts/runs/${er.id}`)).json;
  }
  assert.ok(!er.results[0].out.includes(process.env.SIFT_TOKEN), er.results[0].out);
  assert.equal((await post('/api/scripts/run', { command: 'echo hi', paths: ['/elsewhere/x'] })).status, 400);
  // A script that names a file cannot be scheduled: it runs once, in a folder.
  assert.equal((await post('/api/schedules', { script_id: id, folder: '/docs', every_minutes: 60 })).status, 400);
  const dirScript = (await post('/api/scripts', { name: 'List', command: 'dir {dir}' })).json.id;
  const sch = await post('/api/schedules', { script_id: dirScript, folder: '/docs', daily_at: '06:15' });
  assert.equal(sch.status, 200, sch.text);
  assert.equal(sch.json.schedules[0].folder, '/docs');
  assert.equal((await post('/api/schedules', { script_id: dirScript, folder: '/docs' })).status, 400, 'when, as well as what');
  const gone = await call('DELETE', `/api/scripts/${dirScript}`);
  assert.ok(!gone.json.scripts.some((s) => s.id === dirScript));
  assert.equal((await get('/api/scripts')).json.schedules.length, 0, "a deleted script's schedule goes with it");
});

test('a schedule that is due runs, once, and says how it went', async () => {
  const s = (await post('/api/scripts', { name: 'Hello', command: 'echo scheduled-hello' })).json.id;
  await post('/api/schedules', { script_id: s, folder: '/docs', every_minutes: 60 });
  mod.scheduleTick(); // never run: due now
  const runs = mod.scriptRunner.runs;
  const run = runs.find((r) => r.source === 'schedule');
  assert.ok(run, 'it started');
  await settle(mod.scriptRunner, run);
  assert.match(run.results[0].out, /scheduled-hello/);
  mod.scheduleTick(); // it ran: the status is read back, and it is not due again for an hour
  const sch = (await get('/api/scripts')).json.schedules.find((x) => x.script_id === s);
  assert.equal(sch.last_status, 'done');
  assert.equal(mod.scriptRunner.runs.filter((r) => r.source === 'schedule').length, 1, 'once');
});
