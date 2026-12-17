// The package as a whole: one version everywhere, the generated answers current, the native crate's
// lock compiling what the program compiles, the platform packages in step with the loader, and the
// hand-written types naming what the package has.
'use strict';

const assert = require('assert');
const childProcess = require('child_process');
const fs = require('fs');
const path = require('path');
const test = require('node:test');
const lorefile = require('..');
const { PLATFORMS } = require('../native');
const { PACKAGE, REPO } = require('./helpers');

const NODE_CRATE = path.join(REPO, 'bindings', 'node');
const read = (p) => fs.readFileSync(p, 'utf8');
const json = (p) => JSON.parse(read(p));

// The first `version = "…"` of a TOML file: its package's.
function tomlVersion(p) {
  return read(p).match(/^version = "([^"]+)"/m)[1];
}

// Every package of a Cargo.lock: name → its versions.
function locked(p) {
  const out = new Map();
  for (const [, name, version] of read(p).matchAll(/\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"/g)) {
    if (!out.has(name)) out.set(name, new Set());
    out.get(name).add(version);
  }
  return out;
}

test('one version everywhere', () => {
  const crate = tomlVersion(path.join(REPO, 'Cargo.toml'));
  assert.strictEqual(lorefile.VERSION, crate);
  assert.strictEqual(tomlVersion(path.join(NODE_CRATE, 'Cargo.toml')), crate, "bindings/node/Cargo.toml's version is the crate's");
  for (const lock of [path.join(REPO, 'Cargo.lock'), path.join(NODE_CRATE, 'Cargo.lock')]) {
    assert.deepStrictEqual([...locked(lock).get('lorefile')], [crate], `${lock}: run cargo update -p lorefile there`);
  }
  // the six package.json files (scripts/npm-stamp.py writes them; a release stamps its own)
  const out = childProcess.spawnSync('python3', [path.join(REPO, 'scripts', 'npm-stamp.py'), '--check', crate], { encoding: 'utf8' });
  assert.strictEqual(out.status, 0, out.stderr + out.stdout);
});

test('the native file compiles the versions the program does', () => {
  // bindings/node/Cargo.lock is its own: a fix to a dependency in the crate's lock (DuckDB, OpenSSL)
  // reaches the native file only if this one moves too (`cargo update -p <crate> --manifest-path
  // bindings/node/Cargo.toml`)
  const crate = locked(path.join(REPO, 'Cargo.lock'));
  const node = locked(path.join(NODE_CRATE, 'Cargo.lock'));
  const differ = [];
  for (const [name, versions] of node) {
    if (name === 'lorefile' || !crate.has(name)) continue;
    if (![...versions].every((v) => crate.get(name).has(v))) differ.push(`${name}: ${[...versions]} (the program's: ${[...crate.get(name)]})`);
  }
  assert.deepStrictEqual(differ, [], 'bindings/node/Cargo.lock compiles other versions than Cargo.lock');
});

test('the generated answers are current', () => {
  const out = childProcess.spawnSync('python3', [path.join(REPO, 'scripts', 'gen-answers.py'), '--check'], { encoding: 'utf8' });
  assert.strictEqual(out.status, 0, out.stderr + out.stdout);
});

test('the platform packages are the loader’s, each for its own computer', () => {
  const pkg = json(path.join(PACKAGE, 'package.json'));
  const names = Object.values(PLATFORMS).sort();
  assert.deepStrictEqual(Object.keys(pkg.optionalDependencies).sort(), names.map((n) => `@lorefile/${n}`));
  assert.deepStrictEqual(fs.readdirSync(path.join(PACKAGE, 'platforms')).sort(), names);
  for (const [key, name] of Object.entries(PLATFORMS)) {
    const [os, cpu] = key.split(' ');
    const p = json(path.join(PACKAGE, 'platforms', name, 'package.json'));
    assert.strictEqual(p.name, `@lorefile/${name}`);
    assert.deepStrictEqual([p.os, p.cpu], [[os], [cpu]], name);
    assert.strictEqual(p.main, `lorefile.${name}.node`);
    assert.deepStrictEqual(p.files, [p.main, 'LICENSE', 'NOTICE', 'THIRD-PARTY-LICENSES.txt']);
    assert.deepStrictEqual(p.libc, os === 'linux' ? ['glibc'] : undefined, name);
    assert.strictEqual(p.repository.directory, `npm/platforms/${name}`);
    assert.strictEqual(p.license, pkg.license);
  }
});

test('the package publishes every file it loads, and no native file', () => {
  const pkg = json(path.join(PACKAGE, 'package.json'));
  for (const f of ['index.js', 'index.d.ts', 'answers.d.ts', 'native.js', 'bin/lorefile.js']) assert.ok(pkg.files.includes(f), f);
  assert.ok(!pkg.files.some((f) => f.endsWith('.node') || f.includes('*')), 'a native file belongs in its platform package');
  assert.strictEqual(pkg.main, 'index.js');
  assert.strictEqual(pkg.types, 'index.d.ts');
  assert.deepStrictEqual(pkg.exports['.'], { types: './index.d.ts', default: './index.js' });
  assert.strictEqual(pkg.dependencies, undefined, 'the package has no dependency but its own native file');
  for (const name of fs.readdirSync(__dirname).filter((f) => f.endsWith('.js'))) {
    const src = read(path.join(__dirname, name));
    assert.ok(!/\brequire\(['"]\.\.\/(?!index|native|package)/.test(src), `${name} requires a file the package does not publish`);
  }
});

// The names a .d.ts declares at its top: `export declare const|class|function X`, `export type X`,
// `export interface X`.
function declared(text) {
  return new Set([...text.matchAll(/^export (?:declare )?(?:const|class|function|type|interface) ([A-Za-z_$][\w$]*)/gm)].map((m) => m[1]));
}

// The members a class body in a .d.ts declares: `name(`, `static name(`, `readonly name:`.
function members(text, cls) {
  const body = text.match(new RegExp(`export declare class ${cls} [^{]*\\{([\\s\\S]*?)\\n\\}`))[1];
  const out = new Set();
  for (const [, isStatic, name] of body.matchAll(/^ {2}(static )?(?:readonly )?([A-Za-z_$][\w$]*)\??[(:]/gm)) {
    if (name !== 'constructor') out.add(`${isStatic ? 'static ' : ''}${name}`);
  }
  return out;
}

function own(cls) {
  const out = new Set();
  for (const name of Object.getOwnPropertyNames(cls.prototype)) if (name !== 'constructor') out.add(name);
  for (const name of Object.getOwnPropertyNames(cls)) {
    if (!['length', 'name', 'prototype', 'said', 'handle'].includes(name)) out.add(`static ${name}`);
  }
  return out;
}

test('index.d.ts names everything the package has', () => {
  const text = read(path.join(PACKAGE, 'index.d.ts'));
  const names = declared(text);
  for (const name of Object.keys(lorefile)) assert.ok(names.has(name), `index.d.ts lacks ${name}`);
  // and nothing it hasn't: each class or const it declares is exported
  for (const [, name] of text.matchAll(/^export declare (?:const|class) ([A-Za-z_$][\w$]*)/gm)) assert.ok(name in lorefile, `index.d.ts declares ${name}, which index.js doesn't export`);
});

test("index.d.ts's classes have the methods the package's have", () => {
  const text = read(path.join(PACKAGE, 'index.d.ts'));
  for (const cls of ['Space', 'Decider']) {
    const said = members(text, cls);
    const has = own(lorefile[cls]);
    has.delete('toString');
    has.delete(Symbol.for('nodejs.util.inspect.custom').toString());
    assert.deepStrictEqual([...said].sort(), [...has].filter((n) => typeof n === 'string').sort(), cls);
  }
  // a Proposal shows a Waiting's fields: the generated interface lists the same ones
  const answers = read(path.join(PACKAGE, 'answers.d.ts'));
  const waiting = answers.match(/export interface Waiting \{([\s\S]*?)\n\}/)[1];
  assert.ok(text.includes('export interface Proposal extends Readonly<Waiting> {}'));
  assert.ok(waiting.includes('  id: string;') && waiting.includes('  acceptable: boolean;'));
});

test("the error kinds are the Rust error's cases", () => {
  const text = read(path.join(PACKAGE, 'index.d.ts'));
  const kinds = text.match(/export type ErrorKind = ([^;]+);/)[1].match(/'([a-z_]+)'/g).map((k) => k.slice(1, -1));
  const native = read(path.join(NODE_CRATE, 'src', 'lib.rs'));
  const made = [...native.matchAll(/=> \("([a-z_]+)", /g)].map((m) => m[1]);
  assert.deepStrictEqual(kinds.sort(), [...new Set(made)].sort());
  const api = read(path.join(REPO, 'stability', 'api.txt'));
  const cases = [...api.matchAll(/^enum Error::([A-Za-z]+) /gm)].map((m) => m[1].replace(/[A-Z]/g, (c, i) => (i ? '_' : '') + c.toLowerCase()));
  assert.deepStrictEqual(cases.sort(), kinds.filter((k) => k !== 'other').sort());
});
