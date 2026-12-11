//! Menu links an app can add to the page (#112). An app that runs Lorefile inside it gives a group and
//! links (`ServeOptions::menu`, `lorefile serve --menu`), and the page draws them after Use on every
//! screen. Only a path on the same site or an `https://` address is taken, every part is written as
//! text, and without links the page is byte for byte the file it was. The space is made up.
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
    let path = server.login_url().splitn(4, '/').nth(3).map(|p| format!("/{}", p)).unwrap();
    let (s, head, _) = http(server.addr(), &path, &[]);
    assert_eq!(s, 303, "{}", head);
    let cookie = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("Set-Cookie")).map(|(_, v)| v.trim().split(';').next().unwrap().to_string())).unwrap();
    let (s, _, body) = http(server.addr(), "/", &[("Cookie", &cookie)]);
    assert_eq!(s, 200);
    body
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
    let page = page_of(&server);
    assert!(page == PAGE, "the page changed without a menu");
    assert!(!page.contains("lf-menu\">"));
    server.stop().unwrap();
}

#[test]
fn the_apps_links_ride_in_one_block_before_head_in_the_order_given() {
    let s = shop();
    let opts = options().menu("Your account", [("Workspaces", "/account/workspaces"), ("Billing", "https://billing.example.com/acme?tab=invoices&year=2026")]).menu("Help", [("Guide", "/help")]).menu("Your account", [("Sign out", "/account/sign-out")]);
    let server = Server::start(&s.0, &opts).unwrap();
    let page = page_of(&server);
    let (block, without) = block_of(&page);
    assert!(without == PAGE, "nothing else in the page changed");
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
    for (group, label, why) in [("Your account", "", "needs a label"), ("Your account", "a label far longer than forty characters is", "longer than 40"), ("Your\naccount", "Billing", "control character"), ("x".repeat(41).as_str(), "Billing", "longer than 40")] {
        let m = refused(Server::start(&s.0, &options().menu(group, [(label, "/account")])));
        assert!(m.contains(why), "{:?}: {}", label, m);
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

/// The page draws the group after Use, as text, and an address it would not take is left out even if
/// the block somehow held one. Run in node when there is one.
#[test]
fn the_page_draws_the_links_as_text_after_use() {
    let nav = page_snippet("function renderNav(){", "\n}");
    let (use_at, menu_at) = (nav.find("'<h4>Use</h4>'").unwrap(), nav.find("h += menuHtml();").unwrap());
    assert!(use_at < menu_at && menu_at < nav.find("navhint").unwrap(), "after Use, before the hint: {}", nav);
    let has_node = std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        return;
    }
    let block = json!({ "groups": [
        { "name": "Your <b>account</b>", "links": [
            { "label": "<img src=x onerror=alert(1)>", "href": "/account/billing?a=1&b=\"2\"" },
            { "label": "Bad", "href": "javascript:alert(1)" },
            { "label": "Also bad", "href": "//evil.example" },
            { "label": "Wiki", "href": "https://wiki.example.com/x" }
        ] },
        { "name": "Empty", "links": [{ "label": "Bad", "href": "data:text/html,x" }] }
    ] });
    let script = format!(
        "const document = {{ getElementById: (id) => id === 'lf-menu' ? {{ textContent: {} }} : null }};\n{}\nconst icon = () => '<svg></svg>';\n{}\n{}\n{}\nconsole.log(JSON.stringify(menuHtml()));\n",
        serde_json::to_string(&block.to_string()).unwrap(),
        page_snippet("const esc = (s)", "}[c]));"),
        page_snippet("const MENU = (() =>", "})();"),
        page_snippet("const menuHref = (h) =>", ": '';"),
        page_snippet("const menuHtml = () =>", ".join('');\n"),
    );
    let out = std::process::Command::new("node").arg("-e").arg(&script).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let html: String = serde_json::from_slice(&out.stdout).unwrap();
    assert!(html.contains("<h4>Your &lt;b&gt;account&lt;/b&gt;</h4>"), "{}", html);
    assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;") && !html.contains("<img"), "{}", html);
    assert!(html.contains("href=\"/account/billing?a=1&amp;b=&quot;2&quot;\""), "{}", html);
    assert!(html.contains("href=\"https://wiki.example.com/x\""), "{}", html);
    assert!(!html.contains("javascript:") && !html.contains("evil.example") && !html.contains("data:"), "{}", html);
    assert!(!html.contains("Empty"), "a group with no link it takes is not drawn: {}", html);
    // no menu block: nothing drawn
    let none = format!("const document = {{ getElementById: () => null }};\n{}\nconst icon = () => '';\n{}\n{}\n{}\nconsole.log(JSON.stringify(menuHtml()));\n", page_snippet("const esc = (s)", "}[c]));"), page_snippet("const MENU = (() =>", "})();"), page_snippet("const menuHref = (h) =>", ": '';"), page_snippet("const menuHtml = () =>", ".join('');\n"));
    let out = std::process::Command::new("node").arg("-e").arg(&none).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "\"\"");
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
}
