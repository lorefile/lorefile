// Finds and loads Lorefile's native file for this computer: the Rust library and the program,
// compiled into one `.node` file, published as one small package per kind of computer
// (@lorefile/darwin-arm64, …). npm installs only the one that fits, as an optional dependency of
// this package. Internal: use index.js (`require("lorefile")`) or the `lorefile` command.
'use strict';

const fs = require('fs');
const path = require('path');

// Node's platform and CPU names → the package (and file) built for them. Keep in step with
// package.json's optionalDependencies, npm/platforms/ and release.yml's napi matrix.
const PLATFORMS = {
  'darwin arm64': 'darwin-arm64',
  'darwin x64': 'darwin-x64',
  'linux x64': 'linux-x64-gnu',
  'linux arm64': 'linux-arm64-gnu',
  'win32 x64': 'win32-x64-msvc',
};

const VERSION = JSON.parse(fs.readFileSync(path.join(__dirname, 'package.json'), 'utf8')).version;

// glibc builds do not load on musl Linux (Alpine). Node's report says which libc it runs on; asked
// once, and without its list of network interfaces, which is the slow part (the app's own setting is
// put back after).
let musl = null;
function isMusl() {
  if (process.platform !== 'linux') return false;
  if (musl === null) {
    const report = process.report;
    const was = report && report.excludeNetwork;
    try {
      report.excludeNetwork = true;
      musl = !report.getReport().header.glibcVersionRuntime;
    } catch (_) {
      musl = false;
    } finally {
      try {
        if (report) report.excludeNetwork = was;
      } catch (_) {
        // an older Node without the setting
      }
    }
  }
  return musl;
}

// The platform package's name for this computer, or null when none is built for it.
function platform() {
  if (isMusl()) return null;
  return PLATFORMS[`${process.platform} ${process.arch}`] || null;
}

let loaded = null;

// An Error saying what is wrong, with `code` saying which of four things: LOREFILE_NO_BUILD (none is
// built for this computer), LOREFILE_NOT_INSTALLED (npm left the platform package out),
// LOREFILE_LOAD_FAILED (it is there but this computer can't load it) or LOREFILE_VERSION (it is
// another version's). bin/lorefile.js downloads the binary for the first two only.
function failure(code, message, cause) {
  const e = new Error(message);
  e.code = code;
  if (cause) e.cause = cause;
  return e;
}

// The native module, loaded once. Throws a `failure` saying what is wrong and what to do.
function load() {
  if (loaded) return loaded;
  const name = platform();
  if (!name) {
    const what = isMusl() ? 'musl Linux (Alpine)' : `${process.platform} on ${process.arch}`;
    throw failure(
      'LOREFILE_NO_BUILD',
      `Lorefile has no build for ${what}. Builds exist for macOS (arm64, x64), Linux with glibc 2.28 or newer (x64, arm64) and Windows (x64).`
    );
  }
  // a build beside this file first (a checkout, after `cargo build`), then the platform package
  const local = path.join(__dirname, `lorefile.${name}.node`);
  const pkg = `@lorefile/${name}`;
  let native;
  try {
    native = require(fs.existsSync(local) ? local : pkg);
  } catch (err) {
    if (err && err.code === 'MODULE_NOT_FOUND' && String(err.message).includes(pkg)) {
      throw failure(
        'LOREFILE_NOT_INSTALLED',
        `Lorefile's native package ${pkg} is not installed. npm installs it with lorefile, as an optional dependency: install again without --omit=optional (or --no-optional).`,
        err
      );
    }
    throw failure('LOREFILE_LOAD_FAILED', `Lorefile's native package ${pkg} is installed but this computer could not load it: ${err && err.message}`, err);
  }
  const about = JSON.parse(native.about());
  // a dry run's package is 0.4.26-dev.<commit> and its native file 0.4.26
  if (about.version !== VERSION && !VERSION.startsWith(`${about.version}-dev.`)) {
    throw failure(
      'LOREFILE_VERSION',
      `Lorefile's native package is ${about.version} but this package is ${VERSION}: install them together (npm install lorefile@${VERSION}).`
    );
  }
  loaded = { native, about };
  return loaded;
}

module.exports = { load, platform, PLATFORMS, VERSION };
