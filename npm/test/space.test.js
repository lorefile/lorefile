// The package's API: each call answers as the Rust library does (the same code), values go in as
// JavaScript's own, answers come out as plain objects with the Rust answer's fields, and errors as
// LorefileError with its kind.
'use strict';

const assert = require('assert');
const childProcess = require('child_process');
const fs = require('fs');
const path = require('path');
const test = require('node:test');
const lorefile = require('..');
const { Space, Decider, Proposal, LorefileError } = lorefile;
const { PACKAGE, SHOP, CARD, NOW, scratch, shop, write, run, at } = require('./helpers');

async function refused(promise, kind, match) {
  await assert.rejects(promise, (e) => {
    assert.ok(e instanceof LorefileError, `not a LorefileError: ${e && e.stack}`);
    assert.strictEqual(e.kind, kind, e.message);
    if (match) assert.match(e.message, match);
    return true;
  });
}

test('refund_order fails for a customer who did not place the order', async () => {
  await at(NOW, async () => {
    // the README's before/after: CUS-0103 did not place ORD-1007, so RT-005 blocks the refund
    const space = await Space.load(SHOP);
    const c = await space.check('refund_order', { order: 'ORD-1007', rma: 'RET-501', payment_method: CARD, customer: 'CUS-0103' });
    assert.strictEqual(c.verdict, 'fail');
    assert.deepStrictEqual(c.results.filter((r) => !r.passed).map((r) => r.id), ['RT-005']);
    assert.ok(c.summary.includes('RT-005'));
    assert.strictEqual(c.requires_approval_from, '');
    // the customer who placed it: the same check passes
    const ok = await space.check('refund_order', { order: 'ORD-1007', rma: 'RET-501', payment_method: CARD, customer: 'CUS-0107' });
    assert.strictEqual(ok.verdict, 'pass', ok.summary);
    // a plain object, whose JSON is the answer's
    assert.strictEqual(Object.getPrototypeOf(c), Object.prototype);
    assert.deepStrictEqual(JSON.parse(JSON.stringify(c)), c);
  });
});

test('inputs, kinds and metrics are refused when JSON cannot say them', async () => {
  const space = await Space.load(SHOP);
  const loop = {};
  loop.self = loop;
  // eslint-disable-next-line no-sparse-arrays
  for (const bad of [NaN, Infinity, { total_usd: -Infinity }, [1, NaN], 10n, () => 1, Symbol('x'), new Map(), new Set(), [1, undefined], [1, , 3], loop, Buffer.from('x'), new URL('https://shop.example/'), new Number(NaN)]) {
    await assert.rejects(space.check('refund_order', { order: bad }), TypeError);
  }
  // a Date would become a UTC timestamp, which can be the day before where the app runs: refused
  await assert.rejects(space.check('refund_order', { order: { placed_on: new Date(2026, 11, 1) } }), /holds a Date, which JSON would turn into something else/);
  // a String, Number or Boolean object is its value, as JSON.stringify reads it
  await at(NOW, async () => {
    const given = { order: 'ORD-1007', rma: 'RET-501', payment_method: CARD, customer: 'CUS-0103' };
    const boxed = { ...given, order: new String('ORD-1007'), customer: new String('CUS-0103') };
    assert.deepStrictEqual(await space.check('refund_order', boxed), await space.check('refund_order', given));
  });
  // `{ inputs: { … } }`, as an MCP call is written, would be one input called `inputs`
  await assert.rejects(space.check('refund_order', { inputs: { order: 'ORD-1007' } }), /give check the inputs themselves/);
  await assert.rejects(space.check('refund_order', { order: 'ORD-1007' }, { metrics: { refund_rate: NaN } }), /JSON can't say/);
  for (const notAnObject of ['ORD-1007', ['ORD-1007'], 12, new Map([['order', 'ORD-1007']])]) {
    await assert.rejects(space.check('refund_order', notAnObject), /inputs must be an object/);
  }
  await assert.rejects(space.check('refund_order', {}, { caler: 'x' }), /"caler", which it doesn't take/);
  await assert.rejects(space.check('refund_order', {}, { kinds: { order: 12 } }), /kinds\["order"\] must be a string/);
  await assert.rejects(space.check(12, {}), /action must be a string/);
  // an input left undefined is left out, as JSON.stringify leaves it out
  await at(NOW, async () => {
    const given = { order: 'ORD-1007', rma: 'RET-501', payment_method: CARD, customer: 'CUS-0103' };
    const a = await space.check('refund_order', { ...given, note: undefined });
    const b = await space.check('refund_order', given);
    assert.deepStrictEqual(a, b);
  });
});

test("an unknown action is refused in the program's words", async () => {
  const space = await Space.load(SHOP);
  await assert.rejects(space.check('no_such_action', { order: 'ORD-1007' }), (e) => {
    assert.ok(e instanceof LorefileError && e instanceof Error);
    assert.strictEqual(e.name, 'LorefileError');
    assert.strictEqual(e.kind, 'refused');
    assert.ok(e.message.includes('no_such_action'));
    assert.strictEqual(e.code, null);
    assert.deepStrictEqual(e.diagnostics, []);
    assert.strictEqual(e.dir, null);
    assert.ok(e.stack.includes('space.test.js'), 'the stack shows where it was asked');
    return true;
  });
});

test('a folder with no space is not found', async () => {
  const dir = scratch();
  await assert.rejects(Space.load(dir), (e) => {
    assert.ok(e instanceof LorefileError);
    assert.strictEqual(e.kind, 'not_found');
    assert.strictEqual(e.dir, dir);
    assert.ok(e.message.includes('ontology.yaml'));
    return true;
  });
  await assert.rejects(Space.load(12), TypeError);
});

test('summary, whereIs and validate answer as MCP does', async () => {
  const space = await Space.load(SHOP);
  const text = await space.summary({ task: 'refund an order', maxWords: 60 });
  assert.strictEqual(typeof text, 'string');
  assert.ok(text.toLowerCase().includes('refund'));
  assert.strictEqual(text, await space.tool('summary', { task: 'refund an order', max_words: 60 }));
  const w = await space.whereIs('Order');
  assert.strictEqual(w.entity, 'Order');
  const report = await space.validate();
  assert.ok(report.ok);
  assert.deepStrictEqual(report.errors(), []);
  assert.deepStrictEqual(JSON.parse(JSON.stringify(report)), { diagnostics: report.diagnostics });
  await refused(space.whereIs('NoSuchEntity'), 'refused');
  await assert.rejects(space.summary({ maxWords: -1 }), /maxWords must be a whole number/);
  await assert.rejects(space.summary({ max_words: 60 }), /"max_words", which it doesn't take/);
});

test('plan writes nothing and propose queues one proposal', async () => {
  const dir = shop();
  const space = await Space.load(dir);
  const ops = [{ op: 'add_term', term: 'purchase', means: 'Order', description: 'What Support calls an order.' }];
  const files = () => fs.readdirSync(dir, { recursive: true }).sort();
  const before = files();
  const plan = await space.plan(ops);
  assert.ok(plan.ok && plan.files.length && plan.files[0].after.includes('purchase'));
  assert.deepStrictEqual(files(), before, 'plan wrote something');
  assert.deepStrictEqual(await space.plan(ops[0]), plan, 'one op is a change of one op');
  await assert.rejects(space.propose(ops, {}), /reason must be a string/);
  const q = await space.propose(ops, { reason: 'Support says purchase', agent: 'support-agent' });
  assert.ok(q.id && fs.existsSync(q.path));
  const waiting = await space.proposals();
  assert.deepStrictEqual(waiting.map((p) => p.id), [q.id]);
  const p = waiting[0];
  assert.ok(p instanceof Proposal && p.acceptable && p.via.includes('support-agent') && p.reason === 'Support says purchase');
  assert.ok(Object.isFrozen(p));
  assert.strictEqual(JSON.parse(JSON.stringify(p)).id, q.id);
  for (const k of ['id', 'summary', 'files', 'acceptable', 'via', 'reason', 'created_at']) assert.ok(k in p, k);
  await assert.rejects(space.accept(JSON.parse(JSON.stringify(p)), Decider.person('Sam')), /Proposal from space.proposals/);
  await assert.rejects(space.accept(p, { person: 'Sam' }), /takes a Decider/);
  await refused(space.accept(p, Decider.person('Claude')), 'refused'); // an agent's name never decides
  const done = await space.accept(p, Decider.person('Sam').app('support desk'));
  assert.ok(done.written && done.id === q.id && done.by.includes('Sam'));
  assert.ok(fs.readFileSync(path.join(dir, 'glossary.yaml'), 'utf8').includes('purchase'));
  assert.deepStrictEqual(await space.proposals(), []);
});

test('an accept is refused when the space changed since it was listed', async () => {
  const dir = shop();
  const space = await Space.load(dir);
  await space.propose([{ op: 'add_term', term: 'purchase', means: 'Order', description: 'What Support calls an order.' }], { reason: 'Support says purchase' });
  const [p] = await space.proposals();
  // someone else changes the file the proposal writes, after the person was shown it
  const glossary = path.join(dir, 'glossary.yaml');
  fs.writeFileSync(glossary, fs.readFileSync(glossary, 'utf8') + '\n# edited on the side\n');
  await assert.rejects(space.accept(p, Decider.person('Sam')), LorefileError);
  assert.ok(!fs.readFileSync(glossary, 'utf8').includes('purchase'));
});

test('a change that leaves an error is invalid with its diagnostics', async () => {
  const dir = shop();
  const space = await Space.load(dir);
  const broken = [{ op: 'add_relationship', type: 'Order', name: 'shipped_from', to: 'Nowhere', cardinality: 'many-to-one', description: 'Where it left.' }];
  await assert.rejects(space.propose(broken, { reason: 'r' }), (e) => {
    assert.ok(e instanceof LorefileError && ['invalid', 'refused'].includes(e.kind), e.message);
    if (e.kind === 'invalid') {
      assert.ok(e.diagnostics.length && e.diagnostics.every((d) => ['error', 'warning'].includes(d.level)));
      assert.ok(e.code && e.code.startsWith('E'));
    }
    return true;
  });
  const queued = path.join(dir, '.lorefile', 'proposals');
  assert.ok(!fs.existsSync(queued) || fs.readdirSync(queued).length === 0);
});

const SHOP_WITH_A_MODEL = {
  'ontology.yaml': 'name: shop\nformat: 5\n',
  'types/order.yaml': 'entity: Order\ndescription: One checkout.\nproperties:\n  order_id: { type: string, key: true, description: The order number. }\ninstances:\n  - { order_id: O-1 }\n  - { order_id: O-2 }\n',
  'actions/refund.yaml': 'action: refund\ndescription: Refund an order.\ninputs:\n  order: Order\n',
  'constraints/refunds.yaml':
    "constraints:\n  - id: RF-010\n    name: No refund on a risky order\n    applies_to: refund\n    rule: 'app(\"fraud_score\", order.order_id) <= 80'\n    severity: block\n    rationale: The fraud model says this order is likely fraud.\n",
};

test('a guardrail calls a JavaScript function the app gives, plain or async', async () => {
  const space = await Space.load(write(scratch(), SHOP_WITH_A_MODEL));
  const asked = [];
  const scored = space.function('fraud_score', (orderId) => {
    asked.push(orderId);
    return orderId === 'O-1' ? 95 : 10;
  });
  assert.strictEqual((await scored.check('refund', { order: 'O-1' })).verdict, 'fail');
  assert.strictEqual((await scored.check('refund', { order: 'O-2' })).verdict, 'pass');
  assert.deepStrictEqual(asked, ['O-1', 'O-2']);
  // a Promise is waited for
  const later = space.function('fraud_score', async (orderId) => {
    await new Promise((resolve) => setTimeout(resolve, 20));
    return orderId === 'O-1' ? 95 : 10;
  });
  assert.strictEqual((await later.check('refund', { order: 'O-1' })).verdict, 'fail');
  assert.strictEqual((await later.check('refund', { order: 'O-2' })).verdict, 'pass');
  // the space it was called on is unchanged: without the function the guardrail can't be worked out
  assert.strictEqual((await space.check('refund', { order: 'O-1' })).verdict, 'unknown');
  // a function that throws, or rejects, makes the guardrail unknown, never a pass; the rule's error
  // names what was thrown by its class only, never its words (they may carry what it was reading)
  const secret = 'https://risk.globex.example/score?api_key=sk_live_GLOBEX123';
  class ConnectionError extends Error {}
  for (const leaky of [() => { throw new ConnectionError(secret); }, async () => { throw new ConnectionError(secret); }]) {
    const c = await space.function('fraud_score', leaky).check('refund', { order: 'O-2' });
    assert.strictEqual(c.verdict, 'unknown');
    assert.ok((c.results[0].error || '').includes('ConnectionError'), c.results[0].error);
    assert.ok(!JSON.stringify(c).includes('sk_live'));
  }
  // nor what reading its value threw (a getter, a toJSON, a Proxy), nor a thrown object's own fields
  const leaks = [
    () => { throw secret; },
    () => { throw { constructor: { name: 'sk_live_GLOBEX123' } }; },
    () => ({ get score() { throw new ConnectionError(secret); } }),
    async () => ({ toJSON() { throw new ConnectionError(secret); } }),
    () => new Proxy({}, { ownKeys() { throw new ConnectionError(secret); } }),
  ];
  for (const leaky of leaks) {
    const c = await space.function('fraud_score', leaky).check('refund', { order: 'O-2' });
    assert.strictEqual(c.verdict, 'unknown');
    assert.ok(!JSON.stringify(c).includes('sk_live'), c.results[0].error);
  }
  const nothing = await space.function('fraud_score', () => { throw null; }).check('refund', { order: 'O-2' });
  assert.ok(nothing.results[0].error.includes('threw null'), nothing.results[0].error);
  // even what can't be named: a thrown Proxy whose prototype can't be read, a value whose getter throws
  // one; and a value's keys, which may be data, are not named either
  const evil = new Proxy({}, { getPrototypeOf() { throw new ConnectionError(secret); } });
  for (const leaky of [() => { throw evil; }, () => ({ get score() { throw evil; } }), () => ({ 'jane@example.com': new Date() })]) {
    const c = await space.function('fraud_score', leaky).check('refund', { order: 'O-2' });
    assert.strictEqual(c.verdict, 'unknown');
    assert.ok(!/sk_live|jane@/.test(JSON.stringify(c)), c.results[0].error);
  }
  // a boxed true is true
  const boxedTrue = await space.function('fraud_score', () => new Number(95)).check('refund', { order: 'O-1' });
  assert.strictEqual(boxedTrue.verdict, 'fail');
  // a value JSON can't say makes it unknown too, never read as null
  for (const bad of [NaN, undefined, 10n]) {
    const c = await space.function('fraud_score', () => bad).check('refund', { order: 'O-2' });
    assert.strictEqual(c.verdict, 'unknown', String(bad));
    assert.ok(c.results[0].error.includes('not JSON-like'), c.results[0].error);
  }
  assert.throws(() => space.function('fraud_score', 12), /takes a function/);
});

test('a function slower than the core allows makes its guardrail unknown', async () => {
  const space = await Space.load(write(scratch(), SHOP_WITH_A_MODEL));
  const slow = space.function('fraud_score', () => new Promise((resolve) => setTimeout(() => resolve(10), 3000)));
  const started = Date.now();
  const c = await slow.check('refund', { order: 'O-2' });
  assert.strictEqual(c.verdict, 'unknown');
  assert.ok(Date.now() - started < 2900, 'the check waited for the slow function');
});

test('checks run on several threads at once, while their functions run on the JavaScript thread', async () => {
  await at(NOW, async () => {
    let now = 0;
    let most = 0;
    const space = (await Space.load(write(scratch(), SHOP_WITH_A_MODEL))).function('fraud_score', async () => {
      most = Math.max(most, ++now);
      await new Promise((resolve) => setTimeout(resolve, 200));
      now--;
      return 10;
    });
    const verdicts = await Promise.all(Array.from({ length: 8 }, (_, n) => space.check('refund', { order: `O-${1 + (n % 2)}` }).then((c) => c.verdict)));
    assert.deepStrictEqual(verdicts, Array(8).fill('pass'));
    // the checks waited for their functions at the same time, not one after another
    assert.ok(most > 1, `at most ${most} function ran at once`);
  });
});

test('a call an app function makes of its own goes through, however many checks wait for it', async () => {
  // more checks at once than run at once (256): each waits for a function that asks Lorefile again
  const base = await Space.load(write(scratch(), SHOP_WITH_A_MODEL));
  const space = base.function('fraud_score', async () => {
    await base.whereIs('Order');
    return 10;
  });
  const verdicts = await Promise.all(Array.from({ length: 300 }, () => space.check('refund', { order: 'O-2' }).then((c) => c.verdict)));
  assert.deepStrictEqual([...new Set(verdicts)], ['pass']);
});

test('a worker thread ended while its checks run ends alone, never the process', () => {
  const script = `
    const { Worker, isMainThread, parentPort } = require('worker_threads');
    if (isMainThread) {
      let left = 6;
      const next = () => {
        const w = new Worker(__filename);
        w.on('message', () => setTimeout(() => w.terminate(), 5 * left));
        w.on('exit', () => (--left > 0 ? next() : console.log('all ended')));
      };
      next();
    } else {
      const { Space } = require(${JSON.stringify(PACKAGE)});
      (async () => {
        const space = (await Space.load(${JSON.stringify(write(scratch(), SHOP_WITH_A_MODEL))})).function('fraud_score', () => new Promise((r) => setTimeout(() => r(10), 100)));
        parentPort.postMessage('started');
        await Promise.all(Array.from({ length: 10 }, () => space.check('refund', { order: 'O-1' })));
      })();
    }`;
  const file = path.join(scratch(), 'workers.js');
  fs.writeFileSync(file, script);
  const out = childProcess.spawnSync(process.execPath, [file], { encoding: 'utf8', timeout: 120000 });
  assert.strictEqual(out.status, 0, `${out.signal || ''} ${out.stderr}`);
  assert.strictEqual(out.stdout.trim(), 'all ended');
});

test('Node ends when the work is done, with a function given and a space kept', () => {
  // the function's way back from Rust never keeps Node running by itself
  const script = `
    const { Space } = require(${JSON.stringify(PACKAGE)});
    (async () => {
      const space = (await Space.load(${JSON.stringify(write(scratch(), SHOP_WITH_A_MODEL))})).function('fraud_score', () => 10);
      globalThis.kept = space;
      console.log((await space.check('refund', { order: 'O-2' })).verdict);
    })();`;
  const out = childProcess.spawnSync(process.execPath, ['-e', script], { encoding: 'utf8', timeout: 60000 });
  assert.strictEqual(out.status, 0, out.stderr);
  assert.strictEqual(out.stdout.trim(), 'pass');
});

// JavaScript has one kind of number, and Lorefile reads a whole one as an integer, as it reads an MCP
// agent's `7`; the command line reads `share=7` as text, and so as a decimal. A rule that divides two
// whole numbers can answer differently: this test pins what CHANGELOG 0.4.26's Known issues says.
test('a whole number is an integer: a rule that divides it can answer otherwise than the command line', async () => {
  const dir = write(scratch(), {
    'ontology.yaml': 'name: credits\nformat: 5\n',
    'actions/credit.yaml': 'action: credit\ndescription: Give a credit.\ninputs:\n  share: number\n',
    'constraints/credits.yaml': "constraints:\n  - id: CR-001\n    name: Half a share at most three\n    applies_to: credit\n    rule: 'share / 2 <= 3'\n    severity: block\n    rationale: A test.\n",
  });
  const space = await Space.load(dir);
  assert.strictEqual((await space.check('credit', { share: 7 })).verdict, 'pass'); // 7 / 2 is 3
  assert.strictEqual((await space.check('credit', { share: 7.5 })).verdict, 'fail');
  // the way round it the Known issue gives: the number as text, read as the command line reads it
  assert.strictEqual((await space.check('credit', { share: '7' })).verdict, 'fail'); // 7.0 / 2 is 3.5
  const cli = run(['check', 'credit', 'share=7', '--json', '--no-examples', '--dir', dir]);
  assert.strictEqual(JSON.parse(cli.stdout).verdict, 'fail', cli.stderr);
});

test("a warning that names two definitions says both in `pair`", async () => {
  const space = await Space.fromFiles({
    'ontology.yaml': 'name: p\nformat: 5\n',
    'types/sale.yaml': 'entity: Sale\ndescription: A sale.\nproperties:\n  sale_id: { type: string, key: true, description: Its number. }\n',
    'types/customer.yaml': 'entity: Customer\ndescription: A customer.\nproperties:\n  customer_id: { type: string, key: true, description: Its number. }\n',
    'glossary.yaml': 'terms:\n  - term: promo\n    means: Sale\n    description: A promo sale.\n  - term: promo\n    means: Customer\n    description: A promo customer.\n',
  });
  const w117 = (await space.validate()).warnings().find((d) => d.code === 'W117');
  assert.deepStrictEqual(w117.pair, ['term:promo=Customer', 'term:promo=Sale']);
});

const PRIVATE = {
  'ontology.yaml': 'name: hr\nformat: 5\n',
  'types/shift.yaml': 'entity: Shift\ndescription: Hours on one day.\nproperties:\n  shift_id: { type: string, key: true, description: Its number. }\n',
  'types/pay.yaml': 'entity: Pay\nprivate: true\ndescription: What somebody earns.\nproperties:\n  pay_id: { type: string, key: true, description: Its number. }\n',
};

test('private definitions are left out unless asked for', async () => {
  const space = await Space.load(write(scratch(), PRIVATE));
  assert.strictEqual(space.includesPrivate, false);
  await refused(space.whereIs('Pay'), 'refused');
  const owner = space.includePrivate();
  assert.strictEqual(owner.includesPrivate, true);
  assert.strictEqual((await owner.whereIs('Pay')).entity, 'Pay');
  assert.ok(!(await space.summary()).includes('What somebody earns.'));
  assert.ok((await owner.summary()).includes('What somebody earns.'));
});

test('isStale and refresh', async () => {
  const dir = shop();
  const space = await Space.load(dir);
  assert.strictEqual(await space.isStale(), false);
  assert.ok((await space.refresh()) instanceof Space);
  const glossary = path.join(dir, 'glossary.yaml');
  fs.writeFileSync(glossary, fs.readFileSync(glossary, 'utf8') + '\n# a note\n');
  assert.strictEqual(await space.isStale(), true);
  const fresh = await space.refresh();
  assert.strictEqual(await fresh.isStale(), false);
  assert.strictEqual(await space.isStale(), true); // the old one keeps answering from what it read
});

test('a space from files in memory', async () => {
  const files = { ...PRIVATE };
  delete files['types/pay.yaml'];
  const space = await Space.fromFiles(files);
  assert.ok((await space.validate()).ok);
  assert.strictEqual((await space.whereIs('Shift')).entity, 'Shift');
  await refused(Space.fromFiles({ 'types/shift.yaml': PRIVATE['types/shift.yaml'] }), 'not_found');
  await assert.rejects(Space.fromFiles({ 'ontology.yaml': 12 }), /must be a string/);
  await assert.rejects(Space.fromFiles(files, { row: 'x' }), /"row", which it doesn't take/);
});

test('tool never shows private definitions because an argument asked', async () => {
  const space = await Space.load(write(scratch(), PRIVATE));
  for (const asked of [true, 'true', 1]) {
    await refused(space.tool('describe', { name: 'Pay', include_private: asked }), 'refused', /include_private/);
    await refused(space.tool('summary', { include_private: asked }), 'refused', /include_private/);
  }
  assert.ok(!(await space.tool('summary', { include_private: false })).includes('What somebody earns.'));
  assert.strictEqual((await space.includePrivate().tool('describe', { name: 'Pay' })).name, 'Pay');
});

test("tool answers MCP's read tools and refuses the ones that write", async () => {
  const space = await Space.load(SHOP);
  assert.strictEqual((await space.tool('describe', { name: 'Order' })).name, 'Order');
  for (const writes of ['propose_patch', 'learn_file', 'learn_run', 'no_such_tool']) {
    await refused(space.tool(writes, { ops: [] }), 'refused', /only reads/);
  }
});

test('dir, the classes no one else makes, and how they print', async () => {
  const space = await Space.load(SHOP);
  assert.strictEqual(space.dir, SHOP);
  assert.strictEqual(String(space), `Space.load(${JSON.stringify(SHOP)})`);
  assert.ok(String(space.includePrivate()).endsWith('.includePrivate()'));
  assert.ok(require('util').inspect(space).startsWith('Space.load('));
  assert.strictEqual(String(Decider.person('Sam').app('desk')), 'Decider.person("Sam").app("desk")');
  // `reason` is for a dismiss, which the package doesn't have yet: not offered, so never dropped
  assert.strictEqual(Decider.person('Sam').reason, undefined);
  assert.throws(() => new Space(), TypeError);
  assert.throws(() => new Proposal(), TypeError);
  assert.throws(() => new Decider(), TypeError);
  assert.throws(() => Decider.person(12), TypeError);
  assert.ok(Object.isFrozen(space) && Object.isFrozen(Decider.person('Sam')));
});

// By the file's URL: the package's own name needs an install, which scripts/smoke-npm.py makes.
test('an ES module imports the same names', () => {
  const url = require('url').pathToFileURL(path.join(PACKAGE, 'index.js')).href;
  const script = `import { Space, Decider, LorefileError, VERSION, FORMAT, FEATURES } from ${JSON.stringify(url)};
    console.log([typeof Space.load, typeof Decider.person, typeof LorefileError, VERSION, FORMAT, Array.isArray(FEATURES)].join(' '));`;
  const out = childProcess.spawnSync(process.execPath, ['--input-type=module', '-e', script], { encoding: 'utf8' });
  assert.strictEqual(out.status, 0, out.stderr);
  assert.strictEqual(out.stdout.trim(), `function function function ${lorefile.VERSION} ${lorefile.FORMAT} true`);
});
