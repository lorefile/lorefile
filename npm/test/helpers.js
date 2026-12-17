// Shared helpers for the Node package's tests. They read the repository's own examples and pinned
// verdicts (tests/fixtures/verdicts/), the same list tests/library_pins.rs and the Python package's
// tests read. npm/test/README.md says how to run them.
'use strict';

const childProcess = require('child_process');
const fs = require('fs');
const net = require('net');
const os = require('os');
const path = require('path');

const PACKAGE = path.resolve(__dirname, '..');
const REPO = path.resolve(PACKAGE, '..');
const SHOP = path.join(REPO, 'examples', 'ecommerce');
// the card ORD-1007 was paid with, as an app fetched it from the payments warehouse (the pins' row)
const CARD = { payment_method_id: 'PM-88213', customer_id: 'CUS-0107', kind: 'card', brand: 'visa', last4: '4242', expires: '2028-09', status: 'active' };
// the pins' clock: `today()` in a rule reads it
const NOW = '2026-12-02T12:00:00Z';

// Fresh folders of the tests' own, removed when the process ends.
const made = [];
process.on('exit', () => {
  for (const dir of made) fs.rmSync(dir, { recursive: true, force: true });
});
function scratch(name = 'lorefile-test-') {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), name));
  made.push(dir);
  return dir;
}

// A copy of examples/ecommerce that a test may write to.
function shop() {
  const dst = path.join(scratch(), 'shop');
  fs.cpSync(SHOP, dst, { recursive: true, filter: (src) => !/[\\/]\.(lorefile|git)$/.test(src) });
  return dst;
}

function write(folder, files) {
  for (const [rel, text] of Object.entries(files)) {
    const p = path.join(folder, rel);
    fs.mkdirSync(path.dirname(p), { recursive: true });
    fs.writeFileSync(p, text);
  }
  return folder;
}

// The `lorefile` program this package carries, as `npx lorefile` runs it.
function program(...args) {
  return [process.execPath, [path.join(PACKAGE, 'bin', 'lorefile.js'), ...args]];
}

function run(args, options = {}) {
  const [cmd, argv] = program(...args);
  return childProcess.spawnSync(cmd, argv, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, ...options });
}

function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.unref();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

// Run `f` with LOREFILE_NOW set to `now`, then put it back.
async function at(now, f) {
  const was = process.env.LOREFILE_NOW;
  process.env.LOREFILE_NOW = now;
  try {
    return await f();
  } finally {
    if (was === undefined) delete process.env.LOREFILE_NOW;
    else process.env.LOREFILE_NOW = was;
  }
}

module.exports = { PACKAGE, REPO, SHOP, CARD, NOW, scratch, shop, write, program, run, freePort, at };
