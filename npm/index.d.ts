// The types of the Node package `lorefile` (#64): Space, Proposal, Decider and LorefileError,
// written by hand beside index.js (npm/test/package.test.js checks they name what it has). The
// answers' types are in answers.d.ts, generated from stability/api.txt.
//
// Every name here is experimental in 0.4.x; answer fields follow the Rust library's levels
// (STABILITY.md, rule 11).

import type { Accepted, Check, Diagnostic, Json, Plan, Queued, Report, Waiting, WhereIs } from './answers';

export * from './answers';

/** This package's version, the crate's: "0.4.26". */
export declare const VERSION: string;
/** The file format it reads and writes: 5. */
export declare const FORMAT: number;
/** The features its native file was built with, as the crate's feature names: ["cli", "duckdb", …]. */
export declare const FEATURES: readonly string[];

/** What `check` takes besides the action and its inputs. */
export interface CheckOptions {
  /** Who asks (`may_be_called_by`). */
  caller?: string | null;
  /** Which entity an input is: { order: "WholesaleOrder" }. */
  kinds?: Record<string, string> | null;
  /** A metric's value a rule reads: { refund_rate: 0.04 }. */
  metrics?: Record<string, Json> | null;
}

/** What `summary` takes. */
export interface SummaryOptions {
  /** One area only. */
  area?: string | null;
  /** Cut to this task: "refund an order". */
  task?: string | null;
  /** At most about this many words. */
  maxWords?: number | null;
}

/** What `propose` takes besides the ops. */
export interface ProposeOptions {
  /** Why, in the agent's words. */
  reason: string;
  /** Your agent's name in the record (`agent via library (support-agent)`). */
  agent?: string | null;
}

/** What `fromFiles` takes besides the files. */
export interface FromFilesOptions {
  /** A folder whose `data/` rows checks may read. */
  rows?: string | null;
}

/** One op of a change, as MCP `propose_patch` takes it: { op: "add_term", term: …, means: … }. */
export type Op = { op: string; [key: string]: Json | undefined };

/** A function a guardrail reads by name (`app("fraud_score", order.order_id)`): it gets the values
 * after the name and returns a JSON-like value, or a Promise of one. */
export type AppFunction = (...args: Json[]) => Json | Promise<Json>;

/** A space: one folder of YAML files (or files given in memory), read and compiled once. Every
 * method answers as the command line and MCP answer for the same space. A Space is never changed
 * by a call: `includePrivate()`, `function()` and `refresh()` give another one. */
export declare class Space {
  private constructor();
  /** Read and compile the space in `dir` (the folder holding ontology.yaml). */
  static load(dir: string): Promise<Space>;
  /** [experimental] A space from files held in memory, `{ "ontology.yaml": "…", "types/order.yaml": "…" }`. */
  static fromFiles(files: Record<string, string>, options?: FromFilesOptions): Promise<Space>;
  /** May this action run with these inputs? The verdict `lorefile check` gives. */
  check(action: string, inputs?: Record<string, Json | undefined> | null, options?: CheckOptions): Promise<Check>;
  /** The Markdown an agent loads into its context, as MCP `summary` answers. */
  summary(options?: SummaryOptions): Promise<string>;
  /** Where an entity's rows live, as `lorefile where` and MCP `where_is` answer. */
  whereIs(entity: string): Promise<WhereIs>;
  /** Every E and W code, as `lorefile validate` gives them. `.ok` is true with no error. */
  validate(): Promise<Report>;
  /** What a change would write. Writes nothing. */
  plan(ops: Op[] | Op): Promise<Plan>;
  /** Queue the change for a person to accept: one proposal under `.lorefile/proposals/`. */
  propose(ops: Op[] | Op, options: ProposeOptions): Promise<Queued>;
  /** [experimental] The proposals waiting for a person, oldest first. */
  proposals(): Promise<Proposal[]>;
  /** [experimental] Accept a proposal for a named person, through the page's save gate. */
  accept(proposal: Proposal, decider: Decider): Promise<Accepted>;
  /** The same space, with `f` as the function a guardrail reads by `name`. */
  function(name: string, f: AppFunction): Space;
  /** The same space, answering with its private definitions shown and tagged. */
  includePrivate(): Space;
  /** Whether this space answers with private definitions shown. */
  readonly includesPrivate: boolean;
  /** Whether a file this space was read from looks different on disk now. */
  isStale(): Promise<boolean>;
  /** This space as its files are now. */
  refresh(): Promise<Space>;
  /** [experimental] One of MCP's tools that only read, with the arguments MCP takes. */
  tool(name: string, args?: Record<string, Json | undefined> | null): Promise<Json>;
  /** The folder it was read from (for a space from files, a name Lorefile gives it). */
  readonly dir: string;
}

/** [experimental] A proposal waiting for a person, as `space.proposals()` lists it: a Waiting
 * answer's fields, and what the person was shown, which `space.accept` checks. */
export declare class Proposal {
  private constructor();
}
export interface Proposal extends Readonly<Waiting> {}

/** [experimental] Who decides on a proposal: a person or a team, by name, never an agent. */
export declare class Decider {
  private constructor();
  /** The person (or team) who decides: "Sam". */
  static person(name: string): Decider;
  /** Your app's name, shown in the record: `Sam via library (assistant)`. */
  app(name: string): Decider;
}

/** Which case of `lorefile::Error` a LorefileError is. "other" is a case a later version adds. */
export type ErrorKind = 'not_found' | 'io' | 'newer_format' | 'refused' | 'invalid' | 'conflict' | 'other';

/** Something Lorefile refused or could not do. `message` is the sentence the command line and MCP
 * say. */
export declare class LorefileError extends Error {
  /** not_found (no ontology.yaml there), io, newer_format (E019), refused (an unknown action, entity
   * or area; an op that doesn't plan; a private name asked without includePrivate()), invalid (the
   * change would leave errors: see `diagnostics`), conflict (the store moved). */
  readonly kind: ErrorKind;
  /** "E019" for a newer format, the first error's code for `invalid`, else null. */
  readonly code: string | null;
  /** What an `invalid` change would leave (empty otherwise). */
  readonly diagnostics: Diagnostic[];
  /** The folder asked for, for `not_found`. */
  readonly dir: string | null;
}
