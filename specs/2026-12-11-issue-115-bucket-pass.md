# Keyless bucket sign-in: the app lends a short-lived pass (#115)

Build spec, 2026-12-11, against `release-0-4-11`. Lane C of 0.4.11. The issue is the contract; this says how.

## The shape

```rust
ServeOptions::new()
    .bucket("gs://restaurant/hr")
    .bucket_pass(|| my_keyless_google_pass())   // Ok((access_token, when_it_ends)) or Err(the app's sentence)
```

`bucket_pass` takes `Fn() -> Result<(String, SystemTime), String> + Send + Sync + 'static`. No new public type: a token and a time are all it needs, and an `Err` is the sentence a person sees.

```
BEFORE                                   AFTER
host: keyless pass from Google  ✓        host: keyless pass from Google  ✓
Lorefile: "give me a key file"  ✗        Lorefile: asks the host for a pass when it needs one  ✓
=> a service-account key in the host     => no key anywhere
```

## Decisions

1. **When it is called.** When Lorefile has no pass, or its pass ends within a minute; at no other time. A pass Google turns down (401) is dropped, so the next call has none and asks once more, as a key's pass is today.
2. **Where it is kept.** In memory, in the `Opening` it came with, and nowhere else: never written, logged, shown, put in an error, or saved to the bucket. It goes to Google Cloud Storage's address only, in the `Authorization` head of each call. A pass with characters a pass can't have (a line break, a space) is refused without being repeated.
3. **When it fails.** The app's `Err` is the reason, in the same place as "the bucket can't be reached": a save is refused with the app's sentence, people go on reading, and the page's Storage line says so. A pass that has already ended when it is lent is refused as "had ended". A panic in the app's function is an error too, never a dead request.
4. **With it, no key is looked for.** `GOOGLE_APPLICATION_CREDENTIALS` is not read (nor its place checked), and no Google server is asked for its own account. `STORAGE_EMULATOR_HOST` still points at a stand-in, and then the pass is sent to the stand-in, so tests check it.
5. **Without it, nothing changes.** The key file and a Google Cloud server's account sign in as in 0.4.10.
6. **`Opening` and `Home::open_with` (for lane D's Host).** `Opening::new(pass)` holds the pass, one `ureq::Agent` and the pass while it lasts. `Home::open_with(dir, address, &opening)` opens one space with it; every space opened with one `Opening` shares its connections and its lent pass, so 1,000 spaces call the app once per pass, not 1,000 times. `Home::open(dir, address)` is `open_with` with an `Opening` of its own, as before. Dropping a `Home` closes the lock file it holds (`.lorefile/bucket/lock`): nothing else stays open.

## STABILITY rule 11: what it means here

Rule 11 says Lorefile keeps lore and never acts, holds no credential, and writes nowhere directly. `ServeOptions::bucket` is its one exception: a server with a bucket signs in to that bucket. `bucket_pass` makes the exception smaller. **The host lends a short-lived pass; Lorefile keeps no credential.** It never sees a key, a refresh token or a workload identity file. It holds an access token that ends within the hour, in memory, for the one thing the host lent it for: reading and writing that bucket's files. When the pass ends, Lorefile has nothing until the host lends another.

Sentence for STABILITY.md, rule 11 (the release step copies it):

> A server started with `ServeOptions::bucket_pass` reads no key at all: the app lends it a short-lived Google access token when it needs one, and Lorefile keeps that token in memory only, sends it to Cloud Storage only, and never writes, logs or shows it.

## Tests

- `tests/support/bucket.rs`: `StandIn::passes(&[..])` lets in only those bearer tokens from then on; any other call gets 401 as Google answers an ended pass. With no list, it checks nothing (the tests of a key and of no key, as before).
- `tests/bucket_pass.rs` (the library, the stand-in, no key anywhere): a space saved with a pass; the pass is asked for once while it lasts; a pass that ends is replaced a minute before, with no failed save; one Google takes back early is replaced once; a failing app gives its sentence on a refused save while reading goes on; an ended pass is said to have ended; a new computer fills its folder with the pass; a first start whose pass fails is refused with the sentence. The key file `GOOGLE_APPLICATION_CREDENTIALS` names is no key, and nothing complains: it is never read, and Google's sign-in is never asked. No pass is in any file of the folder or the bucket, any answer, any request but in its `Authorization` head, or the options' `Debug`.
- `src/bucket/google.rs` unit tests: through one `Opening`, two spaces call the app once; a pass with a line break is refused without being repeated; a panic is an error.
- `src/bucket/tests.rs`: opening and dropping a `Home` 200 times leaves no file open, and the folder can be opened again at once.

## For the release notes (CHANGELOG, 0.4.11, Added)

- `ServeOptions::bucket_pass` (experimental, `bucket` feature): sign in to the bucket with a short-lived pass your app lends, and no key anywhere, for hosts that use keyless sign-in such as workload identity federation (serverless functions, other clouds, CI). Lorefile asks for a pass when it has none or its pass ends within a minute, keeps it in memory only, and never writes, logs or shows it. Without it, nothing changes. (#115)

## For the crate docs (lib.rs, the bucket paragraph)

> With `ServeOptions::bucket_pass`, your app lends the server a short-lived Google access token instead of a key: no key file is read and no Google server is asked for its account.
