# Menu links an app can add to the page (#112)

Build notes, 2026-12-11, lane A of 0.4.11, against `release-0-4-11` (0.4.10, 173e1da). The issue is the contract; this says how, and holds the sentences the release step copies into the CHANGELOG, the README, STABILITY.md and the crate docs.

## How it works

- `ServeOptions::menu(group, links)` keeps (group, label, address) as given. Called again with another group, another group; with the same group, more links in it.
- `lorefile serve --menu LINK` (repeatable): `Help=https://wiki.example.com/lorefile`, or with a group, `"Your account: Billing=/account/billing"`. The label ends at the first `=`, the group at the first `:`. A link with no group goes in a group called Links.
- `serve::menu_link` checks one link: label and group 1 to 40 characters with no control character; the address a path on the same site (`/…`, not `//…` or `/\…`) or `https://` with a host, printable ASCII only, with no space, quote, `<`, `>`, backslash or backtick. Anything else is refused with a sentence that names the label and says what is taken. `Server::start` refuses with `Error::Refused`; the program refuses at the flag. More than 20 links in all is refused too.
- `serve::menu_page` builds the page once, at start: one `<script type="application/json" id="lf-menu">` block put before `</head>`. `<`, `>`, `&`, U+2028 and U+2029 in the JSON are written as `\u…`, so nothing in a label or an address can end the block. Without links there is no block and the page is `INDEX_HTML` as it is, byte for byte.
- The page reads the block once (`MENU`), and `renderNav` draws one `<h4>` per group after Use, each link an `<a class="step">` with the globe icon, so it shows folded too and in the phone drawer. Every part goes through `esc()`, and the page uses an address only if it is a path here or `https://` (`menuHref`), whatever the block holds.
- The links change nothing in a space, a check or `/mcp`.

## Tests

`tests/menu_links.rs`: the page is byte for byte the file without a menu; the block, its place and the order of groups and links; a label with `<script>` in it stays text (in the block, and drawn by the page's own `menuHtml` in node); every unsafe address and bad label refused at start with a sentence; the program's flag refuses the same.

## Sentences for the release

**CHANGELOG (0.4.11, Added):**
- Menu links an app can add to the page (#112, experimental): `ServeOptions::menu("Your account", [("Billing", "/account/billing")])`, or `lorefile serve --menu "Help=https://wiki.example.com/lorefile"`, draws one more group in the side menu, after Use, on every screen. An address is a path on the same site or an `https://` address; anything else is refused when the server starts, with a sentence that says why. Labels are shown as text. Without it, the page is exactly as before.

**README (the `lorefile serve` flags, or the library's server section):**
- `--menu LINK` adds a link to the page's side menu, after Use: `LABEL=ADDRESS` or `GROUP: LABEL=ADDRESS`. The address is a path on this site (`/account`) or an `https://` address. Repeat it for more links, 20 at most.

**STABILITY.md (experimental list):**
- `ServeOptions::menu` and `lorefile serve --menu` (#112).

**Crate docs (`lib.rs`, the server section), one line:**
- `ServeOptions::menu` adds your app's own pages (workspaces, billing) to the page's side menu.

## Open questions

- None for the code. A phone check by eye (the drawer) was done in a browser for the report; there is no automated test of the drawn menu at two widths, since the same `renderNav` HTML is used at every width.
