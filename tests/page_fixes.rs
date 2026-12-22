//! Five page bugs of 0.4.33, fixed in 0.4.34: an action named in CamelCase reads as words in a guardrail's lines, a
//! stamp stays in its column and names the person, a long guardrail name wraps in its list with its "!", and the
//! Sources, Entities and Words badges are each explained at the top of the page they open, with the same number. A
//! shared shape whose kinds have the data is no entity "without data". The spaces are made up: acme and globex, with
//! Dana Reyes and Sam Lee. The page's own code runs in node where there is one (CI has it).
#![cfg(feature = "serve")]

use lorefile::{ServeOptions, Server};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const PAGE: &str = include_str!("../src/ui/index.html");
const LOGIN: &str = "page-fixes-login-0123456789abcdefghijklmnop";
const AGENT: &str = "page-fixes-agent-0123456789abcdefghijklmnop";

struct Space(PathBuf);
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn space(files: &[(&str, &str)]) -> Space {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-page-fixes-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    for (rel, text) in files {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    Space(dir)
}

fn start(s: &Space) -> Server {
    Server::start(&s.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap()
}

fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\n", method, path, addr.port(), body.len());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    s.write_all((req + "\r\n" + body).as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes).to_string();
    let (head, rest) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let (mut out, mut r) = (String::new(), rest);
        while let Some((n, after)) = r.split_once("\r\n") {
            let n = usize::from_str_radix(n.trim(), 16).unwrap_or(0);
            if n == 0 || after.len() < n {
                break;
            }
            out.push_str(&after[..n]);
            r = after[n..].strip_prefix("\r\n").unwrap_or(&after[n..]);
        }
        out
    } else {
        rest.to_string()
    };
    (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), body)
}

/// A GET the page makes, signed in with the login token.
fn get(server: &Server, path: &str) -> Json {
    let auth = format!("Bearer {}", LOGIN);
    let (code, body) = http(server.addr(), "GET", path, &[("Authorization", &auth), ("X-Lorefile", "page")], "");
    assert_eq!(code, 200, "{}: {}", path, body);
    serde_json::from_str(&body).unwrap_or_else(|_| panic!("{}: {}", path, body))
}

/// A write the page makes, signed in with the login token's cookie, as `who`.
fn post(server: &Server, path: &str, who: &str, body: Json) -> Json {
    let head = {
        let mut s = TcpStream::connect(server.addr()).unwrap();
        let login = json!({ "token": LOGIN }).to_string();
        s.write_all(format!("POST /api/login HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", server.addr().port(), login.len(), login).as_bytes()).unwrap();
        let mut bytes = Vec::new();
        let _ = s.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).to_string()
    };
    let cookie = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("set-cookie")).map(|(_, v)| v.trim().split(';').next().unwrap().to_string())).unwrap_or_else(|| panic!("no cookie: {}", head));
    let (code, text) = http(server.addr(), "POST", path, &[("Cookie", &cookie), ("X-Lorefile", "write"), ("X-Lorefile-Me", who), ("Content-Type", "application/json")], &body.to_string());
    assert_eq!(code, 200, "{}: {}", path, text);
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("{}: {}", path, text))
}

/// The text of MCP's `summary`, on the agent token.
fn summary_text(server: &Server) -> String {
    tool_text(server, "summary", json!({}))
}

/// The text of one MCP tool's answer, on the agent token.
fn tool_text(server: &Server, tool: &str, args: Json) -> String {
    let auth = format!("Bearer {}", AGENT);
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string();
    let (_, text) = http(server.addr(), "POST", "/mcp", &[("Authorization", &auth), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")], &body);
    let line = text.lines().find_map(|l| l.strip_prefix("data: ")).map(str::to_string).unwrap_or(text);
    let j: Json = serde_json::from_str(&line).unwrap_or_else(|_| panic!("{}", line));
    j["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

/// A function of the page, from its first line to the next one that starts a function at the left margin.
fn function(name: &str) -> &'static str {
    let a = PAGE.find(&format!("function {}(", name)).unwrap_or_else(|| panic!("no function {}", name));
    let a = PAGE[..a].rfind('\n').map(|i| i + 1).unwrap_or(a);
    let rest = &PAGE[a + 1..];
    let b = ["\nfunction ", "\nasync function ", "\nconst ", "\n// "].iter().filter_map(|m| rest.find(m)).min().unwrap_or(rest.len());
    &PAGE[a..a + 1 + b]
}

/// One `const` of the page, written on one line.
fn constant(name: &str) -> &'static str {
    let a = PAGE.find(&format!("\nconst {} = ", name)).unwrap_or_else(|| panic!("no const {}", name)) + 1;
    &PAGE[a..a + PAGE[a..].find('\n').unwrap()]
}

/// The page's own helpers these checks run, as the page has them.
fn helpers(consts: &[&str], functions: &[&str]) -> String {
    let mut out: Vec<String> = consts.iter().map(|c| constant(c).to_string()).collect();
    out.extend(functions.iter().map(|f| function(f).to_string()));
    out.join("\n")
}

/// Runs a script in node and reads the JSON it prints; `None` when there is no node here (CI has one).
fn node(script: &str) -> Option<Json> {
    let has_node = std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        assert!(std::env::var_os("CI").is_none(), "node is needed for the page's checks, and CI has it");
        return None;
    }
    let out = std::process::Command::new("node").arg("-e").arg(script).output().unwrap();
    assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stderr), script);
    Some(serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{}: {}", e, String::from_utf8_lossy(&out.stdout))))
}

const WORDS: [&str; 9] = ["esc", "jq", "snake", "human", "labelOf", "labelSnake", "lowLabel", "breakName", "aAn"];

/// Bug 1: a guardrail on an action named in CamelCase says "When running Start supplier sync", on its page, in its
/// "Checked" line and in the list's heading; `refund_order` still reads "Refund order", and a name in capitals stays.
#[test]
fn an_action_in_camel_case_reads_as_words_in_its_guardrails() {
    let s = space(&[
        ("ontology.yaml", "name: acme\nformat: 5\n"),
        ("types/supplier.yaml", "entity: Supplier\ndescription: A business acme buys from.\nproperties:\n  supplier_id: { type: string, key: true, description: Its id. }\n  verified: { type: boolean, description: Whether acme checked it. }\n"),
        ("actions/start_supplier_sync.yaml", "action: StartSupplierSync\ndescription: Starts reading a supplier's catalogue.\ninputs:\n  supplier: Supplier\n"),
        ("actions/refund_order.yaml", "action: refund_order\ndescription: Gives an order's money back.\ninputs:\n  supplier: Supplier\n"),
        ("actions/kpi.yaml", "action: KPI\ndescription: Counts the week.\ninputs:\n  supplier: Supplier\n"),
        ("constraints/sync.yaml", "constraints:\n  - id: SUP-001\n    name: Only a verified supplier is synced\n    applies_to: StartSupplierSync\n    rule: supplier.verified == true\n    severity: block\n  - id: REF-001\n    name: Only a verified supplier is refunded\n    applies_to: refund_order\n    rule: supplier.verified == true\n    severity: warn\n  - id: KPI-001\n    name: The week is counted for a verified supplier\n    applies_to: KPI\n    rule: supplier.verified == true\n    severity: info\n"),
    ]);
    let server = start(&s);
    let rows = get(&server, "/api/list?kind=guardrail")["rows"].as_array().unwrap().clone();
    let of = |id: &str| rows.iter().find(|r| r["id"] == id).cloned().unwrap_or_else(|| panic!("{}: {:?}", id, rows));
    for (id, words) in [("SUP-001", "Start supplier sync"), ("REF-001", "Refund order"), ("KPI-001", "KPI")] {
        let r = of(id);
        // its page's head and its "Checked" line read `when`; the list's heading reads `group`
        assert_eq!(r["when"], format!("when running {}", words), "{}", r);
        assert_eq!(r["group"], format!("When running {}", words), "{}", r);
    }
    server.stop().unwrap();
    // the page: the guardrail's head and "Checked" line, and the heading in the list, read the server's words
    let rules = function("renderRules");
    assert!(rules.contains("<h4>${esc(wordsOf(c.group || g))}</h4>") && rules.contains("<dt>Checked</dt><dd>${esc(cap(c.when || whenOf(c)))}</dd>"), "{}", rules);
    assert!(!PAGE.contains("human(act.action).toLowerCase()") && !PAGE.contains("human(n).toLowerCase()"), "no action's name is squashed into one word");
    // and its own words, when the server's are missing, split CamelCase too
    let script = format!(
        "{}\nconst linkWords = (n) => String(n || '').replace(/_/g, ' ');\nlet O = {{ relationships: [], types: [], actions: [{{ action: 'StartSupplierSync' }}, {{ action: 'refund_order' }}, {{ action: 'KPI' }}] }};\n{}\nconsole.log(JSON.stringify([whenOf({{ applies_to: 'StartSupplierSync' }}), whenOf({{ applies_to: 'refund_order' }}), whenOf({{ applies_to: 'KPI' }}), lowLabel('StartSupplierSync'), lowLabel('KPI'), labelOf('HTTPSync'), labelOf('SyncHTTPOrders'), labelOf('APIKey2Go')]));",
        helpers(&WORDS, &[]),
        constant("whenOf")
    );
    if let Some(got) = node(&script) {
        // a name that starts with capitals reads as the server's `review::label` writes it (0.4.34 review)
        assert_eq!(got, json!(["when running Start supplier sync", "when running Refund order", "when running KPI", "start supplier sync", "KPI", "Http sync", "Sync http orders", "Api key2 go"]));
    }
}

/// Bug 2: a guardrail accepted by "dana at acme.com", whose People entry is Dana Reyes, is stamped "Dana Reyes" on its
/// About tab, the date on a line of its own, and the id kept in its title; the stamp wraps inside its column.
#[test]
fn a_stamp_names_the_person_and_stays_in_its_column() {
    let s = space(&[
        ("ontology.yaml", "name: acme\nformat: 5\n"),
        ("people.yaml", "people:\n  - name: Dana Reyes\n    also: [dana at acme.com]\n"),
        ("types/supplier.yaml", "entity: Supplier\ndescription: A business acme buys from.\nowner: Sam Lee\nproperties:\n  supplier_id: { type: string, key: true, description: Its id. }\n  verified: { type: boolean, description: Whether acme checked it. }\n"),
        ("constraints/scope.yaml", "constraints:\n  - id: SCOPE-001\n    name: Verify source scope and read permissions for the intended workspace\n    applies_to: Supplier\n    rule: verified == true\n    severity: block\n    owner: Dana Reyes\n  - id: SCOPE-002\n    name: A supplier is verified before its first order\n    applies_to: Supplier\n    rule: verified == true\n    severity: warn\n    owner: Sam Lee\n"),
    ]);
    let server = start(&s);
    post(&server, "/api/trust", "dana at acme.com", json!({ "op": "accept", "kind": "guardrail", "name": "SCOPE-001", "by": "dana at acme.com" }));
    post(&server, "/api/trust", "samlee at acme.com", json!({ "op": "accept", "kind": "guardrail", "name": "SCOPE-002", "by": "samlee at acme.com" }));
    let rows = get(&server, "/api/list?kind=guardrail")["rows"].as_array().unwrap().clone();
    let grade = |id: &str| rows.iter().find(|r| r["id"] == id).map(|r| r["grade"].clone()).unwrap_or_else(|| panic!("{}: {:?}", id, rows));
    let (dana, sam) = (grade("SCOPE-001"), grade("SCOPE-002"));
    assert_eq!((dana["grade"].as_str(), sam["grade"].as_str()), (Some("accepted"), Some("accepted")), "{} {}", dana, sam);
    let people = get(&server, "/api/people");
    server.stop().unwrap();
    // the About tab's stamp sits in the stamp's column (`.lg-stamp`), and Notes has the big one
    let rules = function("renderRules");
    assert!(rules.contains("<span class=\"lg-stamp\">${stamp(TR('guardrail', c.id))}</span>") && rules.contains("stamp(t, { big: true })"), "{}", rules);
    // a stamp of two lines or more never runs past its column: its lines wrap, and beside a title it keeps its width
    for rule in [".stamp.two{white-space:normal;max-width:100%}", ".stamp.two > span{overflow-wrap:anywhere}", ".nt-title > .stamp{flex:none;max-width:var(--w-stamp)}", ".lg-stamp{grid-area:stamp;display:flex;padding-top:var(--sp-1);min-width:0}"] {
        assert!(PAGE.contains(rule), "{}", rule);
    }
    // the stamps as the page draws them, on the grades and People the server gave; the day fixed, so the words are
    let script = format!(
        "{}\nconst agentOf = (via) => 'An agent';\nlet PEOPLE = null;\n{}\n{}\nconst day = {{ at: '2026-12-22' }}, dana = Object.assign({{}}, {}, day), sam = Object.assign({{}}, {}, day);\nconst before = stamp(dana);\nPEOPLE = {};\nconst out = {{ before, dana: stamp(dana), big: stamp(dana, {{ big: true }}), row: stamp(dana, {{ small: true, oneLine: true }}), sam: stamp(sam), short: stamp({{ grade: 'accepted', by: 'Sam via page', at: '2026-12-22' }}) }};\nconsole.log(JSON.stringify(out));",
        helpers(&["esc", "shortDate", "whoSaid", "anonBy", "whoWords", "agentWho", "importedBy", "MONTHS", "longDate", "STAMP_LINE", "foldName", "personOf", "personName"], &[]),
        function("stampWords"),
        function("stamp"),
        dana,
        sam,
        people
    );
    let Some(got) = node(&script) else { return };
    let (before, html, big, row, sam_html, short) = (got["before"].as_str().unwrap(), got["dana"].as_str().unwrap(), got["big"].as_str().unwrap(), got["row"].as_str().unwrap(), got["sam"].as_str().unwrap(), got["short"].as_str().unwrap());
    // Dana Reyes, her date on its own line (the two don't fit together), and the full id in the title and aria-label
    assert!(html.contains("class=\"stamp accepted two\"") && html.contains("<span>Accepted</span><span>Dana Reyes</span><span>22 Dec</span>"), "{}", html);
    assert!(html.contains("title=\"Accepted by Dana Reyes (dana at acme.com) on ") && html.contains("aria-label=\"Accepted by Dana Reyes (dana at acme.com) on "), "{}", html);
    assert!(big.contains("class=\"stamp accepted two big\""), "{}", big);
    // in a list's row, one line: what, who and when
    assert!(row.contains("<span>Accepted · Dana Reyes · 22 Dec</span>") && !row.contains(" two"), "{}", row);
    // a sign-in People joined to a person by itself (samlee at acme.com is Sam Lee)
    assert!(sam_html.contains("Sam Lee") && sam_html.contains("(samlee at acme.com)"), "{}", sam_html);
    // a short name keeps who and when on one line
    assert!(short.contains("<span><span>Sam</span> · 22 Dec</span>"), "{}", short);
    // before People is read: the sign-in, marked so the name fills in once it is
    assert!(before.contains("<span data-signin=\"dana at acme.com\">dana at acme.com</span>"), "{}", before);
    assert!(function("loadPeople").contains("fillStampNames();") && function("fillStampNames").contains("'.stamp [data-signin]'"));
}

/// Bug 3: a long snake_case guardrail name breaks at its underscores in the Guardrails list, and its "!" (nobody signs
/// off) sits in a cell of its own that never shrinks. Source names and field names break the same way.
#[test]
fn a_long_guardrail_name_wraps_in_its_row_and_its_mark_shows() {
    let s = space(&[
        ("ontology.yaml", "name: acme\nformat: 5\n"),
        ("types/supplier.yaml", "entity: Supplier\ndescription: A business acme buys from.\nproperties:\n  supplier_id: { type: string, key: true, description: Its id. }\n  mapped: { type: boolean, description: Whether its columns are mapped. }\n"),
        ("constraints/onboarding.yaml", "constraints:\n  - id: ONB-001\n    name: required_mappings_verified_before_onboarding\n    applies_to: Supplier\n    rule: mapped == true\n    severity: block\n"),
    ]);
    let server = start(&s);
    let row = get(&server, "/api/list?kind=guardrail")["rows"][0].clone();
    assert_eq!((row["name"].as_str(), row["owner"].as_str().unwrap_or("")), (Some("required_mappings_verified_before_onboarding"), ""), "{}", row);
    server.stop().unwrap();
    let rules = function("renderRules");
    assert!(rules.contains("<span class=\"nm\">${breakName(c.name)}</span>${c.owner ? '' : `<span class=\"gap\" title=\"no one signs off yet\">!</span>`}"), "{}", rules);
    for rule in [".list .item .nm{min-width:0;overflow-wrap:anywhere}", ".list .item .gap{flex:none;white-space:nowrap}"] {
        assert!(PAGE.contains(rule), "{}", rule);
    }
    // every list row's name can wrap; source names and field names break at their underscores too
    assert!(constant("frameItem").contains("<span class=\"nm\">${label}"));
    assert!(function("renderSources").contains("breakName(s.connection)") && function("fieldRow").contains("<span class=\"f-name\">${breakName(p.name)}</span>"));
    assert!(PAGE.contains(".f-name{font-family:var(--mono);font-size:var(--fs-ui);font-weight:var(--fw-mid);min-width:0;overflow-wrap:anywhere}"));
    let script = format!("{}\nconsole.log(JSON.stringify([breakName('required_mappings_verified_before_onboarding'), breakName('PurchaseOrderLine'), breakName('<b>a_b</b>')]));", helpers(&WORDS, &[]));
    if let Some(got) = node(&script) {
        assert_eq!(got, json!(["required_<wbr>mappings_<wbr>verified_<wbr>before_<wbr>onboarding", "Purchase<wbr>Order<wbr>Line", "&lt;b&gt;a_<wbr>b&lt;/b&gt;"]));
    }
}

/// Bug 4: acme has no sources and 3 entities with no rows. The badge says 3, the sidebar's line "no sources yet · 3
/// entities without data" (0.4.34 review: "none yet" read as no entities in `summary`), and the top of the Sources page names the 3, each opening its entity, with New source and how to
/// say a place nobody confirmed. A shared shape whose kinds have the data is no entity without data (globex).
#[test]
fn the_sources_badge_is_explained_at_the_top_of_sources() {
    let s = space(&[
        ("ontology.yaml", "name: acme\nformat: 5\n"),
        ("types/supplier.yaml", "entity: Supplier\ndescription: A business acme buys from.\nproperties:\n  supplier_id: { type: string, key: true, description: Its id. }\n"),
        ("types/purchase_order.yaml", "entity: PurchaseOrder\ndescription: What acme orders from a supplier.\nproperties:\n  po_id: { type: string, key: true, description: Its number. }\n"),
        ("types/invoice.yaml", "entity: Invoice\ndescription: What a supplier bills.\nproperties:\n  invoice_id: { type: string, key: true, description: Its number. }\n"),
        ("types/region.yaml", "entity: Region\ndescription: Where acme sells.\nproperties:\n  region_id: { type: string, key: true, description: Its code. }\ninstances:\n  - { region_id: eu }\n  - { region_id: us }\n"),
    ]);
    let server = start(&s);
    let sum = get(&server, "/api/summary");
    let step = sum["build"][0].clone();
    assert_eq!((step["step"].as_str(), step["todo"].as_u64(), step["words"].as_str()), (Some("Sources"), Some(3), Some("no sources yet · 3 entities without data")), "{}", step);
    // needs::build's words reach the AI's summary too
    let text = summary_text(&server);
    assert!(text.contains("Build: no sources yet · 3 entities without data (Sources)"), "{}", text);
    // the server lists every one of them, for a space the page loads in pages
    let without = get(&server, "/api/list?kind=entity&without=data");
    let mut names: Vec<&str> = without["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    names.sort();
    assert_eq!((without["total"].as_u64(), names), (Some(3), vec!["Invoice", "PurchaseOrder", "Supplier"]), "{}", without);
    let (code, refused) = http(server.addr(), "GET", "/api/list?kind=metric&without=data", &[("Authorization", &format!("Bearer {}", LOGIN)), ("X-Lorefile", "page")], "");
    assert!(code >= 400 && refused.contains("without=data is not a list of metrics"), "{} {}", code, refused);
    let types = sum["types"].clone();
    server.stop().unwrap();

    // the sidebar says what the number counts when there is no source yet
    let nav = function("renderNav");
    let line = &nav[nav.find("['sources', 'Sources', 'cylinder',").unwrap()..];
    let line = &line[..line.find('\n').unwrap()];
    assert!(line.contains("`no sources yet · ${plural(f.unbound.length, 'entity', 'entities')} without data`"), "{}", line);
    // the server's words win where the page has them (0.4.34 review): shapes and a shared base said the same way
    assert!(nav.contains("if (b.step === 'Sources' && b.words) build[i][3] = "), "{}", nav);
    // and Sources draws the strip at its top, with no source as with one open
    let src = function("renderSources");
    assert!(src.contains("const strip = editing ? '' : await sourcesStrip(f);") && src.contains("+ strip + empty + ") && src.contains("top: roBanner() + strip + "), "{}", src);
    let script = format!(
        "{}\nconst grouped = (n) => Number(n || 0).toLocaleString('en-US');\nconst plural = (n, word, many) => `${{n}} ${{n === 1 ? word : (many || word + 's')}}`;\nconst icon = (n) => `[${{n}}]`;\nconst ro = () => false, PAGED = () => false;\nlet ui = {{}};\nconst O = {{ sources: [] }}, types = {};\nconst f = {{ types, unbound: types.filter(t => !t.has_source) }};\n{}\n{}\n{}\n{}\n{}\n{}\nconst navRow = {};\n(async () => {{ console.log(JSON.stringify({{ strip: await sourcesStrip(f), nav: [navRow[3], navRow[4]], none: await sourcesStrip({{ unbound: [] }}) }})); }})();",
        helpers(&WORDS, &[]),
        types,
        constant("STRIP_NAMES"),
        function("badgeNames"),
        constant("badgeStrip"),
        function("sourcesStrip"),
        function("unboundStrip"),
        function("shapesStrip"),
        line.trim().trim_end_matches(',')
    );
    let Some(got) = node(&script) else { return };
    let strip = got["strip"].as_str().unwrap();
    assert!(strip.contains("<b>3 entities have no data yet</b>"), "{}", strip);
    for name in ["Supplier", "PurchaseOrder", "Invoice"] {
        assert!(strip.contains(&format!("onclick=\"ui.typeTab='data';go('entities',&quot;{}&quot;)\">{}</button>", name, name)), "{}: {}", name, strip);
    }
    assert!(!strip.contains("Region") && !strip.contains("more</span>"), "{}", strip);
    assert!(strip.contains("Each needs a source: where its rows live.") && strip.contains("[plus] New source") && strip.contains("Not sure where it lives yet? A source with status “proposed” says so."), "{}", strip);
    assert_eq!((got["nav"].clone(), got["none"].as_str()), (json!(["no sources yet · 3 entities without data", 3]), Some("")), "{}", got);
}

/// Bug 4, the shape: globex's `DailySpend` is a shared shape its two kinds extend, each bound to a table of its own.
/// The kinds have the data, so the shape is not counted, nor listed, as an entity without data; `Note` still is. It is
/// named apart (0.4.34 review, ontology 5): Lorefile can't tell whether it has rows of its own too. `Sale`, whose rows
/// are its kinds' (`rows: kinds`), is neither. `where_is` and the entity page say where its kinds' rows are.
#[test]
fn a_shape_whose_kinds_have_the_data_is_not_without_data() {
    let s = space(&[
        ("ontology.yaml", "name: globex\nformat: 5\n"),
        ("sources/globex_bigquery.yaml", "connection: globex_bigquery\nkind: bigquery\ndescription: Where globex's spend lands.\n"),
        ("types/daily_spend.yaml", "entity: DailySpend\ndescription: What was spent on one day, on one channel.\nproperties:\n  day: { type: date, key: true, description: The day. }\n  amount: { type: number, description: What was spent. }\n"),
        ("types/meta_spend.yaml", "entity: MetaSpend\nextends: DailySpend\ndescription: Spend on Meta.\nsource: { connection: globex_bigquery, table: meta_spend, key: day }\n"),
        ("types/search_spend.yaml", "entity: SearchSpend\nextends: DailySpend\ndescription: Spend on search.\nsource: { connection: globex_bigquery, table: search_spend, key: day }\n"),
        ("types/sale.yaml", "entity: Sale\ndescription: One sale.\nrows: kinds\nproperties:\n  sale_id: { type: string, key: true, description: Its id. }\n"),
        ("types/shop_sale.yaml", "entity: ShopSale\nextends: Sale\ndescription: A sale in a shop.\nsource: { connection: globex_bigquery, table: shop_sales, key: sale_id }\n"),
        ("types/note.yaml", "entity: Note\ndescription: A note someone wrote.\nproperties:\n  note_id: { type: string, key: true, description: Its id. }\n"),
    ]);
    let server = start(&s);
    let sum = get(&server, "/api/summary");
    let step = sum["build"][0].clone();
    assert_eq!((step["todo"].as_u64(), step["words"].as_str()), (Some(1), Some("1 entity without data · 1 shape: its kinds have the rows")), "{}", step);
    let row = |n: &str| sum["types"].as_array().unwrap().iter().find(|t| t["name"] == n).cloned().unwrap();
    let shape = row("DailySpend");
    assert_eq!((shape["has_source"].clone(), shape["has_rows"].clone(), shape["rows_in_kinds"].clone()), (json!(true), json!(false), json!(true)), "its kinds have the data: {}", shape);
    let sale = row("Sale");
    assert_eq!((sale["has_source"].clone(), sale["rows_in_kinds"].clone()), (json!(true), json!(false)), "its rows are its kinds': {}", sale);
    assert_eq!(sum.get("built_on"), None, "nothing builds on globex");
    let without = get(&server, "/api/list?kind=entity&without=data");
    assert_eq!(without["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Note"], "{}", without);
    // an AI asks where its rows are: its kinds', each named
    let said = tool_text(&server, "where_is", json!({ "type": "DailySpend" }));
    assert!(said.contains("DailySpend has no binding of its own; its kinds have rows: MetaSpend, SearchSpend. Ask where_is about each.") && !said.contains("concept only"), "{}", said);
    server.stop().unwrap();
    // the Sources page names it apart, calm, with what to do if it has rows of its own
    let script = format!(
        "{}\nconst grouped = (n) => Number(n || 0).toLocaleString('en-US');\nconst plural = (n, word, many) => `${{n}} ${{n === 1 ? word : (many || word + 's')}}`;\nconst icon = (n) => `[${{n}}]`;\nconst ro = () => false, PAGED = () => false;\nlet ui = {{}};\nconst O = {{ sources: [1] }}, types = {};\nconst f = {{ types, unbound: [], shapes: types.filter(t => t.rows_in_kinds) }};\n{}\n{}\n{}\n{}\n{}\n{}\n(async () => {{ console.log(JSON.stringify({{ strip: await sourcesStrip(f) }})); }})();",
        helpers(&WORDS, &[]),
        sum["types"],
        constant("STRIP_NAMES"),
        function("badgeNames"),
        constant("badgeStrip"),
        function("sourcesStrip"),
        function("unboundStrip"),
        function("shapesStrip"),
    );
    if let Some(got) = node(&script) {
        let strip = got["strip"].as_str().unwrap();
        assert!(strip.starts_with("<div class=\"card step-strip\" id=\"strip-shapes\"") && strip.contains("<b>1 shape has no rows of its own: its kinds have them</b>") && strip.contains(">DailySpend</button> <span class=\"hint\">(MetaSpend, SearchSpend)</span>"), "{}", strip);
        assert!(strip.contains("If one has rows of its own too, give it a source.") && !strip.contains("Sale<") && !strip.contains("strip-sources"), "{}", strip);
    }
    // the entity page says where its kinds' rows are, never "No data behind it yet"
    let notes = function("entityNotes");
    assert!(notes.contains("ft.has_source && ft.has_rows === false ? `<span>Its kinds have the rows: ") && notes.contains("!ft.has_source && !O.built_on) look.push(['No data behind it', ''])"), "{}", notes);
    // and "Could also answer" asks where data lives of an entity with rows of its own
    assert!(PAGE.contains("T.find(t => t.has_source && t.has_rows !== false)"));
}

/// The 0.4.34 review (ontology 5a): on a shared base, an entity without data may be a shape whose kinds live in the
/// spaces built on it. The base's Sources words and page say so, and never ask for a customer's table in the base.
#[test]
fn a_shared_base_never_asks_for_a_customers_table() {
    let s = space(&[
        ("acme-base/ontology.yaml", "name: acme-base\nformat: 5\n"),
        ("acme-base/types/order.yaml", "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true, description: Its id. }\n"),
        ("client-globex/ontology.yaml", "name: client-globex\nformat: 5\nuses: [{ space: acme-base }]\n"),
        ("client-globex/sources/globex_db.yaml", "connection: globex_db\nkind: postgres\ndescription: Globex's shop.\n"),
        ("client-globex/types/globex_order.yaml", "entity: GlobexOrder\nextends: Order\ndescription: An order in globex's shop.\nsource: { connection: globex_db, table: orders, key: order_id }\n"),
    ]);
    let server = Server::start(&s.0.join("acme-base"), &ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true)).unwrap();
    let sum = get(&server, "/api/summary");
    assert_eq!(sum["built_on"], true, "{}", sum["built_on"]);
    assert_eq!(sum["build"][0]["words"], "no sources yet · 1 entity without data here: spaces built on this one bind their own kinds", "{}", sum["build"][0]);
    assert!(summary_text(&server).contains("Build: no sources yet · 1 entity without data here: spaces built on this one bind their own kinds (Sources)"));
    server.stop().unwrap();
    let script = format!(
        "{}\nconst grouped = (n) => Number(n || 0).toLocaleString('en-US');\nconst plural = (n, word, many) => `${{n}} ${{n === 1 ? word : (many || word + 's')}}`;\nconst icon = (n) => `[${{n}}]`;\nconst ro = () => false, PAGED = () => false;\nlet ui = {{}};\nconst O = {{ sources: [], built_on: true }}, types = {};\nconst f = {{ types, unbound: types.filter(t => !t.has_source), shapes: [] }};\n{}\n{}\n{}\n{}\n{}\n{}\n(async () => {{ console.log(JSON.stringify({{ strip: await sourcesStrip(f) }})); }})();",
        helpers(&WORDS, &[]),
        sum["types"],
        constant("STRIP_NAMES"),
        function("badgeNames"),
        constant("badgeStrip"),
        function("sourcesStrip"),
        function("unboundStrip"),
        function("shapesStrip"),
    );
    if let Some(got) = node(&script) {
        let strip = got["strip"].as_str().unwrap();
        assert!(strip.contains("Spaces build on this one: each binds its own kind of these") && !strip.contains("Each needs a source"), "{}", strip);
    }
}

/// Bug 5: acme has 10 entities, 2 of them with fields that have no plain words. The badge says 2, the strip at the
/// top of Entities names both with how many each, and each row says "N to describe"; the line at the list's foot is
/// gone. Words does the same for its badge, the words with no description.
#[test]
fn the_entities_and_words_badges_are_explained_at_the_top_of_their_pages() {
    let mut files: Vec<(String, String)> = vec![("ontology.yaml".into(), "name: acme\nformat: 5\n".into())];
    for i in 0..8 {
        files.push((format!("types/thing{}.yaml", i), format!("entity: Thing{}\ndescription: A thing acme keeps.\nproperties:\n  id: {{ type: string, key: true, description: Its id. }}\n", i)));
    }
    files.push(("types/company.yaml".into(), "entity: Company\ndescription: A business.\nproperties:\n  company_id: { type: string, key: true }\n  name: { type: string }\n  vat: { type: string }\n  country: { type: string }\n".into()));
    files.push(("types/sales_profile.yaml".into(), "entity: SalesProfile\ndescription: How a company buys.\nproperties:\n  profile_id: { type: string, key: true, description: Its id. }\n  tier: { type: string }\n  region: { type: string }\n".into()));
    files.push(("glossary.yaml".into(), "terms:\n  - { term: POC, means: Company, description: A company sales talk to. }\n  - { term: account, means: Company }\n".into()));
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let s = space(&refs);
    let server = start(&s);
    let sum = get(&server, "/api/summary");
    let step = sum["build"][1].clone();
    assert_eq!((step["step"].as_str(), step["todo"].as_u64(), step["words"].as_str()), (Some("Entities"), Some(2), Some("2 entities need plain words")), "{}", step);
    assert_eq!(sum["build"][4]["todo"], 1, "{}", sum["build"][4]);
    let without = get(&server, "/api/list?kind=entity&without=words");
    let mut names: Vec<&str> = without["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["Company", "SalesProfile"], "{}", without);
    let bare = get(&server, "/api/list?kind=word&without=description");
    assert_eq!(bare["rows"].as_array().unwrap().iter().map(|r| r["term"].as_str().unwrap()).collect::<Vec<_>>(), ["account"], "{}", bare);
    let (types, glossary) = (sum["types"].clone(), sum["glossary"].clone());
    server.stop().unwrap();

    // each row's number says what it is, and the foot's key is gone
    let ents = PAGE[PAGE.find("async function entIndex(){").unwrap()..PAGE.find("async function redrawEntIndex(").unwrap()].to_string();
    assert!(ents.contains("${gap} to describe</span>") && !PAGE.contains("The number is how many fields still have no plain words."), "{}", ents);
    let things = function("renderThings");
    assert!(things.contains("const strip = await entitiesStrip(f);") && things.contains("top: roBanner() + strip + "), "{}", things);
    let words = function("renderWords");
    assert!(words.contains("const strip = await wordsStrip(f);") && words.contains("top: roBanner() + strip + ") && words.contains("+ strip + (f.words"), "{}", words);
    let script = format!(
        "{}\nconst grouped = (n) => Number(n || 0).toLocaleString('en-US');\nconst plural = (n, word, many) => `${{n}} ${{n === 1 ? word : (many || word + 's')}}`;\nconst icon = (n) => `[${{n}}]`;\nconst ro = () => false, PAGED = () => false;\nlet ui = {{}};\nconst types = {};\nconst O = {{ glossary: {} }};\nconst f = {{ gapTypes: types.filter(t => t.described < t.fields), wordsNoDesc: O.glossary.filter(g => !(g.description || '').trim()).length }};\n{}\n{}\n{}\n{}\n{}\n(async () => {{ console.log(JSON.stringify({{ ents: await entitiesStrip(f), words: await wordsStrip(f) }})); }})();",
        helpers(&WORDS, &[]),
        types,
        glossary,
        constant("STRIP_NAMES"),
        function("badgeNames"),
        constant("badgeStrip"),
        function("entitiesStrip"),
        function("wordsStrip")
    );
    let Some(got) = node(&script) else { return };
    let strip = got["ents"].as_str().unwrap();
    assert!(strip.contains("<b>2 entities have fields with no plain words yet</b>"), "{}", strip);
    assert!(strip.contains(">Company</button> <span class=\"hint\">(4)</span>") && strip.contains(">SalesProfile</button> <span class=\"hint\">(2)</span>"), "{}", strip);
    assert!(strip.contains("ui.typeTab='fields'"), "{}", strip);
    let w = got["words"].as_str().unwrap();
    assert!(w.contains("<b>1 word has no description yet</b>") && w.contains(">“account”</button>") && !w.contains("POC"), "{}", w);
}
