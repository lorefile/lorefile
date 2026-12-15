//! The review's Picture tab (0.4.13, issue 139), its layout run in node when there is one: the page's
//! own lines, from "the Picture tab of a review" to its notes, with the few helpers they call stubbed.
//! A small suggestion lays out every card in its section, no two cards or sections overlap, and no
//! arrow runs through a card; over 40 cards every section folds into a block and opens one at a time;
//! 1,000 and 5,000 changes lay out in well under a second; the same parts give the same picture; the
//! sentence says what it adds in the plain words.

const PAGE: &str = include_str!("../src/ui/index.html");

fn snippet() -> String {
    let a = PAGE.find("// ---------- the Picture tab of a review").expect("the Picture's code");
    let b = a + PAGE[a..].find("// ---------- the notes a click opens").expect("its notes follow");
    PAGE[a..b].to_string()
}

/// What node printed, as JSON; `None` when there is no node on this computer. CI's runners have one,
/// so there a missing node fails the test instead of passing it unrun.
fn node(body: &str) -> Option<serde_json::Value> {
    let has_node = std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        assert!(std::env::var_os("CI").is_none(), "node is needed to run the Picture's layout checks, and CI has it");
        return None;
    }
    let stubs = r#"
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const jq = (s) => esc(JSON.stringify(String(s ?? '')));
const fmtN = (n) => Number(n || 0).toLocaleString('en-US');
const plural = (n, word, many) => `${n} ${n === 1 ? word : (many || word + 's')}`;
const pluralWord = (w) => w + 's';
const SYM = { add: '+', change: '~', remove: '−', rename: '↷' };
const KIND_WORD = { entity: 'entity', metric: 'metric', link: 'link', rule: 'guardrail' };
const icon = () => '';
const fold = (s) => String(s || '').toLowerCase();
const labelOf = (n) => String(n);
const ui = {};
"#;
    let script = format!("{}\n{}\n{}", stubs, snippet(), body);
    let out = std::process::Command::new("node").arg("-e").arg(&script).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    Some(serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{}: {}", e, String::from_utf8_lossy(&out.stdout))))
}

/// Checks a layout in node: cards inside their section, nothing overlapping, no arrow through a card.
const CHECKS: &str = r#"
const over = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
function check(L){
  const [cw, ch] = PC_CARD, bad = [];
  const cards = Object.entries(L.pos).map(([n, p]) => ({ n, x: p[0], y: p[1], w: cw, h: ch }));
  L.units.forEach((u, i) => L.units.slice(i + 1).forEach(v => { if (over(u, v)) bad.push('sections overlap: ' + u.key + ' ' + v.key); }));
  cards.forEach(c => { const u = L.byKey[L.unitOf[c.n]]; if (!(c.x >= u.x && c.y >= u.y && c.x + cw <= u.x + u.w && c.y + ch <= u.y + u.h)) bad.push('outside its section: ' + c.n); });
  if (cards.length <= 400) cards.forEach((c, i) => cards.slice(i + 1).forEach(d => { if (over(c, d)) bad.push('cards overlap: ' + c.n + ' ' + d.n); }));
  L.edges.filter(e => !e.a.startsWith('u:') && !e.b.startsWith('u:')).forEach(e => {
    for (let i = 1; i < e.pts.length; i++) {
      const [p, q] = [e.pts[i - 1], e.pts[i]], s = { x: Math.min(p[0], q[0]), y: Math.min(p[1], q[1]), w: Math.abs(q[0] - p[0]) || 0.1, h: Math.abs(q[1] - p[1]) || 0.1 };
      cards.forEach(c => { if (c.n !== e.a && c.n !== e.b && over(s, { x: c.x + 2, y: c.y + 2, w: cw - 4, h: ch - 4 })) bad.push('an arrow ' + e.a + '→' + e.b + ' runs through ' + c.n); });
    }
  });
  return bad;
}
function big(sections, per, links, one){
  const cards = [], secs = [], ls = [];
  for (let s = 0; s < sections; s++) { secs.push({ key: 'area:S' + s, name: 'S' + s, op: 'add', needs: [], take: ['area:S' + s], cards: per }); for (let i = 0; i < per; i++) cards.push({ name: 'E' + s + '_' + i, label: 'E' + s + ' ' + i, op: 'add', section: 'area:S' + s, area: 'S' + s, key: 'id', fields: 4 }); }
  let seed = 7; const rnd = (n) => { seed = (seed * 16807) % 2147483647; return seed % n; };
  for (let k = 0; k < links; k++) { const s = k % sections, f = 'E' + s + '_' + rnd(per), t = rnd(10) < 1 ? 'E' + rnd(sections) + '_' + rnd(per) : 'E' + s + '_' + rnd(per); if (f !== t) ls.push({ from: f, to: t, name: 'l' + k, label: 'link ' + k, op: 'add' }); }
  return { large: true, total: secs.length + cards.length + ls.length, picture: { sections: secs, cards, links: ls, there: {} } };
}
"#;

const THIRTEEN: &str = r#"{ "changes": [1,2,3,4,5,6,7,8,9,10,11,12,13], "status": "pending", "picture": {
  "sections": [
    { "key": "area:Purchasing", "name": "Purchasing", "description": "Purchase orders.", "op": "add", "entities": 3, "things": 7, "needs": [{ "key": "area:Suppliers", "name": "Suppliers", "why": "1 link points at entities in Suppliers" }], "take": ["area:Purchasing", "area:Suppliers"], "cards": 3 },
    { "key": "area:Suppliers", "name": "Suppliers", "description": "Who we buy from.", "op": "add", "entities": 3, "things": 6, "needs": [], "take": ["area:Suppliers"], "cards": 3 } ],
  "cards": [
    { "name": "PurchaseOrder", "label": "Purchase order", "op": "add", "section": "area:Purchasing", "area": "Purchasing", "key": "po_id", "fields": 6 },
    { "name": "PurchaseOrderLine", "label": "Purchase order line", "op": "add", "section": "area:Purchasing", "area": "Purchasing", "key": "line_id", "fields": 5 },
    { "name": "SupplyContract", "label": "Supply contract", "op": "add", "section": "area:Purchasing", "area": "Purchasing", "key": "contract_id", "fields": 5 },
    { "name": "Supplier", "label": "Supplier", "op": "add", "section": "area:Suppliers", "area": "Suppliers", "key": "supplier_id", "fields": 5 },
    { "name": "SupplierCertificate", "label": "Supplier certificate", "op": "add", "section": "area:Suppliers", "area": "Suppliers", "key": null, "fields": 3 },
    { "name": "SupplierContact", "label": "Supplier contact", "op": "add", "section": "area:Suppliers", "area": "Suppliers", "key": "contact_id", "fields": 5 },
    { "name": "Variant", "label": "Variant", "op": "same", "section": "", "area": "Catalogue & stock", "key": "variant_id", "fields": 6, "why": "end" } ],
  "links": [
    { "from": "PurchaseOrder", "to": "Supplier", "name": "placed_with", "label": "placed with", "op": "add", "cardinality": "many-to-one" },
    { "from": "PurchaseOrderLine", "to": "Variant", "name": "orders", "label": "orders", "op": "add", "cardinality": "many-to-one" },
    { "from": "PurchaseOrderLine", "to": "PurchaseOrder", "name": "part_of", "label": "part of", "op": "add", "cardinality": "many-to-one" },
    { "from": "SupplierCertificate", "to": "Supplier", "name": "held_by", "label": "held by", "op": "add", "cardinality": "many-to-one" },
    { "from": "SupplierContact", "to": "Supplier", "name": "works_for", "label": "works for", "op": "add", "cardinality": "many-to-one" } ],
  "there": { "ends": 1, "near": 0, "more": 0 }, "across": [], "across_total": 0 } }"#;

#[test]
fn a_small_suggestion_draws_every_card_in_its_section_and_no_arrow_through_a_card() {
    let body = format!(
        "{}\nconst r = {};\nconst M = pcModel(r), L = pcLayout(M, {{ show: {{}} }}), L2 = pcLayout(pcModel(r), {{ show: {{}} }});\nconsole.log(JSON.stringify({{ folded: L.folded, units: L.units.map(u => [u.key, u.folded, u.n]), placed: Object.keys(L.pos).length, edges: L.edges.map(e => [e.a, e.b, e.text, e.pts.length]), bad: check(L), same: JSON.stringify(L) === JSON.stringify(L2), sentence: pcSentence(r, M).replace(/<[^>]+>/g, ''), more: ((r2) => pcSentence(r2, pcModel(r2)))({{ ...r, changes: new Array(16) }}).replace(/<[^>]+>/g, ''), noAdd: Object.keys(pcLayout(M, {{ show: {{ add: false }} }}).pos) }}));",
        CHECKS, THIRTEEN
    );
    let Some(got) = node(&body) else { return };
    assert_eq!(got["folded"], false, "13 changes are drawn open: {}", got);
    assert_eq!(got["units"], serde_json::json!([["area:Purchasing", false, 3], ["area:Suppliers", false, 3], ["", false, 1]]), "the sections, then what is already there");
    assert_eq!(got["placed"], 7);
    assert_eq!(got["bad"], serde_json::json!([]), "{}", got["bad"]);
    assert_eq!(got["edges"].as_array().unwrap().len(), 5, "one arrow per connection: {}", got["edges"]);
    assert!(got["edges"].as_array().unwrap().iter().any(|e| e[0] == "PurchaseOrder" && e[1] == "Supplier" && e[2] == "placed with"), "labelled with the connection's words: {}", got["edges"]);
    assert_eq!(got["same"], true, "the same parts give the same picture");
    // the things by name (four at most), the rest counted (0.4.19; was "Adds 2 sections, 6 kinds of things and 5 connections.")
    assert_eq!(got["sentence"], "Adds Purchase order, Purchase order line, Supply contract and 3 other things, 2 sections and 5 connections.");
    assert_eq!(got["more"], "Adds Purchase order, Purchase order line, Supply contract and 3 other things, 2 sections and 5 connections, plus 3 other changes.");
    assert_eq!(got["noAdd"], serde_json::json!(["Variant"]), "the filter takes the new cards out");
}

#[test]
fn over_forty_cards_every_section_folds_and_one_opens_at_a_time() {
    let body = format!(
        "{}\nconst r = big(10, 33, 660);\nconst M = pcModel(r), t0 = Date.now(), L = pcLayout(M, {{ show: {{}} }}), t1 = Date.now(), Op = pcLayout(M, {{ show: {{}}, open: 'area:S3' }}), t2 = Date.now();\nconsole.log(JSON.stringify({{ folded: L.folded, blocks: L.units.filter(u => u.folded).length, placed: Object.keys(L.pos).length, edges: L.edges.length, counts: L.edges.every(e => /^\\d+ connections?$/.test(e.text)), open: Op.units.filter(u => !u.folded).map(u => u.key), openPlaced: Object.keys(Op.pos).length, bad: check(L).concat(check(Op)), ms: [t1 - t0, t2 - t1] }}));",
        CHECKS
    );
    let Some(got) = node(&body) else { return };
    assert_eq!(got["folded"], true, "330 cards start folded: {}", got);
    assert_eq!(got["blocks"], 10);
    assert_eq!(got["placed"], 0, "no card is drawn while every section is folded");
    assert!(got["edges"].as_u64().unwrap() <= 45, "one arrow per pair of sections at most: {}", got["edges"]);
    assert_eq!(got["counts"], true, "an arrow between blocks says how many connections it stands for");
    assert_eq!(got["open"], serde_json::json!(["area:S3"]), "one section open");
    assert_eq!(got["openPlaced"], 33);
    assert_eq!(got["bad"], serde_json::json!([]), "{}", got["bad"]);
    for ms in got["ms"].as_array().unwrap() {
        assert!(ms.as_u64().unwrap() < 1000, "laid out in under a second: {}", got["ms"]);
    }
}

#[test]
fn five_thousand_cards_in_one_section_lay_out_in_well_under_a_second() {
    let body = format!(
        "{}\nconst r = big(1, 5000, 9000);\nconst M = pcModel(r), t0 = Date.now(), L = pcLayout(M, {{ show: {{}} }}), t1 = Date.now();\nconst at = new Set(Object.values(L.pos).map(p => p.join(',')));\nconsole.log(JSON.stringify({{ open: L.units.filter(u => !u.folded).map(u => u.key), placed: Object.keys(L.pos).length, distinct: at.size, ms: t1 - t0 }}));",
        CHECKS
    );
    let Some(got) = node(&body) else { return };
    assert_eq!(got["open"], serde_json::json!(["area:S0"]), "a single section opens by itself");
    assert_eq!(got["placed"], 5000);
    assert_eq!(got["distinct"], 5000, "every card has a place of its own");
    assert!(got["ms"].as_u64().unwrap() < 3000, "{} ms", got["ms"]);
}

#[test]
fn the_buttons_are_the_reviews_own_accept_paths() {
    let s = snippet();
    assert!(PAGE.contains("post(B + '/api/proposals/accept_group', { id: r.id, groups, seen: r.fingerprint || '' })"), "Accept this section only is accept by area");
    assert!(s.contains("'Accept this section only'") && s.contains("Accept them together: "));
    assert!(PAGE.contains("on ? `Accept all ${fmtN((r.changes || []).length)}` : 'Accept as {n}'"), "Accept all N on the Picture, as before on Details");
    // a card's notes ask for its own changes when opened, never all of a large review's cards
    assert!(PAGE.contains("'/changes?of=' + encodeURIComponent(id)"));
    // Details is drawn only when shown
    assert!(PAGE.contains("const details = () =>") && PAGE.contains("pcTabsHtml(r, details)"));
}

#[test]
fn what_a_section_needs_is_said_in_the_plain_words_and_first_only_where_it_works() {
    let body = r#"
const secs = (a, b, c) => [
  { key: 'area:A', name: 'A', op: 'add', needs: [{ key: 'area:B', name: 'B', why: '2 links point at entities in B' }], take: a },
  { key: 'area:B', name: 'B', op: 'add', needs: b ? [{ key: 'area:A', name: 'A', why: '1 link points at entities in A' }] : [], take: b ? ['area:A', 'area:B'] : ['area:B'] },
  { key: 'area:C', name: 'C', op: 'add', needs: [{ key: '', name: 'the space', why: '' }], take: ['area:C'] } ];
const model = (list) => pcModel({ changes: [], picture: { sections: list, cards: [], links: [] } });
ui.pc = { M: model(secs(['area:A', 'area:B'], false)) };
const oneWay = pcNeedWays(ui.pc.M.secs[0]);
ui.pc = { M: model(secs(['area:A', 'area:B'], true)) };
const both = [pcNeedWays(ui.pc.M.secs[0]), pcNeedWays(ui.pc.M.secs[1])];
const lone = pcNeedWays(ui.pc.M.secs[2]);
const why = ['1 entity is a kind of an entity in Stands', '3 entities are a kind of an entity in Stands', '1 action takes an entity in Stands', '2 words mean entities in Stands', '1 word means an entity in Stands', '1 link points at entities in Stands', '4 links point at entities in Stands', '1 function uses an entity in Stands'].map(pcPlainWhy);
console.log(JSON.stringify({ oneWay, both, lone, why, words: pcNeedWords(ui.pc.M.secs[0]) }));
"#;
    let Some(got) = node(body) else { return };
    assert_eq!(got["oneWay"], "Accept them together, or accept B first: then A waits, and can be accepted alone after.");
    for w in got["both"].as_array().unwrap() {
        let w = w.as_str().unwrap();
        assert!(w.contains("can only be accepted together") && !w.contains("first"), "two sections that need each other: {}", w);
    }
    assert_eq!(got["lone"], "It comes with Accept all only.");
    assert_eq!(
        got["why"],
        serde_json::json!([
            "1 kind of thing builds on a kind of thing in Stands",
            "3 kinds of things build on a kind of thing in Stands",
            "1 action takes a kind of thing in Stands",
            "2 words mean kinds of things in Stands",
            "1 word means a kind of thing in Stands",
            "1 connection points into kinds of things in Stands",
            "4 connections point into kinds of things in Stands",
            "1 function uses a kind of thing in Stands"
        ])
    );
    assert_eq!(got["words"], "Needs B: 2 connections point into kinds of things in B.");
    // the hints say what the files call them, as format 5 writes it
    assert!(PAGE.contains("In the files, an entity lists them under properties:.") && PAGE.contains("In the files, an entity lists them under relationships:."));
    assert!(!PAGE.contains("The files call it a field") && !PAGE.contains("The files call it a link"));
}

/// 0.4.19 (a user's screenshot): a suggestion that changed four entities and a source said "Changes 4 kinds of
/// things and 1 source"; cards said "~ changed" and nothing of what; the figure said "0 connections" under two
/// dashed lines; and a link's label sat on the "Already in your space" heading.
#[test]
fn a_change_says_what_by_name_and_each_card_says_what_changes() {
    let body = format!(
        r#"{}
const card = (name, label, op, section, extra) => Object.assign({{ name, label, op, section, area: section ? 'Client onboarding' : 'Client onboarding', key: 'id', fields: 14 }}, extra || {{}});
const r = {{ status: 'pending', changes: [
    {{ kind: 'entity', op: 'change', name: 'Client' }}, {{ kind: 'entity', op: 'change', name: 'MeasurementDiscovery' }},
    {{ kind: 'entity', op: 'change', name: 'MarketingDataContract' }}, {{ kind: 'entity', op: 'change', name: 'MediaSpendDaily' }},
    {{ kind: 'source', op: 'change', name: 'harbor_bigquery', label: 'harbor_bigquery' }} ],
  picture: {{ sections: [{{ key: 'area:Onboarding', name: 'Client onboarding', op: '', needs: [], take: ['area:Onboarding'], cards: 2 }}, {{ key: 'area:Contracts', name: 'Marketing data contracts', op: '', needs: [], take: ['area:Contracts'], cards: 2 }}],
    cards: [card('Client', 'Client', 'change', 'area:Onboarding', {{ what: ['4 notes became 5 questions'] }}), card('MeasurementDiscovery', 'Measurement discovery', 'change', 'area:Onboarding'),
      card('MarketingDataContract', 'Marketing data contract', 'change', 'area:Contracts', {{ what: ['new description'] }}), card('MediaSpendDaily', 'Media spend daily', 'change', 'area:Contracts', {{ what: ['+ 3 fields: impressions, reach, frequency'] }}),
      card('Brand', 'Brand', 'same', '', {{ why: 'near' }}), card('Mapping', 'Marketing table mapping', 'same', '', {{ why: 'near' }})],
    links: [{{ from: 'Brand', to: 'Client', name: 'onboarded_for', label: 'onboarded for', op: 'same' }}, {{ from: 'Mapping', to: 'MarketingDataContract', name: 'uses_contract', label: 'uses contract', op: 'same' }}],
    there: {{ ends: 0, near: 2, more: 0 }}, across: [], across_total: 0 }} }};
const M = pcModel(r), L = pcLayout(M, {{ show: {{}} }});
ui.pc = {{ M, L, sel: null }};
const [cw, ch] = PC_CARD, heads = L.units.filter(u => !u.folded).map(u => [u.x, u.y, u.x + u.w, u.y + PC_PAD[1] - 16]);
const onHead = L.edges.filter(e => e.text && !e.crowd).filter(e => {{ const tw = String(e.text).length * 7.2 + 22, b = [e.lab[0] - tw / 2, e.lab[1] - 13, e.lab[0] + tw / 2, e.lab[1] + 13]; return heads.some(h => h[0] < b[2] && h[2] > b[0] && h[1] < b[3] && h[3] > b[1]); }}).map(e => e.text);
console.log(JSON.stringify({{ sentence: pcSentence(r, M).replace(/<[^>]+>/g, ''), foot: pcFootWords(M), media: pcCardHtml(M.by.MediaSpendDaily, [0, 0]), plain: pcCardHtml(M.by.MeasurementDiscovery, [0, 0]), onHead, shown: L.edges.filter(e => e.text && !e.crowd).map(e => e.text) }}));"#,
        CHECKS
    );
    let Some(got) = node(&body) else { return };
    assert_eq!(got["sentence"], "Changes Client, Measurement discovery, Marketing data contract and Media spend daily, and the source harbor_bigquery.");
    assert_eq!(got["foot"], "2 sections · 4 things changed · 2 connections already there", "never \"0 connections\" under drawn lines");
    let media = got["media"].as_str().unwrap();
    assert!(media.contains("+ 3 fields: impressions, reach, frequency") && media.contains("14 fields"), "the card says what changes: {}", media);
    assert!(got["plain"].as_str().unwrap().contains("key"), "a card with nothing more to say keeps its key: {}", got["plain"]);
    assert_eq!(got["onHead"], serde_json::json!([]), "no label sits on a section's heading: {}", got);
}
