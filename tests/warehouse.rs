//! A first draft from a warehouse (0.4.22, specs/2026-12-16-draft-from-warehouse.md), end to end with the real
//! binary: Acme's BigQuery dataset `acme_ads` read by Priya Shah's AI with its own login and handed over as a
//! table list. `learn_schema` without answers saves nothing; with them, an agent token's draft is one suggestion,
//! a person's AI's is one save on their branch. The command line takes the same JSON. A join nobody counted says
//! "not checked" in `describe`, and a bare join an AI writes by hand hears W186. Made-up names only.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

#[path = "support/agent.rs"]
mod agent;

use agent::Agent;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/warehouse")
}

/// Acme's space in a folder of this test's own: `Campaign` typed by hand, and the source `acme_bigquery`.
fn acme(tag: &str) -> PathBuf {
    let to = std::env::temp_dir().join(format!("lorefile-wh-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&to);
    for sub in ["", "types", "sources"] {
        fs::create_dir_all(to.join(sub)).unwrap();
        for e in fs::read_dir(fixture().join("acme").join(sub)).unwrap().flatten().filter(|e| e.path().is_file()) {
            fs::copy(e.path(), to.join(sub).join(e.file_name())).unwrap();
        }
    }
    to
}

fn acme_ads() -> Json {
    serde_json::from_str(&fs::read_to_string(fixture().join("acme_ads.json")).unwrap()).unwrap()
}

/// Priya's answers, and her AI's counts of the four joins it was asked to count.
fn answered() -> Json {
    let mut a = acme_ads();
    a["checked"] = json!([
        { "from": "ads.campaign_id", "to": "campaigns.campaign_id", "rows": 48210, "unmatched": 0 },
        { "from": "ad_groups.campaign_id", "to": "campaigns.campaign_id", "rows": 6104, "unmatched": 0 },
        { "from": "campaigns.account_id", "to": "accounts.account_id", "rows": 1840, "unmatched": 0 },
        { "from": "ad_stats_daily.ad_id", "to": "ads.ad_id", "rows": 48210, "unmatched": 312 }
    ]);
    a["answers"] = json!({ "area": "Ads", "by": "Priya Shah" });
    a
}

/// Every file under the folder, with its bytes.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.insert(p.strip_prefix(dir).unwrap().to_path_buf(), fs::read(&p).unwrap_or_default());
            }
        }
    }
    out
}

fn json_of(text: &str) -> Json {
    serde_json::from_str(text).unwrap_or_else(|_| panic!("not JSON: {}", text))
}

fn proposals(dir: &Path) -> Vec<Json> {
    fs::read_dir(dir.join(".lorefile/proposals")).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).map(|e| json_of(&fs::read_to_string(e.path()).unwrap())).collect()
}

#[test]
fn without_answers_nothing_is_saved_and_the_plan_and_questions_come_back() {
    let d = acme("dry");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    // the server starts the space's history when it opens: what is there after that
    a.tool("summary", json!({}));
    let before = snapshot(&d);
    let j = json_of(&a.tool("learn_schema", acme_ads()));
    assert_eq!(j["saved"], false, "{}", j);
    assert!(j["next"].as_str().unwrap().starts_with("Nothing was saved. Count the joins in `count_first`"), "{}", j);
    assert_eq!(j["would_make"]["source"]["said"], "already here: used, not copied");
    assert_eq!(j["would_make"]["joins"].as_array().unwrap().len(), 5, "{}", j);
    assert_eq!(j["count_first"].as_array().unwrap().len(), 4, "{}", j);
    assert!(j["left_out"][0].as_str().unwrap().starts_with("tmp_ads_bak"), "{}", j);
    assert!(j["questions"].as_array().unwrap().iter().any(|q| q["ask"] == "Which area do these go in?"));
    // nothing on disk, no proposal, no branch
    assert_eq!(snapshot(&d), before);
    assert!(proposals(&d).is_empty());
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn an_agent_tokens_draft_is_one_suggestion_and_the_same_call_twice_queues_nothing_more() {
    let d = acme("agent");
    let campaign = fs::read_to_string(d.join("types/campaign.yaml")).unwrap();
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let j = json_of(&a.tool("learn_schema", answered()));
    assert_eq!(j["saved"], true, "{}", j);
    let id = j["queued"].as_str().unwrap_or_else(|| panic!("not queued: {}", j)).to_string();
    assert!(j["say"].as_str().unwrap().starts_with(&format!("Saved for review as a suggestion, {}: 4 new entities, Campaign +3; 5 joins", id)), "{}", j);
    assert!(j["say"].as_str().unwrap().contains("1 open question for Priya Shah: a join nobody has checked (it shows as not checked until Priya Shah answers)."), "{}", j);
    // never written, whatever the edit mode: main is as it was
    assert_eq!(fs::read_to_string(d.join("types/campaign.yaml")).unwrap(), campaign);
    assert!(!d.join("types/account.yaml").exists() && !d.join("types/ads/account.yaml").exists());
    let ps = proposals(&d);
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0]["id"], id.as_str());
    // what it adds says nothing twice (W180) and every join says how it is known (W186)
    let said = j.to_string();
    assert!(!said.contains("W180") && !said.contains("W186"), "{}", said);
    // the same call again: nothing new
    let again = json_of(&a.tool("learn_schema", answered()));
    assert_eq!(again["saved"], false, "{}", again);
    assert!(again["say"].as_str().unwrap().starts_with(&format!("Already waiting as {}", id)), "{}", again);
    assert_eq!(proposals(&d).len(), 1);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn refused_in_words_before_anything_is_planned() {
    let d = acme("refused");
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let mut sql = acme_ads();
    sql["joins_seen"] = json!([{ "left": "ads.ad_id", "right": "ad_stats_daily.ad_id", "queries": 9, "query": "SELECT …" }]);
    let (t, err) = a.call("learn_schema", sql);
    assert!(err && t.contains("never takes query text or rows") && t.ends_with("(nothing was saved)"), "{}", t);
    let mut token = acme_ads();
    // a made-up login in the words (never a real key's shape: GitHub's push protection reads tests too)
    token["tables"][0]["comment"] = json!("Read with password=made-up-value");
    let (t, err) = a.call("learn_schema", token);
    assert!(err && t.contains("carries a password, token or key") && !t.contains("made-up-value"), "{}", t);
    let many: Vec<Json> = (0..101).map(|i| json!({ "name": format!("ads_{}", i), "columns": [{ "name": "id", "key": true }] })).collect();
    let (t, err) = a.call("learn_schema", json!({ "source": { "kind": "bigquery", "dataset": "acme_ads" }, "tables": many }));
    assert!(err && t.starts_with("101 tables in one call; at most 100. Send one dataset, or one name prefix, at a time: ads_ (101)"), "{}", t);
    let wide: Vec<Json> = (0..201).map(|i| json!({ "name": format!("c{}", i) })).collect();
    let (t, err) = a.call("learn_schema", json!({ "source": { "kind": "bigquery", "dataset": "acme_ads" }, "tables": [{ "name": "wide", "columns": wide }] }));
    assert!(err && t.contains("201 columns; at most 200"), "{}", t);
    assert!(proposals(&d).is_empty());
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_private_entity_is_never_matched_or_written_for_a_caller_who_may_not_see_it() {
    let d = acme("private");
    let c = fs::read_to_string(d.join("types/campaign.yaml")).unwrap().replace("owner: Priya Shah\n", "owner: Priya Shah\nprivate: true\n");
    fs::write(d.join("types/campaign.yaml"), c).unwrap();
    let mut a = Agent::start_with(&d, &["--allow-edit"]);
    let (t, err) = a.call("learn_schema", answered());
    assert!(err && t.contains("include_private"), "{}", t);
    assert!(proposals(&d).is_empty());
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn the_command_line_takes_the_same_json_and_queues_one_proposal() {
    let d = acme("cli");
    let file = d.with_extension("acme_ads.json");
    let mut args = answered();
    args.as_object_mut().unwrap().remove("answers");
    fs::write(&file, args.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["import", "--from-schema", file.to_str().unwrap(), "--into", d.to_str().unwrap(), "--by", "Priya Shah", "--area", "Ads", "--json"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let j = json_of(&String::from_utf8_lossy(&out.stdout));
    let id = j["landed"]["queued"].as_str().unwrap_or_else(|| panic!("{}", j)).to_string();
    assert_eq!(j["draft"]["questions_opened"], 1, "{}", j);
    let p = proposals(&d).into_iter().find(|p| p["id"] == id.as_str()).unwrap();
    assert_eq!(p["kind"], "import", "{}", p);
    // twice: nothing new
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["import", "--from-schema", file.to_str().unwrap(), "--into", d.to_str().unwrap(), "--by", "Priya Shah", "--area", "Ads"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains(&format!("Already waiting as {}", id)), "{}", String::from_utf8_lossy(&out.stderr));
    // a CSV keeps today's behaviour: it is not read as JSON
    let csv = d.with_extension("cols.csv");
    fs::write(&csv, "table,column,type,is_key\nbudgets,budget_id,STRING,true\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_lorefile")).args(["import", "--from-schema", csv.to_str().unwrap(), "--into", d.to_str().unwrap(), "--kind", "bigquery"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let _ = fs::remove_dir_all(&d);
    let _ = fs::remove_file(&file);
    let _ = fs::remove_file(&csv);
}

/// A space where Ad and Campaign read one BigQuery dataset, for the joins an AI writes by hand.
fn ads_space(tag: &str, link: &str) -> PathBuf {
    let d = acme(tag);
    fs::write(d.join("types/campaign.yaml"), "entity: Campaign\ndescription: One ad campaign.\nproperties:\n  campaign_id: { type: string, key: true, description: The campaign's id. }\nsource: { connection: acme_bigquery, table: campaigns }\n").unwrap();
    fs::write(d.join("types/ad.yaml"), format!("entity: Ad\ndescription: One ad.\nproperties:\n  ad_id: {{ type: string, key: true, description: The ad's id. }}\n  campaign_id: {{ type: string, description: The campaign it runs in. }}\n{}source: {{ connection: acme_bigquery, table: ads }}\n", link)).unwrap();
    d
}

#[test]
fn a_bare_join_an_ai_writes_hears_w186_and_one_that_says_how_it_is_known_does_not() {
    let d = ads_space("w186", "");
    let mut a = Agent::start_with(&d, &["--allow-edit", "--no-commit-edits"]);
    let bare = json_of(&a.tool("propose_patch", json!({ "op": "add_relationship", "type": "Ad", "name": "campaign", "to": "Campaign", "via": "campaign_id", "description": "Each ad runs in one campaign.", "reason": "test" })));
    let codes: Vec<&str> = bare["diagnostics"].as_array().into_iter().flatten().filter_map(|x| x["code"].as_str()).collect();
    assert!(codes.contains(&"W186"), "{}", bare);
    let w = bare["diagnostics"].as_array().unwrap().iter().find(|x| x["code"] == "W186").unwrap();
    assert!(w["message"].as_str().unwrap().starts_with("link `Ad.campaign` joins two tables of acme_bigquery and nothing says how the join is known"), "{}", w);
    assert!(w["fix"].as_str().unwrap_or("").contains("learn_schema"), "{}", w);
    let d2 = ads_space("w186-said", "");
    let mut b = Agent::start_with(&d2, &["--allow-edit", "--no-commit-edits"]);
    let said = b.tool("propose_patch", json!({ "op": "add_relationship", "type": "Ad", "name": "campaign", "to": "Campaign", "via": "campaign_id", "description": "Each ad runs in one campaign. Counted on 2026-12-16: 48,210 rows, 0 unmatched.", "reason": "test" }));
    assert!(!said.contains("W186"), "{}", said);
    let _ = fs::remove_dir_all(&d);
    let _ = fs::remove_dir_all(&d2);
}

#[test]
fn describe_and_where_is_say_unverified_while_the_question_is_open_and_stop_when_it_is_settled() {
    let open = "relationships:\n  campaign:\n    to: Campaign\n    cardinality: many-to-one\n    via: campaign_id\n    description: \"Each Ad names a Campaign: `campaign_id` holds its key. Guessed: the column has the same name and type as Campaign's key; no row was counted.\"\n    decided:\n      - by: Priya Shah\n        at: 2026-12-16\n        status: open\n        source: { kind: schema, ref: acme-data.acme_ads }\n        statement: Guessed from column names, and no row was counted. Does every ads row name a campaign in campaigns?\n";
    let d = ads_space("unverified", open);
    let mut a = Agent::start(&d);
    let link = json_of(&a.tool("describe", json!({ "name": "Ad.campaign" })));
    assert_eq!(link["unverified"], "guessed from column names; no row was counted", "{}", link);
    let ad = json_of(&a.tool("describe", json!({ "name": "Ad" })));
    assert_eq!(ad["unverified"][0]["link"], "Ad.campaign", "{}", ad);
    let campaign = json_of(&a.tool("describe", json!({ "name": "Campaign" })));
    assert_eq!(campaign["unverified"][0]["link"], "Ad.campaign", "{}", campaign);
    let w = json_of(&a.tool("where_is", json!({ "type": "Ad" })));
    assert_eq!(w["unverified"][0]["unverified"], "guessed from column names; no row was counted", "{}", w);
    drop(a);
    // Priya's AI counted it: a decision that answers the question
    let settled = format!("{}      - by: Priya Shah\n        at: 2026-12-17\n        supersedes: 2026-12-16\n        source: {{ kind: schema, ref: acme-data.acme_ads }}\n        statement: Counted, every ads row names a campaign in campaigns.\n", open);
    fs::write(d.join("types/ad.yaml"), fs::read_to_string(d.join("types/ad.yaml")).unwrap().replace(open, &settled)).unwrap();
    let mut a = Agent::start(&d);
    let link = json_of(&a.tool("describe", json!({ "name": "Ad.campaign" })));
    assert!(link.get("unverified").is_none(), "{}", link);
    let _ = fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------------------
// A person's own AI: one save on their branch (My branch)
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod branch {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::process::{Child, Stdio};
    use std::time::{Duration, Instant};

    const LOGIN: &str = "acme-test-login-0123456789-abcdefghijklmn";
    const AGENT: &str = "acme-test-agent-0123456789-abcdefghijklmn";

    fn has_git() -> bool {
        Command::new("git").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
    }

    struct Server {
        child: Child,
        port: u16,
        log: PathBuf,
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = fs::remove_file(&self.log);
        }
    }

    fn serve(root: &Path) -> Server {
        loop {
            let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
            let log = root.with_extension(format!("{}.log", port));
            let child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
                .args(["serve", "--dir", root.to_str().unwrap(), "--port", &port.to_string(), "--no-examples", "--allow-edit", "--token", LOGIN, "--agent-token", AGENT])
                .stdout(Stdio::null())
                .stderr(fs::File::create(&log).unwrap())
                .env_remove("LOREFILE_TOKEN")
                .env_remove("LOREFILE_AGENT_TOKEN")
                .env_remove("LOREFILE_PUBLIC_URL")
                .spawn()
                .unwrap();
            let mut srv = Server { child, port, log };
            let until = Instant::now() + Duration::from_secs(60);
            loop {
                let said = fs::read_to_string(&srv.log).unwrap_or_default();
                let ended = srv.child.try_wait().unwrap().is_some();
                if !ended && said.lines().any(|l| l.starts_with("Edit ")) {
                    return srv;
                }
                assert!(Instant::now() < until && (!ended || said.contains("cannot bind")), "the server did not start: {}", said);
                if ended {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    fn raw(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
        let mut req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\nHost: 127.0.0.1:{}\r\n", method, path, body.len(), port);
        for (k, v) in headers {
            req.push_str(&format!("{}: {}\r\n", k, v));
        }
        s.write_all((req + "\r\n" + body).as_bytes()).unwrap();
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

    /// A browser's cookie, from a link that ends in `?token=…`.
    fn open(port: u16, token: &str) -> String {
        let (status, head, _) = raw(port, "GET", &format!("/?token={}", token), &[], "");
        assert_eq!(status, 303, "{}", head);
        let set = head.lines().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case("Set-Cookie")).map(|(_, v)| v.trim().to_string())).unwrap();
        set.split(';').next().unwrap().to_string()
    }

    fn post(port: u16, cookie: &str, me: &str, path: &str, body: Json) -> Json {
        let mut h = vec![("Cookie", cookie), ("Content-Type", "application/json"), ("X-Lorefile", "page")];
        if !me.is_empty() {
            h.push(("X-Lorefile-Me", me));
        }
        let (s, _, b) = raw(port, "POST", path, &h, &body.to_string());
        assert_eq!(s, 200, "POST {}: {}", path, b);
        json_of(&b)
    }

    fn mcp(port: u16, bearer: &str, tool: &str, args: Json) -> String {
        let auth = format!("Bearer {}", bearer);
        let (_, _, b) = raw(port, "POST", "/mcp", &[("Authorization", &auth), ("Content-Type", "application/json")], &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string());
        let j: Json = serde_json::from_str(&b).unwrap_or_default();
        j["result"]["content"][0]["text"].as_str().unwrap_or(&b).to_string()
    }

    #[test]
    fn priyas_chatgpt_saves_one_commit_on_her_branch_and_she_reads_it_at_once() {
        if !has_git() {
            return;
        }
        let space = acme("branch");
        let root = space.with_extension("root");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::rename(&space, root.join("acme")).unwrap();
        let dir = root.join("acme");
        let srv = serve(&root);
        let port = srv.port;
        // the owner adds Priya; Priya makes a token for her ChatGPT
        let owner = open(port, LOGIN);
        let priya_link = post(port, &owner, "Dana", "/api/team", json!({ "name": "Priya Shah" }))["added"]["token"].as_str().unwrap().to_string();
        let priya = open(port, &priya_link);
        let chatgpt = post(port, &priya, "", "/api/tokens", json!({ "app": "ChatGPT" }))["made"]["token"].as_str().unwrap().to_string();
        // the first step saves nothing
        let dry = json_of(&mcp(port, &chatgpt, "learn_schema", acme_ads()));
        assert_eq!(dry["saved"], false, "{}", dry);
        // with her answers: one save on her branch, who is asked is Priya, counted by her ChatGPT
        let mut args = answered();
        args["answers"].as_object_mut().unwrap().remove("by");
        let j = json_of(&mcp(port, &chatgpt, "learn_schema", args));
        assert_eq!(j["saved"], true, "{}", j);
        assert_eq!(j["saved_to"], "your branch", "{}", j);
        assert!(j["say"].as_str().unwrap().starts_with("Saved to Priya Shah's branch: 4 new entities, Campaign +3"), "{}", j);
        // main untouched; the branch holds the draft as one commit
        assert!(!fs::read_to_string(dir.join("types/campaign.yaml")).unwrap().contains("start_date"));
        assert!(proposals(&dir).is_empty());
        // her ChatGPT reads it at once, marked, and the join with orphans is not checked
        let s = json_of(&mcp(port, &chatgpt, "describe", json!({ "name": "AdStatsDaily.ad" })));
        assert_eq!(s["unverified"], "counted: 312 of 48,210 ad_stats_daily rows name an ad that is not in ads", "{}", s);
        let ad = mcp(port, &chatgpt, "describe", json!({ "name": "Ad.campaign" }));
        assert!(ad.contains("Counted by ChatGPT for Priya Shah on ") && ad.contains("all 48,210 rows match"), "{}", ad);
        drop(srv);
        let _ = fs::remove_dir_all(&root);
    }
}
