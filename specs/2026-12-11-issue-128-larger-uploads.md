# Uploads bigger than 4 MB (#128)

Build spec and release notes, 2026-12-11, lane E of 0.4.11, stacked on the work for #116. The issue is the contract; this says what was built, and gives the sentences the release step copies into CHANGELOG, README, `docs/index.html` and STABILITY.md.

## What was built

One setting: `lorefile serve --max-upload-mb N`, `ServeOptions::max_upload_mb(N)`, 1 to 1024.

| | Without it (as before) | With `--max-upload-mb N` |
|---|---|---|
| A request body on the page | 4 MB | N MB |
| A request body on `/mcp` | 12 MB | 2 × N + 2 MB (JSON escaping can nearly double a bundle's text) |
| The text of one bundle (`propose_bundle`, from the page or `/mcp`) | 5 MB | N MB |
| OAuth's own addresses | 16 KB | 16 KB |

```
BEFORE                                   AFTER
Dana imports a 20 MB bundle              Dana's app starts the server with --max-upload-mb 50
-> 413 "the request body is larger       -> the 20 MB import is queued, and waits for a person
   than 12 MB"                           (a server that sets nothing still stops at 4 MB and 12 MB)
```

### Decisions

1. **One place.** `serve::Uploads` holds the setting and answers every limit: `page()`, `mcp()`, `bundle()`, and `body_cap(oauth, path)`, which gives the limit for a request and the words for its refusal. `read_body` asks `body_cap`; `/mcp`'s hub and the page's tool path pass `bundle()` to the tool. Another way of reading a body (an in-app server answering without a port) asks the same `body_cap`.
2. **Refused before it is read, by its declared length**, as before: `read_body` compares `Content-Length` with the limit first.
3. **1 to 1024 MB.** A body is held whole in memory while it is answered, so a server can't be told to take more than 1 GB. Another number stops the start in a sentence (the program) or is `Error::Refused` (the library), before any folder or bucket is opened in the library.
4. **The bundle's own check moved, not changed:** `bundle::check_size_within(files, max)` and `bundle::queue_within(…, max)`; `bundle::queue` keeps today's 5 MB, so `lorefile import` and the library's `Space` imports are unchanged.
5. **The words for a limit** come from `bundle::size_words`: `4 MB`, `12 MB`, `16 KB` as before, `1.5 MB` for a limit that is not whole.

## Where

- `src/serve.rs`: `Uploads`, `Ctx::uploads`, `Setup::uploads` (at `// lane E: mcp`), `read_body`, the page's tool path in `mutate`, `/mcp`'s hub.
- `src/mcp.rs`: `Server::with_max_bundle`, `Hub::max_bundle`, `propose_bundle`.
- `src/bundle.rs`: `check_size_within`, `queue_within`, `size_words`.
- `src/api.rs`: `ServeOptions::max_upload_mb`, one field, one Debug line, `setup_of`.
- `src/cli.rs`: `--max-upload-mb`.
- `tests/uploads.rs`: a 20 MB import refused without the setting (413 on `/mcp` and on the page, and by its declared length, with no body sent), and queued with `--max-upload-mb 50` over `/mcp` and from the page; past an 8 MB setting, the bundle and the page's body refused in words, a 6 MB bundle queued; 0 and 2000 refused by the program and the library; the library's server takes a 6 MB bundle with `max_upload_mb(8)`.

## Sentences for the release step

### CHANGELOG (under 0.4.11, a "New" section)

```markdown
### New: uploads bigger than 4 MB (experimental, #128)

- **Before:** Dana's app checks a 20 MB bundle itself and sends it to Lorefile. Lorefile answers "the request body is larger than 12 MB", and nothing is imported. **After:** the app starts the server with `lorefile serve --max-upload-mb 50` (or `ServeOptions::max_upload_mb(50)`), and the import is queued for a person to accept.
- The setting is the largest request body on the page and the largest bundle, in megabytes, 1 to 1024. `/mcp` takes twice that and 2 MB more, as JSON escaping can nearly double a bundle's text.
- A body over its limit is still refused by its declared length, before it is read.
- Without it, nothing changes: 4 MB on the page, 12 MB on `/mcp`, 5 MB of text in a bundle.
```

### README (where the server's limits and `propose_bundle` are described)

```markdown
**Larger uploads:** `--max-upload-mb N` (1 to 1024) makes the largest request body on the page and the largest bundle N MB, and `/mcp`'s largest body 2 × N + 2 MB. Without it they are 4 MB, 5 MB and 12 MB. A body over its limit is refused by its declared length, before it is read.
```

README synopsis (`lorefile serve …`), add: `[--max-upload-mb MB]`.

README library section: `ServeOptions::max_upload_mb(50)` is `--max-upload-mb 50`.

### docs/index.html

The same, as HTML, at the matching places.

### STABILITY.md (the experimental list)

```markdown
- `ServeOptions::max_upload_mb` and `lorefile serve --max-upload-mb` (#128): experimental.
```
