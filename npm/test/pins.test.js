// Every pinned verdict in tests/fixtures/verdicts/ (STABILITY.md, rule 2), checked through the Node
// package on the pin's own clock, as tests/library_pins.rs checks it through the Rust library: one
// list all three read. The verdict and the rules it ran, failed, could not work out, skipped and found
// waived equal the pin; and the whole answer equals `lorefile check --json` from the program the same
// package carries.
'use strict';

const assert = require('assert');
const fs = require('fs');
const path = require('path');
const test = require('node:test');
const YAML = require('yaml'); // a test tool, not a dependency of the package (npm/test/README.md)
const lorefile = require('..');
const { REPO, run, at } = require('./helpers');

const PINS = fs
  .readdirSync(path.join(REPO, 'tests', 'fixtures', 'verdicts'))
  .filter((f) => f.endsWith('.yaml'))
  .sort()
  .map((f) => path.join(REPO, 'tests', 'fixtures', 'verdicts', f));

// `name=value` as the command line reads it: JSON when it starts with `{` or `[`, else text.
function value(v) {
  v = v.trim();
  return v.startsWith('{') || v.startsWith('[') ? JSON.parse(v) : v;
}

// A pin's command-line inputs as the package's: `--kind a=B`, `--metric m=7`, `--caller=x`.
function ask(items) {
  const inputs = {};
  const kinds = {};
  const metrics = {};
  let caller = null;
  for (let i = 0; i < items.length; i++) {
    const arg = items[i];
    if (arg.startsWith('--caller=')) {
      caller = arg.slice('--caller='.length);
      continue;
    }
    const flag = ['--kind', '--metric', '--caller'].includes(arg) ? arg : null;
    const pair = flag ? items[++i] : arg;
    if (flag === '--caller') {
      caller = pair;
      continue;
    }
    const at = pair.indexOf('=');
    const k = pair.slice(0, at).trim();
    const v = pair.slice(at + 1);
    if (flag === '--kind') kinds[k] = v.trim();
    else if (flag === '--metric') metrics[k] = value(v);
    else inputs[k] = value(v);
  }
  const options = { caller };
  if (Object.keys(kinds).length) options.kinds = kinds;
  if (Object.keys(metrics).length) options.metrics = metrics;
  return [inputs, options];
}

function summary(check) {
  const ids = (keep) => [...new Set(check.results.filter(keep).map((r) => r.id))].sort();
  return {
    verdict: check.verdict,
    ran: ids(() => true),
    failed: ids((r) => !r.passed && r.error === undefined),
    unknown: ids((r) => r.error !== undefined),
    skipped: [...new Set((check.skipped || []).map((s) => s.id))].sort(),
    waived: ids((r) => r.waived !== undefined),
  };
}

// Built without DuckDB, a rule that needs it answers unknown, and only that (tests/library_pins.rs).
function onlyMoreUnknown(got, want) {
  const gu = new Set(got.unknown);
  const gf = new Set(got.failed);
  const wf = new Set(want.failed);
  return (
    ['ran', 'skipped', 'waived'].every((k) => JSON.stringify(got[k]) === JSON.stringify(want[k])) &&
    want.unknown.every((id) => gu.has(id)) &&
    got.failed.every((id) => wf.has(id)) &&
    want.failed.filter((id) => !gf.has(id)).every((id) => gu.has(id)) &&
    [want.verdict, 'unknown'].includes(got.verdict)
  );
}

const CASES = [];
for (const file of PINS) {
  const pinned = YAML.parse(fs.readFileSync(file, 'utf8'));
  for (const pin of pinned.checks) CASES.push([pinned, pin]);
}

test('the pins are all there', () => {
  assert.ok(CASES.length > 90, `${CASES.length} pins`);
});

const spaces = new Map();
async function space(dir) {
  if (!spaces.has(dir)) spaces.set(dir, await lorefile.Space.load(path.join(REPO, dir)));
  return spaces.get(dir);
}

for (const [pinned, pin] of CASES) {
  test(`pin ${pin.pin}`, async () => {
    const items = pin.inputs.map(String);
    const [inputs, options] = ask(items);
    const check = await at(pinned.now, async () => (await space(pinned.space)).check(pin.action, inputs, options));
    const got = summary(check);
    const want = { verdict: pin.verdict };
    for (const k of ['ran', 'failed', 'unknown', 'skipped', 'waived']) want[k] = [...(pin[k] || [])].map(String).sort();
    if (JSON.stringify(got) !== JSON.stringify(want)) {
      const needsDuckdb =
        !lorefile.FEATURES.includes('duckdb') &&
        onlyMoreUnknown(got, want) &&
        check.results
          .filter((r) => !want.unknown.includes(r.id))
          .every((r) => r.error === undefined || r.error.includes('without DuckDB') || r.error.includes('without the `duckdb` feature'));
      assert.ok(needsDuckdb, `${pin.pin}: pinned ${JSON.stringify(want)}, the package answers ${JSON.stringify(got)}`);
    }
    // the whole answer, every field, is the program's `--json` (the program in this same package),
    // given the values as JavaScript writes them: it has one kind of number, so `100.0` is `100`
    const same = items.map((arg) => {
      const at = arg.indexOf('=');
      return at > 0 && !arg.startsWith('--') && /^\s*[[{]/.test(arg.slice(at + 1)) ? `${arg.slice(0, at)}=${JSON.stringify(value(arg.slice(at + 1)))}` : arg;
    });
    const out = run(['check', pin.action, ...same, '--json', '--no-examples', '--dir', path.join(REPO, pinned.space)], {
      env: { ...process.env, LOREFILE_NOW: pinned.now },
    });
    assert.ok(out.stdout.trim(), `${pin.pin}: the program printed nothing: ${out.stderr}`);
    assert.deepStrictEqual(check, JSON.parse(out.stdout), `${pin.pin}: ${out.stderr}`);
    // an input the command line reads as `true`/`false` gives the same answer given as a boolean
    if (Object.values(inputs).some((v) => v === 'true' || v === 'false')) {
      const native = Object.fromEntries(Object.entries(inputs).map(([k, v]) => [k, v === 'true' ? true : v === 'false' ? false : v]));
      const again = await at(pinned.now, async () => (await space(pinned.space)).check(pin.action, native, options));
      assert.deepStrictEqual(summary(again), got, `${pin.pin}: true/false read differently from "true"/"false"`);
    }
  });
}
