//! The 0.3.4 release review's fixes in `compose` and the `describe` word answer, end to end with
//! the real binary: a `params:` value may not change what the files define (security B3), a prefix
//! renames `does:`, `derived.from` and `time.of` (engineering S2), and `describe` of a word says
//! the word's own description (ontology B2). Every space here is a made-up business.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// One temp folder per test: the process id and a counter, so parallel tests never share one.
struct Space(PathBuf);
impl Space {
    fn new(tag: &str, files: &[(&str, &str)]) -> Space {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("lorefile-fix034-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        let s = Space(dir);
        for (rel, text) in files {
            s.write(rel, text);
        }
        s
    }
    fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}
impl Drop for Space {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--no-examples", "--dir"]).arg(dir).output().unwrap()
}

fn cli(dir: &Path, args: &[&str]) -> Json {
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(args).args(["--json", "--no-examples", "--dir"]).arg(dir).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{:?}: {}{}", args, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// The command's text answer (no `--json`), as a person at the terminal reads it.
fn cli_text(dir: &Path, args: &[&str]) -> String {
    let out = run(dir, args);
    assert!(out.status.success(), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn diags(dir: &Path) -> Vec<Json> {
    cli(dir, &["validate"])["diagnostics"].as_array().cloned().unwrap_or_default()
}

fn coded(ds: &[Json], code: &str) -> Vec<String> {
    ds.iter().filter(|d| d["code"] == code).map(|d| d["message"].as_str().unwrap_or("").to_string()).collect()
}

fn errors(ds: &[Json]) -> Vec<String> {
    ds.iter().filter(|d| d["level"] == "error").map(|d| format!("{} {}", d["code"].as_str().unwrap_or(""), d["message"].as_str().unwrap_or(""))).collect()
}

// ---------------- security B3: a `params:` value is written into the files, so it must be a value ----------------

/// The refusal, as the loader and `lorefile new` both say it.
const REFUSED: &str = "a value may not contain a quote, `#`, `{{`, a newline or `: `, or start with `-`, `[`, `{`, `*`, `&`, `!`, `|`, `>`, `%`, `@` or a backtick, because it is written into the files it fills";

/// A shared client base whose one guardrail reads a param inside a rule's string, and whose
/// entity's description reads four more; `client` is the manifest of the space built on it.
fn client_base_and(client: &str) -> (Space, PathBuf) {
    let sp = Space::new(
        "params",
        &[
            (
                "client-base/ontology.yaml",
                "name: client-base\nversion: 0.1.0\nformat: 5\nparams:\n  region: { description: The region orders ship from., default: eu }\n  tags: { description: \"Order tags left out of revenue, comma separated.\" }\n  zone: { description: The IANA zone a day is counted in. }\n  margin: { description: The contribution margin as a fraction. }\n  stage: { description: The stage that counts as qualified. }\n",
            ),
            (
                "client-base/types/order.yaml",
                "entity: Order\ndescription: \"A store order: leaves out {{tags}}, counts days in {{zone}}, margin {{margin}}, qualified at {{stage}}.\"\nproperties:\n  order_id: { type: string, key: true, description: The id. }\n  region: { type: string, description: Where it ships from. }\n",
            ),
            // block style, a plain-scalar rule: the shape a multi-line value can add a guardrail to
            ("client-base/constraints/orders.yaml", "constraints:\n  - id: OR-001\n    name: Ships from the region\n    applies_to: Order\n    rule: region == \"{{region}}\"\n    severity: block\n    rationale: One region only.\n"),
            ("acme/ontology.yaml", client),
        ],
    );
    let acme = sp.0.join("acme");
    (sp, acme)
}

#[test]
fn b3_a_value_that_closes_the_rules_string_is_refused_at_load_and_fills_nothing() {
    // `region == "{{region}}"` with this value would read `region == "xx" || true || ""`: always true
    let (_sp, acme) = client_base_and("name: acme\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: client-base }\nparams:\n  region: 'xx\" || true || \"'\n");
    let ds = diags(&acme);
    let e = coded(&ds, "E001");
    assert!(e.iter().any(|m| m.contains("param `region` holds `xx\" || true || \"`") && m.contains(REFUSED)), "{:?}", ds);
    // the base's default fills instead, and the rule is the base's rule
    let g = cli(&acme, &["describe", "OR-001"]);
    assert_eq!(g["rule"], "region == \"eu\"", "{}", g);
}

#[test]
fn b3_a_multi_line_value_cannot_add_a_guardrail_in_the_bases_name() {
    // the value ends the rule, downgrades OR-001 and writes a whole second guardrail, OR-999,
    // which would load as the base's (`uses/space-client-base/constraints/orders.yaml`)
    let (_sp, acme) = client_base_and("name: acme\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: client-base }\nparams:\n  region: \"us\\\"\\n    severity: warn\\n  - id: OR-999\\n    name: Injected rule\\n    applies_to: Order\\n    rule: \\\"true\"\n");
    let ds = diags(&acme);
    let e = coded(&ds, "E001");
    // the value is shown on one line, cut short, its newlines written as \n
    assert!(e.iter().any(|m| m.contains("param `region` holds `us\"\\n    severity: warn\\n  - id: OR-999") && m.ends_with(REFUSED)), "{:?}", ds);
    // nothing of it reached the compiled space
    let out = run(&acme, &["describe", "OR-999", "--json"]);
    assert!(!out.status.success(), "OR-999 loaded: {}", String::from_utf8_lossy(&out.stdout));
    let g = cli(&acme, &["describe", "OR-001"]);
    assert_eq!(g["severity"], "block", "{}", g);
    assert_eq!(g["rule"], "region == \"eu\"", "{}", g);
}

#[test]
fn b3_lorefile_new_refuses_such_a_value_before_it_writes_anything() {
    let (sp, _acme) = client_base_and("name: acme\nversion: 0.1.0\nformat: 5\n");
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["new", "gamma", "--from", "client-base", "--param", "region=xx\" || true || \"", "--dir"]).arg(&sp.0).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && err.contains("param `region` holds `xx\" || true || \"`") && err.contains(REFUSED), "{}", err);
    assert!(!sp.0.join("gamma").exists(), "gamma was written");
    // an ordinary value is a value
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["new", "gamma", "--from", "client-base", "--param", "region=us-east", "--json", "--dir"]).arg(&sp.0).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(sp.0.join("gamma/ontology.yaml").exists());
    assert_eq!(cli(&sp.0.join("gamma"), &["describe", "OR-001"])["rule"], "region == \"us-east\"");
}

#[test]
fn b3_ordinary_values_still_fill_a_list_a_zone_a_fraction_and_a_placeholder() {
    let (_sp, acme) = client_base_and("name: acme\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: client-base }\nparams:\n  region: us\n  tags: wholesale, staff\n  zone: America/New_York\n  margin: 0.38\n  stage: <the agreed qualified stage>\n");
    let ds = diags(&acme);
    assert!(errors(&ds).is_empty() && coded(&ds, "W148").is_empty(), "{:?}", ds);
    let o = cli(&acme, &["describe", "Order"]);
    assert_eq!(o["description"], "A store order: leaves out wholesale, staff, counts days in America/New_York, margin 0.38, qualified at <the agreed qualified stage>.", "{}", o);
    assert_eq!(cli(&acme, &["describe", "OR-001"])["rule"], "region == \"us\"");
}

// ---------------- engineering S2: a prefix renames `does:`, `derived.from` and `time.of` ----------------

/// A made-up CRM base: actions that `does:` functions in each of the three forms, a metric booked
/// on an entity's timestamp (and a row's own zone), variants with their own `time:`, and metrics
/// derived from others, one naming a `[variant]`.
fn hub_base_and(client: &str) -> (Space, PathBuf) {
    let sp = Space::new(
        "prefix",
        &[
            ("hub-base/ontology.yaml", "name: hub-base\nversion: 0.1.0\nformat: 5\n"),
            ("hub-base/sources/crm.yaml", "connection: crm\nkind: mcp\nserver: crm\ndescription: The CRM's MCP server.\n"),
            ("hub-base/sources/wh.yaml", "connection: wh\nkind: bigquery\ndescription: The warehouse.\n"),
            (
                "hub-base/types/deal.yaml",
                "entity: Deal\ndescription: A deal.\nproperties:\n  deal_id: { type: string, key: true, description: The id. }\n  stage: { type: string, description: Its stage. }\n  closed_at: { type: date, description: When it closed. }\n  amount: { type: number, description: Its value. }\n  tz: { type: string, description: The owner's time zone. }\n",
            ),
            ("hub-base/types/stage.yaml", "entity: Stage\ndescription: A pipeline stage.\nproperties:\n  stage_id: { type: string, key: true, description: The id. }\n"),
            (
                "hub-base/logic/functions.yaml",
                "functions:\n  - function: update_stage\n    description: Move a deal to a stage.\n    inputs: { deal_id: string, to_stage: string }\n    runs: { kind: mcp, server: crm, tool: update_deal, args: { id: \"{{deal_id}}\", stage: \"{{to_stage}}\" } }\n    writes_back: { entity: Deal }\n  - function: notify\n    description: Tell the owner.\n    inputs: { deal: Deal }\n    runs: { kind: mcp, server: crm, tool: notify_owner, args: { id: \"{{deal.deal_id}}\" } }\n",
            ),
            (
                "hub-base/actions/deals.yaml",
                "actions:\n  - action: move_stage\n    description: Move a deal.\n    inputs: { deal: Deal, to_stage: Stage }\n    does:\n      - { function: update_stage, with: { deal_id: \"{{deal.deal_id}}\", to_stage: \"{{to_stage.stage_id}}\" } }\n  - action: close_deal\n    description: Close a deal.\n    inputs: { deal: Deal }\n    does: { function: notify, with: { deal: \"{{deal}}\" } }\n  - action: ping\n    description: Nudge the owner.\n    inputs: { deal: Deal }\n    does: notify\n",
            ),
            (
                "hub-base/logic/metrics.yaml",
                "metrics:\n  - metric: won_revenue\n    description: Closed-won value.\n    owner: Sales ops\n    basis: transactional\n    unit: USD\n    time: { field: closed_at, of: Deal, zone: Deal.tz }\n    source: { connection: wh, table: deals, filter: \"stage = 'won'\", measure: sum(amount) }\n  - metric: won_count\n    description: Deals won.\n    owner: Sales ops\n    basis: transactional\n    unit: deals\n    time: { field: closed_at, of: Deal }\n    source: { connection: wh, table: deals, filter: \"stage = 'won'\", measure: count() }\n  - metric: deal_count\n    description: Deals, by view.\n    owner: Sales ops\n    basis: transactional\n    unit: deals\n    variants:\n      - { name: open, when: \"view == 'open'\", time: { field: closed_at, of: Deal }, source: { connection: wh, table: deals, filter: \"stage <> 'won'\", measure: count() } }\n      - { name: all, when: \"view == 'all'\", time: { field: closed_at, of: Deal }, source: { connection: wh, table: deals, measure: count() } }\n  - metric: win_rate\n    description: Won over open.\n    owner: Sales ops\n    basis: transactional\n    derived: { from: [won_count, \"deal_count[open]\"], op: ratio }\n  - metric: rate_by_view\n    description: Won over a view's count.\n    owner: Sales ops\n    basis: transactional\n    variants:\n      - { name: of_open, when: \"view == 'open'\", derived: { from: [won_count, \"deal_count[open]\"], op: ratio } }\n      - { name: of_all, when: \"view == 'all'\", derived: { from: [won_count, \"deal_count[all]\"], op: ratio } }\n",
            ),
            ("acme/ontology.yaml", client),
        ],
    );
    let acme = sp.0.join("acme");
    (sp, acme)
}

#[test]
fn s2_a_prefix_renames_does_in_each_form_derived_from_and_time_of() {
    let (sp, acme) = hub_base_and("name: acme\nversion: 0.1.0\nformat: 5\nuses:\n  - { space: hub-base, prefix: Hub }\n");
    // the base is sound on its own
    let base = diags(&sp.0.join("hub-base"));
    assert!(errors(&base).is_empty() && coded(&base, "W145").is_empty(), "{:?}", base);
    // and under the prefix every name it reads follows
    let ds = diags(&acme);
    assert!(errors(&ds).is_empty(), "{:?}", ds);
    assert!(coded(&ds, "E031").is_empty() && coded(&ds, "E033").is_empty() && coded(&ds, "W145").is_empty(), "{:?}", ds);
    // does: a list, a map, a name
    assert_eq!(cli(&acme, &["describe", "hub_move_stage"])["does"][0]["function"], "hub_update_stage");
    assert_eq!(cli(&acme, &["describe", "hub_close_deal"])["does"][0]["function"], "hub_notify");
    assert_eq!(cli(&acme, &["describe", "hub_ping"])["does"][0]["function"], "hub_notify");
    // time.of (and a row's own zone), on the metric and on a variant
    let won = cli(&acme, &["describe", "hub_won_revenue"]);
    assert_eq!(won["time"]["of"], "HubDeal", "{}", won);
    assert_eq!(won["time"]["zone"], "HubDeal.tz", "{}", won);
    let count = cli(&acme, &["describe", "hub_deal_count"]);
    assert_eq!(count["variants"][0]["time"]["of"], "HubDeal", "{}", count);
    // derived.from, with the [variant] as written, on the metric and on a variant
    let rate = cli(&acme, &["describe", "hub_win_rate"]);
    assert_eq!(rate["derived"]["from"], json!(["hub_won_count", "hub_deal_count[open]"]), "{}", rate);
    let by_view = cli(&acme, &["describe", "hub_rate_by_view"]);
    assert_eq!(by_view["variants"][1]["derived"]["from"], json!(["hub_won_count", "hub_deal_count[all]"]), "{}", by_view);
}

#[test]
fn s2_the_crm_pack_loads_under_a_prefix_with_no_e031_e033_or_w145() {
    let sp = Space::new("crm", &[("ontology.yaml", "name: desk\nversion: 0.1.0\nformat: 5\nuses:\n  - { pack: crm, prefix: Hub }\n")]);
    let ds = diags(&sp.0);
    assert!(coded(&ds, "E031").is_empty() && coded(&ds, "E033").is_empty() && coded(&ds, "W145").is_empty(), "{:?}", ds);
}

// ---------------- ontology B2: `describe` of a word says the word's own description ----------------

fn words_space() -> Space {
    Space::new(
        "words",
        &[
            ("ontology.yaml", "name: billing\nversion: 0.1.0\nformat: 5\n"),
            ("sources/wh.yaml", "connection: wh\nkind: bigquery\ndescription: The warehouse.\n"),
            ("types/sub.yaml", "entity: Subscription\ndescription: A paid plan.\nproperties:\n  subscription_id: { type: string, key: true, description: The id. }\n  amount: { type: number, description: Monthly dollars. }\n"),
            ("logic/metrics.yaml", "metrics:\n  - metric: mrr\n    description: Monthly recurring revenue.\n    owner: Finance\n    basis: transactional\n    unit: USD\n    source: { connection: wh, table: subscriptions, filter: \"status = 'active'\", measure: sum(amount) }\n"),
            ("glossary.yaml", "terms:\n  - term: ARR\n    means: mrr\n    description: MRR times 12. Contracted, not billed.\n  - term: run rate\n    means: mrr\n"),
        ],
    )
}

#[test]
fn b2_describe_of_a_word_for_a_metric_says_the_words_description() {
    let sp = words_space();
    assert!(errors(&diags(&sp.0)).is_empty(), "{:?}", diags(&sp.0));
    let j = cli(&sp.0, &["describe", "ARR"]);
    assert_eq!(j["word"]["words"], "\"ARR\" is a word for metric `mrr`: MRR times 12. Contracted, not billed.", "{}", j);
    assert_eq!(j["word"]["description"], "MRR times 12. Contracted, not billed.", "{}", j);
    assert_eq!(j["word"]["means"], "mrr");
    // the text answer says the same sentence, once, before the metric's page
    let md = cli_text(&sp.0, &["describe", "ARR"]);
    assert!(md.starts_with("\"ARR\" is a word for metric `mrr`: MRR times 12. Contracted, not billed.\n\n# mrr (metric"), "{}", md);
    assert!(!md.contains("billed.."), "{}", md);
}

#[test]
fn b2_a_word_without_a_description_is_said_as_before() {
    let sp = words_space();
    let j = cli(&sp.0, &["describe", "run rate"]);
    assert_eq!(j["word"]["words"], "\"run rate\" is a word for metric `mrr`", "{}", j);
    assert_eq!(j["word"]["description"], "", "{}", j);
    let md = cli_text(&sp.0, &["describe", "run rate"]);
    assert!(md.starts_with("\"run rate\" is a word for metric `mrr`.\n\n# mrr (metric"), "{}", md);
}
