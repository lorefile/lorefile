//! Business templates (specs/2026-12-18-starting-templates.md, experimental): each template alone,
//! and every combination of them, makes a space that compiles with no error and no warning (the only
//! things it asks are its open questions, which are no warning); the core and shared parts are
//! written once; a template brings no row, no source and no binding; `started_from` is written; and
//! an unknown name is refused with the list. Through the library alone, so every feature set runs it.

use lorefile::{Error, Space, Template};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

fn scratch(tag: &str) -> PathBuf {
    let n = N.fetch_add(1, Ordering::SeqCst);
    let d = std::env::temp_dir().join(format!("lorefile-templates-{}-{}-{}", std::process::id(), n, tag));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// Every file under `dir` as (path inside it, text).
fn files(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else {
                out.insert(p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read_to_string(&p).unwrap());
            }
        }
    }
    out
}

/// Every combination of the four, each in the page's order: 4 alone, then 11 together.
fn combinations() -> Vec<Vec<String>> {
    let names: Vec<String> = Template::list().into_iter().map(|t| t.name).collect();
    let mut out = Vec::new();
    for mask in 1u32..(1 << names.len()) {
        out.push(names.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, n)| n.clone()).collect());
    }
    out.sort_by_key(|c: &Vec<String>| c.len());
    out
}

fn make(names: &[String]) -> (PathBuf, Space) {
    let dir = scratch(&names.join("-"));
    let asked: Vec<&str> = names.iter().map(String::as_str).collect();
    let space = Space::create_from_templates(&dir, "sam-co", &asked).unwrap_or_else(|e| panic!("{:?}: {:?}", names, e));
    (dir, space)
}

#[test]
fn four_templates_in_the_pages_order() {
    let list = Template::list();
    let names: Vec<&str> = list.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["d2c", "saas", "services", "agency"]);
    for t in &list {
        assert!(!t.title.is_empty() && !t.summary.is_empty() && t.version == 1, "{:?}", t);
        // the core comes with each
        for core in ["Customer", "Person", "Offer"] {
            assert!(t.entities.iter().any(|e| e == core), "{} lacks {}", t.name, core);
        }
        assert!(t.questions.len() >= 6 && t.questions.iter().all(|q| q.ends_with('?')), "{}: {:?}", t.name, t.questions);
        assert!(!t.suggested_packs.is_empty());
    }
    let saas = &list[1];
    assert_eq!(saas.suggested_packs, ["stripe", "amplitude", "crm"]);
}

#[test]
fn each_template_and_every_combination_compiles_clean() {
    let all = combinations();
    assert_eq!(all.len(), 15);
    for names in all {
        let (dir, space) = make(&names);
        let report = space.validate();
        let said: Vec<String> = report.diagnostics().iter().map(|d| format!("{} {} [{}]", d.code, d.message, d.file)).collect();
        assert!(said.is_empty(), "{:?} says:\n{}", names, said.join("\n"));
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn core_and_shared_parts_are_written_once_and_nothing_but_definitions() {
    for names in combinations() {
        let (dir, _) = make(&names);
        let fs = files(&dir);
        // one file per entity, and no entity twice
        let mut entities: BTreeMap<String, usize> = BTreeMap::new();
        for (rel, text) in &fs {
            if let Some(line) = text.lines().find(|l| l.starts_with("entity: ")) {
                assert!(rel.starts_with("types/"), "{}", rel);
                *entities.entry(line["entity: ".len()..].trim().to_string()).or_default() += 1;
            }
        }
        assert!(entities.values().all(|n| *n == 1), "{:?}: {:?}", names, entities);
        for core in ["Customer", "Person", "Offer"] {
            assert_eq!(entities.get(core), Some(&1), "{:?}", names);
        }
        let needs_invoice = names.iter().any(|n| n != "d2c");
        assert_eq!(entities.contains_key("Invoice"), needs_invoice, "{:?}", names);
        // the work part (a retainer is one thing in services and agencies, with the time spent on it)
        for shared in ["Engagement", "Retainer", "Deliverable", "TimeEntry"] {
            assert_eq!(entities.contains_key(shared), names.iter().any(|n| n == "services" || n == "agency"), "{:?}: {}", names, shared);
        }
        // definitions only: no rows, no source, no binding, no data folder, no `uses:`, no template file
        for (rel, text) in &fs {
            assert!(!rel.starts_with("data/") && !rel.starts_with("sources/") && !rel.ends_with(".csv") && rel != "template.yaml", "{:?} wrote {}", names, rel);
            for key in ["instances:", "source:", "sources:", "connection:", "uses:"] {
                assert!(!text.lines().any(|l| l.trim_start().starts_with(key)), "{:?}: {} has `{}`", names, rel, key);
            }
        }
        // every entity has a key, its own or its parent's, and every link says which field holds the other end's key
        for (rel, text) in fs.iter().filter(|(r, _)| r.starts_with("types/")) {
            assert!(text.contains("key: true") || text.lines().any(|l| l.starts_with("extends: ")), "{}: {} has no key", names.join("+"), rel);
            for link in text.lines().filter(|l| l.contains("{ to: ")) {
                assert!(link.contains(" via: "), "{}: {} has a link with no via: {}", names.join("+"), rel, link);
            }
        }
        // a new space's description is a plain fact, never an instruction to the AIs that read it first
        let manifest = &fs["ontology.yaml"];
        assert!(manifest.contains("What this business does is not written here yet.") && !manifest.contains("Say in"), "{}", manifest);
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn saas_and_services_start_as_the_spec_says_with_started_from() {
    let (dir, space) = make(&["saas".into(), "services".into()]);
    let fs = files(&dir);
    let manifest = &fs["ontology.yaml"];
    assert!(manifest.contains("started_from: [saas@1, services@1]"), "{}", manifest);
    assert!(manifest.starts_with("name: sam-co\n") && manifest.contains("format: 5"), "{}", manifest);
    let count = |needle: &str| fs.values().map(|t| t.lines().filter(|l| l.trim_start().starts_with(needle)).count()).sum::<usize>();
    assert_eq!(count("entity: "), 14);
    let guardrails: usize = fs.iter().filter(|(r, _)| r.starts_with("constraints/")).map(|(_, t)| t.lines().filter(|l| l.starts_with("  - id: ")).count()).sum();
    assert_eq!(guardrails, 7, "guardrails");
    assert_eq!(fs.values().map(|t| t.matches("status: open").count()).sum::<usize>(), 12, "questions");
    assert_eq!(fs["glossary.yaml"].lines().filter(|l| l.starts_with("  - term: ")).count(), 14, "words");
    // the two Billing areas are one
    assert_eq!(manifest.matches("- name: Billing").count(), 1, "{}", manifest);
    assert!(space.validate().ok());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_unknown_name_is_refused_with_the_list_and_nothing_is_written() {
    let dir = scratch("unknown");
    match Space::create_from_templates(&dir, "sam-co", &["saas", "shop"]) {
        Err(Error::Refused { message }) => assert!(message.contains("no template called 'shop'") && message.contains("d2c, saas, services, agency"), "{}", message),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert!(!dir.exists());
    // a folder that holds a space already is refused too, and left as it was
    let (made, _) = make(&["d2c".into()]);
    let before = files(&made);
    assert!(matches!(Space::create_from_templates(&made, "again", &["saas"]), Err(Error::Refused { .. })));
    assert_eq!(files(&made), before);
    std::fs::remove_dir_all(&made).ok();
}

#[test]
fn each_suggested_pack_sits_beside_its_template_with_its_prefix() {
    // what the page's "Use stripe" writes: `uses:` with the pack's prefix where its names would meet a template's
    let prefix = |p: &str| -> Option<&str> {
        match p {
            "shopify" => Some("Shopify"),
            "stripe" => Some("Stripe"),
            "amplitude" => Some("Amplitude"),
            "meta-ads" => Some("Meta"),
            "google-ads" => Some("Google"),
            _ => None,
        }
    };
    for t in Template::list() {
        let (dir, _) = make(&[t.name.clone()]);
        let mut manifest = std::fs::read_to_string(dir.join("ontology.yaml")).unwrap();
        manifest.push_str("uses:\n");
        for p in &t.suggested_packs {
            manifest.push_str(&match prefix(p) {
                Some(x) => format!("  - {{ pack: {}, prefix: {} }}\n", p, x),
                None => format!("  - {{ pack: {} }}\n", p),
            });
        }
        std::fs::write(dir.join("ontology.yaml"), manifest).unwrap();
        let space = Space::load(&dir).unwrap();
        // W127: a pack brings actions, and no action checks the template's guardrails yet: the owner's next step
        let said: Vec<String> = space.validate().diagnostics().iter().filter(|d| d.code != "W127").map(|d| format!("{} {}", d.code, d.message)).collect();
        assert!(said.is_empty(), "{} with {:?}:\n{}", t.name, t.suggested_packs, said.join("\n"));
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn a_key_renamed_as_its_description_allows_breaks_no_link() {
    // every link says `via:` (0.4.27 review, S1): Customer keyed `account_id`, as a billing system may have it
    for names in combinations() {
        let (dir, _) = make(&names);
        let path = dir.join("types/customer.yaml");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("  customer_id: { type: string, key: true"), "{}", text);
        std::fs::write(&path, text.replace("  customer_id: { type: string, key: true", "  account_id: { type: string, key: true")).unwrap();
        let space = Space::load(&dir).unwrap();
        let said: Vec<String> = space.validate().diagnostics().iter().map(|d| format!("{} {}", d.code, d.message)).collect();
        assert!(said.is_empty(), "{:?}:\n{}", names, said.join("\n"));
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[test]
fn a_new_space_keeps_the_name_it_was_given() {
    // walk of 0.4.27: the typed name is the manifest's `name:`, as a rename writes it; the folder is its id
    let dir = scratch("typed");
    Space::create_from_templates(&dir, "Client: Brand C", &["d2c"]).unwrap();
    let manifest = std::fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    assert!(manifest.starts_with("name: \"Client: Brand C\"\n"), "{}", manifest);
    assert!(manifest.contains("Client: Brand C. Started from the D2C brand template. What this business does is not written here yet."), "{}", manifest);
    std::fs::remove_dir_all(&dir).ok();
}
