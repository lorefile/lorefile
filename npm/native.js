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

// glibc builds do not load on musl Linux (Alpine). Node's report says which libc it runs on.
function isMusl() {
  if (process.platform !== 'linux') return false;
  try {
    return !process.report.getReport().header.glibcVersionRuntime;
  } catch (_) {
    return false;
  }
}

// The platform package's name for this computer, or null when none is built for it.
function platform() {
  if (isMusl()) return null;
  return PLATFORMS[`${process.platform} ${process.arch}`] || null;
}

let loaded = null;

// The native module, loaded once. Throws an Error saying what is missing and what to do.
function load() {
  if (loaded) return loaded;
  const name = platform();
  if (!name) {
    const what = isMusl() ? 'musl Linux (Alpine)' : `${process.platform} on ${process.arch}`;
    throw new Error(
      `Lorefile has no build for ${what}. Builds exist for macOS (arm64, x64), Linux with glibc (x64, arm64) and Windows (x64).`
    );
  }
  // a build beside this file first (a checkout, after `cargo build`), then the platform package
  const local = path.join(__dirname, `lorefile.${name}.node`);
  let native;
  if (fs.existsSync(local)) {
    native = require(local);
  } else {
    try {
      native = require(`@lorefile/${name}`);
    } catch (err) {
      const e = new Error(
        `Lorefile's native package @lorefile/${name} could not be loaded (${err.message}). ` +
          'npm installs it with lorefile, as an optional dependency: install again without --omit=optional (or --no-optional).'
      );
      e.cause = err;
      throw e;
    }
  }
  const about = JSON.parse(native.about());
  if (about.version !== VERSION.replace(/-.*$/, '')) {
    throw new Error(
      `Lorefile's native package is ${about.version} but this package is ${VERSION}: install them together (npm install lorefile@${VERSION}).`
    );
  }
  loaded = { native, about };
  return loaded;
}

module.exports = { load, platform, PLATFORMS, VERSION };
