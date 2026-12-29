//! What to do next (`advice`): the questions, what is kept, and each step with what it must never say.

use super::*;
use crate::validate::{ontology_of, validate};

fn place(id: &str, files: &[(&str, &str)]) -> Place {
    let dir = std::env::temp_dir().join(format!("lorefile-advice-{}-{}-{}", std::process::id(), id, SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    for (f, t) in files {
        let p = dir.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }
    let l = crate::spaces::Loaded::open(&dir, false).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    Place { id: id.into(), loaded: Some(Arc::new(l)), ..Default::default() }
}

static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn said(answers: &[(&str, &str)]) -> Said {
    Said { answers: answers.iter().map(|(k, t)| (k.to_string(), Answer { text: t.to_string(), ..Default::default() })).collect(), ..Default::default() }
}

fn around(id: &str, others: Vec<Place>) -> Around {
    Around { id: id.into(), others, said: said(&[("purpose", "One customer's data and numbers")]), ..Default::default() }
}

fn run(files: &[(&str, &str)], a: &Around) -> Vec<Step> {
    let ont = ontology_of(files);
    let r = validate(&ont);
    steps(&ont, &r.diags, a, &[])
}

fn kinds(s: &[Step]) -> Vec<&'static str> {
    s.iter().map(|x| x.kind).collect()
}

const GLOBEX: (&str, &str) = ("ontology.yaml", "name: client-globex\nformat: 5\ndescription: What Globex sells and spends.\n");
const CONTACT: (&str, &str) = ("types/contact.yaml", "entity: Contact\ndescription: A person we talk to.\nproperties: { email: { type: string, key: true }, name: string, mood: string }\ninstances:\n  - { email: ana@globex.example, name: Ana Ruiz, mood: warm }\n");
const NOTE: (&str, &str) = ("types/note.yaml", "entity: CallNote\ndescription: What was said on a call.\nproperties: { id: { type: string, key: true }, text: string }\ninstances:\n  - { id: c1, text: They want weekly numbers }\n");
const INTERNAL_TOP: (&str, &str) = ("ontology.yaml", "name: acme-internal\nformat: 5\ndescription: Our own side, never shown to a customer.\n");
const INTERNAL_CONTACT: (&str, &str) = ("types/contact.yaml", "entity: Contact\ndescription: A person we talk to.\nproperties: { email: { type: string, key: true }, name: string }\n");

/// Item 7: a contact and call notes saved in a customer's space. The one that exists in the internal space gets its row
/// written out for there, with the fields that entity has; the other is offered as one move.
#[test]
fn our_own_notes_belong_in_the_internal_space() {
    let a = around("client-globex", vec![place("acme-internal", &[INTERNAL_TOP, INTERNAL_CONTACT]), place("client-initech", &[("ontology.yaml", "name: client-initech\nformat: 5\n"), INTERNAL_CONTACT])]);
    let s = run(&[GLOBEX, CONTACT, NOTE], &a);
    assert_eq!(kinds(&s)[..2], ["belongs_elsewhere", "belongs_elsewhere"], "{:#?}", s);
    assert_eq!((s[0].id.as_str(), s[0].title.as_str()), ("belongs_elsewhere:Contact", "Add Contact to acme-internal, not here"));
    assert!(s[0].why.starts_with("Contact already exists in acme-internal: add the rows there."), "{}", s[0].why);
    assert_eq!(s[0].call["args"], json!({ "space": "acme-internal", "op": "set_row", "type": "Contact", "key": "ana@globex.example", "set": { "name": "Ana Ruiz" } }));
    assert_eq!(s[1].call["args"]["op"], "move");
    assert_eq!((&s[1].call["args"]["names"], &s[1].call["args"]["to"]), (&json!([{ "kind": "entity", "name": "CallNote" }]), &json!("acme-internal")));
    assert!(s[1].ask.as_deref().unwrap().ends_with("Shall I move it to acme-internal?"));
    assert_eq!(s[1].act["post"]["path"], "/api/structure/move");
    // never into another customer's space, whatever it holds
    assert!(!format!("{:?}", s).contains("initech"), "{:#?}", s);
}

/// The mark is the owner's to know: a caller who isn't the owner hears of a marked space only what it can read there.
#[test]
fn a_marked_space_is_not_called_internal_to_anybody_but_the_owner() {
    let mut p = place("acme", &[("ontology.yaml", "name: acme\nformat: 5\ndescription: Acme.\n"), INTERNAL_CONTACT]);
    p.marked = true;
    let mut a = around("client-globex", vec![p]);
    let s = run(&[GLOBEX, CONTACT, NOTE], &a);
    let text = format!("{:?}", s);
    assert!(text.contains("Contact already exists in acme") && !text.contains("internal") && !s.iter().any(|x| x.id == "belongs_elsewhere:CallNote"), "{:#?}", s);
    a.owner = true;
    let s = run(&[GLOBEX, CONTACT, NOTE], &a);
    assert!(s.iter().any(|x| x.id == "belongs_elsewhere:CallNote" && x.why.contains("acme is internal: no customer key ever reads it")), "{:#?}", s);
}

/// With no space that is ours, the owner is offered one; anybody else, and a space on its own, hears nothing.
#[test]
fn an_internal_space_is_offered_where_there_is_none() {
    let mut a = around("client-globex", vec![]);
    a.said = said(&[("readers", "Both")]);
    assert!(!kinds(&run(&[GLOBEX, NOTE], &a)).contains(&"make_internal"));
    (a.owner, a.may_make) = (true, true);
    let s = run(&[GLOBEX, NOTE], &a);
    assert_eq!((s[0].kind, &s[0].call["tool"], &s[0].call["args"]["internal"]), ("make_internal", &json!("make_space"), &json!(true)));
    // the internal space itself, and one whose notes are private, say nothing
    a.id = "acme-internal".into();
    assert!(!kinds(&run(&[INTERNAL_TOP, NOTE], &a)).iter().any(|k| k.contains("internal") && *k != "mark_internal"));
    a.id = "client-globex".into();
    let hidden = ("types/note.yaml", "entity: CallNote\nprivate: true\ndescription: x\nproperties: { id: { type: string, key: true } }\n");
    assert!(!format!("{:?}", run(&[GLOBEX, hidden], &a)).contains("CallNote"));
}

/// Business entities with such a word inside their name stay where they are, and so does one read from a table.
#[test]
fn ordinary_entities_stay() {
    let a = around("client-globex", vec![place("acme-internal", &[INTERNAL_TOP])]);
    for t in ["EmailCampaign", "MessageTemplate", "ContactRate", "CallCenter", "NoteBook"] {
        let y = format!("entity: {}\ndescription: x\nproperties: {{ id: {{ type: string, key: true }} }}\n", t);
        assert!(!kinds(&run(&[GLOBEX, ("types/x.yaml", &y)], &a)).contains(&"belongs_elsewhere"), "{}", t);
    }
    let bound = ("types/m.yaml", "entity: SupportMessage\ndescription: x\nproperties: { id: { type: string, key: true } }\nsource: { connection: wh, table: support.messages }\n");
    assert!(!kinds(&run(&[GLOBEX, ("sources/wh.yaml", "connection: wh\nkind: bigquery\n"), bound], &a)).contains(&"belongs_elsewhere"));
}

/// The reverse: a customer's table in the internal space.
#[test]
fn a_customers_table_goes_to_its_own_space() {
    let mut a = around("acme-internal", vec![place("client-globex", &[GLOBEX]), place("client-initech", &[("ontology.yaml", "name: client-initech\nformat: 5\n")])]);
    a.said = Said::default();
    let s = run(&[INTERNAL_TOP, ("sources/wh.yaml", "connection: wh\nkind: bigquery\n"), ("types/o.yaml", "entity: GlobexOrder\ndescription: x\nproperties: { id: { type: string, key: true } }\nsource: { connection: wh, table: globex_dw.orders }\n")], &a);
    let c = s.iter().find(|x| x.kind == "customer_elsewhere").unwrap_or_else(|| panic!("{:#?}", s));
    assert_eq!((c.title.as_str(), c.why.as_str()), ("Move GlobexOrder to client-globex", "It reads a table named after globex, which has a space of its own here"));
    assert_eq!(c.call["args"]["to"], "client-globex");
}

/// Item 6 as a step, then as a leftover once the sources are there.
#[test]
fn notes_become_sources_and_then_go() {
    let audit = ("types/a.yaml", "entity: SourceAudit\ndescription: What was connected\nproperties: { audit_id: { type: string, key: true }, connections: string, destination_dataset: string }\ninstances:\n  - { audit_id: a1, connections: \"Shopify, Meta\", destination_dataset: globex_dw in BigQuery }\n");
    let a = around("client-globex", vec![]);
    let s = run(&[GLOBEX, audit], &a);
    assert_eq!((s[0].kind, &s[0].call["args"]), ("notes_as_sources", &json!({ "space": "client-globex", "op": "add_source", "connection": "globex_bigquery", "kind": "bigquery", "status": "proposed" })), "{:#?}", s);
    let s = run(&[GLOBEX, audit, ("sources/w.yaml", "connection: globex_bigquery\nkind: bigquery\nstatus: proposed\n")], &a);
    assert!(kinds(&s).contains(&"leftover_audit") && !kinds(&s).contains(&"notes_as_sources"), "{:#?}", s);
    // the source nothing reads yet is asked about
    assert!(s.iter().any(|x| x.id == "connect_tables:globex_bigquery" && x.call["tool"] == "learn_schema"), "{:#?}", s);
}

#[test]
fn the_rest_of_the_steps() {
    let a = around("client-globex", vec![]);
    let src = ("sources/wh.yaml", "connection: wh\nkind: bigquery\nproject: globex\ndataset: dw\ndescription: The warehouse\n");
    let s = run(&[GLOBEX, src, ("types/o.yaml", "entity: Order\ndescription: One order\nproperties: { order_id: string, total: number }\nsource: { connection: wh, table: orders }\n"), ("types/r.yaml", "entity: Refund\ndescription: One refund\nproperties: { refund_id: { type: string, key: true }, total: number }\n")], &a);
    let key = s.iter().find(|x| x.kind == "no_key").unwrap();
    assert_eq!((key.ask.as_deref(), &key.call["args"]["key"]), (Some("Does order_id tell one Order from another?"), &json!(["order_id"])));
    let table = s.iter().find(|x| x.kind == "connect_tables").unwrap();
    assert_eq!((table.id.as_str(), &table.call["args"]["connection"], &table.call["args"]["table"]), ("connect_tables:Refund", &json!("wh"), &json!("<the table they name>")));
    // a base's shapes have no table on purpose
    let base = Around { is_base: true, ..a.clone() };
    assert!(!kinds(&run(&[GLOBEX, ("types/r.yaml", "entity: Refund\ndescription: One refund\nproperties: { refund_id: { type: string, key: true }, total: number }\n")], &base)).contains(&"connect_tables"));

    // the customer's name on every entity of its own space
    let e = |n: &str| format!("entity: {}\ndescription: x\nproperties: {{ id: {{ type: string, key: true }} }}\nsource: {{ connection: wh, table: {} }}\n", n, n.to_lowercase());
    let (o, r, d) = (e("GlobexOrder"), e("GlobexRefund"), e("GlobexSpend"));
    let s = run(&[GLOBEX, src, ("types/o.yaml", &o), ("types/r.yaml", &r), ("types/s.yaml", &d)], &a);
    assert_eq!(s.iter().find(|x| x.kind == "name_repeated").map(|x| x.title.as_str()), Some("Leave \"Globex\" out of the names"), "{:#?}", s);
    assert!(kinds(&s).contains(&"questions"));

    // results typed in beside an MCP that gives them
    let typed = ("types/w.yaml", "entity: WeeklyResult\ndescription: x\nproperties: { week: { type: date, key: true }, spend: number, revenue: number }\ninstances:\n  - { week: 2026-12-07, spend: 1, revenue: 2 }\n  - { week: 2026-12-14, spend: 1, revenue: 2 }\n  - { week: 2026-12-21, spend: 1, revenue: 2 }\n");
    let s = run(&[GLOBEX, ("sources/m.yaml", "connection: numbers\nkind: mcp\nserver: numbers\ndescription: The numbers server\n"), typed], &a);
    assert_eq!(s.iter().find(|x| x.kind == "typed_results").map(|x| x.call["args"]["tool"].clone()), Some(json!("<the tool that gives them>")), "{:#?}", s);
}

/// Every step a person sets aside stays quiet, for the definitions it named, and a new one speaks again.
#[test]
fn not_now_is_kept_by_name() {
    let mut a = around("client-globex", vec![place("acme-internal", &[INTERNAL_TOP])]);
    a.said.not_now.insert("belongs_elsewhere:CallNote".into(), Answer::default());
    assert!(!kinds(&run(&[GLOBEX, NOTE], &a)).contains(&"belongs_elsewhere"));
    let s = run(&[GLOBEX, NOTE, CONTACT], &a);
    assert_eq!(s.iter().find(|x| x.kind == "belongs_elsewhere").map(|x| x.id.as_str()), Some("belongs_elsewhere:Contact"));
}

/// From the trials (item 8): a small model wrote the tables into the source's description. Lorefile hands back the exact
/// ops, with the names it was given; an entity of that name with no table is connected, and a base's shape is built on.
#[test]
fn tables_named_in_words_come_back_as_calls() {
    let source = ("sources/s.yaml", "sources:\n  - connection: globex_bigquery\n    kind: bigquery\n    description: \"Their warehouse: ads.meta_insights, shop.orders and shop.refunds\"\n  - connection: globex_promos\n    kind: google_sheets\n    description: 'The promo calendar, tab \"promos\"'\n");
    let refund = ("types/r.yaml", "entity: Refund\ndescription: One refund.\nproperties: { refund_id: { type: string, key: true } }\nsource: { connection: globex_bigquery, table: shop.refunds }\n");
    let orders = ("types/o.yaml", "entity: Orders\ndescription: One order.\nproperties: { order_id: { type: string, key: true } }\n");
    let a = around("client-globex", vec![]);
    let s = run(&[GLOBEX, source, refund, orders], &a);
    let c = s.iter().find(|x| x.kind == "connect_tables").unwrap();
    assert_eq!((c.id.as_str(), c.title.as_str(), &c.ask), ("connect_tables:globex_bigquery,globex_promos", "Connect the 3 tables globex_bigquery and globex_promos name", &None));
    let ops = c.call["args"]["ops"].as_array().unwrap();
    assert_eq!(ops[0], json!({ "op": "add_type", "name": "MetaInsight", "description": "<what one row is, in the user's words>" }));
    assert_eq!(ops[1], json!({ "op": "set_source", "type": "MetaInsight", "connection": "globex_bigquery", "table": "ads.meta_insights" }));
    assert_eq!(ops[2], json!({ "op": "set_source", "type": "Orders", "connection": "globex_bigquery", "table": "shop.orders" }));
    assert_eq!(ops[4]["table"], "promos");
    assert_eq!(ops.len(), 5, "the refunds are connected already: {:#?}", ops);
}

/// The key `add_type` writes when nobody names one is not a key anybody knows of: the columns are asked for.
#[test]
fn a_stand_in_key_is_asked_about() {
    let source = ("sources/s.yaml", "sources:\n  - connection: globex_bigquery\n    kind: bigquery\n");
    let ty = |f: &str| format!("entity: Order\ndescription: One order.\nproperties:\n  order_id: {{ type: string, key: true, description: {} }}\nsource: {{ connection: globex_bigquery, table: shop.orders }}\n", f);
    let a = around("client-globex", vec![]);
    let (stand_in, said) = (ty("Identifier of one Order"), ty("The shop's order number"));
    let s = run(&[GLOBEX, source, ("types/o.yaml", &stand_in)], &a);
    let k = s.iter().find(|x| x.kind == "no_key").unwrap();
    assert_eq!((k.title.as_str(), k.call["tool"].as_str()), ("Get the columns of shop.orders", Some("learn_schema")));
    assert!(!kinds(&run(&[GLOBEX, source, ("types/o.yaml", &said)], &a)).contains(&"no_key"));
}

/// Many like it: a few calls written out and the rest named, so an answer keeps room for what the save found.
#[test]
fn a_long_step_stays_short() {
    let files: Vec<(String, String)> = (0..23).map(|i| (format!("types/t{}.yaml", i), format!("entity: Table{}\ndescription: t\nproperties: {{ day: date, amount: number }}\n", i))).collect();
    let mut f = vec![GLOBEX];
    f.extend(files.iter().map(|(a, b)| (a.as_str(), b.as_str())));
    let s = run(&f, &around("client-globex", vec![]));
    let c = s.iter().find(|x| x.kind == "connect_tables").unwrap();
    assert_eq!(c.call["args"]["ops"].as_array().unwrap().len(), TO_FILL);
    assert!(c.call["and"].as_str().unwrap().starts_with("the same for Table1"), "{}", c.call["and"]);
}

/// A space anybody can read is the business's own is asked nothing: what it is for is known.
#[test]
fn our_own_space_is_not_asked_what_it_is_for() {
    let quiet = |id: &str, top: (&str, &str)| !kinds(&run(&[top], &Around { id: id.into(), ..Default::default() })).contains(&"ask_first");
    assert!(quiet("acme-internal", INTERNAL_TOP));
    assert!(!quiet("client-globex", GLOBEX));
}

#[test]
fn nobody_said_what_it_is_for() {
    let a = Around { id: "client-globex".into(), ..Default::default() };
    let s = run(&[GLOBEX], &a);
    assert_eq!((s[0].kind, s[0].call["args"]["op"].as_str()), ("ask_first", Some("setup_answers")));
    assert_eq!(questions().as_array().unwrap().len(), 5);
    assert!(questions().as_array().unwrap().iter().all(|q| q["options"].as_array().unwrap().len() >= 3));
    let own = Around { id: "acme".into(), owner: true, said: said(&[("purpose", "Our own business, for our team only")]), ..Default::default() };
    assert_eq!(kinds(&run(&[("ontology.yaml", "name: acme\nformat: 5\n")], &own)), ["mark_internal"]);
}

#[test]
fn answers_are_read_and_checked() {
    assert_eq!(read_answers(&json!({ "questions": ["What did we spend?", "Who bought?"], "readers": " Both " })).unwrap().len(), 2);
    for (bad, why) in [(json!({}), "needs `answers`"), (json!({ "mood": "x" }), "has no question `mood`"), (json!({ "systems": 4 }), "as text"), (json!({ "systems": "password: hunter2" }), "looks like it holds a secret"), (json!({ "systems": "x".repeat(601) }), "at most 600")] {
        assert!(read_answers(&bad).unwrap_err().contains(why), "{}", bad);
    }
    assert!(said(&[("readers", "The customer, or their AI")]).customer_reads() && !said(&[("readers", "Only our team")]).customer_reads());
}

#[cfg(feature = "serve")]
#[test]
fn answers_and_not_now_are_kept_and_forgotten() {
    let d = std::env::temp_dir().join(format!("lorefile-advice-kept-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    assert_eq!(super::said(&d, "globex"), Said::default());
    answer(&d, "globex", &[("purpose".into(), "One customer's data".into())], "Dana").unwrap();
    not_now(&d, "globex", "no_key:Order,Refund", false, "Dana").unwrap();
    let s = super::said(&d, "globex");
    assert_eq!((s.answers["purpose"].by.as_str(), s.not_now.len()), ("Dana", 2));
    assert_eq!(unanswered(&s).as_array().unwrap().len(), 4);
    not_now(&d, "globex", "no_key:Order", true, "Dana").unwrap();
    assert_eq!(super::said(&d, "globex").not_now.keys().collect::<Vec<_>>(), ["no_key:Refund"]);
    assert!(not_now(&d, "globex", "delete:Order", false, "Dana").is_err());
    answer(&d, "globex", &[("purpose".into(), String::new())], "Dana").unwrap();
    assert!(super::said(&d, "globex").answers.is_empty());
    forget(&d, "globex");
    assert_eq!(super::said(&d, "globex"), Said::default());
    let _ = std::fs::remove_dir_all(&d);
}

/// From the trials: "keep these with our team" was said, kept out of the customer's space, and written nowhere. The space
/// of the business's own gets it as rows, until something there names the customer; the page says it in its own words.
#[test]
fn what_stays_with_the_team_is_written_in_the_teams_space() {
    let named = ("types/contact.yaml", "entity: Contact\ndescription: A person we talk to.\nproperties: { email: { type: string, key: true, description: Their address. }, name: { type: string, description: Their name. } }\ninstances:\n  - { email: ana@globex.example, name: Ana Ruiz }\n");
    let mut a = around("client-globex", vec![place("acme-internal", &[INTERNAL_TOP, INTERNAL_CONTACT]), place("client-initech", &[("ontology.yaml", "name: client-initech\nformat: 5\n"), INTERNAL_CONTACT])]);
    assert!(!kinds(&run(&[GLOBEX], &a)).contains(&"keep_inside"), "nobody said what stays");
    a.said.answers.insert("internal".into(), Answer { text: "Contacts, emails and call notes".into(), ..Default::default() });
    let s = run(&[GLOBEX], &a);
    let k = s.iter().find(|x| x.kind == "keep_inside").unwrap_or_else(|| panic!("{:#?}", s));
    assert_eq!((k.title.as_str(), &k.call["args"]["space"], &k.call["args"]["type"]), ("Save in acme-internal what stays with your team", &json!("acme-internal"), &json!("Contact")));
    assert!(k.why.contains("Contacts, emails and call notes. acme-internal says nothing about globex yet"), "{}", k.why);
    assert_eq!(k.call["args"]["key"], json!("<an id you make up, such as globex-1>"));
    let page = k.page();
    assert!(page["do"]["space"] == "acme-internal" && !page["why"].as_str().unwrap().contains("chat"), "{:#}", page);
    assert!(!format!("{:?}", s).contains("initech"), "{:#?}", s);
    // a row there names Globex: it is kept
    let kept = Around { others: vec![place("acme-internal", &[INTERNAL_TOP, named])], ..a.clone() };
    assert!(!kinds(&run(&[GLOBEX], &kept)).contains(&"keep_inside"));
    // nothing stays, or it was set aside
    let mut no = a.clone();
    no.said.answers.insert("internal".into(), Answer { text: "Nothing, they may see all of it".into(), ..Default::default() });
    assert!(!kinds(&run(&[GLOBEX], &no)).contains(&"keep_inside"));
    a.said.not_now.insert("keep_inside:".into(), Answer::default());
    assert!(!kinds(&run(&[GLOBEX], &a)).contains(&"keep_inside"));
}

/// The systems they named are the first sources, and a table an entity's own description writes out connects it.
#[test]
fn systems_they_named_become_sources_and_a_described_table_connects() {
    let mut a = around("client-umbrella", vec![]);
    let top = ("ontology.yaml", "name: client-umbrella\nformat: 5\ndescription: Umbrella's clinics.\n");
    a.said.answers.insert("systems".into(), Answer { text: "Snowflake and a Google Sheet".into(), ..Default::default() });
    let s = run(&[top], &a);
    let c = s.iter().find(|x| x.kind == "connect_tables").unwrap_or_else(|| panic!("{:#?}", s));
    let ops = c.call["args"]["ops"].as_array().unwrap();
    assert_eq!(c.title, "Add Snowflake and Google Sheets as sources");
    assert_eq!((&ops[0]["op"], &ops[0]["connection"], &ops[0]["kind"], &ops[1]["kind"]), (&json!("add_source"), &json!("umbrella_snowflake"), &json!("snowflake"), &json!("google_sheets")));
    // a question kept as a question names no system
    a.said.answers.insert("systems".into(), Answer { text: "Nothing yet".into(), ..Default::default() });
    assert!(!kinds(&run(&[top], &a)).contains(&"connect_tables"));

    let src = ("sources/s.yaml", "connection: umbrella_snowflake\nkind: snowflake\ndescription: Their warehouse.\n");
    let visit = ("types/a.yaml", "entity: Appointment\ndescription: One booked visit (BOOKINGS.APPOINTMENTS), kept for ACME.OTHER_THINGS too.\nproperties: { appointment_id: { type: string, key: true, description: The booking. } }\n");
    let s = run(&[top, src, visit], &a);
    let c = s.iter().find(|x| x.kind == "connect_tables").unwrap_or_else(|| panic!("{:#?}", s));
    let text = c.call.to_string();
    assert!(text.contains("\"BOOKINGS.APPOINTMENTS\"") && text.contains("\"Appointment\"") && !text.contains("OTHER_THINGS"), "{:#}", c.call);
}

/// Two kinds of one shared shape, each on a table of its own, are two on purpose: never "probably one entity".
#[test]
fn kinds_with_a_table_each_are_not_taken_for_one() {
    let base = ("types/ad.yaml", "entity: AdDay\ndescription: One ad on one day.\nproperties: { ad_id: { type: string, key: true }, day: { type: date, key: true } }\n");
    let src = ("sources/wh.yaml", "connection: wh\nkind: bigquery\ndescription: The warehouse\n");
    let kind = |name: &str, table: &str, extends: &str| format!("entity: {}\n{}description: Ads.\nproperties: {{ spend: number, clicks: integer, views: integer, sales: number, country: string }}\nsource: {{ connection: wh, table: {} }}\n", name, extends, table);
    let twice = |extends: &str| {
        let (g, m) = (kind("GoogleAdDay", "ads.google", extends), kind("MetaAdDay", "ads.meta", extends));
        let ont = ontology_of(&[GLOBEX, base, src, ("types/g.yaml", &g), ("types/m.yaml", &m)]);
        validate(&ont).diags.iter().any(|d| d.code == "W116" && d.message.contains("MetaAdDay"))
    };
    assert!(twice(""), "with nothing shared by name, still asked");
    assert!(!twice("extends: AdDay\n"));
}

/// The note says every step that needs nobody's answer, since a small model reads it and not the list.
#[test]
fn the_note_names_the_steps_that_wait_for_nobody() {
    let step = |title: &str, ask: Option<&str>| if let Some(a) = ask { json!({ "title": title, "ask": a }) } else { json!({ "title": title }) };
    assert_eq!(next_words(&[]), None);
    assert_eq!(next_words(&[step("Give Order a key", Some("Which?"))]).unwrap(), "next, ask the user what `next_steps` says (give Order a key)");
    assert_eq!(next_words(&[step("Give Order a key", Some("Which?")), step("Connect X", None)]).unwrap(), "not done yet, and it needs no answer from the user: connect X. Send the call in `next_steps` now");
    assert_eq!(next_words(&[step("Connect X", None), step("Save Y", None)]).unwrap(), "not done yet, and they need no answer from the user: connect X; save Y. Send their calls in `next_steps` now, one after the other");
}
