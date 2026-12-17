// The `lorefile` program that rides in the package: `npx lorefile` runs bin/lorefile.js, which runs
// the program from the native file in its own process. It reads the arguments it was given (not
// Node's own), passes its exit code through, keeps stdout for the program, and Ctrl+C stops
// `lorefile serve`.
'use strict';

const assert = require('assert');
const childProcess = require('child_process');
const http = require('http');
const path = require('path');
const test = require('node:test');
const lorefile = require('..');
const { REPO, program, run, shop, freePort } = require('./helpers');

test('lorefile --version says the package version', () => {
  const out = run(['--version']);
  assert.strictEqual(out.status, 0, out.stderr);
  assert.ok(out.stdout.startsWith(`lorefile ${lorefile.VERSION} (file format ${lorefile.FORMAT}`), out.stdout);
  assert.strictEqual(out.stderr, '', 'the launcher said something');
});

test('validate and exit codes pass through', () => {
  const ok = run(['validate', '--no-examples', '--dir', path.join(REPO, 'examples', 'supply-chain')]);
  assert.strictEqual(ok.status, 0, ok.stderr);
  const bad = run(['no-such-command']);
  assert.strictEqual(bad.status, 2, bad.stderr); // clap's usage error, as the program's
  assert.ok(bad.stderr.includes('no-such-command'));
  const gone = run(['validate', '--dir', path.join(REPO, 'no-such-folder')]);
  assert.notStrictEqual(gone.status, 0);
});

test('the program in the package runs without a download, even with LOREFILE_DOWNLOAD_URL nowhere', () => {
  const out = run(['--version'], { env: { ...process.env, LOREFILE_DOWNLOAD_URL: 'http://127.0.0.1:9/nowhere', XDG_CACHE_HOME: path.join(REPO, 'no-such-cache') } });
  assert.strictEqual(out.status, 0, out.stderr);
});

test('mcp starts over stdio, answers, and stops when its client hangs up', () => {
  const hello = { jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'node-test', version: '1' } } };
  // one line in, then stdin closes: the server answers and ends; never waits longer than a minute
  const out = run(['mcp', '--no-examples', '--dir', shop()], { input: JSON.stringify(hello) + '\n', timeout: 60000 });
  assert.strictEqual(out.status, 0, out.stderr);
  const answer = JSON.parse(out.stdout.split('\n')[0]); // stdout is the server's alone
  assert.strictEqual(answer.id, 1);
  assert.ok(answer.result.serverInfo, out.stdout);
});

function get(port) {
  return new Promise((resolve, reject) => {
    const req = http.get({ host: '127.0.0.1', port, path: '/', timeout: 2000 }, (res) => {
      res.resume();
      res.on('end', resolve);
    });
    req.on('error', reject);
    req.on('timeout', () => req.destroy(new Error('timeout')));
  });
}

test('Ctrl+C stops lorefile serve', { skip: process.platform === 'win32' && 'Ctrl+C is a console event on Windows, not a signal a test can send' }, async () => {
  const port = await freePort();
  const [cmd, argv] = program('serve', '--dir', shop(), '--port', String(port), '--no-examples', '--no-auth', '--no-history');
  const p = childProcess.spawn(cmd, argv, { stdio: ['ignore', 'ignore', 'pipe'] });
  let stderr = '';
  p.stderr.on('data', (d) => (stderr += d));
  const ended = new Promise((resolve) => p.on('exit', (code, signal) => resolve({ code, signal })));
  try {
    const deadline = Date.now() + 60000;
    for (;;) {
      try {
        await get(port);
        break;
      } catch (_) {
        assert.strictEqual(p.exitCode, null, stderr);
        assert.ok(Date.now() < deadline, 'the page never answered');
        await new Promise((r) => setTimeout(r, 250));
      }
    }
    p.kill('SIGINT');
    const timer = new Promise((resolve) => setTimeout(() => resolve(null), 15000));
    const how = await Promise.race([ended, timer]);
    assert.ok(how, 'Ctrl+C did not stop `lorefile serve`');
    // ended by the signal itself, as the binary is (Node's own handler ends the process with it)
    assert.ok(how.signal === 'SIGINT' || how.code === 130, JSON.stringify(how));
  } finally {
    if (p.exitCode === null && p.signalCode === null) p.kill('SIGKILL');
  }
});
