// Lorefile from Node: a team's business knowledge in plain YAML files, for AI agents.
//
// The same Rust code as the `lorefile` program, MCP and the page, called in your own process:
//
//   const { Space } = require("lorefile");          // or: import { Space } from "lorefile";
//   const space = await Space.load("shop/");
//   const card = { payment_method_id: "PM-88213", customer_id: "CUS-0107", status: "active" };
//   const c = await space.check("refund_order",
//     { order: "ORD-1007", rma: "RET-501", payment_method: card, customer: "CUS-0103" });
//   c.verdict                  // "fail"
//   c.requires_approval_from   // who must say yes first; "" when nobody
//
// Lorefile never runs an action: your code does, after a check says it may. Every call that reads
// or writes a space returns a Promise and runs off Node's JavaScript thread. Answers are plain
// objects with the Rust answer's field names (MCP's), so JSON.stringify(answer) is the answer's
// JSON; their types are in answers.d.ts, generated from stability/api.txt. The `lorefile` command
// comes with the same install (`npx lorefile serve`, `npx lorefile mcp`).
//
// Every name here is experimental in 0.4.x; answer fields follow the Rust library's levels
// (STABILITY.md, rule 11).
'use strict';

const { AsyncLocalStorage } = require('async_hooks');
const { load } = require('./native');

const { native, about } = load();

// Only this file makes a Space or a Proposal: they hold the native objects behind them.
const MINE = Symbol('lorefile');

/** Something Lorefile refused or could not do. `kind` says which: not_found, io, newer_format,
 * refused, invalid, conflict (or other, for a case a later version adds). */
class LorefileError extends Error {
  constructor(message, info = {}) {
    super(message);
    this.name = 'LorefileError';
    this.kind = info.kind || 'other';
    this.code = info.code == null ? null : info.code;
    this.diagnostics = Array.isArray(info.diagnostics) ? info.diagnostics : [];
    this.dir = info.dir == null ? null : info.dir;
  }
}

// How many native calls run at once, each on a thread of its own; the rest wait their turn, in the
// order they were made. So a burst of checks never asks the system for more threads than it gives
// (a container's limit is often a few thousand), and a call never fails for want of one. Most of
// these threads wait (for an app function, a file), so the number is generous.
const AT_ONCE = 256;
let running = 0;
const queue = [];

// Set while an app's function runs for a guardrail, to `{ live: true }` until the function settles:
// a call it makes meanwhile (a lookup, a check of its own) goes straight through, since the check
// waiting for it holds a turn already, and queueing behind such checks would wait on itself. Work
// the function leaves running after it settled (a timer, a listener) queues as any call does.
const insideAppFunction = new AsyncLocalStorage();

// How a native call failed, as its JSON said it: read in `call`, where the error is made, so its
// stack shows the caller's code.
class Failed {
  constructor(json) {
    this.said = JSON.parse(json);
  }
}

// A native call, `start(done)`, made when its turn comes; it answers through `done(failed, value)`.
// Its answer as a Promise: a refusal from Rust becomes a LorefileError.
async function call(start) {
  const mark = insideAppFunction.getStore();
  const queued = !(mark && mark.live);
  if (queued) {
    if (running < AT_ONCE) running++;
    else await new Promise((resolve) => queue.push(resolve)); // the turn is handed over below
  }
  try {
    return await new Promise((resolve, reject) => {
      start((failed, value) => (failed === null || failed === undefined ? resolve(value) : reject(new Failed(failed))));
    });
  } catch (err) {
    if (err instanceof Failed) {
      throw err.said.lorefile ? new LorefileError(err.said.message, err.said.lorefile) : new Error(err.said.message);
    }
    throw err;
  } finally {
    if (queued) {
      const next = queue.shift();
      if (next) next();
      else running--;
    }
  }
}

function isPlainObject(value) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) return false;
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

// The name of a value's class, from its prototype (never from the value's own fields), with "a" or
// "an" before it. A value whose prototype can't be read (a Proxy that throws) is "an object".
function className(value) {
  let name = '';
  try {
    const proto = Object.getPrototypeOf(value);
    const made = proto && proto.constructor;
    name = made && typeof made.name === 'string' ? made.name : '';
  } catch (_) {
    name = '';
  }
  if (!/^[A-Za-z_$][\w$]{0,63}$/.test(name)) return 'an object';
  return `${/^[AEIO]/.test(name) ? 'an' : 'a'} ${name}`;
}

function describe(value) {
  if (value === null) return 'null';
  if (Array.isArray(value)) return 'an array';
  if (typeof value === 'object') return className(value);
  return typeof value === 'string' ? `the string ${JSON.stringify(value)}` : `${typeof value} ${String(value)}`;
}

// A value JSON can't say, refused by `toJson`: its own class, so a caller can tell this refusal
// from an error the value itself threw while it was read (a getter, a Proxy). `holds` says what it
// was without where (an app function's value is named without its keys, which may be data).
class NotJson extends TypeError {
  constructor(where, holds, advice) {
    super(`${where} holds ${holds}, which ${advice}`);
    this.holds = `${holds}, which ${advice}`;
  }
}

// A copy of a value with only what JSON says: null, booleans, finite numbers, strings, arrays and
// objects. Anything else is refused rather than written as null, left out or turned into something
// else: NaN and the infinities, BigInt, functions, symbols, undefined in an array, Map and Set, an
// object that holds itself, and an object with a `toJSON` of its own (a Date would become a UTC
// timestamp, which can move a date to the day before, and a Buffer an object of bytes). A key whose
// value is undefined is left out, as JSON.stringify leaves it out. Copying first means JSON.stringify
// never runs the value's own code.
function plain(where, value, holding) {
  // a String, Number or Boolean object is its value, as JSON.stringify reads it
  if (value instanceof String || value instanceof Number || value instanceof Boolean) value = value.valueOf();
  if (value === null || typeof value === 'string' || typeof value === 'boolean') return value;
  if (typeof value === 'number') {
    if (!Number.isFinite(value)) throw new NotJson(where, String(value), "JSON can't say: give a number or null");
    return value;
  }
  if (typeof value === 'bigint') throw new NotJson(where, 'a BigInt', "JSON can't say: give a number or a string");
  if (typeof value !== 'object') throw new NotJson(where, value === undefined ? 'undefined' : `a ${typeof value}`, "JSON can't say");
  if (holding.includes(value)) throw new NotJson(where, 'itself', "JSON can't say");
  if (value instanceof Map || value instanceof Set) throw new NotJson(where, className(value), "JSON can't say: give an object or an array");
  if (typeof value.toJSON === 'function') {
    const what = value instanceof Date ? 'a Date' : className(value);
    throw new NotJson(where, what, 'JSON would turn into something else: give it as text (a date as "2026-12-01") or as a plain object');
  }
  const inside = holding.concat([value]);
  if (Array.isArray(value)) {
    const out = [];
    for (let i = 0; i < value.length; i++) {
      if (!(i in value)) throw new NotJson(`${where}[${i}]`, 'an empty slot', "JSON can't say");
      out.push(plain(`${where}[${i}]`, value[i], inside));
    }
    return out;
  }
  const out = {};
  for (const key of Object.keys(value)) {
    const v = value[key];
    // defined, not assigned: a key named __proto__ is a key like any other
    if (v !== undefined) Object.defineProperty(out, key, { value: plain(`${where}.${key}`, v, inside), enumerable: true, writable: true, configurable: true });
  }
  return out;
}

// A value as JSON text: `plain`'s copy, written out.
function toJson(what, value) {
  if (value === undefined) throw new NotJson(what, 'undefined', 'JSON can\'t say: give an object, array, string, number, boolean or null');
  return JSON.stringify(plain(what, value, []));
}

// An object of named values (inputs, metrics, tool arguments) as JSON text.
function namedJson(what, value) {
  if (value === undefined || value === null) return '{}';
  if (!isPlainObject(value)) throw new TypeError(`${what} must be an object of names and values, such as { order: "ORD-1007" }, not ${describe(value)}`);
  return toJson(what, value);
}

// `{ inputs: { order: … } }`, as an MCP call is written, would be one input called `inputs`, which a
// check ignores when the action doesn't take it: it could pass on nothing it was meant to read.
function notWrapped(inputs) {
  if (isPlainObject(inputs) && Object.keys(inputs).length === 1 && isPlainObject(inputs.inputs)) {
    throw new TypeError('give check the inputs themselves: check(action, { order: "ORD-1007" }). { inputs: { … } } reads as one input called `inputs`');
  }
}

function text(what, value) {
  if (typeof value !== 'string') throw new TypeError(`${what} must be a string, not ${describe(value)}`);
  return value;
}

function maybeText(what, value) {
  return value === undefined || value === null ? null : text(what, value);
}

function options(what, value, known) {
  if (value === undefined || value === null) return {};
  if (!isPlainObject(value)) throw new TypeError(`${what} must be an object, such as { ${known[0]}: … }, not ${describe(value)}`);
  const unknown = Object.keys(value).filter((k) => !known.includes(k));
  if (unknown.length) throw new TypeError(`${what} has ${unknown.map((k) => JSON.stringify(k)).join(', ')}, which it doesn't take: it takes ${known.join(', ')}`);
  return value;
}

// The ops of a change: an array of op objects, as MCP `propose_patch` takes them; one object is one op.
function opsJson(ops) {
  const list = isPlainObject(ops) ? [ops] : ops;
  if (!Array.isArray(list)) throw new TypeError(`ops is an array of op objects, such as [{ op: "add_term", … }], not ${describe(ops)}`);
  const bad = list.find((op) => !isPlainObject(op));
  if (bad !== undefined) throw new TypeError(`each op is an object, such as { op: "add_term", … }, not ${describe(bad)}`);
  return toJson('ops', list);
}

/** A validate answer: the Rust `Report`, with `ok`, `errors()` and `warnings()` as in Rust. */
class Report {
  constructor(answer) {
    // own fields, defined rather than assigned: a field Rust adds later named like a method here
    // (`ok`) is the answer's, not an error
    for (const [key, value] of Object.entries(answer)) {
      Object.defineProperty(this, key, { value, enumerable: true, writable: true, configurable: true });
    }
  }
  /** No diagnostic is an error (Rust `Report::ok`). */
  get ok() {
    return !this.diagnostics.some((d) => d.level === 'error');
  }
  /** The diagnostics that are errors. */
  errors() {
    return this.diagnostics.filter((d) => d.level === 'error');
  }
  /** The diagnostics that are warnings. */
  warnings() {
    return this.diagnostics.filter((d) => d.level === 'warning');
  }
}

/** [experimental] Who decides on a proposal: a person or a team, by name, never an agent.
 * `Decider.person("Sam")`, optionally `.app("assistant")` (your app's name in the record). */
class Decider {
  #person;
  #app;
  constructor(token, person, app) {
    if (token !== MINE) throw new TypeError('make a Decider with Decider.person("Sam")');
    this.#person = person;
    this.#app = app;
    Object.freeze(this);
  }
  /** The person (or team) who decides: "Sam". A name that reads as an agent's ("Claude") or a
   * stand-in ("admin", "the user") is refused when it is used. */
  static person(name) {
    return new Decider(MINE, text('Decider.person(name)', name), null);
  }
  /** Your app's name, shown in the record: `Sam via library (assistant)`. */
  app(name) {
    return new Decider(MINE, this.#person, text('app(name)', name));
  }
  toString() {
    return `Decider.person(${JSON.stringify(this.#person)})${this.#app === null ? '' : `.app(${JSON.stringify(this.#app)})`}`;
  }
  static said(decider) {
    return [decider.#person, decider.#app];
  }
}

/** [experimental] A proposal waiting for a person, as `space.proposals()` lists it: the fields of
 * a Waiting answer (`id`, `summary`, `reason`, `via`, `files`, `acceptable`, `blocked`, …), and what
 * the person was shown, which `space.accept` checks. */
class Proposal {
  #native;
  constructor(token, handle) {
    if (token !== MINE) throw new TypeError('a Proposal comes from space.proposals()');
    this.#native = handle;
    Object.assign(this, JSON.parse(handle.json));
    Object.freeze(this);
  }
  static handle(proposal) {
    return proposal.#native;
  }
}

function isProposal(value) {
  try {
    Proposal.handle(value);
    return true;
  } catch (_) {
    return false;
  }
}

function isDecider(value) {
  try {
    Decider.said(value);
    return true;
  } catch (_) {
    return false;
  }
}

// What an app's function threw, named by its class only: its words may carry what it was reading
// (an address with a key in it), and a rule's error reaches answers and agents.
function thrown(err) {
  if (err === null) return 'null';
  if (typeof err === 'object' || typeof err === 'function') return className(err);
  return err === undefined ? 'undefined' : `a ${typeof err}`;
}

// The function native code calls for a guardrail's `app("name", …)`: it runs the app's function `f`
// with the rule's values, waits for it when it returns a Promise, and answers through native.reply.
function trampoline(name, f) {
  return (ticket, given) => {
    const answer = (ok, said) => {
      try {
        native.reply(ticket, ok, said);
      } catch (_) {
        // the check stopped waiting: nothing is listening
      }
    };
    // a call the function makes goes straight through while it runs (insideAppFunction, above)
    const mark = { live: true };
    insideAppFunction.run(mark, () =>
      Promise.resolve()
        .then(() => f(...JSON.parse(given)))
        .finally(() => {
          mark.live = false;
        })
        .then(
          (value) => {
            let json;
            try {
              json = toJson('its value', value);
            } catch (err) {
              // only this package's own words: reading the value (a getter, a Proxy) may have thrown
              // an error whose words carry what it was reading, and a key may be data
              const why = err instanceof NotJson ? `it holds ${err.holds}` : `reading it threw ${thrown(err)}`;
              return answer(false, `the app function ${name} returned a value that is not JSON-like: ${why}`);
            }
            answer(true, json);
          },
          (err) => answer(false, `the app function ${name} threw ${thrown(err)}`)
        )
        // never an unhandled rejection: whatever went wrong above, the guardrail is unknown
        .catch(() => answer(false, `the app function ${name} could not be answered`))
    );
  };
}

/** A space: one folder of YAML files (or files given in memory), read and compiled once. Every
 * method answers as the command line and MCP answer for the same space. A Space is never changed
 * by a call: `includePrivate()`, `function()` and `refresh()` give another one. */
class Space {
  #native;
  constructor(token, handle) {
    if (token !== MINE) throw new TypeError('make a Space with await Space.load(dir) or await Space.fromFiles(files)');
    this.#native = handle;
    Object.freeze(this);
  }

  /** Read and compile the space in `dir` (the folder holding ontology.yaml). */
  static async load(dir) {
    const at = text('dir', dir);
    return new Space(MINE, await call((done) => native.NativeSpace.load(at, done)));
  }

  /** [experimental] A space from files held in memory, `{ "ontology.yaml": "…", "types/order.yaml": "…" }`,
   * nothing read from or written to a folder (tests, notebooks). `rows` names a folder whose
   * `data/` rows checks may read. */
  static async fromFiles(files, opts) {
    const { rows } = options('fromFiles options', opts, ['rows']);
    if (!isPlainObject(files)) throw new TypeError(`files must be an object of paths and texts, such as { "ontology.yaml": "name: shop\\nformat: 5\\n" }, not ${describe(files)}`);
    for (const [p, t] of Object.entries(files)) text(`files[${JSON.stringify(p)}]`, t);
    const said = [JSON.stringify(files), maybeText('rows', rows)];
    return new Space(MINE, await call((done) => native.NativeSpace.fromFiles(...said, done)));
  }

  /** May this action run with these inputs? The verdict `lorefile check` gives. `inputs` names each
   * input: a row's key ("ORD-1007"), a value, or a whole row as an object. `caller` is who asks
   * (`may_be_called_by`); `kinds` says which entity an input is ({ order: "WholesaleOrder" });
   * `metrics` gives a metric's value a rule reads. */
  async check(action, inputs, opts) {
    const { caller, kinds, metrics } = options('check options', opts, ['caller', 'kinds', 'metrics']);
    notWrapped(inputs);
    const asked = namedJson('inputs', inputs);
    if (kinds !== undefined && kinds !== null) {
      if (!isPlainObject(kinds)) throw new TypeError(`kinds must be an object of inputs and entities, such as { order: "WholesaleOrder" }, not ${describe(kinds)}`);
      for (const [input, entity] of Object.entries(kinds)) text(`kinds[${JSON.stringify(input)}]`, entity);
    }
    const said = [text('action', action), asked, namedJson('kinds', kinds), namedJson('metrics', metrics), maybeText('caller', caller)];
    return JSON.parse(await call((done) => this.#native.check(...said, done)));
  }

  /** The Markdown an agent loads into its context, as MCP `summary` answers: for one `area`, cut
   * to a `task`, at most about `maxWords`. */
  async summary(opts) {
    const { area, task, maxWords } = options('summary options', opts, ['area', 'task', 'maxWords']);
    if (maxWords !== undefined && maxWords !== null && !(Number.isInteger(maxWords) && maxWords >= 0 && maxWords <= 0xffffffff)) {
      throw new TypeError(`maxWords must be a whole number of words, not ${describe(maxWords)}`);
    }
    const said = [maybeText('area', area), maybeText('task', task), maxWords === undefined ? null : maxWords];
    return call((done) => this.#native.summary(...said, done));
  }

  /** Where an entity's rows live, as `lorefile where` and MCP `where_is` answer. */
  async whereIs(entity) {
    const name = text('entity', entity);
    return JSON.parse(await call((done) => this.#native.whereIs(name, done)));
  }

  /** Every E and W code, as `lorefile validate` gives them. `.ok` is true with no error. */
  async validate() {
    return new Report(JSON.parse(await call((done) => this.#native.validate(done))));
  }

  /** What a change would write, compiled and checked with the space. Writes nothing. `ops` are the
   * ops MCP `propose_patch` takes: [{ op: "add_term", term: …, means: … }]. */
  async plan(ops) {
    const change = opsJson(ops);
    return JSON.parse(await call((done) => this.#native.plan(change, done)));
  }

  /** Queue the change for a person to accept (on the page, or with `accept`): writes one proposal
   * under `.lorefile/proposals/` and never the space's YAML files. `reason` is why, in the agent's
   * words; `agent` names your agent in the record (`agent via library (support-agent)`). */
  async propose(ops, opts) {
    const { reason, agent } = options('propose options', opts, ['reason', 'agent']);
    const said = [opsJson(ops), text('reason', reason), maybeText('agent', agent)];
    return JSON.parse(await call((done) => this.#native.propose(...said, done)));
  }

  /** [experimental] The proposals waiting for a person, oldest first, as the page shows them. Each
   * is a Proposal that `accept` takes: it keeps what was shown, so an accept is refused when the
   * space changed since. */
  async proposals() {
    return (await call((done) => this.#native.proposals(done))).map((handle) => new Proposal(MINE, handle));
  }

  /** [experimental] Accept a proposal for a named person, through the page's save gate: compiled
   * again on today's files, refused if the space would have an error or if the files it writes
   * changed since it was listed, written, committed when the space has its own history, recorded
   * with who accepted. This space keeps answering from the files it read: `refresh()` after. */
  async accept(proposal, decider) {
    if (!isProposal(proposal)) throw new TypeError('accept takes a Proposal from space.proposals(), which keeps what the person was shown');
    if (!isDecider(decider)) throw new TypeError('accept takes a Decider: Decider.person("Sam")');
    const [person, app] = Decider.said(decider);
    const handle = Proposal.handle(proposal);
    return JSON.parse(await call((done) => this.#native.accept(handle, person, app, done)));
  }

  /** The same space, with `f` as the function a guardrail reads by `name`: a rule calls it as
   * `app("fraud_score", order.order_id)` and `f` gets the values after the name. It returns a
   * JSON-like value, or a Promise of one, and only works one out: rules decide when it runs and with
   * what, so it must not act. One that throws, or takes longer than the core allows (2 seconds),
   * makes that guardrail unknown, never a pass; the rule's error names what was thrown by its class
   * only. The space you call this on is not changed: use the one it returns. */
  function(name, f) {
    text('name', name);
    if (typeof f !== 'function') throw new TypeError(`function(${JSON.stringify(name)}, …) takes a function, such as (orderId) => 12`);
    return new Space(MINE, this.#native.function(name, trampoline(name, f)));
  }

  /** The same space, answering with its private definitions shown and tagged, as MCP answers a
   * caller who asks with `include_private: true`. Nothing is read again. */
  includePrivate() {
    return new Space(MINE, this.#native.includePrivate());
  }

  /** Whether this space answers with private definitions shown (`includePrivate()`). */
  get includesPrivate() {
    return this.#native.includesPrivate;
  }

  /** Whether a file this space was read from looks different on disk now. */
  async isStale() {
    return call((done) => this.#native.isStale(done));
  }

  /** This space as its files are now: read again (an unchanged space gives the same answers). */
  async refresh() {
    return new Space(MINE, await call((done) => this.#native.refresh(done)));
  }

  /** [experimental] Ask one of MCP's tools that only read (`search`, `list`, `describe`,
   * `neighbors`, `instances`, …) with the arguments MCP takes, as an object: the answer an agent
   * gets, as an object (or a string for an answer in words). A tool that writes is refused: use
   * `propose`. */
  async tool(name, args) {
    const said = [text('name', name), namedJson('args', args)];
    return JSON.parse(await call((done) => this.#native.tool(...said, done)));
  }

  /** The folder it was read from (for a space from files, a name Lorefile gives it). */
  get dir() {
    return this.#native.dir;
  }

  toString() {
    return `Space.load(${JSON.stringify(this.dir)})${this.includesPrivate ? '.includePrivate()' : ''}`;
  }

  [Symbol.for('nodejs.util.inspect.custom')]() {
    return this.toString();
  }
}

/** This package's version, the crate's: "0.4.26". */
exports.VERSION = about.version;
/** The file format it reads and writes: 5. */
exports.FORMAT = about.format;
/** The features its native file was built with, as the crate's feature names: ["cli", "duckdb", …]. */
exports.FEATURES = Object.freeze(about.features.slice());
exports.Space = Space;
exports.Proposal = Proposal;
exports.Decider = Decider;
exports.LorefileError = LorefileError;
