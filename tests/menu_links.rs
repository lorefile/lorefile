//! Menu links an app can add to the page (#112). An app that runs Lorefile inside it gives a group and
//! links (`ServeOptions::menu`, `lorefile serve --menu`), and the page draws them after Use on every
//! screen. Only a path on the same site or an `https://` address is taken, every part is written as
//! text, and without links the page is byte for byte the file it was. A path written `inside:/…` opens
//! inside the page, in a frame that shows this site alone (#136), and the page's own How to use it,
//! Agents and Connect an agent can be the app's links or hidden (#137). The space is made up.
#![cfg(feature = "serve")]

use lorefile::{Error, ServeOptions, Server};
use serde_json::{json, Value as Json};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const PAGE: &str = include_str!("../src/ui/index.html");

/// What a server without `--team-tools` serves: the file without the parts that flag adds (0.4.39), which stand between two
/// marks. A mark alone on its line takes the line with it.
fn plain_page() -> String {
    let (mut out, mut rest) = (String::new(), PAGE);
    while let Some((before, marked)) = rest.split_once("/*tt<*/") {
        let (_, after) = marked.split_once("/*>tt*/").expect("each part has its end");
        out.push_str(before);
        rest = if out.ends_with('\n') { after.strip_prefix('\n').unwrap_or(after) } else { after };
    }
    out + rest
}
const LOGIN: &str = "menu-links-login-0123456789abcdefghijklmn";
const AGENT: &str = "menu-links-agent-0123456789abcdefghijklmn";

/// A shop's space in a folder of its own, removed when dropped.
struct Shop(PathBuf);
impl Drop for Shop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn shop() -> Shop {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-menu-links-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("types")).unwrap();
    fs::write(dir.join("ontology.yaml"), "name: shop\nformat: 5\n").unwrap();
    fs::write(dir.join("types/order.yaml"), "entity: Order\ndescription: One order.\nproperties:\n  order_id: { type: string, key: true, description: Its number. }\n").unwrap();
    Shop(dir)
}

fn options() -> ServeOptions {
    ServeOptions::new().login_token(LOGIN).agent_token(AGENT)
}

fn http(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> (u16, String, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n", path, addr.port());
    for (k, v) in headers {
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    s.write_all((req + "\r\n").as_bytes()).unwrap();
    let mut bytes = Vec::new();
    let _ = s.read_to_end(&mut bytes);
    let at = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(bytes.len());
    let head = String::from_utf8_lossy(&bytes[..at]).to_string();
    let mut rest = &bytes[at..];
    let mut whole = Vec::new();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        while let Some(i) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..i]).trim(), 16).unwrap_or(0);
            if n == 0 || rest.len() < i + 2 + n {
                break;
            }
            whole.extend_from_slice(&rest[i + 2..i + 2 + n]);
            rest = rest.get(i + 4 + n..).unwrap_or(&[]);
        }
    } else {
        whole = rest.to_vec();
    }
    (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head, String::from_utf8_lossy(&whole).into_owned())
}

/// The page as a signed-in browser gets it: the login link's cookie, then `/`.
fn page_of(server: &Server) -> String {
    page_with_head(server).1
}

/// The page and its answer's head.
fn page_with_head(server: &Server) -> (String, String) {
    let path = server.login_url().splitn(4, '/').nth(3).map(|p| format!("/{}", p)).unwrap();
    page_at(server.addr(), &path)
}

/// The page and its answer's head, signed in with the login link `path`.
fn page_at(addr: SocketAddr, path: &str) -> (String, String) {
    let (s, head, _) = http(addr, path, &[]);
    assert_eq!(s, 303, "{}", head);
    let cookie = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("Set-Cookie")).map(|(_, v)| v.trim().split(';').next().unwrap().to_string())).unwrap();
    let (s, head, body) = http(addr, "/", &[("Cookie", &cookie)]);
    assert_eq!(s, 200);
    (head, body)
}

/// The answer's Content-Security-Policy.
fn csp(head: &str) -> String {
    head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("Content-Security-Policy")).map(|(_, v)| v.trim().to_string())).unwrap_or_default()
}

/// The JSON block the server put in the page, and the page with it taken out again.
fn block_of(page: &str) -> (String, String) {
    let open = "<script type=\"application/json\" id=\"lf-menu\">";
    let a = page.find(open).expect("the page has the menu's block");
    let b = a + page[a..].find("</script>\n").unwrap();
    (page[a + open.len()..b].to_string(), format!("{}{}", &page[..a], &page[b + "</script>\n".len()..]))
}

fn refused(r: Result<Server, Error>) -> String {
    match r {
        Err(Error::Refused { message }) => message,
        Err(e) => panic!("refused another way: {:?}", e),
        Ok(s) => {
            let _ = s.stop();
            panic!("it started")
        }
    }
}

#[test]
fn without_a_menu_the_page_is_byte_for_byte_the_file() {
    let s = shop();
    let server = Server::start(&s.0, &options()).unwrap();
    let (head, page) = page_with_head(&server);
    assert!(page == plain_page(), "the page changed without a menu");
    assert!(!page.contains("lf-menu\">"));
    assert_eq!(csp(&head), "frame-ancestors 'none'", "the headers as in 0.4.11");
    server.stop().unwrap();
}

#[test]
fn the_apps_links_ride_in_one_block_before_head_in_the_order_given() {
    let s = shop();
    let opts = options().menu("Your account", [("Workspaces", "/account/workspaces"), ("Billing", "https://billing.example.com/acme?tab=invoices&year=2026")]).menu("Help", [("Guide", "/help")]).menu("Your account", [("Sign out", "/account/sign-out")]);
    let server = Server::start(&s.0, &opts).unwrap();
    let page = page_of(&server);
    let (block, without) = block_of(&page);
    assert!(without == plain_page(), "nothing else in the page changed");
    assert!(page.find("id=\"lf-menu\"").unwrap() < page.find("</head>").unwrap(), "in the head, before any script runs");
    assert!(!block.contains('<') && !block.contains('>') && !block.contains('&'), "{}", block);
    let menu: Json = serde_json::from_str(&block).unwrap();
    assert_eq!(
        menu,
        json!({ "groups": [
            { "name": "Your account", "links": [
                { "label": "Workspaces", "href": "/account/workspaces" },
                { "label": "Billing", "href": "https://billing.example.com/acme?tab=invoices&year=2026" },
                { "label": "Sign out", "href": "/account/sign-out" }
            ] },
            { "name": "Help", "links": [{ "label": "Guide", "href": "/help" }] }
        ] })
    );
    server.stop().unwrap();
}

#[test]
fn a_label_with_script_in_it_stays_text() {
    let s = shop();
    let label = "<script>alert(1)</script> & \u{2028}<!--";
    let opts = options().menu("</script><b>x</b>", [(label, "/x")]);
    let server = Server::start(&s.0, &opts).unwrap();
    let page = page_of(&server);
    let (block, _) = block_of(&page);
    assert!(!block.contains('<') && !block.contains('\u{2028}'), "nothing can end the block: {}", block);
    assert_eq!(page.matches("<script").count(), PAGE.matches("<script").count() + 1, "one script element more: the block");
    let menu: Json = serde_json::from_str(&block).unwrap();
    assert_eq!((menu["groups"][0]["name"].as_str(), menu["groups"][0]["links"][0]["label"].as_str()), (Some("</script><b>x</b>"), Some(label)));
    server.stop().unwrap();
}

#[test]
fn an_address_that_is_not_a_path_here_or_https_is_refused_at_start_with_a_sentence() {
    let s = shop();
    for bad in ["javascript:alert(1)", "JavaScript:alert(1)", " javascript:alert(1)", "data:text/html,<b>x</b>", "vbscript:x", "http://example.com/x", "//evil.example/x", "/\\evil.example", "https://", "https:///x", "ftp://example.com", "mailto:a@example.com", "account/billing", "", "/a b", "/a\"onmouseover=\"x", "/a<b", "/caf\u{e9}"] {
        let m = refused(Server::start(&s.0, &options().menu("Your account", [("Billing", bad)])));
        assert!(m.contains("Billing") || m.contains("label"), "{:?}: {}", bad, m);
        assert!(m.contains("https://") || m.contains("%"), "it says what is taken: {:?}: {}", bad, m);
    }
    for (group, label, why) in [("Your account", "", "needs a label"), ("Your account", "a label far longer than forty characters is", "longer than 40"), ("Your\naccount", "Billing", "control character"), ("x".repeat(41).as_str(), "Billing", "longer than 40"), ("Your account", "Bill\u{202E}gni", "U+202E"), ("Your account", "Bil\u{200B}ling", "U+200B"), ("Your\u{2066}account", "Billing", "U+2066"), ("Your account", "\u{FEFF}Billing", "U+FEFF")] {
        let m = refused(Server::start(&s.0, &options().menu(group, [(label, "/account")])));
        assert!(m.contains(why) && (!why.starts_with("U+") || m.contains("can't be seen or that turns the text around")), "{:?}: {}", label, m);
    }
    let many: Vec<(String, String)> = (0..21).map(|i| (format!("Link {}", i), format!("/l/{}", i))).collect();
    let m = refused(Server::start(&s.0, &options().menu("Many", many)));
    assert!(m.contains("20 links at most"), "{}", m);
    // what is taken: a path here (with a query and %-escapes), and https:// in any capitals
    for good in ["/", "/account/billing?tab=1&x=%20y", "https://wiki.example.com/lorefile#top", "HTTPS://example.com"] {
        let server = Server::start(&s.0, &options().menu("", [("Help", good)])).unwrap_or_else(|e| panic!("{:?}: {:?}", good, e));
        let (block, _) = block_of(&page_of(&server));
        let menu: Json = serde_json::from_str(&block).unwrap();
        assert_eq!((menu["groups"][0]["name"].as_str(), menu["groups"][0]["links"][0]["href"].as_str()), (Some("Links"), Some(good)), "a link with no group goes in Links");
        server.stop().unwrap();
    }
}

/// One line of the page, by how it starts, through its end.
fn page_snippet(starts: &str, ends: &str) -> String {
    let at = PAGE.find(starts).unwrap_or_else(|| panic!("the page has `{}`", starts));
    let end = PAGE[at..].find(ends).unwrap_or_else(|| panic!("`{}` ends with `{}`", starts, ends)) + at + ends.len();
    PAGE[at..end].to_string()
}

/// One line of the page, from how it starts to its end.
fn page_line(starts: &str) -> String {
    page_snippet(starts, "\n").trim_end().to_string()
}

/// A script for node: the page's own lines that read the block and draw the links, with `block` as the
/// block (none: no block) and `route` as the screen open, then `expr` printed as JSON. An item left as
/// it is prints as "as it is", one hidden as "hidden".
fn menu_script(block: Option<&Json>, route: (&str, &str), expr: &str) -> String {
    let doc = match block {
        Some(b) => format!("const document = {{ getElementById: (id) => id === 'lf-menu' ? {{ textContent: {} }} : null }};", serde_json::to_string(&b.to_string()).unwrap()),
        None => "const document = { getElementById: () => null };".to_string(),
    };
    let lines = ["const esc = (s)", "const MENU_BLOCK = ", "const MENU = ", "const plainAddr = ", "const menuHref = ", "const insideKey = ", "const linkOk = ", "const linkHref = ", "const menuIcon = ", "const menuRow = ", "const menuHtml = ", "const ITEMS = ", "const pageItem = ", "const connectTo = ", "const connectLink = ", "const appConnectCard = "].map(page_line).join("\n");
    format!(
        "{}\nconst icon = (g) => '<svg>' + g + '</svg>';\nconst GLYPHS = {{ globe: 1, people: 1, receipt: 1, gear: 1 }};\nlet route = {{ screen: {:?}, arg: {:?} }};\n{}\nconst show = (x) => x === undefined ? 'as it is' : x === null ? 'hidden' : x;\nconsole.log(JSON.stringify({}));\n",
        doc, route.0, route.1, lines, expr
    )
}

/// What node printed, as JSON; `None` when there is no node.
fn node(script: &str) -> Option<Json> {
    let has_node = std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        return None;
    }
    let out = std::process::Command::new("node").arg("-e").arg(script).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    Some(serde_json::from_slice(&out.stdout).unwrap())
}

/// The page draws the group after Use, as text, and an address it would not take is left out even if
/// the block somehow held one. Run in node when there is one.
#[test]
fn the_page_draws_the_links_as_text_after_use() {
    let nav = page_snippet("function renderNav(){", "\n}");
    let (use_at, menu_at) = (nav.find("'<h4>Use</h4>'").unwrap(), nav.find("h += menuHtml();").unwrap());
    assert!(use_at < menu_at && menu_at < nav.find("navhint").unwrap(), "after Use, before the hint: {}", nav);
    let block = json!({ "groups": [
        { "name": "Your <b>account</b>", "links": [
            { "label": "<img src=x onerror=alert(1)>", "href": "/account/billing?a=1&b=2" },
            { "label": "Quoted", "href": "/account/billing?b=\"2\"" },
            { "label": "Bad", "href": "javascript:alert(1)" },
            { "label": "Also bad", "href": "//evil.example" },
            { "label": "Wiki", "href": "https://wiki.example.com/x" }
        ] },
        { "name": "Empty", "links": [{ "label": "Bad", "href": "data:text/html,x" }] }
    ] });
    let Some(Json::String(html)) = node(&menu_script(Some(&block), ("home", ""), "menuHtml()")) else {
        return;
    };
    assert!(html.contains("<h4>Your &lt;b&gt;account&lt;/b&gt;</h4>"), "{}", html);
    assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;") && !html.contains("<img"), "{}", html);
    assert!(!html.contains("Quoted"), "an address the server would refuse is left out: {}", html);
    assert!(html.contains("<a class=\"step\" href=\"/account/billing?a=1&amp;b=2\" title=\"&lt;img src=x onerror=alert(1)&gt;\"><span class=\"lead\"><svg>globe</svg></span>"), "drawn as in 0.4.11: {}", html);
    assert!(html.contains("href=\"https://wiki.example.com/x\""), "{}", html);
    assert!(!html.contains("javascript:") && !html.contains("evil.example") && !html.contains("data:"), "{}", html);
    assert!(!html.contains("Empty"), "a group with no link it takes is not drawn: {}", html);
    // no menu block: nothing drawn, and every item as it is
    let none = node(&menu_script(None, ("home", ""), "[menuHtml(), show(pageItem('how_to_use')), show(pageItem('agents')), show(pageItem('connect_agent'))]")).unwrap();
    assert_eq!(none, json!(["", "as it is", "as it is", "as it is"]));
}

/// Links that open inside the page (#136) carry the name the page's address calls them by: made from the
/// label, shared by links to one address, numbered when another address has it already. A link that
/// leaves the page is written as in 0.4.11. Only a page with an inside link lets a frame in it show this
/// site, and this site alone.
#[test]
fn an_inside_link_has_a_name_in_the_address_and_its_frame_shows_this_site_alone() {
    let s = shop();
    let opts = options()
        .menu("Your account", [("Workspaces", "inside:/_app/workspaces"), ("Billing", " inside:/_app/billing?tab=plan&x=%20y"), ("Help", "https://wiki.example.com/x")])
        .menu("More", [("Plan & billing", "inside:/_app/billing?tab=plan&x=%20y"), ("Billing", "inside:/_app/old-billing"), ("請求", "inside:/_app/ja"), ("Sign out", "/account/sign-out")]);
    let server = Server::start(&s.0, &opts).unwrap();
    let (head, page) = page_with_head(&server);
    let (block, without) = block_of(&page);
    assert!(without == plain_page(), "nothing else in the page changed");
    assert!(!block.contains('<') && !block.contains('>') && !block.contains('&'), "{}", block);
    let menu: Json = serde_json::from_str(&block).unwrap();
    assert_eq!(
        menu,
        json!({ "groups": [
            { "name": "Your account", "links": [
                { "label": "Workspaces", "href": "/_app/workspaces", "inside": "workspaces" },
                { "label": "Billing", "href": "/_app/billing?tab=plan&x=%20y", "inside": "billing" },
                { "label": "Help", "href": "https://wiki.example.com/x" }
            ] },
            { "name": "More", "links": [
                { "label": "Plan & billing", "href": "/_app/billing?tab=plan&x=%20y", "inside": "billing" },
                { "label": "Billing", "href": "/_app/old-billing", "inside": "billing-2" },
                { "label": "請求", "href": "/_app/ja", "inside": "page" },
                { "label": "Sign out", "href": "/account/sign-out" }
            ] }
        ] })
    );
    assert_eq!(csp(&head), "frame-ancestors 'none'; frame-src 'self'");
    assert!(head.contains("X-Frame-Options: DENY"), "nobody else frames the page: {}", head);
    server.stop().unwrap();
    // links that all leave the page: the headers as in 0.4.11
    let server = Server::start(&s.0, &options().menu("Help", [("Guide", "/help")])).unwrap();
    assert_eq!(csp(&page_with_head(&server).0), "frame-ancestors 'none'");
    server.stop().unwrap();
}

/// Inside takes a path on this site and nothing else: no other site, no `//`, no backslash, no scheme,
/// refused when the server starts with a sentence that says what is taken.
#[test]
fn inside_takes_a_path_on_this_site_alone() {
    let s = shop();
    for bad in ["inside:https://example.com/billing", "inside:HTTPS://example.com", "inside://evil.example/x", "inside:/\\evil.example", "inside:javascript:alert(1)", "inside:data:text/html,x", "inside:", "inside:billing", "inside:inside:/x", "inside: /x"] {
        let m = refused(Server::start(&s.0, &options().menu("Your account", [("Billing", bad)])));
        assert!(m.contains("\"Billing\" opens inside the page") && m.contains("path on this site"), "{:?}: {}", bad, m);
    }
    for (bad, why) in [("inside:/a b", "%20"), ("inside:/a\"b", "%20"), ("INSIDE:/x", "inside:/account")] {
        let m = refused(Server::start(&s.0, &options().menu("Your account", [("Billing", bad)])));
        assert!(m.contains("\"Billing\"") && m.contains(why), "{:?}: {}", bad, m);
    }
    // a `.` or `..` part, plain or written with %2e, which a browser resolves: /..//elsewhere is //elsewhere
    for bad in ["inside:/.//evil.com", "inside:/..//evil.com", "inside:/a/../b", "inside:/a/./b", "inside:/a/..", "inside:/%2e%2e//evil.com", "inside:/a/%2E./b", "inside:/a/.%2e?x=1"] {
        let m = refused(Server::start(&s.0, &options().menu("Your account", [("Billing", bad)])));
        assert!(m.contains("\"Billing\" opens inside the page") && m.contains("without `.` or `..` parts"), "{:?}: {}", bad, m);
    }
    for good in ["inside:/", "inside:/_app/billing#plan", "inside:/.well-known/x", "inside:/a..b/c.d?x=/../y"] {
        let server = Server::start(&s.0, &options().menu("", [("Billing", good)])).unwrap_or_else(|e| panic!("{:?}: {:?}", good, e));
        let (block, _) = block_of(&page_of(&server));
        let menu: Json = serde_json::from_str(&block).unwrap();
        assert_eq!(menu["groups"][0]["links"][0], json!({ "label": "Billing", "href": &good["inside:".len()..], "inside": "billing" }));
        server.stop().unwrap();
    }
}

/// The page's own items (#137), by the names they keep: each the app's link, inside the page or not, or
/// hidden, in the same block after the groups. Nothing else in the page changes.
#[test]
fn the_pages_items_replaced_or_hidden_ride_in_the_block() {
    let s = shop();
    let opts = options().replace_item("how_to_use", "Connect AI", "inside:/_app/connect-ai").replace_item(" connect_agent ", "Connect AI", "inside:/_app/connect-ai").hide_item("agents");
    let server = Server::start(&s.0, &opts).unwrap();
    let (head, page) = page_with_head(&server);
    let (block, without) = block_of(&page);
    assert!(without == plain_page(), "nothing else in the page changed");
    let menu: Json = serde_json::from_str(&block).unwrap();
    assert_eq!(
        menu,
        json!({ "groups": [], "items": {
            "how_to_use": { "label": "Connect AI", "href": "/_app/connect-ai", "inside": "connect-ai" },
            "agents": null,
            "connect_agent": { "label": "Connect AI", "href": "/_app/connect-ai", "inside": "connect-ai" }
        } })
    );
    assert_eq!(csp(&head), "frame-ancestors 'none'; frame-src 'self'");
    server.stop().unwrap();
    // beside the menu: one address, one name, whichever names it first
    let opts = options().menu("Your account", [("Connect your AI", "inside:/_app/connect-ai")]).replace_item("how_to_use", "Connect AI", "inside:/_app/connect-ai").replace_item("connect_agent", "Docs", "https://docs.example.com/connect");
    let server = Server::start(&s.0, &opts).unwrap();
    let menu: Json = serde_json::from_str(&block_of(&page_of(&server)).0).unwrap();
    assert_eq!(menu["groups"][0]["links"][0]["inside"], "connect-your-ai");
    assert_eq!(menu["items"], json!({ "how_to_use": { "label": "Connect AI", "href": "/_app/connect-ai", "inside": "connect-your-ai" }, "connect_agent": { "label": "Docs", "href": "https://docs.example.com/connect" } }));
    server.stop().unwrap();
    // an item that leaves the page: the headers as in 0.4.11
    let server = Server::start(&s.0, &options().hide_item("how_to_use").replace_item("connect_agent", "Docs", "/docs/connect")).unwrap();
    assert_eq!(csp(&page_with_head(&server).0), "frame-ancestors 'none'");
    server.stop().unwrap();
}

/// An item the page doesn't have, or one named twice, is refused when the server starts, and so is a
/// link a menu link couldn't be.
#[test]
fn an_item_the_page_does_not_have_or_named_twice_is_refused_at_start() {
    let s = shop();
    for name in ["settings", "How to use it", "", "AGENTS", "connect-agent", "usage"] {
        let m = refused(Server::start(&s.0, &options().hide_item(name)));
        assert!(m.contains("no item") && m.contains("how_to_use, agents, connect_agent"), "{:?}: {}", name, m);
        let m = refused(Server::start(&s.0, &options().replace_item(name, "Connect AI", "/x")));
        assert!(m.contains("no item"), "{:?}: {}", name, m);
    }
    let m = refused(Server::start(&s.0, &options().hide_item("agents").replace_item("agents", "Connect AI", "/x")));
    assert!(m.contains("`agents`") && m.contains("twice"), "{}", m);
    for (label, address, why) in [("", "/x", "needs a label"), ("Connect AI", "javascript:alert(1)", "path on this site"), ("Connect AI", "inside:https://example.com", "opens inside the page"), ("x".repeat(41).as_str(), "/x", "longer than 40"), ("Connect\nAI", "/x", "control character")] {
        let m = refused(Server::start(&s.0, &options().replace_item("how_to_use", label, address)));
        assert!(m.contains(why), "{:?} {:?}: {}", label, address, m);
    }
}

/// The page draws an inside link as an address of its own (`#app/billing`), marked while it is open, and
/// never one whose address isn't a path here or whose name could be anything but letters, digits and
/// dashes; an item is the app's link, hidden, or as it was. A link it can't use hides the item rather than
/// bring the page's own back. Run in node when there is one.
#[test]
fn the_page_draws_inside_links_and_the_apps_items() {
    for line in ["const ca = pageItem('connect_agent');", "${ca === undefined ? `<button type=\"button\" class=\"lnk\" id=\"ft-connect\"", "const it = ITEM_OF[k] && pageItem(ITEM_OF[k]); return it === null || (k === 'data' && !SQL_BUILD()) || (k === 'usage' && !it) ? '' : it ? menuRow(it, g) : row(", "if (O && pageItem('connect_agent') === undefined) out.push({ label: 'Copy the MCP command'", "app: renderApp }[route.screen]"] {
        assert!(PAGE.contains(line), "the page has `{}`", line);
    }
    let app = page_snippet("function renderApp(v){", "\n}");
    assert!(app.contains("sandbox=\"${APP_SANDBOX}\"") && app.contains("src=\"${esc(l.href)}\"") && app.contains("if (was && was.dataset.key === l.inside && !was.hidden) return;"), "{}", app);
    assert!(!PAGE.contains("addEventListener('message'") && !PAGE.contains("onmessage"), "the page listens to nothing a frame sends");
    let block = json!({ "groups": [{ "name": "Your account", "links": [
        { "label": "Billing", "href": "/_app/billing", "inside": "billing" },
        { "label": "Elsewhere", "href": "https://pay.example.com", "inside": "pay" },
        { "label": "Odd name", "href": "/_app/x", "inside": "x\" onclick=\"alert(1)" },
        { "label": "Far", "href": "//evil.example", "inside": "far" },
        { "label": "Help", "href": "/help" }
    ] }], "items": {
        "how_to_use": { "label": "Connect <AI>", "href": "/_app/connect-ai", "inside": "connect-ai" },
        "agents": null,
        "connect_agent": { "label": "Bad", "href": "javascript:alert(1)" }
    } });
    let Some(got) = node(&menu_script(Some(&block), ("app", "billing"), "[menuHtml(), show(pageItem('how_to_use')), show(pageItem('agents')), show(pageItem('connect_agent')), show(pageItem('settings')), linkHref(pageItem('how_to_use')), menuRow(pageItem('how_to_use'), 'chat')]")) else {
        return;
    };
    let html = got[0].as_str().unwrap();
    assert!(html.contains("<a class=\"step active\" aria-current=\"page\" href=\"#app/billing\" title=\"Billing\"><span class=\"lead\"><svg>globe</svg></span>"), "{}", html);
    assert!(html.contains("<a class=\"step\" href=\"/help\" title=\"Help\">"), "{}", html);
    assert!(!html.contains("pay.example.com") && !html.contains("onclick") && !html.contains("evil.example") && !html.contains("Odd name") && !html.contains("Elsewhere"), "{}", html);
    assert_eq!(got[1]["inside"], "connect-ai");
    assert_eq!((got[2].as_str(), got[3].as_str(), got[4].as_str()), (Some("hidden"), Some("hidden"), Some("as it is")));
    assert_eq!(got[5], "#app/connect-ai");
    assert_eq!(got[6], "<a class=\"step\" href=\"#app/connect-ai\" title=\"Connect &lt;AI&gt;\"><span class=\"lead\"><svg>chat</svg></span><span class=\"t\">Connect &lt;AI&gt;</span><span class=\"st\"></span></a>", "in the item's place, with its icon, not marked on another screen");
    // the page's own checks are the server's: a tab or a line break (which a browser drops), and a `.` or `..` part inside
    let checks = node(&menu_script(None, ("home", ""), r#"[menuHref("/\t/evil.com"), menuHref("/\n/evil.com"), menuHref("https:/\t/evil.com"), menuHref("/a b"), menuHref("/help?x=1"), menuHref("/..//evil.com"), insideKey({ href: "/..//evil.com", inside: "x" }), insideKey({ href: "/a/%2E%2e/b", inside: "x" }), insideKey({ href: "/./x", inside: "x" }), insideKey({ href: "/\t/evil.com", inside: "x" }), insideKey({ href: "/a..b/.well-known?x=/../", inside: "x" })]"#)).unwrap();
    assert_eq!(checks, json!(["", "", "", "", "/help?x=1", "/..//evil.com", "", "", "", "", "x"]), "a link that leaves the page is taken as in 0.4.11 when it is plain ASCII");
}

/// Where "how to connect an agent" leads (#137): Lorefile's Agents, the app's connect_agent link (else its
/// agents one), or nowhere when the app hid it; and somebody the app signed in is shown the app's way on
/// the Agents screen, as in Settings, never Lorefile's own tokens. Run in node when there is one.
#[test]
fn how_to_connect_follows_the_apps_items() {
    for line in ["const connect = PERSON() ? (BY_APP() ? appConnectCard() : myAiCard()) : `", "${connectLink('How to connect an agent')}", "ag === undefined ? 'See agents' : ag ? esc(ag.label) : '', ag === undefined ? \"go('agents')\" : \"openLink(pageItem('agents'))\"", "closeDrawer(); f.remove(); render(); });"] {
        assert!(PAGE.contains(line), "the page has `{}`", line);
    }
    let expr = "[connectLink('How to connect an agent'), appConnectCard()]";
    let Some(none) = node(&menu_script(None, ("home", ""), expr)) else {
        return;
    };
    assert_eq!(none[0], "<button type=\"button\" class=\"lnk\" onclick=\"go('agents')\">How to connect an agent</button>");
    assert_eq!(none[1], "<div class=\"card\"><b>Connect my AI</b><div class=\"hint\">Your AI apps connect through the app you signed in with.</div></div>");
    let link = json!({ "label": "Connect <AI>", "href": "/_app/connect-ai", "inside": "connect-ai" });
    let both = node(&menu_script(Some(&json!({ "groups": [], "items": { "connect_agent": link, "agents": { "label": "Agents", "href": "/_app/agents" } } })), ("home", ""), expr)).unwrap();
    assert_eq!(both[0], "<a href=\"#app/connect-ai\">Connect &lt;AI&gt;</a>");
    assert!(both[1].as_str().unwrap().ends_with("<div><a href=\"#app/connect-ai\">Connect &lt;AI&gt;</a></div></div>"), "{}", both[1]);
    let agents = node(&menu_script(Some(&json!({ "groups": [], "items": { "agents": { "label": "Agents here", "href": "https://app.example.com/agents" } } })), ("home", ""), expr)).unwrap();
    assert_eq!(agents[0], "<a href=\"https://app.example.com/agents\">Agents here</a>");
    let hidden = node(&menu_script(Some(&json!({ "groups": [], "items": { "agents": null } })), ("home", ""), expr)).unwrap();
    assert_eq!(hidden[0], "", "the app hid Agents and gave no connect_agent: no link to Lorefile's way");
    let shown_first = node(&menu_script(Some(&json!({ "groups": [], "items": { "agents": null, "connect_agent": link } })), ("home", ""), expr)).unwrap();
    assert_eq!(shown_first[0], "<a href=\"#app/connect-ai\">Connect &lt;AI&gt;</a>", "connect_agent first");
}

/// `lorefile serve --menu`: the program takes the same links, and refuses the same addresses before it starts.
#[cfg(feature = "cli")]
#[test]
fn the_program_takes_the_same_links_as_a_flag() {
    let s = shop();
    let run = |args: &[&str]| std::process::Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["--dir", s.0.to_str().unwrap(), "serve", "--port", "0", "--token", LOGIN, "--agent-token", AGENT]).args(args).output().unwrap();
    let out = run(&["--menu", "Help=javascript:alert(1)"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains("path on this site") && err.contains("https://"), "{}", err);
    let out = run(&["--menu", "no address here"]);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("LABEL=ADDRESS"));
    let many: Vec<String> = (0..21).flat_map(|i| ["--menu".to_string(), format!("L{}=/l/{}", i, i)]).collect();
    let out = run(&many.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("20 links at most"), "{}", String::from_utf8_lossy(&out.stderr));
    // inside (#136) and the page's own items (#137): taken, and the page carries them
    let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_lorefile"))
        .args(["--dir", s.0.to_str().unwrap(), "serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--token", LOGIN, "--agent-token", AGENT, "--no-oauth"])
        .args(["--menu", "Your account: Billing=inside:/_app/billing", "--menu", "Help=https://wiki.example.com/lorefile", "--replace-item", "how_to_use: Connect AI=inside:/_app/connect-ai", "--replace-item", "connect_agent: Docs=/docs/connect", "--hide-item", "agents"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while std::time::Instant::now() < deadline && TcpStream::connect(addr).is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let got = std::panic::catch_unwind(|| page_at(addr, &format!("/?token={}", LOGIN)));
    let _ = child.kill();
    let _ = child.wait();
    let (head, page) = got.expect("the program's page");
    let menu: Json = serde_json::from_str(&block_of(&page).0).unwrap();
    assert_eq!(
        menu,
        json!({ "groups": [
            { "name": "Your account", "links": [{ "label": "Billing", "href": "/_app/billing", "inside": "billing" }] },
            { "name": "Links", "links": [{ "label": "Help", "href": "https://wiki.example.com/lorefile" }] }
        ], "items": {
            "how_to_use": { "label": "Connect AI", "href": "/_app/connect-ai", "inside": "connect-ai" },
            "connect_agent": { "label": "Docs", "href": "/docs/connect" },
            "agents": null
        } })
    );
    assert_eq!(csp(&head), "frame-ancestors 'none'; frame-src 'self'");
    // inside (#136) and the page's own items (#137): the same refusals as the library's
    let out = run(&["--menu", "Your account: Billing=inside:https://pay.example.com"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains("opens inside the page") && err.contains("path on this site"), "{}", err);
    for (args, said) in [(&["--hide-item", "settings"][..], "how_to_use, agents, connect_agent"), (&["--menu", "Billing=inside:/..//evil.com"][..], "without `.` or `..` parts"), (&["--menu", "Bill\u{202E}gni=/x"][..], "U+202E"), (&["--replace-item", "connect_agent: Conn\u{200B}ect=/x"][..], "U+200B"), (&["--replace-item", "usage: Connect AI=/x"][..], "no item `usage`"), (&["--replace-item", "how_to_use Connect AI"][..], "ITEM: LABEL=ADDRESS"), (&["--replace-item", "how_to_use: Connect AI=javascript:x"][..], "path on this site"), (&["--hide-item", "agents", "--replace-item", "agents: Connect AI=inside:/x"][..], "twice")] {
        let out = run(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(said), "{:?}: {}", args, err);
    }
}

/// Where sign-ins are managed (0.4.21, the `team` item): an app's members page, which People's last line and
/// Settings link to, else Lorefile's own Settings › Team; and Data & SQL hidden by an app that wants no SQL page
/// (`data`). Run in node when there is one.
#[test]
fn the_team_item_links_people_to_the_apps_members_and_data_can_be_hidden() {
    let s = shop();
    let server = Server::start(&s.0, &options().replace_item("team", "Members", "inside:/_app/members?inside=1").hide_item("data")).unwrap();
    let menu: Json = serde_json::from_str(&block_of(&page_of(&server)).0).unwrap();
    assert_eq!(menu["items"], json!({ "team": { "label": "Members", "href": "/_app/members?inside=1", "inside": "members" }, "data": null }));
    server.stop().unwrap();
    // People's last line and Settings' card use it; Data & SQL follows the build and the app (SQL_ON)
    assert!(PAGE.contains("Who can sign in: ${teamLink('Settings › Team')}") && PAGE.contains("const t = pageItem('team');"));
    assert!(PAGE.contains("const SQL_ON = () => SQL_BUILD() && pageItem('data') === undefined;"));
    let team = page_line("const teamLink = ");
    let script = |block: Option<&Json>| format!("{}\n{}\nconsole.log(JSON.stringify([teamLink('Settings › Team')]));", menu_script(block, ("people", ""), "null").replace("console.log(JSON.stringify(null));", ""), team);
    let Some(apps) = node(&script(Some(&json!({ "groups": [], "items": { "team": { "label": "Members", "href": "/_app/members?inside=1", "inside": "members" } } })))) else {
        return;
    };
    assert_eq!(apps[0], "<a href=\"#app/members\">Members ›</a>");
    let own = node(&script(None)).unwrap();
    assert!(own[0].as_str().unwrap().contains("go('settings')") && own[0].as_str().unwrap().contains("Settings › Team"), "{}", own);
    let hidden = node(&script(Some(&json!({ "groups": [], "items": { "team": null } })))).unwrap();
    assert_eq!(hidden[0], "");
}

/// A menu link may name its icon (0.4.24, `ServeOptions::menu_with_icons`): one of the page's own glyphs,
/// carried in the block beside its label. A link without one (`menu`, or an empty name) has no `icon`, so
/// the page draws the globe as before, and both calls add to one menu.
#[test]
fn a_menu_link_may_name_its_icon() {
    let s = shop();
    let opts = options()
        .menu_with_icons("Your account", [("Members", "inside:/account/members", "people"), ("Billing", "/account/billing", " receipt "), ("Workspaces", "/account/workspaces", "")])
        .menu("Your account", [("Sign out", "/account/sign-out")]);
    let server = Server::start(&s.0, &opts).unwrap();
    let (block, without) = block_of(&page_of(&server));
    assert!(without == plain_page(), "nothing else in the page changed");
    let menu: Json = serde_json::from_str(&block).unwrap();
    assert_eq!(
        menu,
        json!({ "groups": [{ "name": "Your account", "links": [
            { "label": "Members", "href": "/account/members", "inside": "members", "icon": "people" },
            { "label": "Billing", "href": "/account/billing", "icon": "receipt" },
            { "label": "Workspaces", "href": "/account/workspaces" },
            { "label": "Sign out", "href": "/account/sign-out" }
        ] }] })
    );
    server.stop().unwrap();
}

/// An icon the page doesn't have is refused at start, with a sentence that names the link and lists the
/// icons it may have; each of those is one of the page's glyphs. So only those words reach the page's
/// `<use href="#g-…">`.
#[test]
fn an_icon_the_page_does_not_have_is_refused_at_start() {
    let s = shop();
    let mut listed = String::new();
    for bad in ["recept", "Receipt", "g-people", "people\"", "<script>", "people receipt", "../people", "panel", "__proto__", "constructor", "globe\u{200B}"] {
        let m = refused(Server::start(&s.0, &options().menu_with_icons("Your account", [("Billing", "/account/billing", bad)])));
        assert!(m.contains("the menu link \"Billing\"") && m.contains("which the page doesn't have"), "{:?}: {}", bad, m);
        listed = m.split_once("a menu link's icon is one of ").map(|(_, l)| l.to_string()).unwrap_or_default();
    }
    let names: Vec<&str> = listed.split(", ").collect();
    assert!(names.len() > 30 && names.contains(&"people") && names.contains(&"receipt") && names.contains(&"gear") && names.contains(&"home") && names.contains(&"close") && names.contains(&"globe"), "{}", listed);
    let glyphs = page_snippet("const GLYPHS = {", "\n};");
    for name in names {
        assert!(glyphs.contains(&format!("\n  {}: '", name)) || glyphs.contains(&format!("\n  '{}': '", name)), "`{}` is one of the page's glyphs", name);
        assert!(name.chars().all(|c| c.is_ascii_lowercase() || c == '-'), "{}", name);
    }
    // the label and the address are still checked first, as `menu` checks them
    let m = refused(Server::start(&s.0, &options().menu_with_icons("", [("Help", "javascript:alert(1)", "people")])));
    assert!(m.contains("path on this site"), "{}", m);
}

/// The page draws a link's own icon when it is one of its glyphs, and the globe for any other word, even
/// if the block somehow held one. Run in node when there is one.
#[test]
fn the_page_draws_a_links_own_icon_or_the_globe() {
    let block = json!({ "groups": [{ "name": "Your account", "links": [
        { "label": "Members", "href": "/account/members", "icon": "people" },
        { "label": "Billing", "href": "/account/billing", "icon": "receipt" },
        { "label": "None", "href": "/a" },
        { "label": "Unknown", "href": "/b", "icon": "nope" },
        { "label": "Proto", "href": "/c", "icon": "constructor" },
        { "label": "Quote", "href": "/d", "icon": "people\"><script>" },
        { "label": "Number", "href": "/e", "icon": 7 }
    ] }] });
    let Some(Json::String(html)) = node(&menu_script(Some(&block), ("home", ""), "menuHtml()")) else {
        return;
    };
    let lead = |label: &str| html.split(&format!("title=\"{}\"><span class=\"lead\">", label)).nth(1).and_then(|r| r.split("</span>").next()).unwrap_or_default().to_string();
    assert_eq!(lead("Members"), "<svg>people</svg>", "{}", html);
    assert_eq!(lead("Billing"), "<svg>receipt</svg>", "{}", html);
    for other in ["None", "Unknown", "Proto", "Quote", "Number"] {
        assert_eq!(lead(other), "<svg>globe</svg>", "{}: {}", other, html);
    }
    assert!(!html.contains("<script"), "{}", html);
}
