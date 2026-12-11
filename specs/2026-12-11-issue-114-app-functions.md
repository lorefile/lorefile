# Rule functions an app gives: `app(…)` in guardrails (#114)

Build spec, 2026-12-11, against `release-0-4-11` at 173e1da (0.4.10), rebased onto lane D's seam (20358fd, PR #120). The issue is the contract; this says how, where the code leaves a choice, and holds the sentences the release step copies into STABILITY.md, the README, the CHANGELOG and the crate docs (lanes don't edit those files).

## The shape

```yaml
# constraints/refunds.yaml
constraints:
  - id: RF-010
    name: No refund on a risky order
    applies_to: Order
    rule: app("fraud_score", order.order_id) <= 80
    severity: block
    rationale: The fraud model says this order is likely fraud.
```

```rust
let space = lorefile::Space::load("shop")?
    .function("fraud_score", |args| Ok(json!(my_model.score(&args[0])?)));
// and ServeOptions::new().function("fraud_score", …) for a server
```

```
                                   RF-010
the app, with the function         Pass / Fail, as the function says
lorefile check (no function)       Unknown: "`fraud_score` is a function the app running Lorefile
                                   gives (app("fraud_score", …)), and this copy of Lorefile was
                                   given none by that name, so this can't be checked here"
lorefile validate                  W170 once: "rule RF-010 calls app("fraud_score", …), …"
```

## Decisions

1. **Spelling.** `app("name", value, …)`: the name in quotes first, then any values. The function gets the values as JSON (text, numbers, true/false, null, lists, maps; a timestamp as RFC 3339 text, a duration as its seconds) and gives back one JSON value, which the rule reads as it reads a field (a number, text, a list, a map).
2. **A normal part of format 5, not a preview.** The maintainer decided this on 11 Dec, overriding STABILITY.md rule 1 for this one function. `app` is in `KNOWN_FUNCTIONS` (so no W104), in `OWN_FUNCTIONS` (its errors are its own sentence, without CEL's "Error executing function"), and in `FORMAT_5_FUNCTIONS` (a rule that calls it never marks a space format 4). `stability/format-5.txt` gains one line, generated from the code:
   `rule fn app                                  a function the app running Lorefile gives, by name (format 5, from 0.4.11)`
3. **Where the functions live.** A per-request table in a `thread_local` in `rules.rs` (`APP`, like `METRICS`), set by `rules::with_app_functions(fns, f)`, which puts back what was there when `f` returns or panics. The library sets it in `Space::scoped` (every call of a `Space`); a server sets it in lane D's per-request `within()`: `ServeOptions::function` → `api::setup_of` → `Setup.functions` → `Ctx.functions` → `within()`. The program's `Setup::new` gives none. Outside a scope there are no functions, so the program (`lorefile check`, `lorefile mcp`, `lorefile serve`) always answers unknown for `app(…)`.
4. **Unknown, never a pass.** Each of these makes the guardrail unknown with a sentence that names the function, and the check's summary carries it ("RF-010 could not be evaluated (…)"):
   - no function by that name here;
   - the function says `Err(sentence)`: the app's sentence;
   - it panics: caught on its own thread, with the panic's message;
   - it takes longer than 2 s (`rules::APP_FUNCTION_LIMIT`): the call is left to finish on its thread and its answer is not read;
   - the first value is not a name in quotes.
   CEL's `||` and `&&` absorb an error when the other side decides (`error || true` is true). So `eval_expr` records the first failed `app` call and answers with it, whatever CEL returned: `app("fraud_score", …) <= 80 || order.order_id == "O-2"` is unknown when the function fails, never a pass.
5. **Each call runs on a thread of its own** (`std::thread`, a channel and `recv_timeout`): that is what contains a panic and gives up a slow call. A function that reads its own thread-locals won't see the caller's; the docs say it runs on its own thread.
6. **W170**, a warning: a rule calls `app("name", …)` and this copy of Lorefile was given no function by that name, or calls `app()` without a name in quotes first. Once per name and rule. `validate` reads the names in scope when it runs (`rules::app_function_names`); a `Space` was validated when it was read, before `function()`, so `Space::validate` leaves out each W170 a given function answers (`validate::without_known_app_functions`).
7. **Rule 11.** The function is the app's own code, in the app's process. Lorefile gives it the values the rule passes and reads back one value; it hands it no file, no credential and no way to write, and runs no action for it. Out of scope, as the issue says: a rule calling an outside service by address, and functions that change data.
8. **Same space, same verdict (rule 2).** A space with no `app(…)` evaluates exactly as before: the only change on that path is one more registered function and a thread-local read that finds nothing.
9. **Older copies.** 0.4.0 to 0.4.10 don't know `app`: they warn W104 ("calls `app()`, which the rule language doesn't have") and answer unknown for that rule. Never a pass there either.

## The format guard (needs a second reviewer at release review)

`scripts/format-guard.sh` compares `stability/format-5.txt` with its first frozen copy (`f02fedc`, 0.4.0) and with the last release's (`v0.4.10`), and fails on any difference. This lane adds one variable and one helper:

- `ALLOWED_5='rule fn app … (format 5, from 0.4.11)'`, the exact line, with a comment citing #114 and the maintainer's decision;
- `adds_only_app <commit> <file>`: true only when the file is `stability/format-5.txt`, it holds `ALLOWED_5` exactly once as a whole line, and the file without that line is byte for byte the commit's copy (compared with `git hash-object`).
- Each of the two comparisons gains one `elif` before its `fail`: a list that differs only by that line passes, and says so ("plus the one line #114 allows"). Everything else fails as before: another line beside it, the line twice, the line changed by one character or with a trailing space, a line removed or changed elsewhere, the line in `format-4.txt`.
- After 0.4.11 ships, `v0.4.11` has the line, so the release comparison is exact again, and taking the line out fails against `v0.4.11`.

`FROZEN` is untouched, and `tests/format_guard.rs`'s pin on it still holds. `tests/format_guard.rs` itself never compares `format-5.txt` (it tests the script on scratch repositories with `format-4.txt`), so it needs no allowance; its N5 test now expects exactly one W170 from the everything fixture, which calls `app("invoice_risk", …)` (SU-003). `tests/app_functions.rs` pins `ALLOWED_5` to the generated line, checks `format-5.txt` is `f02fedc`'s copy plus that line (when the history is in the clone), and runs the script on scratch repositories for each case above. `RELEASING.md` says the exception in its two guard sentences.

## Tests

`tests/app_functions.rs` (library, a server with `serve`, the program with `cli`):
- a guardrail reading an app function passes and blocks as it says; one call per check; a clone and `include_private()` keep the function; a list and a map come back as the rule reads them;
- without the function: unknown, the result's error and the summary name it, W170 once (the rule calls it twice), no W104, a warning not an error; another name given doesn't count; a name not in quotes is unknown with W170;
- a function that says `Err`, panics, or sleeps 4 s gives unknown with its sentence; the slow one returns in under 3.5 s; a panic leaves the next check working; `app(…) <= 80 || other` with a failing function is unknown, never a pass;
- `lorefile check` answers unknown and `lorefile validate` warns W170;
- a `Server` given the function passes and blocks on `/mcp` and the page's `/api/check`; without it, or with a failing one, both answer unknown and name it; the library's own check afterwards has none (the table is the request's, not the thread's);
- the guard cases above.

## For the release step: sentences to copy

### STABILITY.md, rule 1 (after "…or under `extra:` (rule 5).")

> One exception, decided by the maintainer for 0.4.11 (#114): the rule function `app("name", …)`, which calls a function the app running Lorefile gives, is a normal part of format 5 from 0.4.11, not a preview. It is the one rule function a 0.4.x release adds, and `stability/format-5.txt` gains its one line; the format guard allows exactly that line. A space that uses it still reads in 0.4.0 to 0.4.10, which answer unknown for that rule (W104), never pass. Why: an app that runs Lorefile inside it has logic a guardrail should read (a fraud score, a credit check), and a preview may be withdrawn in any 0.4.x release, which an app can't build on.

### STABILITY.md, rule 11 (a sentence in its list of what the library does)

> `Space::function` and `ServeOptions::function` (0.4.11, #114) give a guardrail a function of the app's own, called by `app("name", …)`: Lorefile passes it the values the rule gives and reads back one value. It runs in the app's process, on a thread of its own; Lorefile hands it no file, no credential and no way to write, and runs no action for it.

### README, "A rule" (after the paragraph on `filled()` and `round()`)

> **A function your app gives** (format 5, from 0.4.11). An app that runs Lorefile inside it can give a guardrail its own logic, by name: `app("fraud_score", order.order_id) <= 80`. The app gives the function with `Space::function` (the library) or `ServeOptions::function` (a server it starts); it gets the values after the name and gives back one value. Where the function isn't given, as in `lorefile check`, the guardrail is unknown and the answer names the function, and `validate` warns once (W170). A function that fails, panics or takes longer than 2 seconds makes it unknown with its own sentence. It never makes a guardrail pass. Lorefile runs no action for it and gives it no file or credential: it is the app's own code.

### README, the format table (format 5's row)

Add after "`filled()` and `round()` in a rule ([A rule](#a-rule));": "`app(…)` in a rule (0.4.11, [A rule](#a-rule));"

### README, the code table

> `| W170 | A rule calls `app("name", …)`, and this copy of Lorefile was given no function by that name (the program never is), or calls `app()` without the name in quotes first: a check answers unknown for it here ([A rule](#a-rule)) |`

(Already in the README in this PR, the one README line a lane adds: `surface.rs`'s `every_code_is_known_to_review_and_the_readme` needs it.)

### CHANGELOG

> ### New: a guardrail can read a function your app gives (#114)
>
> An app that runs Lorefile inside it may have its own logic a guardrail should read: a fraud score, a credit check, a forecast.
>
> - **Before:** a refund guardrail couldn't say "no when the fraud score is over 80": the score comes from the app's own model. **After:** the rule says `app("fraud_score", order.order_id) <= 80`, and the app gives `fraud_score` with `Space::function` or `ServeOptions::function`. The check passes or blocks as the function says.
> - **Anywhere the function isn't given** (`lorefile check`, another server), the guardrail is unknown, the answer names the function, and `validate` warns once (W170). It is never a pass.
> - **A function that fails, panics or takes longer than 2 seconds** makes the guardrail unknown with its own sentence.
> - Lorefile runs no action for it and gives it no file or credential: the function is the app's own code, in the app's process.
> - `app` is a normal part of format 5, not a preview: the maintainer decided it is the one rule function a 0.4.x release adds (STABILITY.md, rule 1). `stability/format-5.txt` gains that one line. A space that doesn't call `app(…)` gives the same verdicts as before. Lorefile 0.4.10 and older answer unknown for a rule that calls it.

Under "Checks whose answer changes": none (a space that calls `app(…)` was unknown before, W104, and stays unknown without the function).

### Crate docs (`src/lib.rs`), after the paragraph on `Space::check`

> A guardrail can read a function of your app's own: [`Space::function`] gives it by name, and a rule calls it as `app("fraud_score", order.order_id)`. Without it, or when it fails, the guardrail is unknown, never a pass.

## Open questions

- The 2-second limit is fixed (`APP_FUNCTION_LIMIT`). The issue says "a set time (default 2 s)": a setter (`Space::function_limit`) is not built; say if one is wanted.
- `Space::function` is not marked \[experimental\]; `ServeOptions` is, as a whole.
- The summary for an unknown ends with "Fetch the missing rows or fields with your own connector and pass them inline.", which doesn't fit an app function. Left as it is.
- A server loads (and validates) a space on first use, inside a request, so `within()` covers it and W170 doesn't name the server's own functions. A load outside a request (none today) would. Lane E's MCP work and lane D's Host must keep calling through `within()`.
- `McpSession` (the library's MCP without a server) has no `function` of its own; not asked for in #114.
