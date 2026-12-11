# The page trusts the app's sign-in (#113)

Build notes, 2026-12-11, lane A of 0.4.11, against `release-0-4-11` (0.4.10, 173e1da). The issue is the contract; this says how, and holds the sentences the release step copies into the CHANGELOG, the README, STABILITY.md and the crate docs.

## How it works

- **Asked once.** `ServeOptions::identify`'s hook is now asked about every page request too: everything but `/mcp` (which `caller` asks about, as before), `/healthz`, OAuth's own addresses and `/.well-known/…`. `settle_name` calls `ask_host` first; the answer is kept on the request (`Asked::host`, a `HostSaid`), and every later look (`Me::of`, `answer_again`, `settle_again`, `signed_out_since`, a bucket's retries) reads it there. The hook sees what it sees of `/mcp` (`host_ask`): method, full path (`/s/<id>/…` included), up to three headers, never the body, Lorefile's tokens or its cookie.
- **Who.** A `HostCaller` becomes `Me::Host(HostMe)`: a `team::Person` with id `host:<draft id of the name>` and name `Verified::name`, plus the level and the spaces the app gave. `Me::person()` answers for it, so every place that fixes a signed-in person's name (`settle_name`, `settle_by`, the draft laid over main, `own_draft`, `own_suggestion`, Needs you) does so for it: `X-Lorefile-Me` and a typed `by` change nothing. History says "Maya via page".
- **Before Lorefile's sign-in.** The hook's answer wins over the page's cookie. `None` goes on to the cookie and the login token, as in 0.4.10. A hook that answers with tools Lorefile can't take refuses the request with its words (403), as on `/mcp`.
- **Levels** (`host_refusal`, one gate in `answer` after the name checks). Anything that reads (GET, and `reads_by_post`) is open to all. `read`: every other request refused, 403, `app_sign_in: true`, with a sentence. `propose`: only edits from the page that go on their draft, Ask for review, Update my draft, Discard, and a status-only sync; Publish, every decision, grades, Undo, moves to `private/`, `/api/tool`'s propose tools and the rest refused with a sentence. Their edits wait on a draft even without `--require-review` (`edits_wait`), a space with no history refuses them (no draft to wait on), and a draft edit that would touch `private/` is refused (`cfg.reviewed`, read by `draft_write`). `direct`: what one of the people of Settings › Team does.
- **Always, for an app's person:** no Lorefile token is made for them (Connect my AI is refused: the token would outlive the app's word); owner-only things stay the owner's (Team, the agent token, the share address); `HostCaller::spaces` holds on the page (the list shows only theirs, another space is a 404, no space is made); Lorefile's Sign out ends only its own cookie and never signs the owner out.
- **Review.** Nobody accepts their own draft (`own_draft`, by branch and name). A draft asked by an app's person (`host:` id) may be accepted by anybody else, the owner included. Under a required review, what an AI app the hook named "Maya" suggested counts as Maya's.
- **`/api/auth`** adds `app_sign_in: true`, `level`, `team: true`, and `review_required` (also true for `propose`, so the page shows Ask for review instead of Publish). The page hides "Your name", Connect my AI and Sign out for them, says "through the app you signed in with", and shows a `read` person the page read-only.
- **CSRF unchanged.** Writes still need `X-Lorefile`, an `Origin` that matches `Host`, and no `Authorization: Bearer` at all, so an AI app with the app's `/mcp` token can't accept on the page.
- **For lane D.** The page now asks `B + '/api/auth'`, `B + '/api/spaces'` and `B + '/api/logout'` (B is `/s/<id>` on a space's page); the old paths still answer, as they did. Settings › Team, Connections, tokens and the agent token's reveal still use the paths without a prefix (not asked for in 0.4.11).

## Tests

`tests/page_identify.rs`: Maya opens the page with only the app's cookie, no "Your name", and her published edit says "Maya via page" in git; Sam can't be Maya through the header, the body, both, the owner's own cookie, forged headers with no session (401), a bearer beside the session (403) or another Origin (403), and the hook never sees Lorefile's cookie; a `read` person reads, and 14 kinds of write are refused with a sentence and nothing changes; under a required review Maya's change waits for Sam's Accept and Maya can't accept it, and the owner may; a `propose` person drafts and asks, publishes and accepts nothing, and can't save in a space with no history; `None` goes on to Lorefile's sign-in, the hook is asked once per request (a write's too), Maya's Sign out leaves the owner signed in, and without a hook nothing changes; `HostCaller::spaces` holds on the page; `/api/auth`, `/api/spaces`, `/api/logout` answer with and without `/s/<id>`.

One line of `tests/serve_inprocess.rs` had to change: its last assertion said a host caller never opens the page (`GET /api/activity` with the host's header answered 401). That is the rule #113 changes; it now asserts the page opens as that caller.

## Sentences for the release

**CHANGELOG (0.4.11, Added):**
- The page trusts the app's sign-in (#113, experimental): `ServeOptions::identify` is asked about page requests too. A person the app names is that person on the page, with no "Your name" box: their name on every change and in History, their own draft and Needs you, whatever the browser sends. The level the app gives decides what they may do: read, propose (edits wait on their draft for somebody else's Accept) or direct (as one of the people of Settings › Team). Nobody accepts their own draft when a review is required. `None` goes on to Lorefile's own sign-in; without a hook nothing changes.

**CHANGELOG (0.4.11, Changed):**
- `ServeOptions::identify` now covers the web page too, not only `/mcp`. This changes what it does for anyone who has used it since 0.4.5: an app whose check answers `Some` for every request now lets every visitor into the page as that caller. Tell the page and `/mcp` apart with `HostRequest::path()`.
- The page asks for `/api/auth`, `/api/spaces` and `/api/logout` under its space's `/s/<id>/` prefix, as for everything else; the paths without it still answer.

**README (the library's server section):**
- Your app's sign-in (`ServeOptions::identify`) covers the page too: return the person your app signed in, by its own session cookie, and the page opens as them, with the level you give. Page writes still need the page's own header and a matching Origin, and never take a bearer token.

**STABILITY.md (experimental list):**
- `ServeOptions::identify` on the page (#113): `HostRequest::path()` and `method()` now also show page requests.

**Crate docs (`lib.rs`, the server section), one line:**
- `ServeOptions::identify` signs people in to the page and agents in to `/mcp` with your app's own sign-in.

## Open questions

1. **Decided with Vinay (2026-12-11):** the same hook covers the page, as the issue says, with no opt-in: Lorefile has no users outside his own app. The CHANGELOG's Changed line still warns that a hook answering `Some` for every request now signs in the page's visitors too.
2. **Private definitions.** The page shows private definitions to every person it signs in (as to the people of Settings › Team today); `HostCaller::private` is about `/mcp` only, and the docs say so.
3. Names other spaces know (the People list's suggestions, "Acts as") may still come from spaces outside a person's `HostCaller::spaces`; only spaces themselves are held back.
