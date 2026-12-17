# The Node package's tests

`node --test` files for the npm package `lorefile` (#64), run by CI's `node` job on the oldest Node the
package supports (18). From the repository's root:

```bash
cargo build --locked --manifest-path bindings/node/Cargo.toml --no-default-features
cp bindings/node/target/debug/liblorefile_node.dylib npm/lorefile.darwin-arm64.node   # .so on Linux, .dll on Windows; the name is npm/native.js's
npm install --no-save --ignore-scripts --prefix /tmp/lorefile-test-tools yaml@2.9.1 typescript@5.9.3
NODE_PATH=/tmp/lorefile-test-tools/node_modules node --test npm/test/*.test.js
/tmp/lorefile-test-tools/node_modules/.bin/tsc -p npm/test
```

`npm/native.js` loads a native file beside it before the platform package, so the copy is what the
tests use; `npm/.gitignore` keeps it out of git, and `package.json`'s `files` out of the package.
`--no-default-features` leaves DuckDB out, so it builds in a minute or two: a pinned verdict that
needs DuckDB answers unknown there, and `pins.test.js` allows exactly that.

- `pins.test.js`: every pinned verdict in `tests/fixtures/verdicts/` through Node, each whole answer
  equal to `lorefile check --json` from the program in the same package.
- `space.test.js`: the API, JavaScript app functions, Node ending when its work is done, `import`.
- `cli.test.js`: the program (`npx lorefile`): exit codes, MCP over stdio, Ctrl+C stopping `serve`.
- `package.test.js`: one version everywhere, the generated answers current, the platform packages,
  `index.d.ts` naming what the package has.
- `types.ts`: the README's calls, type-checked with `tsc --strict` against the package's types.

The two tools (`yaml` to read the pins, `typescript`) are the tests', never the package's: it has no
dependency but its own native file.
