//! 0.4.14, the page's own lines run in node when there is one:
//! * the Graph's Everything (`wgLayout`, `wgLabels`): every entity in its area's disc, no two circles or discs over
//!   each other, the same picture on every draw, an airport-sized space (13 areas, 550 entities, 1,000 links) laid
//!   out quickly, and a six-entity space of two areas too; the names written never overlap;
//! * History as lanes (`hlRows`): main one line, each suggestion, import or draft a lane that starts where it
//!   began, joins main where it was accepted or ends where it was set aside; no two lanes share a column while both
//!   are open; hundreds of changes are quick.

const PAGE: &str = include_str!("../src/ui/index.html");

fn between(a: &str, b: &str) -> String {
    let i = PAGE.find(a).unwrap_or_else(|| panic!("no {}", a));
    let j = i + PAGE[i..].find(b).unwrap_or_else(|| panic!("no {}", b));
    PAGE[i..j].to_string()
}

fn node(body: &str) -> Option<serde_json::Value> {
    let has_node = std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        assert!(std::env::var_os("CI").is_none(), "node is needed to run the page's layout checks, and CI has it");
        return None;
    }
    let script = format!(
        "{}\n{}\n{}",
        between("// ---------- the whole graph's layout", "// ---------- the whole graph on the page"),
        between("// ---------- History as lanes", "// ---------- History on the page"),
        body
    );
    let out = std::process::Command::new("node").arg("-e").arg(&script).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    Some(serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{}: {}", e, String::from_utf8_lossy(&out.stdout))))
}

const GRAPH: &str = r#"
function space(areas, per, links, subs){
  let seed = 11; const rnd = (n) => { seed = (seed * 16807) % 2147483647; return seed % n; };
  const nodes = [], names = [];
  for (let a = 0; a < areas; a++) { names.push('Area ' + a); for (let s = 0; s < (subs || 1); s++) if (subs) names.push('Area ' + a + ' / Sub ' + s); for (let i = 0; i < per; i++) nodes.push({ name: 'E' + a + '_' + i, label: 'Entity ' + a + ' ' + i, area: subs ? 'Area ' + a + ' / Sub ' + (i % subs) : 'Area ' + a }); }
  const ls = [];
  for (let k = 0; k < links; k++) { const a = rnd(areas), f = a * per + rnd(per), t = rnd(10) < 6 ? a * per + rnd(per) : rnd(areas * per); ls.push([f, t, 'l' + k]); }
  return { areas: names, nodes, links: ls };
}
function check(D, L){
  const bad = [];
  for (let i = 0; i < D.nodes.length; i++) for (let j = i + 1; j < D.nodes.length; j++) { const d = Math.hypot(L.x[i] - L.x[j], L.y[i] - L.y[j]); if (d < L.r[i] + L.r[j]) bad.push('circles over each other: ' + D.nodes[i].name + ' ' + D.nodes[j].name); }
  L.groups.forEach((a, i) => L.groups.slice(i + 1).forEach(b => { if (Math.hypot(a.x - b.x, a.y - b.y) < a.R + b.R) bad.push('discs over each other: ' + a.name + ' ' + b.name); }));
  D.nodes.forEach((n, i) => { const g = L.groups[L.groupOf[i]]; if (g.name !== wgTop(n.area)) bad.push('in the wrong area: ' + n.name); if (Math.hypot(L.x[i] - g.x, L.y[i] - g.y) + L.r[i] > g.R + 0.5) bad.push('outside its disc: ' + n.name); });
  return bad.slice(0, 5);
}
"#;

#[test]
fn every_entity_sits_in_its_areas_disc_and_nothing_overlaps_from_six_entities_to_an_airport() {
    let Some(j) = node(&format!("{}\n{}", GRAPH, r#"
const small = { areas: ['Marketing Data Contracts', 'Source tables'], nodes: [
  { name: 'MarketingDataContract', label: 'Marketing data contract', area: 'Marketing Data Contracts' },
  { name: 'MarketingTableContract', label: 'Marketing table contract', area: 'Marketing Data Contracts' },
  { name: 'BusinessRevenueDaily', label: 'Business revenue daily', area: 'Source tables' },
  { name: 'MediaSpendDaily', label: 'Media spend daily', area: 'Source tables' },
  { name: 'Client', label: 'Client', area: 'Source tables' },
  { name: 'Brand', label: 'Brand', area: 'Source tables' } ],
  links: [[2, 0, 'defined_by'], [1, 0, 'uses_contract'], [3, 0, 'defined_by'], [5, 4, 'owned_by'], [3, 5, 'for_brand']] };
const S = wgLayout(small), S2 = wgLayout(small);
const big = space(13, 42, 1000), t0 = Date.now(), B = wgLayout(big), ms = Date.now() - t0;
const subs = space(3, 60, 150, 4), U = wgLayout(subs);
const one = wgLayout({ areas: [], nodes: [{ name: 'Only', label: 'Only', area: '' }], links: [] });
const none = wgLayout({ areas: ['A'], nodes: [], links: [] });
console.log(JSON.stringify({ small: check(small, S), groups: S.groups.map(g => g.name), same: JSON.stringify([...S.x, ...S.y]) === JSON.stringify([...S2.x, ...S2.y]),
  big: check(big, B), bigGroups: B.groups.length, ms, subs: check(subs, U), one: [one.groups.length, one.groups[0].name, isFinite(one.x[0])], none: none.groups.length,
  radii: [Math.min(...B.r), Math.max(...B.r)] }));
"#)) else { return };
    assert_eq!(j["small"], serde_json::json!([]), "{}", j);
    assert_eq!(j["groups"], serde_json::json!(["Marketing Data Contracts", "Source tables"]), "the space's own order of areas");
    assert_eq!(j["same"], true, "the same picture on every draw");
    assert_eq!(j["big"], serde_json::json!([]), "{}", j);
    assert_eq!(j["bigGroups"], 13);
    assert!(j["ms"].as_u64().unwrap() < 2500, "an airport-sized space lays out quickly: {} ms", j["ms"]);
    assert_eq!(j["subs"], serde_json::json!([]), "sub-areas keep to their top area's disc: {}", j);
    assert_eq!(j["one"], serde_json::json!([1, "Other", true]), "an entity with no area is in Other");
    assert_eq!(j["none"], 0);
    assert!(j["radii"][0].as_f64().unwrap() >= 7.0 && j["radii"][1].as_f64().unwrap() <= 16.0, "{}", j["radii"]);
}

/// The 0.4.14 review: a large space opened on Everything froze the tab for seconds, and an area of hundreds
/// left circles over each other. One area of 2,000 entities: none over another, and laid out in seconds at most.
#[test]
fn one_crowded_area_lays_out_quickly_with_nothing_over_anything() {
    let Some(j) = node(&format!("{}\n{}", GRAPH, r#"
const D = space(1, 2000, 3000), t0 = Date.now(), L = wgLayout(D), ms = Date.now() - t0;
const many = space(14, 357, 9000), t1 = Date.now(), M = wgLayout(many), ms2 = Date.now() - t1;
console.log(JSON.stringify({ bad: check(D, L), ms, bad2: check(many, M), ms2 }));
"#)) else { return };
    assert_eq!(j["bad"], serde_json::json!([]), "{}", j);
    assert_eq!(j["bad2"], serde_json::json!([]), "{}", j);
    assert!(j["ms"].as_u64().unwrap() < 6000 && j["ms2"].as_u64().unwrap() < 10000, "{}", j);
}

#[test]
fn the_names_written_never_overlap_and_the_selected_one_is_always_written() {
    let Some(j) = node(&format!("{}\n{}", GRAPH, r#"
const D = space(4, 40, 200), L = wgLayout(D), out = {};
for (const k of [0.3, 0.6, 1, 2]) {
  const cam = { k, x: 600 - (L.bounds.x0 + L.bounds.x1) / 2 * k, y: 400 - (L.bounds.y0 + L.bounds.y1) / 2 * k };
  const pick = wgLabels(D, L, cam, 1200, 800, [77]);
  const vx0 = -cam.x / k, vy0 = -cam.y / k, vx1 = vx0 + 1200 / k, vy1 = vy0 + 800 / k;
  const inView = D.nodes.filter((_, i) => L.x[i] > vx0 - 60 && L.x[i] < vx1 + 60 && L.y[i] > vy0 - 60 && L.y[i] < vy1 + 60).length;
  const boxes = pick.map(i => { const t = D.nodes[i].label, w = Math.min(t.length, 24) * 6.6 + 6, sx = L.x[i] * k + cam.x, sy = (L.y[i] + L.r[i]) * k + cam.y + 3; return [sx - w / 2, sy, sx + w / 2, sy + 15, i]; });
  let over = 0; boxes.forEach((a, n) => boxes.slice(n + 1).forEach(b => { if (a[4] !== 77 && b[4] !== 77 && a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]) over++; }));
  out[k] = { n: pick.length, over, sel: pick.includes(77), share: pick.length / Math.max(1, inView) };
}
console.log(JSON.stringify(out));
"#)) else { return };
    for k in ["0.3", "0.6", "1", "2"] {
        assert_eq!(j[k]["over"], 0, "names over each other at {}: {}", k, j);
        assert_eq!(j[k]["sel"], true, "the selected entity's name is written at {}", k);
    }
    assert_eq!(j["0.3"]["n"], 1, "far out only the selected one is named: {}", j);
    assert!(j["2"]["share"].as_f64().unwrap() > j["0.6"]["share"].as_f64().unwrap() && j["2"]["share"].as_f64().unwrap() > 0.9, "closer in, a name for nearly every entity in view: {}", j);
}

#[test]
fn area_names_never_touch_from_fit_all_in() {
    let Some(j) = node(&format!("{}\n{}", GRAPH, r#"
const names = ['Airfield', 'Flight operations', 'Turnaround and ground handling', 'Passengers', 'Baggage', 'Cargo and mail', 'Security', 'Safety and compliance', 'Terminal and landside', 'Assets and maintenance', 'Commercial and finance', 'People and rosters', 'Environment'];
const D = space(13, 42, 1000); D.areas = names; D.nodes.forEach((n, i) => { n.area = names[Math.floor(i / 42)]; });
const L = wgLayout(D), b = L.bounds, fit = Math.min(1.4, Math.min(1100 / (b.x1 - b.x0), 700 / (b.y1 - b.y0))), out = {};
for (const [tag, k] of [['fit', fit], ['fit15', fit * 1.5], ['fit3', fit * 3], ['one', 1], ['two', 2]]) {
  const W = wgAreaWords(L, k, 11), per = 11 * 0.8, lh = 11 * 1.3;
  const boxes = W.map(({ i, lines, y }) => { const g = L.groups[i], wide = Math.max(...lines.map(s => s.length)) * per, base = y * k; return [g.x * k - wide / 2, base - 11, g.x * k + wide / 2, base + (lines.length - 1) * lh + 3]; });
  let touch = 0; boxes.forEach((a, n) => boxes.slice(n + 1).forEach(c => { if (a[0] < c[2] && c[0] < a[2] && a[1] < c[3] && c[1] < a[3]) touch++; }));
  out[tag] = { named: W.length, touch, whole: W.filter(w => !w.lines.join(' ').includes('…')).length };
}
console.log(JSON.stringify(out));
"#)) else { return };
    for k in ["fit", "fit15", "fit3", "one", "two"] {
        assert_eq!(j[k]["touch"], 0, "area names touch at {}: {}", k, j);
    }
    assert!(j["fit"]["named"].as_u64().unwrap() >= 9, "most areas are named at Fit all: {}", j);
    assert_eq!(j["one"]["named"], 13, "every area is named at 100%: {}", j);
    assert_eq!(j["one"]["whole"], 13, "and in full: {}", j);
}

const LANES: &str = r#"
function checkLanes(R, L){
  const bad = [];
  const rowOf = (h) => R.findIndex(r => r.kind === 'main' && r.c.hash === h);
  L.lanes.forEach((l, k) => {
    const mine = R.filter(r => r.lane === k && r.kind !== 'main');
    const cols = new Set(mine.map(r => r.col)); if (cols.size > 1) bad.push('a lane changes column: ' + l.id);
    const top = l.joined ? rowOf(l.joined) : -1, from = l.from ? rowOf(l.from) : R.length;
    mine.forEach(r => { if (!(r.n > top && r.n < (from < 0 ? R.length : from))) bad.push('a step outside its lane: ' + l.id + ' row ' + r.n); });
    if (l.joined && !R[rowOf(l.joined)].curves.some(c => c.lane === k && c.way === 'join')) bad.push('no join curve: ' + l.id);
    if (l.from && rowOf(l.from) >= 0 && !R[rowOf(l.from)].curves.some(c => c.lane === k && c.way === 'from')) bad.push('no start curve: ' + l.id);
  });
  // two lanes open over the same row never share a column
  R.forEach(r => { const used = new Map(); r.through.forEach(t => { if (used.has(t.col) && used.get(t.col) !== t.lane) bad.push('two lanes in one column at row ' + r.n); used.set(t.col, t.lane); }); if (r.kind !== 'main' && used.has(r.col) && used.get(r.col) !== r.lane) bad.push('a dot on another lane at row ' + r.n); });
  return bad.slice(0, 5);
}
"#;

#[test]
fn history_lanes_start_where_they_began_and_join_or_end_where_a_person_decided() {
    let Some(j) = node(&format!("{}\n{}", LANES, r#"
const L = {
  total: 6,
  commits: [
    { hash: 'm6', at: '2026-12-12T10:00:00Z' }, { hash: 'm5', at: '2026-12-12T09:00:00Z' }, { hash: 'm4', at: '2026-12-11T18:00:00Z' },
    { hash: 'm3', at: '2026-12-11T12:00:00Z' }, { hash: 'm2', at: '2026-12-10T12:00:00Z' }, { hash: 'm1', at: '2026-12-10T10:00:00Z', first: true } ],
  lanes: [
    { id: 'waiting', kind: 'suggestion', from: 'm5', state: 'waiting', steps: [{ hash: 'w1', at: '2026-12-12T11:00:00Z' }] },
    { id: 'draft', kind: 'draft', from: 'm6', state: 'waiting', steps: [{ hash: 'w2', at: '2026-12-12T11:30:00Z' }] },
    { id: 'accepted', kind: 'suggestion', from: 'm4', joined: 'm6', state: 'joined', steps: [{ hash: 's1', at: '2026-12-12T08:00:00Z' }] },
    { id: 'aside', kind: 'suggestion', from: 'm3', state: 'set aside', ended: '2026-12-12T09:30:00Z', steps: [{ hash: 's2', at: '2026-12-11T15:00:00Z' }] },
    { id: 'published', kind: 'draft', from: 'm2', joined: 'm4', state: 'joined', steps: [{ hash: 'd3', at: '2026-12-11T17:00:00Z' }, { hash: 'd2', at: '2026-12-11T13:00:00Z' }, { hash: 'd1', at: '2026-12-10T13:00:00Z' }] },
    { id: 'import', kind: 'import', from: 'm2', joined: 'm3', state: 'joined', steps: [{ hash: 'i1', at: '2026-12-11T11:00:00Z' }] },
    // its clock says it came before where it started: it is drawn in its lane all the same
    { id: 'skewed', kind: 'suggestion', from: 'm5', joined: 'm6', state: 'joined', steps: [{ hash: 'k1', at: '2026-12-01T00:00:00Z' }] },
    // started on a change older than the list: it runs off the bottom
    { id: 'old', kind: 'suggestion', from: 'zz', from_at: '2026-11-01T00:00:00Z', joined: 'm2', state: 'joined', steps: [{ hash: 'o1', at: '2026-12-10T11:00:00Z' }] } ] };
const R = hlRows(L);
const end = R.find(r => r.kind === 'end'), top = R.find(r => r.c && r.c.hash === 'w2'), first = R.find(r => r.c && r.c.hash === 'm1');
const old = R.find(r => r.c && r.c.hash === 'o1');
// hundreds of changes and lanes
const many = { total: 400, commits: [], lanes: [] };
for (let i = 0; i < 400; i++) many.commits.push({ hash: 'c' + i, at: new Date(Date.UTC(2026, 0, 1) + (400 - i) * 3600e3).toISOString() });
for (let i = 0; i < 150; i++) { const f = 10 + i * 2; many.lanes.push({ id: 'l' + i, kind: ['suggestion', 'draft', 'import'][i % 3], from: 'c' + f, joined: i % 5 ? 'c' + (f - 3) : null, ended: i % 5 ? null : many.commits[f - 1].at, steps: [{ hash: 's' + i, at: new Date(Date.parse(many.commits[f].at) + 1800e3).toISOString() }] }); }
const t0 = Date.now(), RM = hlRows(many), ms = Date.now() - t0;
console.log(JSON.stringify({ bad: checkLanes(R, L), rows: R.length, end: end && [end.lane, end.up, end.down], top: [top.n, top.up, top.down], first: [first.up, first.down], cols: R[0].cols,
  old: [old.down, R.find(r => r.c && r.c.hash === 'm2').curves.filter(c => L.lanes[c.lane].id === 'old').map(c => c.way)], many: checkLanes(RM, many), manyCols: RM[0].cols, ms }));
"#)) else { return };
    assert_eq!(j["bad"], serde_json::json!([]), "{}", j);
    assert_eq!(j["rows"], 6 + 10 + 1, "every change on main, every step and one end: {}", j);
    assert_eq!(j["end"], serde_json::json!([3, false, true]), "the set-aside lane ends at its row: nothing above it");
    assert_eq!(j["top"], serde_json::json!([0, false, true]), "a waiting lane is open at the top");
    assert_eq!(j["first"], serde_json::json!([true, false]), "main stops at the first change");
    assert_eq!(j["old"], serde_json::json!([true, ["join"]]), "a lane that began before the list runs off the bottom");
    assert_eq!(j["many"], serde_json::json!([]), "{}", j);
    assert!(j["manyCols"].as_u64().unwrap() <= 6, "lanes reuse columns once they end: {}", j["manyCols"]);
    assert!(j["ms"].as_u64().unwrap() < 1500, "400 changes and 150 lanes: {} ms", j["ms"]);
}
