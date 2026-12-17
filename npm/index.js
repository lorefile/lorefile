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

// A native call's Promise, its answer read: a refusal from Rust becomes a LorefileError.
async function call(promise) {
  try {
    return await promise;
  } catch (err) {
    if (err && typeof err.lorefile === 'string') {
      throw new LorefileError(err.message, JSON.parse(err.lorefile));
    }
    throw err;
  }
}

function isPlainObject(value) {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) return false;
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function describe(value) {
  if (value === null) return 'null';
  if (Array.isArray(value)) return 'an array';
  if (typeof value === 'object') return value.constructor && value.constructor.name ? `a ${value.constructor.name}` : 'an object';
  return typeof value === 'string' ? `the string ${JSON.stringify(value)}` : `${typeof value} ${String(value)}`;
}

// A value as JSON text, refusing what JSON can't say rather than writing it as null or leaving it
// out: NaN and the infinities, BigInt, functions, symbols, Map and Set. A key whose value is
// undefined is left out, as JSON.stringify leaves it out.
function toJson(what, value) {
  const text = JSON.stringify(value, function (key, v) {
    const where = key === '' ? what : `${what} (at ${JSON.stringify(key)})`;
    if (typeof v === 'number' && !Number.isFinite(v)) {
      throw new TypeError(`${where} holds ${v}, which JSON can't say: give a number or null`);
    }
    if (typeof v === 'bigint') throw new TypeError(`${where} holds a BigInt, which JSON can't say: give a number or a string`);
    if (typeof v === 'function' || typeof v === 'symbol') throw new TypeError(`${where} holds a ${typeof v}, which JSON can't say`);
    if (v instanceof Map || v instanceof Set) throw new TypeError(`${where} holds a ${v.constructor.name}, which JSON can't say: give an object or an array`);
    return v;
  });
  if (text === undefined) throw new TypeError(`${what} must be JSON-like (an object, array, string, number, boolean or null), not ${describe(value)}`);
  return text;
}

// An object of named values (inputs, metrics, tool arguments) as JSON text.
function namedJson(what, value) {
  if (value === undefined || value === null) return '{}';
  if (!isPlainObject(value)) throw new TypeError(`${what} must be an object of names and values, such as { order: "ORD-1007" }, not ${describe(value)}`);
  return toJson(what, value);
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
    Object.assign(this, answer);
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
  if (err !== null && typeof err === 'object') {
    const name = err.constructor && typeof err.constructor.name === 'string' ? err.constructor.name : '';
    return /^[A-Za-z_$][\w$]{0,63}$/.test(name) ? name : 'an object';
  }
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
    Promise.resolve()
      .then(() => f(...JSON.parse(given)))
      .then(
        (value) => {
          let json;
          try {
            json = toJson(`the value the app function ${name} returned`, value);
          } catch (err) {
            return answer(false, `the app function ${name} returned a value that is not JSON-like: ${err.message}`);
          }
          answer(true, json);
        },
        (err) => answer(false, `the app function ${name} threw ${thrown(err)}`)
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
    return new Space(MINE, await call(native.NativeSpace.load(text('dir', dir))));
  }

  /** [experimental] A space from files held in memory, `{ "ontology.yaml": "…", "types/order.yaml": "…" }`,
   * nothing read from or written to a folder (tests, notebooks). `rows` names a folder whose
   * `data/` rows checks may read. */
  static async fromFiles(files, opts) {
    const { rows } = options('fromFiles options', opts, ['rows']);
    if (!isPlainObject(files)) throw new TypeError(`files must be an object of paths and texts, such as { "ontology.yaml": "name: shop\\nformat: 5\\n" }, not ${describe(files)}`);
    for (const [p, t] of Object.entries(files)) text(`files[${JSON.stringify(p)}]`, t);
    return new Space(MINE, await call(native.NativeSpace.fromFiles(JSON.stringify(files), maybeText('rows', rows))));
  }

  /** May this action run with these inputs? The verdict `lorefile check` gives. `inputs` names each
   * input: a row's key ("ORD-1007"), a value, or a whole row as an object. `caller` is who asks
   * (`may_be_called_by`); `kinds` says which entity an input is ({ order: "WholesaleOrder" });
   * `metrics` gives a metric's value a rule reads. */
  async check(action, inputs, opts) {
    const { caller, kinds, metrics } = options('check options', opts, ['caller', 'kinds', 'metrics']);
    const asked = namedJson('inputs', inputs);
    if (kinds !== undefined && kinds !== null) {
      if (!isPlainObject(kinds)) throw new TypeError(`kinds must be an object of inputs and entities, such as { order: "WholesaleOrder" }, not ${describe(kinds)}`);
      for (const [input, entity] of Object.entries(kinds)) text(`kinds[${JSON.stringify(input)}]`, entity);
    }
    const answer = await call(
      this.#native.check(text('action', action), asked, namedJson('kinds', kinds), namedJson('metrics', metrics), maybeText('caller', caller))
    );
    return JSON.parse(answer);
  }

  /** The Markdown an agent loads into its context, as MCP `summary` answers: for one `area`, cut
   * to a `task`, at most about `maxWords`. */
  async summary(opts) {
    const { area, task, maxWords } = options('summary options', opts, ['area', 'task', 'maxWords']);
    if (maxWords !== undefined && maxWords !== null && !(Number.isInteger(maxWords) && maxWords >= 0 && maxWords <= 0xffffffff)) {
      throw new TypeError(`maxWords must be a whole number of words, not ${describe(maxWords)}`);
    }
    return call(this.#native.summary(maybeText('area', area), maybeText('task', task), maxWords === undefined ? null : maxWords));
  }

  /** Where an entity's rows live, as `lorefile where` and MCP `where_is` answer. */
  async whereIs(entity) {
    return JSON.parse(await call(this.#native.whereIs(text('entity', entity))));
  }

  /** Every E and W code, as `lorefile validate` gives them. `.ok` is true with no error. */
  async validate() {
    return new Report(JSON.parse(await call(this.#native.validate())));
  }

  /** What a change would write, compiled and checked with the space. Writes nothing. `ops` are the
   * ops MCP `propose_patch` takes: [{ op: "add_term", term: …, means: … }]. */
  async plan(ops) {
    return JSON.parse(await call(this.#native.plan(opsJson(ops))));
  }

  /** Queue the change for a person to accept (on the page, or with `accept`): writes one proposal
   * under `.lorefile/proposals/` and never the space's YAML files. `reason` is why, in the agent's
   * words; `agent` names your agent in the record (`agent via library (support-agent)`). */
  async propose(ops, opts) {
    const { reason, agent } = options('propose options', opts, ['reason', 'agent']);
    return JSON.parse(await call(this.#native.propose(opsJson(ops), text('reason', reason), maybeText('agent', agent))));
  }

  /** [experimental] The proposals waiting for a person, oldest first, as the page shows them. Each
   * is a Proposal that `accept` takes: it keeps what was shown, so an accept is refused when the
   * space changed since. */
  async proposals() {
    return (await call(this.#native.proposals())).map((handle) => new Proposal(MINE, handle));
  }

  /** [experimental] Accept a proposal for a named person, through the page's save gate: compiled
   * again on today's files, refused if the space would have an error or if the files it writes
   * changed since it was listed, written, committed when the space has its own history, recorded
   * with who accepted. This space keeps answering from the files it read: `refresh()` after. */
  async accept(proposal, decider) {
    if (!isProposal(proposal)) throw new TypeError('accept takes a Proposal from space.proposals(), which keeps what the person was shown');
    if (!isDecider(decider)) throw new TypeError('accept takes a Decider: Decider.person("Sam")');
    const [person, app] = Decider.said(decider);
    return JSON.parse(await call(this.#native.accept(Proposal.handle(proposal), person, app)));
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
    return call(this.#native.isStale());
  }

  /** This space as its files are now: read again (an unchanged space gives the same answers). */
  async refresh() {
    return new Space(MINE, await call(this.#native.refresh()));
  }

  /** [experimental] Ask one of MCP's tools that only read (`search`, `list`, `describe`,
   * `neighbors`, `instances`, …) with the arguments MCP takes, as an object: the answer an agent
   * gets, as an object (or a string for an answer in words). A tool that writes is refused: use
   * `propose`. */
  async tool(name, args) {
    return JSON.parse(await call(this.#native.tool(text('name', name), namedJson('args', args))));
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
