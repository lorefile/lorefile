//! The Entities list folds by area (0.4.28): each area's heading and each sub-area's is a button that folds it or
//! opens it, with a chevron and how many entities are in it; a folded one still shows the orange count of fields with
//! no plain words in it; what is folded is kept per space in the browser; opening an entity opens its area. The server
//! counts every area (`groups=1`) and leaves a folded area's entities out of the rows (`fold=`), so a large space pages
//! only what is open and a folded heading's numbers are right however long the list. The space is made up: Acme.
#![cfg(feature = "serve")]

#[path = "support/synth.rs"]
mod synth;

use lorefile::{ServeOptions, Server};
use serde_json::Value as Json;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const PAGE: &str = include_str!("../src/ui/index.html");
const LOGIN: &str = "entity-folds-login-0123456789abcdefghijklm";

struct Acme(PathBuf);
impl Drop for Acme {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Acme: Sales (Customer, Order and a retired Deal) with a sub-area Sales / Leads (Lead, Prospect), Ops (Warehouse),
/// an older flat area "Ops / Night" that ontology.yaml does not declare under Ops (Shift), and Note in no area.
/// Fields with no plain words: Order 2, Lead 1, Prospect 3, Warehouse 1.
fn acme() -> Acme {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-entity-folds-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    let w = |rel: &str, text: &str| {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    w("ontology.yaml", "name: acme\nformat: 5\nareas:\n  - name: Sales\n    description: Who buys.\n    entities: [Customer, Order, Deal]\n    areas:\n      - name: Leads\n        description: Who might buy.\n  - name: Ops\n    description: Where things are.\n    entities: [Warehouse]\n  - name: Ops / Night\n    description: The night shift, an older flat area.\n    entities: [Shift]\n");
    let ent = |name: &str, area: &str, said: usize, unsaid: usize| {
        let mut s = format!("entity: {}\n{}description: One {}.\nproperties:\n  {}_id: {{ type: string, key: true, description: Its id. }}\n", name, area, name.to_lowercase(), name.to_lowercase());
        for i in 0..said {
            s.push_str(&format!("  said_{}: {{ type: string, description: Something said. }}\n", i));
        }
        for i in 0..unsaid {
            s.push_str(&format!("  unsaid_{}: {{ type: string }}\n", i));
        }
        s
    };
    w("types/customer.yaml", &ent("Customer", "", 1, 0));
    w("types/order.yaml", &ent("Order", "", 1, 2));
    w("types/deal.yaml", "entity: Deal\ndescription: What sales called an order, before orders.\nproperties:\n  deal_id: { type: string, key: true, description: Its id. }\nretired: { since: 2026-11-03, use: Order }\n");
    w("types/lead.yaml", &ent("Lead", "area: Sales / Leads\n", 0, 1));
    w("types/prospect.yaml", &ent("Prospect", "area: Sales / Leads\n", 0, 3));
    w("types/warehouse.yaml", &ent("Warehouse", "", 2, 1));
    w("types/shift.yaml", &ent("Shift", "", 1, 0));
    w("types/note.yaml", &ent("Note", "", 0, 0));
    Acme(dir)
}

fn http(addr: SocketAddr, path: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let req = format!("GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nAuthorization: Bearer {}\r\nX-Lorefile: page\r\n\r\n", path, addr.port(), LOGIN);
    s.write_all(req.as_bytes()).unwrap();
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

fn get(server: &Server, path: &str) -> Json {
    let (code, body) = http(server.addr(), path);
    assert_eq!(code, 200, "{}: {}", path, body);
    serde_json::from_str(&body).unwrap_or_else(|_| panic!("{}: {}", path, body))
}

/// `fold=` as the page sends it: a JSON list, written into the address.
fn fold(areas: &[&str]) -> String {
    let j = serde_json::to_string(areas).unwrap();
    j.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

fn names(j: &Json) -> Vec<String> {
    j["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect()
}

fn groups(j: &Json) -> Vec<(String, u64, u64)> {
    j["groups"].as_array().unwrap().iter().map(|g| (g["group"].as_str().unwrap().to_string(), g["count"].as_u64().unwrap(), g["gaps"].as_u64().unwrap())).collect()
}

fn marks(j: &Json) -> Vec<(String, u64)> {
    j["folded"].as_array().unwrap().iter().map(|m| (m["group"].as_str().unwrap().to_string(), m["at"].as_u64().unwrap())).collect()
}

/// The server's half: every area counted in the list's order with its fields with no plain words, and a folded
/// area's entities left out of the rows and the total, with where its heading sits. A folded area takes its declared
/// sub-areas (an older flat "Ops / Night" stays), a retired entity goes with its area, and the words are case-blind.
#[test]
fn the_server_counts_every_area_and_leaves_out_what_is_folded() {
    let a = acme();
    let server = Server::start(&a.0, &ServeOptions::new().login_token(LOGIN)).unwrap();
    let all = get(&server, "/api/list?kind=entity&groups=1");
    // by area in ontology.yaml's order, each sub-area after its area, a retired one last, then what is in no area
    assert_eq!(names(&all), ["Customer", "Order", "Lead", "Prospect", "Warehouse", "Shift", "Note", "Deal"]);
    assert_eq!(all["total"], 8);
    let want = |v: &[(&str, u64, u64)]| v.iter().map(|(g, n, gaps)| (g.to_string(), *n, *gaps)).collect::<Vec<_>>();
    assert_eq!(groups(&all), want(&[("Sales", 3, 2), ("Sales / Leads", 2, 4), ("Ops", 1, 1), ("Ops / Night", 1, 0), ("Other", 1, 0)]), "{}", all);
    assert!(all.get("folded").is_none() && all.get("outside").is_none(), "{}", all);
    // the rows themselves still say their group and their own count, as before
    let order = &all["rows"][1];
    assert_eq!((order["group"].as_str(), order["fields"].as_u64(), order["described"].as_u64()), (Some("Sales"), Some(4), Some(2)));

    // a sub-area folded: its two entities leave the rows, its heading sits where Lead was
    let leads = get(&server, &format!("/api/list?kind=entity&groups=1&fold={}", fold(&["Sales / Leads"])));
    assert_eq!(names(&leads), ["Customer", "Order", "Warehouse", "Shift", "Note", "Deal"]);
    assert_eq!(leads["total"], 6);
    assert_eq!(marks(&leads), [("Sales / Leads".to_string(), 2)]);
    assert_eq!(groups(&leads), groups(&all), "every area still counted, folded or not");

    // an area folded takes its sub-areas, and its retired Deal listed last; one heading for both folds; any case
    for f in [fold(&["Sales"]), fold(&["Sales", "Sales / Leads"]), fold(&["sales"])] {
        let sales = get(&server, &format!("/api/list?kind=entity&fold={}", f));
        assert_eq!(names(&sales), ["Warehouse", "Shift", "Note"], "{}", f);
        assert_eq!(marks(&sales), [("Sales".to_string(), 0)], "{}", f);
        assert!(sales.get("groups").is_none(), "groups only when asked: {}", sales);
    }
    // an older flat area named "Ops / Night" is its own: folding Ops leaves it
    let ops = get(&server, &format!("/api/list?kind=entity&fold={}", fold(&["Ops"])));
    assert_eq!(names(&ops), ["Customer", "Order", "Lead", "Prospect", "Shift", "Note", "Deal"]);
    assert_eq!(marks(&ops), [("Ops".to_string(), 4)]);
    // what is in no area folds as Other
    let other = get(&server, &format!("/api/list?kind=entity&fold={}", fold(&["Other", "Ops / Night"])));
    assert_eq!(marks(&other), [("Ops / Night".to_string(), 5), ("Other".to_string(), 5)]);
    // a page further on: the marks are places in the whole open list, the total what is open
    let page = get(&server, &format!("/api/list?kind=entity&offset=2&limit=2&fold={}", fold(&["Sales / Leads", "Ops"])));
    assert_eq!((names(&page), page["total"].as_u64()), (vec!["Shift".to_string(), "Note".to_string()], Some(5)));
    assert_eq!(marks(&page), [("Sales / Leads".to_string(), 2), ("Ops".to_string(), 2)]);
    // everything folded: no rows, every heading at the top
    let none = get(&server, &format!("/api/list?kind=entity&fold={}", fold(&["Sales", "Ops", "Ops / Night", "Other"])));
    assert_eq!((none["total"].as_u64(), none["rows"].as_array().unwrap().len()), (Some(0), 0));
    assert_eq!(marks(&none).iter().map(|(g, at)| format!("{}@{}", g, at)).collect::<Vec<_>>(), ["Sales@0", "Ops@0", "Ops / Night@0", "Other@0"]);
    // where an entity sits counts the open rows only
    assert_eq!(get(&server, &format!("/api/list?kind=entity&count=1&at=Note&fold={}", fold(&["Sales"])))["at"], 2);
    // an unknown area folds nothing; a fold that is not a list says how to write one
    assert_eq!(get(&server, &format!("/api/list?kind=entity&fold={}", fold(&["Nowhere"])))["total"], 8);
    let (code, body) = http(server.addr(), "/api/list?kind=entity&fold=Sales");
    assert!(code >= 400 && body.contains("fold is a list of the areas to fold"), "{} {}", code, body);
    server.stop().unwrap();
}

/// At about 1,100 entities in 13 areas and their sub-areas, the counts add up to every entity and match the rows,
/// a folded area leaves exactly its own entities out (its heading where they began), and with every area folded
/// nothing is listed and the headings are all there is: no page of rows to fetch for a folded area.
#[test]
fn folding_holds_at_a_thousand_entities() {
    let made = synth::airport3(1.0, 11);
    let server = Server::start(&made.dir, &ServeOptions::new().login_token(LOGIN)).unwrap();
    let whole = get(&server, "/api/list?kind=entity&groups=1&limit=500");
    let n = whole["total"].as_u64().unwrap() as usize;
    assert!(n > 1000, "{} entities", n);
    let gs = groups(&whole);
    assert_eq!(gs.iter().map(|g| g.1 as usize).sum::<usize>(), n, "every entity in one group");
    // the rows, page by page, come group by group as `groups` lists them (a retired one aside)
    let mut rows: Vec<Json> = Vec::new();
    let mut off = 0;
    while off < n {
        rows.extend(get(&server, &format!("/api/list?kind=entity&offset={}&limit=500", off))["rows"].as_array().unwrap().clone());
        off += 500;
    }
    assert_eq!(rows.len(), n);
    for (g, count, gaps) in &gs {
        let mine: Vec<&Json> = rows.iter().filter(|r| r["group"].as_str() == Some(g)).collect();
        assert_eq!(mine.len() as u64, *count, "{}", g);
        let unsaid: u64 = mine.iter().map(|r| r["fields"].as_u64().unwrap() - r["described"].as_u64().unwrap()).sum();
        assert_eq!(unsaid, *gaps, "{}: the gaps are the rows' own orange counts added up", g);
    }
    // one top area with sub-areas folded: its entities (and its sub-areas') leave, its heading sits where they began
    let tops: Vec<String> = gs.iter().map(|g| g.0.split(" / ").next().unwrap().to_string()).fold(Vec::new(), |mut v, t| {
        if !v.contains(&t) {
            v.push(t);
        }
        v
    });
    assert!(tops.len() >= 10, "{:?}", tops);
    let t = gs.iter().find(|g| g.0.contains(" / ")).map(|g| g.0.split(" / ").next().unwrap().to_string()).unwrap();
    let inside: u64 = gs.iter().filter(|g| g.0 == t || g.0.starts_with(&format!("{} / ", t))).map(|g| g.1).sum();
    let before = rows.iter().position(|r| r["group"].as_str().map(|g| g == t || g.starts_with(&format!("{} / ", t))).unwrap_or(false)).unwrap();
    let folded = get(&server, &format!("/api/list?kind=entity&groups=1&limit=500&fold={}", fold(&[&t])));
    assert_eq!(folded["total"].as_u64().unwrap(), n as u64 - inside);
    assert_eq!(marks(&folded), [(t.clone(), before as u64)]);
    assert!(names(&folded).iter().all(|x| rows.iter().find(|r| r["name"].as_str() == Some(x)).map(|r| { let g = r["group"].as_str().unwrap(); g != t && !g.starts_with(&format!("{} / ", t)) }).unwrap()));
    assert_eq!(groups(&folded), gs, "the counts stay whole");
    // every top area folded: nothing to page, one heading each
    let refs: Vec<&str> = tops.iter().map(String::as_str).collect();
    let shut = get(&server, &format!("/api/list?kind=entity&fold={}", fold(&refs)));
    assert_eq!((shut["total"].as_u64(), shut["next"].clone()), (Some(0), Json::Null));
    assert_eq!(marks(&shut).iter().map(|m| m.0.clone()).collect::<Vec<_>>(), tops);
    server.stop().unwrap();
}

/// A function of the page, from its first line to the next one that starts a function at the left margin.
fn function(name: &str) -> &'static str {
    let a = PAGE.find(&format!("function {}(", name)).unwrap_or_else(|| panic!("no function {}", name));
    let a = PAGE[..a].rfind('\n').map(|i| i + 1).unwrap_or(a);
    let rest = &PAGE[a + 1..];
    let b = ["\nfunction ", "\nasync function ", "\nconst ", "\nlet ", "\n// "].iter().filter_map(|m| rest.find(m)).min().unwrap_or(rest.len());
    &PAGE[a..a + 1 + b]
}

/// The page's half: each heading is a button with `aria-expanded`, a chevron and its count, the orange count only
/// when folded; the list asks for the counts and sends what is folded (nothing while a filter is typed); what is
/// folded is kept per space; arriving at an entity opens its area; a fold draws the list column again, not the page.
#[test]
fn the_page_folds_each_area_heading() {
    let index = function("entIndex");
    // the list asks for every area's count and sends the folded ones, none of either while a filter is typed
    assert!(index.contains("listUrl('entity', { q, groups: q ? '' : 1, fold: F.length ? JSON.stringify(F) : '' })"), "{}", index);
    assert!(index.contains("F = q ? [] : entFolds()") && index.contains("canFold = !q && Array.isArray(EL.extra.groups)"));
    // a heading: a real button inside the heading, its state said, its chevron and count, the orange count folded
    for part in [
        "class=\"idx-fold\" aria-expanded=\"${!closed}\"",
        "aria-label=\"${esc(say)}\"",
        "onclick=\"entFold(${jq(g)},this.id)\"",
        "icon(closed ? 'chevron-left' : 'chevron-down', closed ? 'sm flip' : 'sm')",
        "<span class=\"idx-n\">${s.n}</span>",
        "const closed = shut(g), gaps = closed && s.gaps ?",
        "<span class=\"gap\" title=\"${esc(gaps)}\">${s.gaps}</span>",
        "tag = (x) => sub ? `<h5 class=\"idx-sub\">${x}</h5>` : `<h4>${x}</h4>`",
    ] {
        assert!(index.contains(part), "the heading has {}", part);
    }
    // an area's count adds its sub-areas'; a folded area's sub-areas fold with it; folded headings sit where the
    // server says in a long list
    assert!(index.contains("if (isSubArea(s.group)) add(areaTop(s.group), s)"));
    assert!(index.contains("else if (closedTop && sameArea(d.top, closedTop)) continue"));
    assert!(index.contains("for (const m of folded) (at[m.at] = at[m.at] || []).push(m.group)") && index.contains("marks(EL.start + EL.rows.length)"));
    assert!(index.contains("LIST_REDRAW.ents = () => redrawEntIndex()"), "a fold, a filter or a page of rows redraws the list alone");
    // kept per space, in this browser
    assert!(PAGE.contains("const FOLD_KEY = () => 'lorefile-folds:' + planeKey();"));
    assert!(function("setFolds").contains("keep(FOLD_KEY(), list)"));
    // arriving at an entity opens its area (and the area its sub-area is in), not drawing the same one again
    let things = function("renderThings");
    assert!(things.contains("if (route.arg && RENDERED !== 'entities/' + route.arg && entFolds().length)") && things.contains("entReveal(d0.domain)"), "{}", things);
    assert!(function("entReveal").contains("(isSubArea(g) && sameArea(f, areaTop(g)))"));
    // the list column alone is drawn again, and the heading keeps the focus
    let redraw = function("redrawEntIndex");
    assert!(redraw.contains("now.innerHTML = html; wireLists();") && redraw.contains("if (focus && $(focus)) $(focus).focus()"));
    // a long list scrolled down stays near the heading
    assert!(function("entFold").contains("ENT_NEAR = L && L.start > 0 ? entAnchor(L, g) : ''") && index.contains("lstOpenNear('ents', url, 300, near)"));
    // the other lists draw their own headings, unchanged
    for f in ["renderSources", "renderLinks", "renderRules", "renderActions", "drawPeople"] {
        assert!(!function(f).contains("idx-fold"), "{} keeps its plain headings", f);
    }
}

/// The page's fold code itself, run in node against a stand-in for the list answer (the review of 0.4.28 asked for
/// the code to run, not only to be found): fold and open, a folded area takes its declared sub-area, the orange count
/// on a folded heading only, kept per space; a typed filter folds nothing; opening an entity opens its area; folding
/// never takes the filter box away; a heading alone has nothing to fold unless it was folded before; an area named
/// with markup is escaped.
#[test]
fn the_fold_code_runs_in_node() {
    let has_node = std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        assert!(std::env::var_os("CI").is_none(), "node is needed for the fold checks, and CI has it");
        return;
    }
    let cut = |from: &str, to: &str| -> String {
        let a = PAGE.find(from).unwrap_or_else(|| panic!("{}", from));
        let b = a + PAGE[a..].find(to).unwrap_or_else(|| panic!("{}", to));
        PAGE[a..b].to_string()
    };
    let folds = cut("// ---------- the Entities list folds by area (0.4.28)", "async function renderThings(v){");
    let lst_box = cut("const lstBox = ", "\nfunction lstType");
    // a row's name breaks between its words (0.4.34), as the page writes it
    let break_name = cut("const breakName = ", "\n");
    let stubs = r#"
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const jq = (s) => esc(JSON.stringify(String(s ?? '')));
const icon = (name, cls) => `[${name}]`;
const plural = (n, word, many) => `${n} ${n === 1 ? word : (many || word + 's')}`;
const retiredWords = () => '', retiredTag = () => '', privateTag = () => '';
const skey = (s) => String(s).replace(/[^\w-]/g, '_');
const areaTop = (a) => String(a || '').split(' / ')[0];
const areaSub = (a) => { const i = String(a || '').indexOf(' / '); return i < 0 ? '' : String(a).slice(i + 3); };
const LS = {};
const localStorage = { getItem: k => LS[k] ?? null, setItem: (k, v) => { LS[k] = v; }, removeItem: k => { delete LS[k]; } };
const store = (k, d) => { try { const v = localStorage.getItem(k); return v ? JSON.parse(v) : d; } catch (e) { return d; } };
const keep = (k, v) => localStorage.setItem(k, JSON.stringify(v));
let O = null;
const planeKey = () => O.space.id;
const ro = () => false, facts = () => ({ types: [1] }), PAGED = () => false, LIST_PAGE = 100;
let route = { screen: 'entities', arg: '' };
const LQ = {}, LIST_REDRAW = {}; let LISTS = {}; let ENTS = [], DECL = {}, URLS = [];
function answer(p){
  let names = ENTS.filter(e => !p.q || e[0].toLowerCase().includes(p.q.toLowerCase()));
  const out = {};
  if (p.groups === '1') { const at = {}, g = []; for (const e of names) { if (!(e[1] in at)) { at[e[1]] = g.length; g.push({ group: e[1], count: 0, gaps: 0 }); } g[at[e[1]]].count++; g[at[e[1]]].gaps += e[2]; } out.groups = g; }
  const F = p.fold ? JSON.parse(p.fold) : [];
  if (F.length) {
    const is = a => F.some(f => f.toLowerCase() === a.toLowerCase()), kept = [], marks = [], shown = new Set();
    for (const e of names) { const g = e[1], top = areaTop(g), head = (DECL[g] === top && is(top)) ? top : is(g) ? g : null; if (head) { if (!shown.has(head)) { shown.add(head); marks.push({ group: head, at: kept.length }); } } else kept.push(e); }
    names = kept; out.folded = marks;
  }
  out.total = names.length; out.rows = names.map(e => ({ name: e[0], group: e[1], fields: 4, described: 4 - e[2] }));
  return out;
}
const listUrl = (kind, ps) => '/api/list?kind=' + kind + Object.entries(ps).filter(([, v]) => v !== '' && v != null).map(([k, v]) => '&' + k + '=' + encodeURIComponent(v)).join('');
async function lstOpen(id, url){ URLS.push(url); const r = answer(Object.fromEntries(new URL('http://x' + url).searchParams)); return LISTS[id] = { id, url, start: 0, rows: r.rows, total: r.total, extra: r }; }
const lstOpenNear = (id, url) => lstOpen(id, url);
const lstHead = () => '', lstFoot = () => '', lstAt = (L, i) => `data-li="${L.id}:${i}"`;
const panel = { innerHTML: '' };
const document = { querySelector: (s) => s === '#view > .list .panel-scroll' ? panel : null };
const $ = () => null, wireLists = () => {}, render = async () => { panel.innerHTML = await entIndex(); };
"#;
    let body = r#"
const heads = (h) => [...h.matchAll(/class="idx-fold" aria-expanded="(\w+)" aria-label="([^"]*)"/g)].map(m => (m[1] === 'true' ? 'open ' : 'FOLDED ') + m[2]);
const rows = (h) => (h.match(/class="item /g) || []).length;
const has = (h, re) => re.test(h);
(async () => {
  const out = {};
  // Acme: Sales (60 entities) with Sales / Leads declared under it (5), Ops (50), and 5 in no area: 120 in all
  O = { space: { id: 'acme' }, domains: [{ name: 'Sales' }, { name: 'Sales / Leads', top: 'Sales' }, { name: 'Ops' }] };
  DECL = { 'Sales / Leads': 'Sales' };
  ENTS = [];
  for (let i = 0; i < 60; i++) ENTS.push(['Sale' + i, 'Sales', i < 3 ? 1 : 0]);
  for (let i = 0; i < 5; i++) ENTS.push(['Lead' + i, 'Sales / Leads', 2]);
  for (let i = 0; i < 50; i++) ENTS.push(['Op' + i, 'Ops', 0]);
  for (let i = 0; i < 5; i++) ENTS.push(['Note' + i, 'Other', 0]);
  let h = await entIndex();
  out.open = { heads: heads(h), rows: rows(h), box: has(h, /Filter entities/) };
  await entFold('Sales', 'ef-Sales'); h = panel.innerHTML;
  out.foldSales = { heads: heads(h), rows: rows(h), stored: LS['lorefile-folds:acme'], box: has(h, /Filter entities/), sent: URLS[URLS.length - 1], orange: has(h, /<span class="gap" title="13 fields with no plain words">13<\/span><\/button>/) };
  LQ.ents = 'o'; h = await entIndex(); LQ.ents = '';
  out.filter = { buttons: heads(h).length, sent: URLS[URLS.length - 1] };
  setFolds(['Sales', 'Ops']); entReveal('Sales / Leads'); out.reveal = entFolds();
  setFolds([]);
  // a space with no areas: Types alone, nothing to fold; folded before, it can still be opened
  O = { space: { id: 'solo' }, domains: [] }; DECL = {}; LISTS = {};
  ENTS = [['A', 'Types', 0], ['B', 'Types', 1]];
  h = await entIndex(); out.lone = { buttons: heads(h).length, rows: rows(h), plain: has(h, /<h4>Types<\/h4>/) };
  setFolds(['Types']); h = await entIndex(); out.loneFolded = { heads: heads(h), rows: rows(h) };
  setFolds([]);
  // an area named with markup is escaped
  O = { space: { id: 'mark' }, domains: [{ name: '<img src=x onerror=alert(1)>' }, { name: 'Ops' }] };
  ENTS = [['X', '<img src=x onerror=alert(1)>', 0], ['Y', 'Ops', 0]];
  h = await entIndex(); out.escaped = !h.includes('<img') && h.includes('&lt;img src=x onerror=alert(1)&gt;');
  console.log(JSON.stringify(out));
})().catch(e => { console.error(e); process.exit(1); });
"#;
    let script = format!("{}\n{}\n{}\n{}\n{}", stubs, break_name, lst_box, folds, body);
    let out = std::process::Command::new("node").arg("-e").arg(&script).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let got: Json = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{}: {}", e, String::from_utf8_lossy(&out.stdout)));
    // all open: a button on each heading with entities, a top area's count with its sub-area's, every row, the box
    assert_eq!(got["open"]["heads"], serde_json::json!(["open Sales, 65 entities", "open Leads, 5 entities", "open Ops, 50 entities", "open Other, 5 entities"]), "{}", got);
    assert_eq!((got["open"]["rows"].as_u64(), got["open"]["box"].as_bool()), (Some(120), Some(true)), "{}", got);
    // Sales folded: its declared sub-area goes with it, its 65 rows leave, the orange count (3 + 5 × 2) shows on it,
    // it is kept for this space, the server is sent the fold, and the filter box stays with 55 rows open
    assert_eq!(got["foldSales"]["heads"], serde_json::json!(["FOLDED Sales, 65 entities, 13 fields with no plain words", "open Ops, 50 entities", "open Other, 5 entities"]), "{}", got);
    assert_eq!(got["foldSales"]["rows"], 55);
    assert_eq!(got["foldSales"]["stored"], "[\"Sales\"]");
    assert_eq!(got["foldSales"]["orange"], true, "{}", got);
    assert!(got["foldSales"]["sent"].as_str().unwrap().ends_with("&groups=1&fold=%5B%22Sales%22%5D"), "{}", got);
    assert_eq!(got["foldSales"]["box"], true, "folding never takes the filter box away: {}", got);
    // a typed filter: plain headings, no fold sent, no counts asked
    assert_eq!(got["filter"]["buttons"], 0, "{}", got);
    assert_eq!(got["filter"]["sent"], "/api/list?kind=entity&q=o", "{}", got);
    // opening an entity in Sales / Leads opens Sales (its area), and leaves Ops folded
    assert_eq!(got["reveal"], serde_json::json!(["Ops"]));
    // a heading alone has nothing to fold; folded before, its button shows so it opens again
    assert_eq!(got["lone"], serde_json::json!({ "buttons": 0, "rows": 2, "plain": true }), "{}", got);
    assert_eq!(got["loneFolded"]["heads"], serde_json::json!(["FOLDED Types, 2 entities, 1 field with no plain words"]), "{}", got);
    assert_eq!(got["loneFolded"]["rows"], 0);
    assert_eq!(got["escaped"], true, "an area's name is escaped: {}", got);
}
