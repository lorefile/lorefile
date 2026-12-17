# Lorefile

A team's business knowledge, written down in plain YAML files that AI agents read: what counts as a sale, where the orders live, which number the business runs on, what an agent may never do. One `lorefile` binary serves it three ways: an MCP server for agents, a CLI, and a web page for the people who review it.

This package is the program and, from 0.4.26, the library: `npm install lorefile` gives a Node agent the same Rust code the program runs, called in its own process ([below](#use-it-from-node)). This page is about installing it. The guide to using Lorefile is the project README on GitHub: <https://github.com/lorefile/lorefile#readme>.

## Install

Pick one. Each gives you the same `lorefile` command.

| Way | Command | Needs |
|---|---|---|
| npx | `npx lorefile serve` | Node.js 18 or newer, on macOS (Apple silicon or Intel, 11 or newer), Linux (x86_64 or arm64, glibc 2.28 or newer) or Windows (x86_64) |
| Docker | `docker run -p 7070:7070 -v lorefile-spaces:/spaces ghcr.io/lorefile/lorefile` | Docker |
| cargo | `cargo install lorefile --locked` | Rust 1.87 or newer |
| Install script | `curl -fsSL https://raw.githubusercontent.com/lorefile/lorefile/main/scripts/install.sh \| sh` | macOS or Linux |

### npx

```bash
npx lorefile serve --dir spaces
```

The program comes with the package (0.4.26). npm installs, beside it, the one small package built for your computer (`@lorefile/darwin-arm64`, `@lorefile/darwin-x64`, `@lorefile/linux-x64-gnu`, `@lorefile/linux-arm64-gnu` or `@lorefile/win32-x64-msvc`), whose native file holds the program and the library, and `npx lorefile` runs the program from it. Nothing is downloaded on first use, and nothing runs when the package is installed.

If npm left that package out (`--omit=optional`, `--no-optional`), the command does what it did before 0.4.26: the first run downloads the Lorefile binary built for your computer from the project's GitHub Releases (the release with the same version as this package), checks its SHA-256 checksum against the one published with the package, and keeps it in `~/.cache/lorefile/<version>/` (under `$XDG_CACHE_HOME` if you set it; `%LOCALAPPDATA%\lorefile\` on Windows). Later runs start straight away.

`npm install --global lorefile` gives you a plain `lorefile` command instead.

To run the MCP server for Claude Code over stdio:

```bash
claude mcp add lorefile -- npx -y lorefile mcp --dir /path/to/spaces
```

Other MCP clients (Claude Desktop, Cursor) take the same command in their config:

```json
{ "mcpServers": { "lorefile": { "command": "npx", "args": ["-y", "lorefile", "mcp", "--dir", "/path/to/spaces"] } } }
```

The launcher prints only to stderr, so stdout stays clean for the MCP messages.

### Docker

```bash
docker run -d -p 7070:7070 -v lorefile-spaces:/spaces -e LOREFILE_TOKEN=choose-a-long-secret ghcr.io/lorefile/lorefile
```

Then open <http://127.0.0.1:7070>. Images are published for `linux/amd64` and `linux/arm64`, tagged with each version and `latest` (and `edge` for test builds). The container runs as a non-root user (uid 10001) and keeps your spaces on the `/spaces` volume. It starts read-only; to let the page and agents write, pass the command yourself:

```bash
docker run -d -p 7070:7070 -v lorefile-spaces:/spaces -e LOREFILE_TOKEN=choose-a-long-secret \
  ghcr.io/lorefile/lorefile serve --dir /spaces --host 0.0.0.0 --allow-edit
```

### cargo install

```bash
cargo install lorefile --locked
```

This compiles DuckDB and libgit2 (and, on macOS and Linux, OpenSSL) from source, which takes 5 to 10 minutes and needs `perl` and `make` there.

### Install script (macOS and Linux, no Node needed)

```bash
curl -fsSL https://raw.githubusercontent.com/lorefile/lorefile/main/scripts/install.sh | sh
```

It downloads the latest release for your computer, checks the checksum, puts `lorefile` in `~/.local/bin` (or `/usr/local/bin` when run as root, e.g. with `sudo sh`), and prints what it did. Optional settings go before `sh`:

| Setting | What it does |
|---|---|
| `LOREFILE_VERSION=0.2.0` | that version instead of the latest |
| `LOREFILE_INSTALL_DIR=/opt/bin` | install there (asks `sudo` if the folder needs it) |

For example: `curl -fsSL …/install.sh | LOREFILE_INSTALL_DIR=/opt/bin sh`.

### Binaries

Every release on <https://github.com/lorefile/lorefile/releases> has an archive per platform, each with a `.sha256` file next to it, and one `checksums.txt`:

| Platform | Archive |
|---|---|
| macOS, Apple silicon | `lorefile-<version>-aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `lorefile-<version>-x86_64-apple-darwin.tar.gz` |
| Linux x86_64 (glibc 2.35 or newer) | `lorefile-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux arm64 (glibc 2.35 or newer) | `lorefile-<version>-aarch64-unknown-linux-gnu.tar.gz` |
| Windows x86_64 | `lorefile-<version>-x86_64-pc-windows-msvc.zip` |

macOS builds need macOS 11 or newer. On Alpine and other musl Linux, use Docker or `cargo install`.

There is one build per platform, about 70 MB once unpacked. It includes DuckDB, so the `query` tool and the Data & SQL page can run SQL over local CSV, Parquet and DuckDB files, and its own git, so history needs nothing else on the computer.

## Use it from Node

\[experimental, 0.4.26\] The same install is the library. It asks a space what an agent would ask over MCP, as a call in your own process: the Rust code `lorefile check` runs, compiled into the native file, not written again in JavaScript, so a check answers in Node as the command line does for the same inputs.

```js
import { Space, Decider } from "lorefile";   // an ES module; in CommonJS, require("lorefile") in an async function

const space = await Space.load("shop/");                   // the folder holding ontology.yaml
// the card's row, as your app fetched it from the payments warehouse: Lorefile never reads it
const card = { payment_method_id: "PM-88213", customer_id: "CUS-0107", status: "active" };
const c = await space.check("refund_order",
  { order: "ORD-1007", rma: "RET-501", payment_method: card, customer: "CUS-0103" },
  { caller: "support-agent" });
c.verdict                                    // "fail"
c.results.filter((r) => !r.passed).map((r) => r.id)   // ["RT-005"]: CUS-0103 did not place ORD-1007
c.requires_approval_from                     // "": nobody has to say yes first
```

Every call that reads or writes a space returns a Promise and runs off Node's JavaScript thread: `Space.load`, `Space.fromFiles`, `check`, `summary`, `whereIs`, `validate`, `plan`, `propose`, `proposals`, `accept` (with `Decider.person("Sam")`), `isStale`, `refresh` and `tool` (MCP's other read tools). `function("fraud_score", f)` gives a guardrail's `app("fraud_score", …)` your JavaScript function, plain or async. Answers are plain objects with the Rust answer's field names (a check's are MCP's: `requires_approval_from`, not `requiresApprovalFrom`), so `JSON.stringify(answer)` is the answer's JSON; their TypeScript types come with the package. Values go in as JavaScript's own; what JSON can't say (NaN, BigInt, a `Date`, …) is refused, and a whole number is an integer, so a rule that divides one can answer otherwise than the command line (the project README says when). A refusal is a `LorefileError` with `kind`, `code` and `diagnostics`. The project README has the whole list: <https://github.com/lorefile/lorefile#use-lorefile-from-node>.

## First run: the login token

`lorefile serve` asks for a token before it shows the page or answers the API, the way Jupyter does. On the first run it makes one, saves it in `<dir>/.lorefile/auth.toml`, and prints a login URL with the token in it:

```
Open  http://127.0.0.1:7070/?token=k3f9…
MCP   http://127.0.0.1:7070/mcp    Authorization: Bearer k3f9…
```

Open that URL once and the browser remembers you. To choose the token yourself, set `LOREFILE_TOKEN` (or pass `--token`); that is how Docker and servers get theirs. The same token lets agents use MCP over HTTP, which is what you need when Lorefile runs in a container:

```bash
claude mcp add --transport http lorefile http://127.0.0.1:7070/mcp --header "Authorization: Bearer <token>"
```

## Launcher settings

| Variable | What it does |
|---|---|
| `LOREFILE_BINARY` | run this binary (say, your own build) instead of the program in the package |
| `XDG_CACHE_HOME` | where a downloaded binary is kept, when npm left the platform package out: `<it>/lorefile/<version>/` |
| `LOREFILE_DOWNLOAD_URL` | a folder URL holding the release archives, for a mirror |
| `LOREFILE_REPO` | download from another GitHub repository (a fork) |
| `LOREFILE_CONNECT_TIMEOUT` | seconds to wait for a connection to open before trying once more and giving up (default 60) |

The last four matter only when npm left the platform package out, so the command downloads the binary. Behind a proxy that Node cannot get through, download the archive for your computer from the releases page and set `LOREFILE_BINARY` to the `lorefile` binary inside it.

## Licence

Apache-2.0. Each release archive, and each `@lorefile/<platform>` package, carries the licences of the software compiled into it, DuckDB's included. Built by the team at [Stella](https://stellaheystella.com).
