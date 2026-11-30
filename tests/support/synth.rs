//! Synthetic spaces for the scale tests (specs/2026-11-28-readiness-build-spec.md, Part 1 and
//! work package 1). Seeded and deterministic: the same size and seed write the same files.
//! Nothing here is committed; each space is written to a temp folder and removed when dropped
//! (set LOREFILE_KEEP_SYNTH=1 to keep it for a look).
//!
//! Two shapes:
//! * `readiness(n, seed)`: the readiness spec's Part 1 generator (`gen.py`) in Rust. Entities
//!   with 5 to 16 fields, a key, an owner, an area and a source; about 20% are kinds of another
//!   entity, up to 4 levels; about 3.3 links each, 70% inside the area, plus 5 hubs that 15% of
//!   all entities point at and one that points at 10%; about 1.5 guardrails per entity, an
//!   action for 30%, a metric for 15 to 20%, a word for half. One area per 40 entities.
//! * `airport(scale, seed)`: the airport example's planned shape (specs/2026-11-28-airport-example.md,
//!   Part 5, `gen_airport.py`): 13 top areas, 73 sub-areas written as flat "Top / Sub" areas,
//!   10 hubs, entities that say `domain:`, guardrail ids per area (`BXX-014`), one glossary file
//!   per top area. At scale 1.0 it is about 1,100 entities.
//!
//! The random numbers are SplitMix64, not Python's, so the spaces have the same shape and
//! counts as the Python ones, not the same names.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// SplitMix64: small, fast, and the same on every machine.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// A number in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// A number in [0, n).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next_u64() % n as u64) as usize }
    }
    /// A number in [lo, hi], both included.
    pub fn between(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi - lo + 1)
    }
    pub fn choice<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
    }
    /// `k` different positions out of `n`, in the order drawn.
    pub fn sample(&mut self, n: usize, k: usize) -> Vec<usize> {
        let mut all: Vec<usize> = (0..n).collect();
        let k = k.min(n);
        for i in 0..k {
            let j = i + self.below(n - i);
            all.swap(i, j);
        }
        all.truncate(k);
        all
    }
    /// Normal, by Box-Muller.
    pub fn gauss(&mut self, mu: f64, sigma: f64) -> f64 {
        let u1 = self.f64().max(1e-12);
        let u2 = self.f64();
        mu + sigma * (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

/// `GateAssignment` → `gate_assignment` (an underscore before every capital but the first).
pub fn snake(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// `Ground handling 2` → `ground-handling-2`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// A space written to a temp folder, with what was made.
pub struct Made {
    pub label: String,
    pub dir: PathBuf,
    pub entities: usize,
    pub links: usize,
    pub guardrails: usize,
    pub actions: usize,
    pub metrics: usize,
    pub functions: usize,
    pub sources: usize,
    pub words: usize,
    pub areas: usize,
    pub kinds: usize,
    pub files: usize,
    /// The entity with the most links in and out (ties: the first name).
    pub hub: String,
    /// An ordinary entity from the middle of the list: a few links, no hub.
    pub typical: String,
    /// Another ordinary entity, for a save that describes it.
    pub other: String,
}

impl Drop for Made {
    fn drop(&mut self) {
        if std::env::var("LOREFILE_KEEP_SYNTH").map(|v| v.is_empty() || v == "0").unwrap_or(true) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

impl Made {
    pub fn line(&self) -> String {
        format!(
            "{}: entities={} links={} guardrails={} actions={} metrics={} functions={} sources={} words={} areas={} kinds={} files={} hub={} typical={}",
            self.label, self.entities, self.links, self.guardrails, self.actions, self.metrics, self.functions, self.sources, self.words, self.areas, self.kinds, self.files, self.hub, self.typical
        )
    }
}

struct Writer {
    dir: PathBuf,
    files: usize,
}

impl Writer {
    fn new(label: &str) -> Writer {
        let dir = std::env::temp_dir().join(format!("lorefile-synth-{}-{}", label, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Writer { dir, files: 0 }
    }
    fn write(&mut self, rel: &str, text: &str) {
        let p = self.dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
        self.files += 1;
    }
}

struct Ent {
    name: String,
    area: String,
    /// The top area, for the airport shape (the same as `area` in the readiness one).
    top: String,
    src: usize,
    owner: String,
    parent: Option<String>,
    hub: bool,
    /// name → target, in the order added; a later link of the same name replaces the target.
    rels: Vec<(String, String)>,
}

impl Ent {
    fn link(&mut self, name: String, to: String) {
        match self.rels.iter_mut().find(|(n, _)| *n == name) {
            Some(r) => r.1 = to,
            None => self.rels.push((name, to)),
        }
    }
}

/// Drop the links a kind's ancestors already have (E023), and count what is left.
fn prune_inherited(ents: &mut [Ent]) {
    let pos: HashMap<String, usize> = ents.iter().enumerate().map(|(i, e)| (e.name.clone(), i)).collect();
    for i in 0..ents.len() {
        let mut inherited: HashSet<String> = HashSet::new();
        let mut p = ents[i].parent.clone();
        while let Some(pn) = p {
            let pe = &ents[pos[&pn]];
            inherited.extend(pe.rels.iter().map(|(n, _)| n.clone()));
            p = pe.parent.clone();
        }
        ents[i].rels.retain(|(n, _)| !inherited.contains(n));
    }
}

/// The most linked entity, and two ordinary ones from the middle.
fn pick(ents: &[Ent]) -> (String, String, String) {
    let mut deg: HashMap<&str, usize> = HashMap::new();
    for e in ents {
        for (_, to) in &e.rels {
            *deg.entry(e.name.as_str()).or_insert(0) += 1;
            if *to != e.name {
                *deg.entry(to.as_str()).or_insert(0) += 1;
            }
        }
    }
    let hub = ents.iter().max_by(|a, b| deg.get(a.name.as_str()).unwrap_or(&0).cmp(deg.get(b.name.as_str()).unwrap_or(&0)).then(b.name.cmp(&a.name))).map(|e| e.name.clone()).unwrap_or_default();
    let ordinary: Vec<&Ent> = ents.iter().filter(|e| !e.hub && e.name != hub && e.parent.is_none() && deg.get(e.name.as_str()).copied().unwrap_or(0) <= 8).collect();
    let typical = ordinary.get(ordinary.len() / 2).map(|e| e.name.clone()).unwrap_or_else(|| ents[ents.len() / 2].name.clone());
    let other = ordinary.get(ordinary.len() / 3).map(|e| e.name.clone()).unwrap_or_else(|| ents[ents.len() / 3].name.clone());
    (hub, typical, other)
}

const VERBS: [&str; 6] = ["uses", "belongs_to", "feeds", "follows", "serves", "references"];
const RULES: [(&str, &str); 3] = [("status == \"active\"", "must be active"), ("capacity > 0", "needs room"), ("status != \"closed\"", "cannot be closed")];
const SEVERITIES: [&str; 4] = ["block", "block", "warn", "info"];

fn field_type(f: &str) -> &'static str {
    if f.ends_with("_at") {
        "datetime"
    } else if f.starts_with("valid_") {
        "date"
    } else if matches!(f, "cost_usd" | "cost" | "weight_kg") {
        "number"
    } else if matches!(f, "duration_minutes" | "count" | "priority") {
        "integer"
    } else {
        "string"
    }
}

fn words_of(sn: &str) -> String {
    sn.replace('_', " ")
}

/// The readiness spec's Part 1 shape with `n` entities.
pub fn readiness(n: usize, seed: u64) -> Made {
    let mut rnd = Rng::new(seed);
    const A: [&str; 40] = ["Gate", "Stand", "Runway", "Taxiway", "Flight", "Aircraft", "Baggage", "Belt", "Checkin", "Security", "Lane", "Lounge", "Crew", "Slot", "Fuel", "Deicing", "Catering", "Cargo", "Customs", "Passenger", "Ticket", "Boarding", "Tow", "Pushback", "Maintenance", "Hangar", "Tower", "Radar", "Weather", "Notam", "Incident", "Permit", "Vendor", "Retail", "Parking", "Shuttle", "Bus", "Jetbridge", "Apron", "Terminal"];
    const B: [&str; 30] = ["Assignment", "Schedule", "Event", "Record", "Request", "Inspection", "Allocation", "Plan", "Log", "Reading", "Status", "Alert", "Contract", "Zone", "Unit", "Order", "Check", "Report", "Movement", "Transfer", "Window", "Policy", "Roster", "Shift", "Batch", "Tag", "Scan", "Queue", "Delay", "Closure"];
    const C: [&str; 6] = ["", "Domestic", "International", "Transit", "Priority", "Night"];
    let mut core: Vec<String> = Vec::new();
    let mut rest: Vec<String> = Vec::new();
    for (ci, c) in C.iter().enumerate() {
        for a in A {
            for b in B {
                let name = format!("{}{}{}", c, a, b);
                if ci == 0 { core.push(name) } else { rest.push(name) }
            }
        }
    }
    rnd.shuffle(&mut core);
    rnd.shuffle(&mut rest);
    let names: Vec<String> = core.into_iter().chain(rest).take(n).collect();
    let n = names.len();
    let n_areas = (n / 40).max(8);
    const AW: [&str; 16] = ["Airside", "Landside", "Terminal", "Baggage", "Security", "Ground handling", "Air traffic", "Cargo", "Retail", "Maintenance", "Fuel", "Passenger services", "Safety", "Finance", "Crew", "Customs"];
    let area_names: Vec<String> = (0..n_areas).map(|i| if i < AW.len() { AW[i].to_string() } else { format!("{} {}", AW[i % AW.len()], i / AW.len() + 1) }).collect();
    let people: Vec<String> = ["Asha", "Ben", "Chen", "Dana", "Elif", "Femi", "Gia", "Hugo"].iter().flat_map(|f| ["Okoro", "Lindqvist", "Moreau", "Tanaka", "Ruiz"].iter().map(move |l| format!("{} {}", f, l))).collect();
    let n_src = (n / 100).max(4);
    const KINDS: [&str; 5] = ["postgres", "snowflake", "bigquery", "mcp", "mysql"];
    let sources: Vec<(String, &str)> = (0..n_src).map(|i| (format!("src_{:03}", i), KINDS[i % KINDS.len()])).collect();
    const FIELD_WORDS: [&str; 20] = ["code", "label", "opened_at", "closed_at", "capacity", "duration_minutes", "priority", "zone", "operator", "airline_code", "iata_code", "cost_usd", "weight_kg", "count", "reference", "notes", "planned_at", "actual_at", "risk_level", "shift"];

    let mut ents: Vec<Ent> = names
        .iter()
        .map(|nm| {
            let a = ((rnd.f64().powf(1.3) * n_areas as f64) as usize).min(n_areas - 1);
            let src = rnd.below(n_src);
            let owner = rnd.choice(&people).clone();
            Ent { name: nm.clone(), area: area_names[a].clone(), top: area_names[a].clone(), src, owner, parent: None, hub: false, rels: Vec::new() }
        })
        .collect();
    // kinds: 20% extend an earlier entity; chains up to depth 4, in the parent's area
    let mut depth: HashMap<String, usize> = HashMap::new();
    for i in 0..n {
        if i > 20 && rnd.f64() < 0.20 {
            let p = rnd.below(i);
            let d = depth.get(&ents[p].name).copied().unwrap_or(0) + 1;
            if d <= 4 {
                let (pn, pa) = (ents[p].name.clone(), ents[p].area.clone());
                ents[i].parent = Some(pn);
                ents[i].area = pa.clone();
                ents[i].top = pa;
                depth.insert(ents[i].name.clone(), d);
            }
        }
    }
    let mut by_area: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, e) in ents.iter().enumerate() {
        by_area.entry(e.area.clone()).or_default().push(i);
    }
    // links: 1 to 4 per entity, 70% inside the area
    for i in 0..n {
        let k = *rnd.choice(&[1usize, 2, 2, 3, 3, 4]);
        for _ in 0..k {
            let t = if rnd.f64() < 0.7 { *rnd.choice(&by_area[&ents[i].area]) } else { rnd.below(n) };
            let verb = *rnd.choice(&VERBS);
            let (name, to) = (format!("{}_{}", verb, snake(&ents[t].name)), ents[t].name.clone());
            ents[i].link(name, to);
        }
    }
    // hubs: 5 entities that 15% of all point at, one that points at 10%
    let hub_in = ((n as f64 * 0.15) as usize).max(50).min(n);
    for h in 0..5.min(n) {
        ents[h].hub = true;
        let hn = ents[h].name.clone();
        for e in rnd.sample(n, hub_in) {
            if e != h {
                ents[e].link(format!("at_{}", snake(&hn)), hn.clone());
            }
        }
    }
    if n > 5 {
        ents[5].hub = true;
        for t in rnd.sample(n, ((n as f64 * 0.10) as usize).max(50).min(n)) {
            let tn = ents[t].name.clone();
            ents[5].link(format!("covers_{}", snake(&tn)), tn);
        }
    }
    prune_inherited(&mut ents);

    let label = format!("a{}", n);
    let mut w = Writer::new(&label);
    let mut man = format!("name: airport-synth-{}\nversion: 0.1.0\nformat: 2\ndescription: >\n  A synthetic airport-shaped space with {} entities, for load tests.\ndomains:\n", n, n);
    for a in &area_names {
        let members: Vec<&str> = by_area.get(a).map(|v| v.iter().map(|i| ents[*i].name.as_str()).collect()).unwrap_or_default();
        man.push_str(&format!("  - name: {}\n    description: Everything about {}.\n    types: [{}]\n", a, a.to_lowercase(), members.join(", ")));
    }
    w.write("ontology.yaml", &man);
    for (c, k) in &sources {
        let extra = if *k == "mcp" { format!("server: {}_mcp\n", c) } else { String::new() };
        w.write(&format!("sources/{}.yaml", c), &format!("connection: {}\nkind: {}\n{}description: The {} system that holds part of the airport's operational data.\n", c, k, extra, k));
    }
    let mut guard_id = 0usize;
    let mut guards_by_ent: HashMap<String, Vec<String>> = HashMap::new();
    let mut cons_by_area: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in &ents {
        let sn = snake(&e.name);
        let nf = rnd.between(5, 16);
        let mut y = format!("type: {}\ndescription: >\n  One {} at the airport. Operations staff and agents read this\n  before they touch anything that depends on it.\n", e.name, words_of(&sn));
        if let Some(p) = &e.parent {
            y.push_str(&format!("extends: {}\n", p));
        }
        let mut props = String::new();
        if e.parent.is_none() {
            props.push_str(&format!("  {}_id: {{ type: string, key: true, description: \"Identifier of the {}\" }}\n", sn, words_of(&sn)));
            props.push_str("  status: { type: enum, values: [planned, active, closed], description: \"Where it is in its life\" }\n");
            props.push_str("  capacity: { type: integer, description: \"How many it can take at once\" }\n");
        }
        for fi in rnd.sample(FIELD_WORDS.len(), nf.min(FIELD_WORDS.len())) {
            let f = FIELD_WORDS[fi];
            if f == "capacity" {
                continue;
            }
            props.push_str(&format!("  {}_{}: {{ type: {}, description: \"The {} of this {}\" }}\n", sn, f, field_type(f), words_of(f), words_of(&sn)));
        }
        y.push_str(&if props.is_empty() { "properties: {}\n".to_string() } else { format!("properties:\n{}", props) });
        if !e.rels.is_empty() {
            y.push_str("relationships:\n");
            for (rn, to) in &e.rels {
                y.push_str(&format!("  {}: {{ to: {}, cardinality: many-to-one, description: \"Which {} this one {}\" }}\n", rn, to, to, rn.split('_').next().unwrap_or("uses")));
            }
        }
        let (c, k) = &sources[e.src];
        if *k == "mcp" && e.parent.is_some() {
            // a kind's key is its parent's field: the binding names no key of its own (E029)
            y.push_str(&format!("source:\n  connection: {}\n  tool: list_{}\n", c, sn));
        } else if *k == "mcp" {
            y.push_str(&format!("source:\n  connection: {}\n  tool: list_{}\n  key: {}_id\n", c, sn, sn));
        } else if e.parent.is_none() {
            y.push_str(&format!("source:\n  connection: {}\n  table: ops.{}\n  key: {}_id\n", c, sn, sn));
        }
        y.push_str(&format!("owner: {}\ntags: [{}]\n", e.owner, slug(&e.area)));
        w.write(&format!("types/{}/{}.yaml", slug(&e.area), sn), &y);
        for _ in 0..*rnd.choice(&[0usize, 1, 1, 2, 2, 3]) {
            guard_id += 1;
            let gid = format!("AP-{:05}", guard_id);
            let (rule, nm) = *rnd.choice(&RULES);
            let sev = *rnd.choice(&SEVERITIES);
            cons_by_area.entry(e.area.clone()).or_default().push(format!("  - id: {}\n    name: {} {}\n    applies_to: {}\n    rule: {}\n    severity: {}\n    rationale: Agreed with operations after a past incident.\n    owner: {}\n", gid, e.name, nm, e.name, rule, sev, e.owner));
            guards_by_ent.entry(e.name.clone()).or_default().push(gid);
        }
    }
    for (a, items) in &cons_by_area {
        for (i, chunk) in items.chunks(40).enumerate() {
            w.write(&format!("constraints/{}/rules_{:02}.yaml", slug(a), i + 1), &format!("constraints:\n{}", chunk.join("\n")));
        }
    }
    let mut n_act = 0;
    for e in &ents {
        if rnd.f64() < 0.3 {
            n_act += 1;
            let sn = snake(&e.name);
            let verb = *rnd.choice(&["open", "close", "reassign", "approve", "escalate"]);
            let checks: Vec<String> = guards_by_ent.get(&e.name).map(|v| v.iter().take(2).cloned().collect()).unwrap_or_default();
            w.write(&format!("actions/{}/{}_{}.yaml", slug(&e.area), verb, sn), &format!("action: {}_{}\ndescription: {} one {}.\ninputs:\n  item: {}\nchecks: [{}]\nrequires_approval_from: Duty manager\nside_effects: Updates the status in the operations system.\n", verb, sn, capital(verb), words_of(&sn), e.name, checks.join(", ")));
        }
    }
    let mut mets: BTreeMap<String, String> = BTreeMap::new();
    let mut n_met = 0;
    for e in &ents {
        let (c, k) = &sources[e.src];
        if rnd.f64() < 0.2 && *k != "mcp" {
            n_met += 1;
            let sn = snake(&e.name);
            mets.entry(e.area.clone()).or_default().push_str(&format!("  - metric: {}_count_daily\n    description: How many {}s were active per day.\n    source:\n      connection: {}\n      table: ops.{}\n      filter: status = 'active'\n      measure: count distinct {}_id\n    grain: day\n    basis: transactional\n    owner: {}\n", sn, words_of(&sn), c, sn, sn, e.owner));
        }
    }
    for (a, items) in &mets {
        w.write(&format!("logic/{}.yaml", slug(a)), &format!("metrics:\n{}", items));
    }
    let mut terms = String::from("terms:\n");
    let mut n_terms = 0;
    for i in rnd.sample(n, n / 2) {
        n_terms += 1;
        terms.push_str(&format!("  - term: {} ref\n    means: {}\n    description: What the control room calls it.\n", words_of(&snake(&ents[i].name)), ents[i].name));
    }
    w.write("glossary.yaml", &terms);

    let (hub, typical, other) = pick(&ents);
    Made {
        label,
        entities: n,
        links: ents.iter().map(|e| e.rels.len()).sum(),
        guardrails: guard_id,
        actions: n_act,
        metrics: n_met,
        functions: 0,
        sources: n_src,
        words: n_terms,
        areas: n_areas,
        kinds: depth.len(),
        files: w.files,
        dir: w.dir,
        hub,
        typical,
        other,
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// The airport example's planned shape; about 1,100 entities at scale 1.0. Areas are flat
/// "Top / Sub" names, as format 2 has to write them.
pub fn airport(scale: f64, seed: u64) -> Made {
    airport_with(scale, seed, false)
}

/// The same shape in format 3: 13 areas with their sub-areas nested in ontology.yaml, three field
/// sets (audit, validity, planned_actual) included by about a third of the entities (some with a
/// prefix), and metrics and functions in one file per area. The flat shape's random numbers are
/// untouched: the extra draws happen only here.
pub fn airport3(scale: f64, seed: u64) -> Made {
    airport_with(scale, seed, true)
}

fn airport_with(scale: f64, seed: u64, format3: bool) -> Made {
    let mut rnd = Rng::new(seed);
    let tree: Vec<(&str, Vec<(&str, usize)>)> = vec![
        ("Airfield", vec![("Runways and taxiways", 20), ("Aprons and stands", 22), ("Lighting and navigation aids", 13), ("Works, closures and inspections", 22), ("Winter operations and wildlife", 18)]),
        ("Flight operations", vec![("Schedule and slots", 18), ("Flights and movements", 24), ("Milestones", 16), ("Stand and gate allocation", 20), ("Disruption", 14), ("Weather and air traffic", 13)]),
        ("Turnaround and ground handling", vec![("Turnaround tasks", 22), ("Ground equipment", 20), ("Fuelling", 14), ("De-icing", 14), ("Catering, cleaning and cabin", 14), ("Pushback and towing", 12), ("Load control", 14)]),
        ("Passengers", vec![("Check-in and documents", 18), ("Security and border", 20), ("Boarding", 16), ("Transfers", 12), ("Assistance", 16), ("Lounges and care", 13)]),
        ("Baggage", vec![("Bags and tags", 13), ("Check-in and acceptance", 5), ("Sortation and screening", 14), ("Make-up and loading", 11), ("Transfer", 6), ("Arrival and reclaim", 7), ("Mishandling", 9)]),
        ("Cargo and mail", vec![("Acceptance and documents", 18), ("Warehouse", 16), ("Build-up and containers", 12), ("Dangerous and special cargo", 14), ("Customs and border checks", 12), ("Mail and trucks", 8)]),
        ("Security", vec![("Passenger screening", 16), ("Staff and vehicle access", 18), ("Passes and vetting", 14), ("Perimeter and patrols", 12), ("Incidents and threat", 15)]),
        ("Safety and compliance", vec![("Safety reports", 18), ("Risk and audits", 20), ("Emergency and fire service", 18), ("Airside driving", 12), ("Regulation and obligations", 17)]),
        ("Terminal and landside", vec![("Terminal spaces and gates", 20), ("Check-in halls and shared equipment", 14), ("Displays and announcements", 10), ("Car parks", 16), ("Roads and public transport", 16), ("Cleaning, facilities and lost property", 19)]),
        ("Assets and maintenance", vec![("Asset register", 18), ("Work orders", 18), ("Inspections and statutory checks", 14), ("Bridges, lifts and escalators", 12), ("Utilities", 12), ("Stores and contractors", 16)]),
        ("Commercial and finance", vec![("Airport charges", 18), ("Airline agreements", 12), ("Retail and concessions", 18), ("Property", 12), ("Billing", 17), ("Budgets and projects", 18)]),
        ("People and rosters", vec![("Staff and organisations", 14), ("Competences and training", 18), ("Rosters and shifts", 16), ("Absence and fatigue", 12)]),
        ("Environment", vec![("Noise", 14), ("Emissions and energy", 16), ("Water and de-icing run-off", 10), ("Waste", 10)]),
    ];
    let hubs: [(&str, &str, f64); 10] = [
        ("Flight", "Flight operations / Flights and movements", 0.12),
        ("Airline", "Commercial and finance / Airline agreements", 0.06),
        ("StaffMember", "People and rosters / Staff and organisations", 0.06),
        ("Stand", "Airfield / Aprons and stands", 0.05),
        ("Passenger", "Passengers / Check-in and documents", 0.05),
        ("Asset", "Assets and maintenance / Asset register", 0.05),
        ("Aircraft", "Flight operations / Flights and movements", 0.04),
        ("Terminal", "Terminal and landside / Terminal spaces and gates", 0.04),
        ("Bag", "Baggage / Bags and tags", 0.03),
        ("GroundHandler", "Turnaround and ground handling / Turnaround tasks", 0.03),
    ];
    const B: [&str; 35] = ["Assignment", "Schedule", "Event", "Record", "Request", "Inspection", "Allocation", "Plan", "Log", "Reading", "Status", "Alert", "Contract", "Zone", "Unit", "Order", "Check", "Report", "Movement", "Transfer", "Window", "Policy", "Roster", "Shift", "Batch", "Tag", "Scan", "Queue", "Delay", "Closure", "Permit", "Limit", "Notice", "Fault", "Charge"];
    let roles: Vec<String> = ["Airfield", "Terminal", "Baggage", "Cargo", "Security", "Safety", "Commercial", "Finance", "Maintenance", "Environment", "Rostering", "Passenger services", "Turnaround", "Fuel", "De-icing", "Customs liaison", "Operations centre", "Planning"]
        .iter()
        .flat_map(|a| ["manager", "duty manager", "lead", "coordinator"].iter().map(move |b| format!("{} {}", a, b)))
        .collect();
    const SRC_KINDS: [&str; 7] = ["postgres", "sqlserver", "snowflake", "mcp", "api", "kafka", "oracle"];
    let sources: Vec<(String, &str)> = (0..38).map(|i| (format!("sys_{:02}", i), SRC_KINDS[i % SRC_KINDS.len()])).collect();

    let mut ents: Vec<Ent> = Vec::new();
    let mut used: HashSet<String> = hubs.iter().map(|h| h.0.to_string()).collect();
    for (top, subs) in &tree {
        for (sub, count) in subs {
            let area = format!("{} / {}", top, sub);
            let want = ((*count as f64 * scale).round() as usize).max(2);
            let mut made = 0;
            let stem: String = sub
                .split(|c: char| !c.is_ascii_alphabetic())
                .filter(|w| !w.is_empty() && !matches!(w.to_lowercase().as_str(), "and" | "of" | "the"))
                .map(capital)
                .collect::<String>()
                .chars()
                .take(22)
                .collect();
            for (hn, home, _) in hubs.iter() {
                if *home == area {
                    ents.push(Ent { name: hn.to_string(), area: area.clone(), top: top.to_string(), src: 0, owner: String::new(), parent: None, hub: true, rels: Vec::new() });
                    made += 1;
                }
            }
            let mut bs: Vec<&str> = B.to_vec();
            rnd.shuffle(&mut bs);
            let mut i = 0;
            while made < want {
                let nm = format!("{}{}{}", stem, bs[i % bs.len()], if i < bs.len() { String::new() } else { (i / bs.len() + 1).to_string() });
                i += 1;
                if !used.insert(nm.clone()) {
                    continue;
                }
                ents.push(Ent { name: nm, area: area.clone(), top: top.to_string(), src: 0, owner: String::new(), parent: None, hub: false, rels: Vec::new() });
                made += 1;
            }
        }
    }
    let n = ents.len();
    for e in ents.iter_mut() {
        e.src = rnd.below(sources.len());
        let first = e.top.split_whitespace().next().unwrap_or("").to_lowercase();
        let mine: Vec<&String> = roles.iter().filter(|r| r.split_whitespace().next().map(|w| first.contains(&w.to_lowercase()) || e.top.to_lowercase().contains(&w.to_lowercase())).unwrap_or(false)).collect();
        e.owner = if mine.is_empty() { rnd.choice(&roles).clone() } else { (*rnd.choice(&mine)).clone() };
    }
    let mut by_area: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut by_top: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, e) in ents.iter().enumerate() {
        by_area.entry(e.area.clone()).or_default().push(i);
        by_top.entry(e.top.clone()).or_default().push(i);
    }
    // kinds: 15% of the ordinary entities extend one in their own sub-area, at most 3 levels
    let mut depth: HashMap<String, usize> = HashMap::new();
    for i in 0..n {
        if ents[i].hub || rnd.f64() >= 0.15 {
            continue;
        }
        let pool: Vec<usize> = by_area[&ents[i].area].iter().copied().filter(|&p| (p != i && ents[p].parent.is_none()) || ents[p].hub).collect();
        if pool.is_empty() {
            continue;
        }
        let p = *rnd.choice(&pool);
        let d = depth.get(&ents[p].name).copied().unwrap_or(0) + 1;
        if d <= 3 && p != i {
            ents[i].parent = Some(ents[p].name.clone());
            depth.insert(ents[i].name.clone(), d);
        }
    }
    // links: about 1.5 of its own each, 60% in the sub-area, 25% in the top area, 15% anywhere
    for i in 0..n {
        let k = (rnd.gauss(1.5, 0.9) + 0.5).max(0.0) as usize;
        for _ in 0..k {
            let r = rnd.f64();
            let t = if r < 0.6 { *rnd.choice(&by_area[&ents[i].area]) } else if r < 0.85 { *rnd.choice(&by_top[&ents[i].top]) } else { rnd.below(n) };
            if t == i {
                continue;
            }
            let (name, to) = (format!("{}_{}", rnd.choice(&VERBS), snake(&ents[t].name)), ents[t].name.clone());
            ents[i].link(name, to);
        }
    }
    for (hn, _, share) in hubs.iter() {
        for e in rnd.sample(n, (n as f64 * share) as usize) {
            if ents[e].name != *hn {
                ents[e].link(format!("for_{}", snake(hn)), hn.to_string());
            }
        }
    }
    prune_inherited(&mut ents);

    let label = if format3 { format!("ap{}f3", n) } else { format!("ap{}", n) };
    let mut w = Writer::new(&label);
    let mut man = format!("name: airport-shape-{}\nversion: 0.1.0\nformat: {}\ndescription: >\n  A generated space with the planned airport example's shape ({} entities), for timing only.\ndomains:\n", n, if format3 { 3 } else { 2 }, n);
    let mut areas_in_order: Vec<String> = Vec::new();
    for e in &ents {
        if !areas_in_order.contains(&e.area) {
            areas_in_order.push(e.area.clone());
        }
    }
    if format3 {
        // each top area once, its sub-areas nested under it
        let mut tops: Vec<&str> = Vec::new();
        for a in &areas_in_order {
            let t = a.split(" / ").next().unwrap_or(a);
            if !tops.contains(&t) {
                tops.push(t);
            }
        }
        for t in tops {
            man.push_str(&format!("  - name: \"{}\"\n    description: Everything about {}.\n    areas:\n", t, t.to_lowercase()));
            for a in areas_in_order.iter().filter(|a| a.split(" / ").next() == Some(t)) {
                let sub = a.split(" / ").nth(1).unwrap_or("");
                man.push_str(&format!("      - name: \"{}\"\n        description: Everything about {}.\n", sub, sub.to_lowercase()));
            }
        }
        w.write("fields/audit.yaml", "field_set: audit\ndescription: Who recorded a record and when.\nproperties:\n  recorded_at: { type: datetime, description: \"When it was first written\" }\n  recorded_by: { type: string, description: \"The person or system that wrote it\" }\n  changed_at: { type: datetime, description: \"When it last changed\" }\n  changed_by: { type: string, description: \"Who changed it last\" }\n");
        w.write("fields/validity.yaml", "field_set: validity\ndescription: When a record applies.\nproperties:\n  valid_from: { type: datetime, description: \"First moment it applies\" }\n  valid_to: { type: datetime, description: \"Last moment it applies; empty means still valid\" }\n");
        w.write("fields/planned_actual.yaml", "field_set: planned_actual\ndescription: A moment planned, estimated and done.\nproperties:\n  scheduled_at: { type: datetime, description: \"When it was planned\" }\n  estimated_at: { type: datetime, description: \"The latest estimate\" }\n  actual_at: { type: datetime, description: \"When it happened\" }\n");
    } else {
        for a in &areas_in_order {
            man.push_str(&format!("  - name: \"{}\"\n    description: Everything about {}.\n", a, a.to_lowercase()));
        }
    }
    w.write("ontology.yaml", &man);
    for (c, k) in &sources {
        let extra = if *k == "mcp" { format!("server: {}_mcp\n", c) } else { String::new() };
        w.write(&format!("sources/{}.yaml", c), &format!("connection: {}\nkind: {}\n{}description: A {} system that holds part of the airport's operational data.\n", c, k, extra, k));
    }
    const FW: [&str; 24] = ["code", "label", "opened_at", "closed_at", "capacity", "duration_minutes", "priority", "zone", "operator", "airline_code", "reference", "cost", "weight_kg", "count", "notes", "planned_at", "actual_at", "risk_level", "shift", "valid_from", "valid_to", "recorded_by", "terminal_code", "stand_code"];
    let mut gid: HashMap<String, usize> = HashMap::new();
    let mut guards_by_ent: HashMap<String, Vec<String>> = HashMap::new();
    let mut cons: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut n_guards = 0;
    for e in &ents {
        let sn = snake(&e.name);
        let pre: String = {
            let p: String = e.top.split_whitespace().filter(|w| *w != "and").filter_map(|w| w.chars().next()).collect::<String>().to_uppercase().chars().take(3).collect();
            format!("{:X<3}", p)
        };
        let mut y = format!("type: {}\ndescription: >\n  One {} at the airport. Operations staff and agents read this\n  before they touch anything that depends on it.\ndomain: \"{}\"\n", e.name, words_of(&sn), e.area);
        if let Some(p) = &e.parent {
            y.push_str(&format!("extends: {}\n", p));
        }
        let mut props = String::new();
        let nf = if e.parent.is_none() {
            props.push_str(&format!("  {}_id: {{ type: string, key: true, description: \"Identifier of the {}\" }}\n  status: {{ type: enum, values: [planned, active, closed], description: \"Where it is in its life\" }}\n  capacity: {{ type: integer, description: \"How many it can take at once\" }}\n", sn, words_of(&sn)));
            (rnd.gauss(6.8 - 3.0 + if e.hub { 12.0 } else { 0.0 }, 2.5).max(2.0)) as usize
        } else {
            *rnd.choice(&[0usize, 0, 1, 2])
        };
        for fi in rnd.sample(FW.len(), nf.min(FW.len())) {
            let f = FW[fi];
            if f == "capacity" {
                continue;
            }
            props.push_str(&format!("  {}_{}: {{ type: {}, description: \"The {} of this {}\" }}\n", sn, f, field_type(f), words_of(f), words_of(&sn)));
        }
        y.push_str(&if props.is_empty() { "properties: {}\n".to_string() } else { format!("properties:\n{}", props) });
        if format3 && e.parent.is_none() {
            let mut inc: Vec<String> = Vec::new();
            if rnd.f64() < 0.27 {
                inc.push("audit".into());
            }
            if rnd.f64() < 0.10 {
                inc.push("validity".into());
            }
            if rnd.f64() < 0.04 {
                inc.push("{ set: planned_actual, prefix: start }".into());
                inc.push("{ set: planned_actual, prefix: end }".into());
            }
            if !inc.is_empty() {
                y.push_str(&format!("includes: [{}]\n", inc.join(", ")));
            }
        }
        if !e.rels.is_empty() {
            y.push_str("relationships:\n");
            for (rn, to) in &e.rels {
                y.push_str(&format!("  {}: {{ to: {}, cardinality: many-to-one, description: \"Which {} this one {}\" }}\n", rn, to, to, rn.split('_').next().unwrap_or("uses")));
            }
        }
        let (c, k) = &sources[e.src];
        if e.parent.is_none() {
            y.push_str(&format!("source:\n  connection: {}\n  {}\n  key: {}_id\n", c, if *k == "mcp" { format!("tool: list_{}", sn) } else { format!("table: ops.{}", sn) }, sn));
        }
        y.push_str(&format!("owner: {}\n", e.owner));
        let sub = e.area.split(" / ").nth(1).unwrap_or("");
        w.write(&format!("types/{}/{}/{}.yaml", slug(&e.top), slug(sub), sn), &y);
        let k = (rnd.gauss(1.1 * if e.hub { 4.0 } else { 0.97 }, 0.9) + 0.5).max(0.0) as usize;
        for _ in 0..k {
            let c = gid.entry(pre.clone()).or_insert(0);
            *c += 1;
            n_guards += 1;
            let g = format!("{}-{:03}", pre, c);
            let (rule, nm) = *rnd.choice(&RULES);
            cons.entry(e.area.clone()).or_default().push(format!("  - id: {}\n    name: {} {}\n    applies_to: {}\n    rule: {}\n    severity: {}\n    rationale: Agreed with operations after a past incident; the reason is written here so an agent can repeat it.\n    owner: {}\n", g, e.name, nm, e.name, rule, rnd.choice(&SEVERITIES), e.owner));
            guards_by_ent.entry(e.name.clone()).or_default().push(g);
        }
    }
    for (a, items) in &cons {
        let (top, sub) = a.split_once(" / ").unwrap_or((a, ""));
        let many = items.len() > 50;
        for (i, chunk) in items.chunks(50).enumerate() {
            let suffix = if many { format!("-{}", i + 1) } else { String::new() };
            w.write(&format!("constraints/{}/{}{}.yaml", slug(top), slug(sub), suffix), &format!("constraints:\n{}", chunk.join("\n")));
        }
    }
    let (mut na, mut nm, mut nfn) = (0, 0, 0);
    let mut mets: BTreeMap<String, String> = BTreeMap::new();
    let mut fns: BTreeMap<String, String> = BTreeMap::new();
    let bases = ["transactional", "transactional", "transactional", "transactional", "transactional", "transactional", "transactional", "transactional", "modelled", "modelled"];
    for e in &ents {
        let sn = snake(&e.name);
        let (c, k) = &sources[e.src];
        if rnd.f64() < 0.27 * if e.hub { 3.0 } else { 0.98 } {
            let all = ["open", "close", "reassign", "approve", "escalate"];
            for vi in rnd.sample(all.len(), if e.hub { 3 } else { 1 }) {
                let verb = all[vi];
                na += 1;
                let checks: Vec<String> = guards_by_ent.get(&e.name).map(|v| v.iter().take(3).cloned().collect()).unwrap_or_default();
                w.write(&format!("actions/{}/{}_{}.yaml", slug(&e.top), verb, sn), &format!("action: {}_{}\ndescription: {} one {}.\ninputs:\n  item: {}\nchecks: [{}]\nrequires_approval_from: Duty manager\nside_effects: Updates the status in the operations system.\n", verb, sn, capital(verb), words_of(&sn), e.name, checks.join(", ")));
            }
        }
        if rnd.f64() < 0.17 && *k != "mcp" && e.parent.is_none() {
            nm += 1;
            mets.entry(e.top.clone()).or_default().push_str(&format!("  - metric: {}_count_daily\n    description: How many {}s were active per day.\n    source:\n      connection: {}\n      table: ops.{}\n      filter: status = 'active'\n      measure: count distinct {}_id\n    grain: day\n    basis: {}\n    owner: {}\n", sn, words_of(&sn), c, sn, sn, rnd.choice(&bases), e.owner));
        }
        if rnd.f64() < 0.04 {
            nfn += 1;
            fns.entry(e.top.clone()).or_default().push_str(&format!("  - function: look_up_{}\n    description: Fetch one {} from its system.\n    inputs: {{ id: string }}\n    outputs: {{ row: json }}\n    runs: {{ kind: manual }}\n    owner: {}\n", sn, words_of(&sn), e.owner));
        }
    }
    if format3 {
        // one logic file per area, with both metrics and functions
        let mut tops: Vec<&String> = mets.keys().chain(fns.keys()).collect();
        tops.sort();
        tops.dedup();
        for a in tops {
            let mut text = String::new();
            if let Some(m) = mets.get(a) {
                text.push_str(&format!("metrics:\n{}", m));
            }
            if let Some(f) = fns.get(a) {
                text.push_str(&format!("functions:\n{}", f));
            }
            w.write(&format!("logic/{}.yaml", slug(a)), &text);
        }
    } else {
        for (a, items) in &mets {
            w.write(&format!("logic/{}-metrics.yaml", slug(a)), &format!("metrics:\n{}", items));
        }
        for (a, items) in &fns {
            w.write(&format!("logic/{}-functions.yaml", slug(a)), &format!("functions:\n{}", items));
        }
    }
    let mut nt = 0;
    let mut terms: BTreeMap<String, String> = BTreeMap::new();
    for i in rnd.sample(n, (n as f64 * 0.87 / 1.6) as usize) {
        let suffixes = [" ref", " code", " desk word"];
        let k = *rnd.choice(&[1usize, 2, 2]);
        for si in rnd.sample(suffixes.len(), k) {
            nt += 1;
            terms.entry(ents[i].top.clone()).or_default().push_str(&format!("  - term: {}{}\n    means: {}\n    description: What the control room calls it.\n", words_of(&snake(&ents[i].name)), suffixes[si], ents[i].name));
        }
    }
    for (a, items) in &terms {
        w.write(&format!("glossary/{}.yaml", slug(a)), &format!("terms:\n{}", items));
    }
    let (hub, typical, other) = pick(&ents);
    Made {
        label,
        entities: n,
        links: ents.iter().map(|e| e.rels.len()).sum(),
        guardrails: n_guards,
        actions: na,
        metrics: nm,
        functions: nfn,
        sources: sources.len(),
        words: nt,
        areas: areas_in_order.len(),
        kinds: depth.len(),
        files: w.files,
        dir: w.dir,
        hub,
        typical,
        other,
    }
}

/// Copy a folder (a space) to another place, for a save that must not touch the original.
pub fn copy_dir(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to);
    for entry in walk(from) {
        let rel = entry.strip_prefix(from).unwrap();
        let dest = to.join(rel);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::copy(&entry, &dest).unwrap();
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out
}

/// A draft to bundle onto a space that already has content (readiness WP 10, "Reviewing a
/// bundle"): `n` new entities whose names start with `prefix`, in areas of their own named in each
/// entity's `domain:`; links mostly inside the area, except that the first area also points at the
/// second (so accepting it alone needs the second); about 1.6 guardrails and 0.3 actions per
/// entity; four sources; a few blocking guardrails with no rationale and entities with no key,
/// for "Look at these first". No `ontology.yaml`: the caller lists the areas (returned) in its own.
/// At 312 it is Part 7's example: +312 entities, about +1,040 links, +505 guardrails, +96 actions.
/// A separate generator, so `readiness`'s numbers (and the scale tests' spaces) stay the same.
pub fn draft(n: usize, seed: u64, prefix: &str) -> (Made, Vec<String>) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut rnd = Rng::new(seed);
    const A: [&str; 40] = ["Gate", "Stand", "Runway", "Taxiway", "Flight", "Aircraft", "Baggage", "Belt", "Checkin", "Security", "Lane", "Lounge", "Crew", "Slot", "Fuel", "Deicing", "Catering", "Cargo", "Customs", "Passenger", "Ticket", "Boarding", "Tow", "Pushback", "Maintenance", "Hangar", "Tower", "Radar", "Weather", "Notam", "Incident", "Permit", "Vendor", "Retail", "Parking", "Shuttle", "Bus", "Jetbridge", "Apron", "Terminal"];
    const B: [&str; 30] = ["Assignment", "Schedule", "Event", "Record", "Request", "Inspection", "Allocation", "Plan", "Log", "Reading", "Status", "Alert", "Contract", "Zone", "Unit", "Order", "Check", "Report", "Movement", "Transfer", "Window", "Policy", "Roster", "Shift", "Batch", "Tag", "Scan", "Queue", "Delay", "Closure"];
    const AREAS: [&str; 12] = ["Stands", "Runways", "Taxiways", "Pushback", "Aprons", "Lighting", "Fuelling", "Towing", "Gates", "Bridges", "Ramps", "Hangars"];
    let mut pool: Vec<String> = A.iter().flat_map(|a| B.iter().map(move |b| format!("{}{}{}", prefix, a, b))).collect();
    rnd.shuffle(&mut pool);
    let names: Vec<String> = pool.into_iter().take(n).collect();
    let n = names.len();
    let n_areas = (n / 40).clamp(8, AREAS.len());
    let area_names: Vec<String> = AREAS.iter().take(n_areas).map(|a| a.to_string()).collect();
    let owners = ["Asha Okoro", "Ben Lindqvist", "Chen Moreau", "Dana Tanaka", "Elif Ruiz"];
    let pre = snake(prefix);
    let sources: Vec<String> = (0..4).map(|i| format!("{}_src_{:03}", pre, i)).collect();
    let mut ents: Vec<Ent> = names
        .iter()
        .map(|nm| {
            let a = ((rnd.f64().powf(1.3) * n_areas as f64) as usize).min(n_areas - 1);
            Ent { name: nm.clone(), area: area_names[a].clone(), top: area_names[a].clone(), src: rnd.below(sources.len()), owner: rnd.choice(&owners).to_string(), parent: None, hub: false, rels: Vec::new() }
        })
        .collect();
    let mut depth: HashMap<String, usize> = HashMap::new();
    for i in 0..n {
        if i > 10 && rnd.f64() < 0.15 {
            let same: Vec<usize> = (0..i).filter(|p| ents[*p].area == ents[i].area).collect();
            if same.is_empty() {
                continue;
            }
            let p = *rnd.choice(&same);
            let d = depth.get(&ents[p].name).copied().unwrap_or(0) + 1;
            if d <= 3 {
                ents[i].parent = Some(ents[p].name.clone());
                depth.insert(ents[i].name.clone(), d);
            }
        }
    }
    let mut by_area: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, e) in ents.iter().enumerate() {
        by_area.entry(e.area.clone()).or_default().push(i);
    }
    for i in 0..n {
        let k = *rnd.choice(&[2usize, 3, 3, 4, 4, 4]);
        for _ in 0..k {
            let home = &by_area[&ents[i].area];
            let t = if ents[i].area == area_names[0] && n_areas > 1 && rnd.f64() < 0.1 { *rnd.choice(&by_area[&area_names[1]]) } else { *rnd.choice(home) };
            let (name, to) = (format!("{}_{}", rnd.choice(&VERBS), snake(&ents[t].name)), ents[t].name.clone());
            ents[i].link(name, to);
        }
    }
    prune_inherited(&mut ents);

    let label = format!("draft{}", n);
    let dir = std::env::temp_dir().join(format!("lorefile-synth-{}-{}-{}", label, std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let mut w = Writer { dir, files: 0 };
    for (i, c) in sources.iter().enumerate() {
        w.write(&format!("sources/{}.yaml", c), &format!("connection: {}\nkind: {}\ndescription: The system that holds part of the draft's operational data.\n", c, ["postgres", "snowflake", "bigquery", "mysql"][i % 4]));
    }
    const FIELD_WORDS: [&str; 12] = ["code", "label", "opened_at", "closed_at", "duration_minutes", "priority", "zone", "operator", "cost_usd", "reference", "planned_at", "actual_at"];
    let prefix_id: String = prefix.chars().filter(|c| c.is_ascii_alphabetic()).take(3).collect::<String>().to_uppercase();
    let mut guard_id = 0usize;
    let mut guards_by_ent: HashMap<String, Vec<String>> = HashMap::new();
    let mut cons_by_area: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in &ents {
        let sn = snake(&e.name);
        let mut y = format!("type: {}\ndescription: >\n  One {} on the airside. Operations staff and agents read this\n  before they touch anything that depends on it.\ndomain: \"{}\"\n", e.name, words_of(&sn), e.area);
        if let Some(p) = &e.parent {
            y.push_str(&format!("extends: {}\n", p));
        }
        let no_key = e.parent.is_none() && rnd.f64() < 0.02;
        let mut props = String::new();
        if e.parent.is_none() {
            if !no_key {
                props.push_str(&format!("  {}_id: {{ type: string, key: true, description: \"Identifier of the {}\" }}\n", sn, words_of(&sn)));
            }
            props.push_str("  status: { type: enum, values: [planned, active, closed], description: \"Where it is in its life\" }\n");
            props.push_str("  capacity: { type: integer, description: \"How many it can take at once\" }\n");
        }
        let nf = rnd.between(3, 8);
        for fi in rnd.sample(FIELD_WORDS.len(), nf) {
            let f = FIELD_WORDS[fi];
            props.push_str(&format!("  {}_{}: {{ type: {}, description: \"The {} of this {}\" }}\n", sn, f, field_type(f), words_of(f), words_of(&sn)));
        }
        y.push_str(&format!("properties:\n{}", props));
        if !e.rels.is_empty() {
            y.push_str("relationships:\n");
            for (rn, to) in &e.rels {
                y.push_str(&format!("  {}: {{ to: {}, cardinality: many-to-one, description: \"Which {} this one {}\" }}\n", rn, to, to, rn.split('_').next().unwrap_or("uses")));
            }
        }
        if e.parent.is_none() && !no_key {
            y.push_str(&format!("source:\n  connection: {}\n  table: airside.{}\n  key: {}_id\n", sources[e.src], sn, sn));
        }
        y.push_str(&format!("owner: {}\n", e.owner));
        w.write(&format!("types/{}/{}.yaml", slug(&e.area), sn), &y);
        for _ in 0..*rnd.choice(&[0usize, 1, 1, 2, 2, 2, 2, 3]) {
            guard_id += 1;
            let gid = format!("{}-{:05}", prefix_id, guard_id);
            let (rule, nm) = *rnd.choice(&RULES);
            let sev = *rnd.choice(&SEVERITIES);
            let why = if sev == "block" && rnd.f64() < 0.04 { String::new() } else { "    rationale: Agreed with operations after a past incident.\n".to_string() };
            cons_by_area.entry(e.area.clone()).or_default().push(format!("  - id: {}\n    name: {} {}\n    applies_to: {}\n    rule: {}\n    severity: {}\n{}    owner: {}\n", gid, e.name, nm, e.name, rule, sev, why, e.owner));
            guards_by_ent.entry(e.name.clone()).or_default().push(gid);
        }
    }
    for (a, items) in &cons_by_area {
        for (i, chunk) in items.chunks(40).enumerate() {
            w.write(&format!("constraints/{}/rules_{:02}.yaml", slug(a), i + 1), &format!("constraints:\n{}", chunk.join("\n")));
        }
    }
    let mut n_act = 0;
    for e in &ents {
        if rnd.f64() < 0.3 {
            n_act += 1;
            let sn = snake(&e.name);
            let verb = *rnd.choice(&["open", "close", "reassign", "approve", "escalate"]);
            let checks: Vec<String> = guards_by_ent.get(&e.name).map(|v| v.iter().take(2).cloned().collect()).unwrap_or_default();
            w.write(&format!("actions/{}/{}_{}.yaml", slug(&e.area), verb, sn), &format!("action: {}_{}\ndescription: {} one {}.\ninputs:\n  item: {}\nchecks: [{}]\nrequires_approval_from: Duty manager\nside_effects: Updates the status in the operations system.\n", verb, sn, capital(verb), words_of(&sn), e.name, checks.join(", ")));
        }
    }
    let (hub, typical, other) = pick(&ents);
    let made = Made {
        label,
        entities: n,
        links: ents.iter().map(|e| e.rels.len()).sum(),
        guardrails: guard_id,
        actions: n_act,
        metrics: 0,
        functions: 0,
        sources: sources.len(),
        words: 0,
        areas: n_areas,
        kinds: depth.len(),
        files: w.files,
        dir: w.dir,
        hub,
        typical,
        other,
    };
    (made, area_names)
}
