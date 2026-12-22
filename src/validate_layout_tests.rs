//! W195 (0.4.29): definitions that look like one customer's, kept beside the rest of a space. It speaks for five
//! or more of the space's own entities named after one customer, and for one shape defined under two customers'
//! names; it stays quiet for ordinary first words (an area, an entity, a plain word, a system, the space's own
//! name), for a space of one customer's entities alone, and for what a base brings, a retired or a private entity.
//! Every name is made up (Acme, Globex, Initech, Northwind).

use crate::ontology::Ontology;
use std::path::PathBuf;

fn folder(files: &[(&str, &str)]) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("lorefile-layout-{}-{}", std::process::id(), n));
    let _ = std::fs::remove_dir_all(&d);
    for (rel, text) in files {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    d
}

/// The W195 warnings of the space in `dir`, as "subject: message".
fn said_in(dir: &std::path::Path) -> Vec<String> {
    let ont = Ontology::from_raw(crate::loader::load(dir).unwrap());
    super::validate(&ont).diags.into_iter().filter(|d| d.code == "W195").map(|d| d.subject.map(|s| s.name).unwrap_or_default() + ": " + &d.message).collect()
}

fn said(files: &[(&str, &str)]) -> Vec<String> {
    let d = folder(files);
    let out = said_in(&d);
    let _ = std::fs::remove_dir_all(&d);
    out
}

/// One entity's file, keyed by `id`, with its other fields and an optional binding. Its description names the first
/// word of its name as a name, the way a customer's entities are described ("… for Acme, as its shop exports them").
fn entity(name: &str, fields: &str, binding: Option<&str>) -> (String, String) {
    let first: String = name.chars().take(1).chain(name.chars().skip(1).take_while(|c| !c.is_uppercase())).collect();
    described(name, &format!("The rows of {} for {}, as its shop exports them.", name, first), fields, binding)
}

/// `entity` with its own description.
fn described(name: &str, description: &str, fields: &str, binding: Option<&str>) -> (String, String) {
    let source = binding.map(|b| format!("source: {{ connection: ops_wh, table: {} }}\n", b)).unwrap_or_default();
    (format!("types/{}.yaml", name.to_lowercase()), format!("entity: {}\ndescription: {}\nproperties: {{ id: {{ type: string, key: true }}, {} }}\n{}", name, description, fields, source))
}

/// The business's own side: what any space of an agency holds beside its customers'.
fn internal() -> Vec<(String, String)> {
    vec![
        ("ontology.yaml".into(), "name: agency-ops\nformat: 5\n".into()),
        ("sources/ops_wh.yaml".into(), "connection: ops_wh\nkind: bigquery\ndataset: ops\n".into()),
        entity("Retainer", "monthly_fee: number", None),
        entity("Invoice", "amount: number", None),
        entity("Engagement", "started_on: date", None),
    ]
}

const ACME: [(&str, &str); 6] = [
    ("AcmeOrders", "total: number"),
    ("AcmeShipments", "date: date, region: string, weight: number"),
    ("AcmeReturns", "date: date, reason: string"),
    ("AcmeSessions", "date: date, sessions: integer"),
    ("AcmeRefunds", "amount: number"),
    ("AcmeCustomers", "email_domain: string"),
];

fn with(mut files: Vec<(String, String)>, more: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    files.extend(more);
    files
}

fn borrowed(files: &[(String, String)]) -> Vec<(&str, &str)> {
    files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect()
}

#[test]
fn five_entities_named_after_one_customer_beside_the_rest_are_said_once() {
    let files = with(internal(), ACME.iter().map(|(n, f)| entity(n, f, Some(&format!("acme_marketing.{}", n.to_lowercase())))));
    let w = said(&borrowed(&files));
    assert_eq!(w.len(), 1, "{:?}", w);
    assert_eq!(
        w[0],
        "AcmeCustomers: 6 entities start with `Acme` (`AcmeCustomers`, `AcmeOrders`, `AcmeRefunds` and 3 more) and their tables are in one place: they look like one customer's (or one brand's, store's or region's), beside the rest of this space. When each customer reads its own, a space for that customer, built on a shared base, keeps them apart (`split_space`); when the business reads them side by side, each can be a kind of one shared entity (`extends`)"
    );
    // not bound yet: the names alone say it
    let files = with(internal(), ACME.iter().map(|(n, f)| entity(n, f, None)));
    let w = said(&borrowed(&files));
    assert!(w.len() == 1 && w[0].contains("start with `Acme` (`AcmeCustomers`, `AcmeOrders`, `AcmeRefunds` and 3 more): they look like one customer's"), "{:?}", w);
    // bound to one source, no place in the tables or the source: one source
    let mut files = with(internal(), ACME.iter().map(|(n, f)| entity(n, f, Some(&n.to_lowercase()))));
    files[1].1 = "connection: ops_wh\nkind: bigquery\n".into();
    assert!(said(&borrowed(&files))[0].contains("and 3 more) and read one source: "));
}

#[test]
fn the_fix_suggests_the_layout_and_names_the_ops() {
    let d = super::Diag { level: super::Level::Warning, code: "W195", message: String::new(), file: String::new(), subject: None, pair: None };
    let fix = super::fix_for(&d).unwrap();
    for part in ["Tell the user", "change nothing unless they agree", "one internal space", "`Orders`, not `AcmeOrders`", "`{{customer_tables}}`", "its schema, dataset, catalog or database", "a `default:` that names no customer", "so the base still validates alone", "kind of one shared entity (`extends`", "`uses: [{ space: <base> }]`", "`split_space", "`move", "Never an add in one space and a delete in another", "don't ask again"] {
        assert!(fix.contains(part), "{:?} in {}", part, fix);
    }
    assert!(!super::agent_fixes(&d), "the agent suggests it: it never fixes it by itself");
    assert!(crate::self_check::asks(&d), "a question for the person, never sent round again for it alone");
}

#[test]
fn fewer_than_five_or_nothing_else_beside_them_is_quiet() {
    let files = with(internal(), ACME.iter().take(4).map(|(n, f)| entity(n, f, None)));
    assert!(said(&borrowed(&files)).is_empty());
    // a space holding one customer's entities alone is already that customer's
    let mut files: Vec<(String, String)> = vec![("ontology.yaml".into(), "name: reporting\nformat: 5\n".into())];
    files.extend(ACME.iter().map(|(n, f)| entity(n, f, None)));
    assert!(said(&borrowed(&files)).is_empty());
    // a space named after the customer is its space
    let mut files = with(internal(), ACME.iter().map(|(n, f)| entity(n, f, None)));
    files[0].1 = "name: client-acme\nformat: 5\n".into();
    assert!(said(&borrowed(&files)).is_empty());
}

/// Ordinary first words: a system the business reads, a plain word, an entity's name, an area's word, a source.
#[test]
fn ordinary_first_words_are_quiet() {
    let rests = ["Orders", "Refunds", "Customers", "Sessions", "Payouts", "Disputes"];
    for (word, extra) in [
        ("Shopify", None),
        ("Stripe", None),
        ("Daily", None),
        ("Raw", None),
        ("Campaign", None),
        ("Ledger", Some(("types/ledger.yaml", "entity: Ledger\ndescription: The books.\nproperties: { id: { type: string, key: true } }\n"))),
        ("Finance", Some(("ontology.yaml", "name: agency-ops\nformat: 5\nareas:\n  - name: Finance\n"))),
        ("Northwind", Some(("sources/northwind.yaml", "connection: northwind\nkind: postgres\n"))),
    ] {
        let mut files = with(internal(), rests.iter().map(|r| entity(&format!("{}{}", word, r), "n: number", None)));
        if let Some((path, text)) = extra {
            files.retain(|(p, _)| p != path);
            files.push((path.into(), text.into()));
        }
        assert!(said(&borrowed(&files)).is_empty(), "{} is an ordinary first word", word);
    }
}

/// A word the space writes as a plain word, or never as a name, is no customer's: an airport's `GateAssignment`,
/// `GateSchedule` … beside "One gate assignment". A row or the place its tables are says it is one.
#[test]
fn a_word_never_written_as_a_name_is_quiet() {
    let rests = ["Assignment", "Schedule", "Event", "Record", "Request", "Inspection"];
    let nouns = |text: &dyn Fn(&str) -> String, binding: &dyn Fn(&str) -> Option<String>| with(internal(), rests.iter().map(|r| described(&format!("Gate{}", r), &text(r), "n: number", binding(r).as_deref())));
    let plain = |r: &str| format!("One gate {} at the airport.", r.to_lowercase());
    assert!(said(&borrowed(&nouns(&plain, &|_| None))).is_empty());
    // a capital at the start of a sentence says nothing
    assert!(said(&borrowed(&nouns(&|r| format!("Gate {} rows.", r.to_lowercase()), &|_| None))).is_empty());
    // in lower case more often than with a capital: still a plain word
    let mostly = |r: &str| if r == "Event" { "Kept for the Gate team.".to_string() } else { plain(r) };
    assert!(said(&borrowed(&nouns(&mostly, &|_| None))).is_empty());
    // never in lower case, and in the place its entities' tables are, or in a row: a name
    let bare = |r: &str| format!("{} rows.", r);
    assert!(said(&borrowed(&nouns(&bare, &|_| None))).is_empty(), "nothing says it is a name");
    assert_eq!(said(&borrowed(&nouns(&bare, &|r| Some(format!("gate_marketing.{}", r.to_lowercase()))))).len(), 1);
    let mut files = nouns(&bare, &|_| None);
    files.push(("types/client.yaml".into(), "entity: Client\ndescription: Who the agency works for.\nproperties: { client_id: { type: string, key: true } }\ninstances:\n  - { client_id: gate }\n".into()));
    assert_eq!(said(&borrowed(&files)).len(), 1, "a client's row");
    // the same in backticks is code
    assert!(said(&borrowed(&nouns(&|r| format!("{} rows of `Gate`, for the `Gate` team.", r), &|_| None))).is_empty());
}

#[test]
fn what_a_base_brings_a_retired_or_a_private_entity_is_never_counted() {
    // the customer's entities come from a base beside the space: they are the base's, not this space's
    let mut files: Vec<(String, String)> = vec![("base/ontology.yaml".into(), "name: reporting\nformat: 5\n".into())];
    for (n, f) in ACME {
        let (p, t) = entity(n, f, None);
        files.push((format!("base/{}", p), t));
    }
    for (p, t) in internal() {
        let t = if p == "ontology.yaml" { "name: agency-ops\nformat: 5\nuses:\n  - { space: base }\n".to_string() } else { t };
        files.push((format!("main/{}", p), t));
    }
    let d = folder(&borrowed(&files));
    let ont = Ontology::from_raw(crate::loader::load(&d.join("main")).unwrap());
    assert!(ont.types.contains_key("AcmeOrders"), "the base's entities are read in main");
    assert!(said_in(&d.join("main")).is_empty() && said_in(&d.join("base")).is_empty());
    let _ = std::fs::remove_dir_all(&d);
    // a retired one is not counted: five left in use, then four
    let retire = |files: &mut Vec<(String, String)>, name: &str| {
        let f = files.iter_mut().find(|(p, _)| *p == format!("types/{}.yaml", name.to_lowercase())).unwrap();
        f.1.push_str("retired: { since: 2026-11-03, use: Invoice, reason: Folded into invoices. }\n");
    };
    let mut files = with(internal(), ACME.iter().map(|(n, f)| entity(n, f, None)));
    retire(&mut files, "AcmeRefunds");
    assert!(said(&borrowed(&files))[0].starts_with("AcmeCustomers: 5 entities start with `Acme`"));
    retire(&mut files, "AcmeSessions");
    assert!(said(&borrowed(&files)).is_empty());
    // a private one is never counted or named
    let mut files = with(internal(), ACME.iter().map(|(n, f)| entity(n, f, None)));
    files.push(entity("AcmeAaaMarginPlan", "margin: number", None));
    files.last_mut().unwrap().1.push_str("private: true\n");
    let w = said(&borrowed(&files));
    assert!(w.len() == 1 && w[0].starts_with("AcmeCustomers: 6 entities start with `Acme`") && !w[0].contains("MarginPlan"), "{:?}", w);
}

#[test]
fn one_shape_under_two_customers_names_is_said_once_for_the_pair() {
    let shapes = |word: &str| vec![entity(&format!("{}Shipments", word), "date: date, region: string, weight: number", None), entity(&format!("{}Orders", word), "total: number, placed_on: date", None)];
    let files = with(with(internal(), shapes("Acme")), shapes("Globex"));
    let w = said(&borrowed(&files));
    assert_eq!(w.len(), 1, "{:?}", w);
    assert_eq!(
        w[0],
        "AcmeOrders: `AcmeOrders` has the same fields as `GlobexOrders`, and 1 more of their entities match the same way: `Acme` and `Globex` look like two customers (or brands, stores or regions) with one shape. Define `Orders` once: when each customer reads its own, in a shared base that each builds on in a space of its own, with where its tables are as a `{{customer_tables}}` param (`split_space`, `move`); when the business reads them side by side, as one entity with each one's table a kind of it (`extends`)"
    );
    // three customers: one warning names all three
    let files = with(with(with(internal(), shapes("Acme")), shapes("Globex")), shapes("Initech"));
    let w = said(&borrowed(&files));
    assert!(w.len() == 1 && w[0].contains(": `Acme`, `Globex` and `Initech` look like several customers"), "{:?}", w);
    // with five of one customer's: both are said
    let files = with(with(internal(), ACME.iter().map(|(n, f)| entity(n, f, None))), [entity("GlobexShipments", "date: date, region: string, weight: number", None), entity("GlobexOrders", "total: number", None)]);
    let w = said(&borrowed(&files));
    assert!(w.len() == 2 && w[0].contains("6 entities start with `Acme`") && w[1].contains("`AcmeOrders` has the same fields as `GlobexOrders`"), "{:?}", w);
}

#[test]
fn other_shapes_under_two_words_are_quiet() {
    // one entity under each word: W116 already says it
    let files = with(internal(), [entity("AcmeShipments", "date: date, weight: number", None), entity("GlobexShipments", "date: date, weight: number", None)]);
    assert!(said(&borrowed(&files)).is_empty());
    // different fields
    let files = with(internal(), [entity("AcmeVisits", "date: date, visits: number", None), entity("AcmeOrders", "total: number", None), entity("GlobexVisits", "week: date, cost: number, clicks: integer", None), entity("GlobexOrders", "count: integer", None)]);
    assert!(said(&borrowed(&files)).is_empty());
    // kinds of one entity, each with its own table: the shape of one space that reads both side by side
    let mut files = with(internal(), [entity("Shipments", "date: date, region: string, weight: number", None)]);
    for word in ["Acme", "Globex"] {
        files.push((format!("types/{}_shipments.yaml", word.to_lowercase()), format!("entity: {}Shipments\ndescription: d\nextends: Shipments\nsource: {{ connection: ops_wh, table: {}.shipments }}\n", word, word.to_lowercase())));
        files.push(entity(&format!("{}Orders", word), if word == "Acme" { "total: number" } else { "count: integer" }, None));
    }
    assert!(said(&borrowed(&files)).is_empty(), "{:?}", said(&borrowed(&files)));
    // plain words with one shape (a day's and a month's numbers)
    let files = with(internal(), [entity("DailySales", "date: date, total: number", None), entity("DailySpend", "date: date, spend: number", None), entity("MonthlySales", "date: date, total: number", None), entity("MonthlySpend", "date: date, spend: number", None)]);
    assert!(said(&borrowed(&files)).is_empty());
}

/// One customer's kind of a shared entity: its own table (`table`), or the parent's rows it picks (`pick`, `where:`).
fn kind(word: &str, template: &str, table: Option<&str>, pick: Option<&str>) -> (String, String) {
    let bound = table.map(|t| format!("source: {{ connection: ops_wh, table: {} }}\n", t)).unwrap_or_default();
    let picked = pick.map(|p| format!("where: {{ brand: {} }}\n", p)).unwrap_or_default();
    (format!("types/{}_{}.yaml", word.to_lowercase(), template.to_lowercase()), format!("entity: {}{}\ndescription: The {} of {}, as its shop exports them.\nextends: {}\n{}{}", word, template, template.to_lowercase(), word, template, bound, picked))
}

const TEMPLATES: [&str; 5] = ["Orders", "Refunds", "Sessions", "Customers", "Spend"];

/// 0.4.31: kinds of shared entities, each customer's table bound on its own, beside the business's own side. An AI
/// makes a customer's tables into kinds the KINDS_RULE way, so kinds say nothing about who reads them: W195 asks the
/// user whether that customer will read its own definitions. (0.4.29 and 0.4.30 never counted a kind, and an AI
/// advised one space where each customer was to read its own.)
#[test]
fn kinds_each_on_a_table_of_its_own_ask_who_reads_them() {
    let mut files = internal();
    for template in TEMPLATES {
        files.push(entity(template, "date: date, total: number", None));
        for word in ["Acme", "Globex"] {
            files.push(kind(word, template, Some(&format!("{}.{}", word.to_lowercase(), template.to_lowercase())), None));
        }
    }
    let w = said(&borrowed(&files));
    assert_eq!(w.len(), 2, "{:?}", w);
    assert_eq!(
        w[0],
        "AcmeCustomers: 5 entities start with `Acme` (`AcmeCustomers`, `AcmeOrders`, `AcmeRefunds` and 2 more) and their tables are in one place. Each is a kind of a shared entity (`Customers`, `Orders`, `Refunds` and 2 more), reading a table of its own: they look like one customer's (or one brand's, store's or region's) own tables, beside the rest of this space. If Acme will read its own definitions (a customer key), they need a space of their own built on a shared base (`split_space`); if only the business reads them side by side, kinds in one space are right. Ask the user which"
    );
    assert!(w[1].starts_with("GlobexCustomers: 5 entities start with `Globex`") && w[1].contains("If Globex will read its own definitions"), "{:?}", w);
    // kinds of one shared entity: named once
    let mut files = internal();
    files.push(entity("DailySpend", "date: date, location: string, campaign_id: string, spend: number", None));
    for rest in ["MetaState", "MetaNational", "GoogleState", "GoogleDma", "TiktokTotal"] {
        let (path, text) = kind("Globex", &format!("Spend{}", rest), Some(&format!("globex.spend_{}", rest.to_lowercase())), None);
        files.push((path, text.replace(&format!("extends: Spend{}", rest), "extends: DailySpend")));
    }
    let w = said(&borrowed(&files));
    assert!(w.len() == 1 && w[0].contains("Each is a kind of `DailySpend`, reading a table of its own") && w[0].ends_with("Ask the user which"), "{:?}", w);
    // the fix says what to do with kinds
    let fix = super::fix_for(&super::Diag { level: super::Level::Warning, code: "W195", message: String::new(), file: String::new(), subject: None, pair: None }).unwrap();
    assert!(fix.contains("When they are kinds already, ask the user whether that customer will read its own definitions"), "{}", fix);
}

/// Kinds that are one table the business reads side by side stay quiet: kinds that pick their rows from their
/// parent's table (`where:`), and kinds that share one table. So do kinds alone with the shapes they are kinds of (a
/// space of one customer's tables is that customer's space), and kinds named after a system.
#[test]
fn kinds_of_one_table_alone_or_named_after_a_system_are_quiet() {
    // `where:` on the parent's one table of every brand
    let mut files = internal();
    for template in TEMPLATES {
        let (path, text) = entity(template, "date: date, brand: string, total: number", Some(&format!("all_brands.{}", template.to_lowercase())));
        files.push((path, text));
        files.push(kind("Acme", template, None, Some("acme")));
    }
    assert!(said(&borrowed(&files)).is_empty(), "{:?}", said(&borrowed(&files)));
    // five kinds bound to one table
    let mut files = internal();
    for template in TEMPLATES {
        files.push(entity(template, "date: date, total: number", None));
        files.push(kind("Acme", template, Some("acme.everything"), None));
    }
    assert!(said(&borrowed(&files)).is_empty(), "{:?}", said(&borrowed(&files)));
    // only the customer's kinds and their shapes: its own space
    let mut files: Vec<(String, String)> = internal().into_iter().filter(|(p, _)| !p.starts_with("types/")).collect();
    for template in TEMPLATES {
        files.push(entity(template, "date: date, total: number", None));
        files.push(kind("Acme", template, Some(&format!("acme.{}", template.to_lowercase())), None));
    }
    assert!(said(&borrowed(&files)).is_empty(), "{:?}", said(&borrowed(&files)));
    // named after a system the business reads from
    let mut files = internal();
    for template in TEMPLATES {
        files.push(entity(template, "date: date, total: number", None));
        files.push(kind("Shopify", template, Some(&format!("shopify.{}", template.to_lowercase())), None));
    }
    assert!(said(&borrowed(&files)).is_empty(), "{:?}", said(&borrowed(&files)));
}

/// 0.4.29 review: the business's own side is no customer: a team, a department or a region, a product of its own
/// ("Lumen, our analytics product", "our Lumen product"), its own name ("Lumen's own"), or a name its space's own
/// description gives.
#[test]
fn the_business_own_side_is_quiet() {
    let rests = ["Orders", "Refunds", "Customers", "Sessions", "Payouts", "Disputes"];
    let six = |word: &str, text: &dyn Fn(&str) -> String| with(internal(), rests.iter().map(|r| described(&format!("{}{}", word, r), &text(r), "n: number", None)));
    for word in ["Growth", "Finance", "Ops", "Emea", "Apac", "North"] {
        assert!(said(&borrowed(&six(word, &|r: &str| format!("The {} rows for the {} team.", r.to_lowercase(), word)))).is_empty(), "{}", word);
    }
    let named = |r: &str| format!("The {} rows for Lumen, as it exports them.", r.to_lowercase());
    assert_eq!(said(&borrowed(&six("Lumen", &named))).len(), 1, "a name, until the space says it is its own");
    assert!(said(&borrowed(&six("Lumen", &|r: &str| if r == "Orders" { "Orders for our Lumen product.".to_string() } else { named(r) }))).is_empty());
    assert!(said(&borrowed(&six("Lumen", &|r: &str| if r == "Orders" { "The orders of Lumen, our analytics product.".to_string() } else { named(r) }))).is_empty());
    assert!(said(&borrowed(&six("Lumen", &|r: &str| if r == "Orders" { "Lumen's own orders, for Lumen.".to_string() } else { named(r) }))).is_empty());
    let mut files = six("Lumen", &named);
    files[0].1 = "name: analytics\nformat: 5\ndescription: Lumen's analytics workspace, with its users and their sessions.\n".into();
    assert!(said(&borrowed(&files)).is_empty(), "named by the space's own description");
    // a name the description gives without saying it is the business's is a customer's like any other (0.4.29 re-check)
    files[0].1 = "name: analytics\nformat: 5\ndescription: Our analytics work, with the tables Lumen sends us.\n".into();
    assert_eq!(said(&borrowed(&files)).len(), 1, "a customer the description names is still a customer");
    files[0].1 = "name: analytics\nformat: 5\ndescription: Agency ops, with Lumen's tables for now.\n".into();
    assert_eq!(said(&borrowed(&files)).len(), 1, "only the name the description opens with is the business's");
}

/// Every shipped example and pack (and the demos) holds no W195: none of them mixes one customer's definitions
/// with the rest. The business templates are checked clean, every combination, by tests/templates.rs.
#[test]
fn no_shipped_example_or_pack_has_it() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut seen = 0;
    for top in ["examples", "packs", "demos"] {
        for e in std::fs::read_dir(root.join(top)).into_iter().flatten().flatten() {
            if e.path().join("ontology.yaml").exists() {
                assert!(said_in(&e.path()).is_empty(), "{}: {:?}", e.path().display(), said_in(&e.path()));
                // nor W196 (0.4.31)
                let ont = Ontology::from_raw(crate::loader::load(&e.path()).unwrap());
                let w196: Vec<String> = super::validate(&ont).diags.into_iter().filter(|d| d.code == "W196").map(|d| d.message).collect();
                assert!(w196.is_empty(), "{}: {:?}", e.path().display(), w196);
                seen += 1;
            }
        }
    }
    assert!(seen >= 15, "{}", seen);
}

/// W196 (0.4.31): a catalog entity whose rows name the tables three or more of the space's entities are bound to is
/// said once; two are quiet, and so is a private catalog.
#[test]
fn a_catalog_that_repeats_three_bindings_is_said_once() {
    let mut files = internal();
    for (t, table) in [("AcmeOrders", "acme_orders"), ("AcmeRefunds", "acme_refunds"), ("AcmeSessions", "acme_sessions")] {
        files.push(described(t, &format!("The {} table.", t), "total: number", Some(&format!("acme_data.{}", table))));
    }
    let catalog = |rows: &[&str], private: bool| -> (String, String) {
        let rows: String = rows.iter().enumerate().map(|(i, r)| format!("  - {{ id: \"t{}\", table_name: {}, grain: day }}\n", i, r)).collect();
        ("types/table_profile.yaml".into(), format!("entity: TableProfile\ndescription: What each table holds.\n{}properties: {{ id: {{ type: string, key: true }}, table_name: string, grain: string }}\ninstances:\n{}", if private { "private: true\n" } else { "" }, rows))
    };
    let w = |files: &[(String, String)]| -> Vec<String> {
        let d = folder(&borrowed(files));
        let ont = Ontology::from_raw(crate::loader::load(&d).unwrap());
        let out = super::validate(&ont).diags.into_iter().filter(|d| d.code == "W196").map(|d| d.message).collect();
        let _ = std::fs::remove_dir_all(&d);
        out
    };
    let said = w(&with(files.clone(), [catalog(&["acme_orders", "acme_refunds", "acme_sessions"], false)]));
    assert_eq!(said.len(), 1, "{:?}", said);
    assert!(said[0].starts_with("TableProfile's rows name the tables 3 entities of this space are bound to (`AcmeOrders`, `AcmeRefunds` and `AcmeSessions`)"), "{:?}", said);
    assert!(w(&with(files.clone(), [catalog(&["acme_orders", "acme_refunds"], false)])).is_empty());
    assert!(w(&with(files.clone(), [catalog(&["acme_orders", "acme_refunds", "acme_sessions"], true)])).is_empty());
    // the whole table's name counts too
    assert_eq!(w(&with(files.clone(), [catalog(&["acme_data.acme_orders", "acme_data.acme_refunds", "acme_data.acme_sessions"], false)])).len(), 1);
    // a plain word a row holds for another reason is no table's name (0.4.31 reviews): `orders` beside `public.orders`
    let mut plain = internal();
    for t in ["Orders", "Customers", "Invoices"] {
        plain.push(described(t, &format!("The {} table.", t), "total: number", Some(&format!("public.{}", t.to_lowercase()))));
    }
    assert!(w(&with(plain, [catalog(&["orders", "customers", "invoices"], false)])).is_empty());
    let fix = super::fix_for(&super::Diag { level: super::Level::Warning, code: "W196", message: String::new(), file: String::new(), subject: None, pair: None }).unwrap();
    assert!(fix.starts_with("Ask the user first."), "{}", fix);
}

/// W197 (0.4.33): a shared shape whose text names one customer, a word two or more of its kinds start with, is said
/// once; plain words, a system, the business's own name, a word in the shape's name and a private kind stay quiet.
#[test]
fn a_shared_shape_that_names_one_customer_is_said() {
    let shape = |desc: &str, field_desc: &str| -> (String, String) {
        ("types/daily_spend.yaml".into(), format!("entity: DailySpend\ndescription: \"{}\"\nproperties:\n  id: {{ type: string, key: true, description: Its id. }}\n  spend: {{ type: number, description: \"{}\" }}\n", desc, field_desc))
    };
    let kind = |name: &str, private: bool| -> (String, String) {
        (format!("types/{}.yaml", name.to_lowercase()), format!("entity: {}\nextends: DailySpend\ndescription: One of Globex's spend tables.\n{}source: {{ connection: ops_wh, table: globex_marketing.{} }}\n", name, if private { "private: true\n" } else { "" }, name.to_lowercase()))
    };
    let kinds = |private: bool| -> Vec<(String, String)> { ["GlobexSpendGoogle", "GlobexSpendMeta", "GlobexSpendTiktok", "GlobexSpendBing", "GlobexSpendSnap", "GlobexSpendPinterest"].iter().map(|n| kind(n, private)).collect() };
    let w = |files: &[(String, String)]| -> Vec<String> {
        let d = folder(&borrowed(files));
        let ont = Ontology::from_raw(crate::loader::load(&d).unwrap());
        let out = super::validate(&ont).diags.into_iter().filter(|d| d.code == "W197").map(|d| d.message).collect();
        let _ = std::fs::remove_dir_all(&d);
        out
    };
    let space = |desc: &str, field: &str, private: bool| with(with(internal(), [shape(desc, field)]), kinds(private));
    let said = w(&space("Globex's spend tables, one row per day and campaign.", "Spend in the source's currency.", false));
    assert_eq!(said.len(), 1, "{:?}", said);
    assert!(said[0].starts_with("DailySpend is shared: 6 kinds of it start with Globex (GlobexSpendBing, GlobexSpendGoogle, GlobexSpendMeta, …). Its description names Globex: \"Globex's spend tables"), "{:?}", said);
    assert!(said[0].ends_with("put Globex's own on its kinds."), "{:?}", said);
    // in a field's description too, and in capitals, naming the field
    let field = w(&space("Spend per day and campaign.", "GLOBEX reports it after tax.", false));
    assert!(field.len() == 1 && field[0].contains("Its field `spend` names Globex"), "{:?}", field);
    // never a private field's text (the 0.4.33 review)
    let hidden = with(with(internal(), [("types/daily_spend.yaml".to_string(), "entity: DailySpend\ndescription: Spend per day and campaign.\nproperties:\n  id: { type: string, key: true, description: Its id. }\n  margin: { type: number, description: \"Globex's negotiated rate is 12% of spend.\", private: true }\n".to_string())]), kinds(false));
    assert!(w(&hidden).is_empty(), "{:?}", w(&hidden));
    // quiet: plain words, a system, the business's own name, and kinds the caller may not see
    assert!(w(&space("Daily spend per campaign, in the source's currency.", "Spend.", false)).is_empty());
    assert!(w(&space("Shopify spend per day.", "Spend.", false)).is_empty());
    assert!(w(&space("Agency's reusable spend shape.", "Spend.", false)).is_empty());
    assert!(w(&space("Globex's spend tables.", "Spend.", true)).is_empty(), "a private kind is never named");
    // a system or a plain word in the space's own name stays plain (the 0.4.33 re-check): `globex-shopify`'s Shopify kinds
    let mut shop = vec![("ontology.yaml".to_string(), "name: globex-shopify\nformat: 5\n".to_string()), ("sources/ops_wh.yaml".into(), "connection: ops_wh\nkind: bigquery\ndataset: ops\n".into())];
    shop.push(("types/order.yaml".into(), "entity: Order\ndescription: \"Shopify orders, one row per order.\"\nproperties:\n  id: { type: string, key: true, description: Its id. }\n".into()));
    for n in ["ShopifyOrders", "ShopifyRefunds"] {
        shop.push((format!("types/{}.yaml", n.to_lowercase()), format!("entity: {}\nextends: Order\ndescription: One of the store's tables, from Shopify.\n", n)));
    }
    assert!(w(&shop).is_empty(), "{:?}", w(&shop));
    let fix = super::fix_for(&super::Diag { level: super::Level::Warning, code: "W197", message: String::new(), file: String::new(), subject: None, pair: None }).unwrap();
    assert!(fix.starts_with("If you wrote it in this save, fix it now") && fix.contains("space: <that base>"), "{}", fix);
}
