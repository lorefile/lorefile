//! Other MCPs as sources (0.4.37, `specs/2026-12-24-mcp-sources.md`, Parts 1 and 6). The made-up Acme sells a
//! forecasting platform; its MCP, `acme-platform`, lists each customer's studies. Its source says where a person connects
//! it and how they sign in (`url`, `sign_in`, `connect`, in its open settings), and every recipe on it carries a
//! `connect` block: what the AI tells the person when it doesn't have the server. Nothing that looks like a login or a
//! key is ever shown (W130), a shared sign-in is warned about (W198), and a document database gets a recipe in its own
//! words: the collection, the database and the match.

use lorefile::{Change, Space};
use serde_json::{json, Value as Json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A space folder of its own, removed when dropped.
struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn folder(tag: &str) -> Folder {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("lorefile-mcp-sources-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    Folder(dir)
}

const STUDY: &str = "entity: Study\ndescription: One forecasting study the platform runs for a customer.\nproperties:\n  study_id: { type: string, key: true, description: The study's id on the platform. }\n  customer: { type: string, description: The customer's id on the platform. }\nsource: { connection: acme-platform, tool: list_studies, params: { customer: globex } }\n";
const QUESTIONS: &str = "questions:\n  - question: latest_study\n    asks: Did Globex's latest study finish?\n    answer: Call list_studies for the customer and say when the newest study finished and whether its check passed.\n    uses: [Study]\n    run: { connection: acme-platform, tool: list_studies, params: { customer: globex } }\n";

/// The platform's source with these settings after its name and description.
fn platform(settings: &str) -> String {
    format!("connection: acme-platform\nkind: mcp\nserver: acme-platform\ndescription: \"Acme's platform: each customer's studies, their versions and checks.\"\nowner: Platform team\n{}", settings)
}

/// Acme's space: the platform's source with `settings`, Study bound to it, and one known question on it.
fn acme(tag: &str, settings: &str) -> Folder {
    let f = folder(tag);
    put(&f.0, "ontology.yaml", "name: acme\nformat: 5\npreview: [known-questions]\ndescription: Acme's platform and the studies it runs.\n");
    put(&f.0, "sources/acme_platform.yaml", &platform(settings));
    put(&f.0, "types/study.yaml", STUDY);
    put(&f.0, "logic/questions.yaml", QUESTIONS);
    f
}

const CONNECTED: &str = "url: https://mcp.acme.example\nsign_in: each_person\nconnect: In your AI app add a connector with this address, then sign in with your own Acme account.\n";

fn codes(space: &Space, code: &str) -> Vec<String> {
    space.validate().diagnostics().iter().filter(|d| d.code == code).map(|d| d.message.clone()).collect()
}

/// Every answer a reading AI gets about the platform, joined: where_is, describe (entity and source), list, can_answer,
/// validate, and the SQL `sources` table where this build has SQL.
fn every_answer(space: &Space) -> String {
    let mut all = vec![
        space.tool("where_is", json!({ "type": "Study" })).unwrap(),
        space.tool("describe", json!({ "name": "Study" })).unwrap(),
        space.tool("describe", json!({ "name": "acme-platform" })).unwrap(),
        space.tool("list", json!({ "kind": "source" })).unwrap(),
        space.tool("can_answer", json!({ "question": "Did Globex's latest study finish?" })).unwrap(),
        space.tool("summary", json!({})).unwrap(),
    ];
    #[cfg(feature = "duckdb")]
    all.push(space.tool("query", json!({ "sql": "select * from sources" })).unwrap());
    all.push(json!(space.validate().diagnostics().iter().map(|d| d.message.clone()).collect::<Vec<_>>()));
    all.iter().map(Json::to_string).collect::<Vec<_>>().join("\n")
}

#[test]
fn every_recipe_on_the_platform_says_how_to_connect_it() {
    let f = acme("connect", CONNECTED);
    let space = Space::load(&f.0).unwrap();
    let words = "If you don't have `acme-platform`, ask the person to connect it at https://mcp.acme.example and sign in as themselves. Don't use another person's login. To connect it: In your AI app add a connector with this address, then sign in with your own Acme account.";
    let want = json!({ "server": "acme-platform", "url": "https://mcp.acme.example", "sign_in": "each_person", "words": words });
    // where_is: the recipe carries it, and the call is as before
    let w = space.tool("where_is", json!({ "type": "Study" })).unwrap();
    assert_eq!(w["recipe"]["connect"], want, "{}", w);
    assert_eq!((w["recipe"]["how"].as_str(), w["recipe"]["tool"].as_str(), w["readable_here"].as_bool()), (Some("call"), Some("list_studies"), Some(false)));
    // describe: on the entity's source, on the source itself, and on its first recipe
    let d = space.tool("describe", json!({ "name": "Study" })).unwrap();
    assert_eq!(d["source"]["connect"], want, "{}", d);
    let s = space.tool("describe", json!({ "name": "acme-platform" })).unwrap();
    assert_eq!(s["connect"], want, "{}", s);
    assert_eq!(s["recipe"]["connect"], want, "{}", s);
    // can_answer: the known question's run
    let a = space.tool("can_answer", json!({ "question": "Did Globex's latest study finish?" })).unwrap();
    assert_eq!(a["known"][0]["name"], "latest_study", "{}", a);
    assert_eq!(a["known"][0]["run"]["connect"], want, "{}", a);
    let q = space.tool("describe", json!({ "name": "latest_study" })).unwrap();
    assert_eq!(q["run"]["connect"], want, "{}", q);
    // nothing to warn about
    for code in ["W198", "W158", "W130"] {
        assert!(codes(&space, code).is_empty(), "{}: {:?}", code, codes(&space, code));
    }
}

#[test]
fn a_login_in_the_address_is_never_shown_and_a_token_is_hidden_with_w130() {
    // a login before the host: the address is left out of every answer, and the password never shows
    let f = acme("login", "url: https://sam:hunter2pass@mcp.acme.example\napi_token: tok_0123456789abcdefABCDEF0123\nheaders:\n  Authorization: Bearer abc123def456\n");
    let space = Space::load(&f.0).unwrap();
    let c = &space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"];
    assert!(c.get("url").is_none() && c["url_hidden"] == true, "{}", c);
    assert!(c["words"].as_str().unwrap().contains("connect the `acme-platform` MCP and sign in as themselves") && c["words"].as_str().unwrap().contains("Its address isn't shown here"), "{}", c);
    let all = every_answer(&space);
    for secret in ["hunter2pass", "tok_0123456789abcdefABCDEF0123", "abc123def456", "sam:"] {
        assert!(!all.contains(secret), "{} in {}", secret, all);
    }
    // W130 once for each, telling them to take it out: nobody needs it here
    let w130 = codes(&space, "W130");
    assert_eq!(w130.len(), 3, "{:?}", w130);
    assert!(w130.iter().any(|m| m.contains("`url` has a login before the host")), "{:?}", w130);
    assert!(w130.iter().any(|m| m.contains("`api_token`") && m.contains("each person signs in in their own AI app")), "{:?}", w130);
    assert!(w130.iter().any(|m| m.contains("`headers`")), "{:?}", w130);

    // a token in the path is masked; a key in the query is cleaned away, and both are said
    let f = acme("token", "url: https://mcp.acme.example/k/AbCdEf0123456789GhIjKl\n");
    let space = Space::load(&f.0).unwrap();
    let c = &space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"];
    assert_eq!(c["url"], "https://mcp.acme.example/k/***", "{}", c);
    assert!(!every_answer(&space).contains("AbCdEf0123456789GhIjKl"));
    assert_eq!(codes(&space, "W130").len(), 1, "{:?}", codes(&space, "W130"));
    let f = acme("query", "url: https://mcp.acme.example/sse?key=Zx81Qw72Er63Ty54Ui45\n");
    let space = Space::load(&f.0).unwrap();
    let c = &space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"];
    assert_eq!(c["url"], "https://mcp.acme.example/sse", "{}", c);
    assert!(!every_answer(&space).contains("Zx81Qw72Er63Ty54Ui45"));
    assert_eq!(codes(&space, "W130").len(), 1, "{:?}", codes(&space, "W130"));

    // a connect line that holds a password: no line in any answer, W130
    let f = acme("line", "url: https://mcp.acme.example\nconnect: Sign in as admin, the password is Hunter2Pass99\n");
    let space = Space::load(&f.0).unwrap();
    let c = &space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"];
    assert!(c["connect_hidden"] == true && c["url"] == "https://mcp.acme.example", "{}", c);
    assert!(!every_answer(&space).contains("Hunter2Pass99"));
    assert!(codes(&space, "W130").iter().any(|m| m.contains("`connect`")), "{:?}", codes(&space, "W130"));
}

/// 0.4.37 review (S1, E1): a `connect` line in any of the shapes people paste a credential in is never shown, gets
/// W130, and the ops refuse it without saying it back. An honest line is shown as written.
#[test]
fn a_connect_line_with_a_credential_in_any_shape_is_never_shown() {
    let lines = [
        ("Send header Authorization: Basic c2FtOmh1bnRlcjJCQVNFNjQ=", "c2FtOmh1bnRlcjJCQVNFNjQ"),
        ("Send header Authorization: Bearer abc123def456ghi", "abc123def456ghi"),
        ("Use Bearer Tk9x2LmQ7vR4 in your app", "Tk9x2LmQ7vR4"),
        ("Use the header X-API-Key: 9f8e7d6c5b4a", "9f8e7d6c5b4a"),
        ("Set your token to tok_live_83hd8shd", "tok_live_83hd8shd"),
        ("Use key=ab12cd34ef56gh78 in the URL", "ab12cd34ef56gh78"),
        ("Connect with client_secret 8d9f7a6b5c4d3e2f1a0b", "8d9f7a6b5c4d3e2f1a0b"),
        ("Add https://mcp.acme.example/k/AbCdEf0123456789GhIjKl as a connector in your AI app.", "AbCdEf0123456789GhIjKl"),
        ("Add mcp.acme.example/k/AbCdEf0123456789GhIjKl as a connector.", "AbCdEf0123456789GhIjKl"),
        ("Go to https://sam:Hunter2Pass@mcp.acme.example and sign in", "Hunter2Pass"),
        ("Use %73%6B%5F%6C%69%76%65%5F%61%62%63%64%65%66 as the key", "%73%6B%5F%6C"),
        ("Paste Authorization%3A%20Bearer%20Zx81Qw72Er63 into your app", "Zx81Qw72Er63"),
    ];
    for (line, secret) in lines {
        let f = acme("connect-secret", &format!("url: https://mcp.acme.example\nconnect: \"{}\"\n", line));
        let space = Space::load(&f.0).unwrap();
        let c = &space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"];
        assert!(c["connect_hidden"] == true, "{}: {}", line, c);
        let all = every_answer(&space);
        assert!(!all.contains(secret), "{} shown in {}", secret, all);
        let w130 = codes(&space, "W130");
        assert!(w130.iter().any(|m| m.contains("`connect`") && m.contains("each person signs in in their own AI app")), "{}: {:?}", line, w130);
        // the ops refuse it, and never say it back
        let e = space.plan(&Change::ops([json!({ "op": "set_source_info", "connection": "acme-platform", "connect": line })])).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("Lorefile never keeps a key or a token") && !e.contains(secret), "{}: {}", line, e);
        let e = space.plan(&Change::ops([json!({ "op": "add_source", "connection": "acme_crm", "kind": "mcp", "server": "acme-crm", "connect": line })])).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("Lorefile never keeps a key or a token") && !e.contains(secret), "{}: {}", line, e);
    }
    // honest lines are shown as written, with no warning
    for line in [
        "In your AI app add a connector with this address, then sign in with your own Acme account.",
        "Use your own API key from Settings › API keys, in your AI app's own settings.",
        "Create a token in Acme's Settings, then paste it into your AI app, never here.",
        "Authorization is handled by Acme: sign in with Google (SSO, 2FA).",
        "Basic plan users: ask Sam Lee to add you first.",
        "Add https://mcp.acme.example/sse as a connector, or email support@acme.example for access.",
        "Add Bearer Token auth in your app with your own token.",
    ] {
        let f = acme("connect-honest", &format!("url: https://mcp.acme.example\nconnect: \"{}\"\n", line));
        let space = Space::load(&f.0).unwrap();
        let c = &space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"];
        assert!(c.get("connect_hidden").is_none() && c["words"].as_str().unwrap().contains(line.trim_end_matches('.')), "{}: {}", line, c);
        assert!(codes(&space, "W130").is_empty(), "{}: {:?}", line, codes(&space, "W130"));
        assert!(space.plan(&Change::ops([json!({ "op": "set_source_info", "connection": "acme-platform", "connect": line })])).is_ok(), "{}", line);
    }
}

/// 0.4.37 review (S, note): a login before the host is a login however the address starts, and an MCP source's
/// setting named like a session is hidden only when its value looks like one (`session_timeout: 30m` is a setting).
#[test]
fn a_login_without_a_scheme_is_hidden_and_a_session_setting_is_judged_by_its_value() {
    for url in ["//sam:PWone11@mcp.acme.example/sse", "https:/\\\\sam:PWone11@mcp.acme.example", "https:///sam:PWone11@mcp.acme.example/sse", "sam:PWone11@mcp.acme.example", "https://sam%3APWone11%40mcp.acme.example/sse"] {
        let f = acme("login-shape", &format!("url: \"{}\"\n", url));
        let space = Space::load(&f.0).unwrap();
        let c = &space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"];
        assert!(c.get("url").is_none() && c["url_hidden"] == true, "{}: {}", url, c);
        let all = every_answer(&space);
        assert!(!all.contains("PWone11"), "{} shown in {}", url, all);
        assert!(codes(&space, "W130").iter().any(|m| m.contains("`url`")), "{}: {:?}", url, codes(&space, "W130"));
        let e = space.plan(&Change::ops([json!({ "op": "set_source_info", "connection": "acme-platform", "url": url })])).err().unwrap().to_string();
        assert!(e.contains("Lorefile never keeps a key or a token") && !e.contains("PWone11"), "{}", e);
    }
    // a session's settings that are settings: shown, no warning
    let f = acme("session-settings", "url: https://mcp.acme.example\nsession_timeout: 30m\nrefresh: 15 min\nsession_length: 1800\nauth: oauth\n");
    let space = Space::load(&f.0).unwrap();
    assert!(codes(&space, "W130").is_empty(), "{:?}", codes(&space, "W130"));
    #[cfg(feature = "duckdb")]
    {
        let q = space.tool("query", json!({ "sql": "select * from sources" })).unwrap().to_string();
        assert!(q.contains("30m") && q.contains("15 min"), "{}", q);
    }
    // a session's value, a code or a header: hidden, W130
    let f = acme("session-values", "url: https://mcp.acme.example\nsession_id: 8f7d6c5b4a39e2d1\npin: 4471\nauthorization: Bearer Zx81Qw72Er63\n");
    let space = Space::load(&f.0).unwrap();
    assert_eq!(codes(&space, "W130").len(), 3, "{:?}", codes(&space, "W130"));
    let all = every_answer(&space);
    for secret in ["8f7d6c5b4a39e2d1", "4471", "Zx81Qw72Er63"] {
        assert!(!all.contains(secret), "{} shown in {}", secret, all);
    }
}

#[test]
fn a_shared_sign_in_is_warned_about_and_the_other_words_are_not() {
    let f = acme("shared", "url: https://mcp.acme.example\nsign_in: shared\n");
    let space = Space::load(&f.0).unwrap();
    assert_eq!(codes(&space, "W198"), ["`acme-platform` is shared: everyone reads as one account, so the server can't tell who asked, and its own access rules see one person. Use `sign_in: each_person` if each person can sign in."]);
    let c = &space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"];
    assert_eq!(c["sign_in"], "shared");
    assert!(c["words"].as_str().unwrap().contains("one shared account, so it can't tell who asked"), "{}", c);
    // a warning, never an error
    assert!(space.validate().ok());
    for word in ["each_person", "none"] {
        let f = acme(word, &format!("url: https://mcp.acme.example\nsign_in: {}\n", word));
        let space = Space::load(&f.0).unwrap();
        assert!(codes(&space, "W198").is_empty() && codes(&space, "W158").is_empty(), "{}", word);
        assert_eq!(space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"]["sign_in"], word);
    }
    let f = acme("none-words", "url: https://mcp.acme.example\nsign_in: none\n");
    let space = Space::load(&f.0).unwrap();
    assert!(space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"]["words"].as_str().unwrap().contains("It needs no sign-in."));
    // another word: kept, read as each_person, warned about (W158)
    let f = acme("everyone", "url: https://mcp.acme.example\nsign_in: everyone\n");
    let space = Space::load(&f.0).unwrap();
    assert_eq!(codes(&space, "W158"), ["source `acme-platform`: `sign_in` is `everyone`, which is not one of each_person, shared, none; it is kept as written, and answers read it as each_person"]);
    assert_eq!(space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"]["sign_in"], "each_person");
    // the spec's own shape: the three under a `config:` map
    let f = acme("nested", "config:\n  url: https://mcp.acme.example\n  sign_in: shared\n");
    let space = Space::load(&f.0).unwrap();
    assert_eq!(codes(&space, "W198").len(), 1);
    assert_eq!(space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"]["connect"]["url"], "https://mcp.acme.example");
}

#[test]
fn an_mcp_source_with_no_settings_answers_as_before_with_a_connect_block() {
    let f = acme("plain", "");
    let space = Space::load(&f.0).unwrap();
    let w = space.tool("where_is", json!({ "type": "Study" })).unwrap();
    assert_eq!(w["recipe"]["words"], "Call tool `list_studies` on the `acme-platform` MCP server with params {\"customer\":\"globex\"}; that server returns the rows, this ontology says what they mean.");
    assert_eq!(w["hint"], w["recipe"]["words"]);
    assert_eq!(w["recipe"]["connect"], json!({ "server": "acme-platform", "sign_in": "each_person", "words": "If you don't have `acme-platform`, ask the person to connect the `acme-platform` MCP and sign in as themselves. Don't use another person's login." }));
    let report = space.validate();
    assert!(report.ok() && report.warnings().all(|d| !["W198", "W158", "W130"].contains(&d.code.as_str())), "{:?}", report.diagnostics());
}

#[test]
fn an_ai_saves_how_to_connect_and_is_refused_a_secret() {
    let f = acme("ops", "");
    let space = Space::load(&f.0).unwrap();
    let plan = |op: Json| space.plan(&Change::ops([op]));
    // add_source: the three settings, sign_in written as its word
    let p = plan(json!({ "op": "add_source", "connection": "acme_crm", "kind": "mcp", "server": "acme-crm", "description": "Acme's deals.", "url": "https://crm.acme.example/mcp", "sign_in": "Each person", "connect": "Add it as a connector in your AI app." })).unwrap();
    let text = &p.files[0].after;
    assert!(text.contains("url: https://crm.acme.example/mcp") && text.contains("sign_in: each_person") && text.contains("connect: Add it as a connector in your AI app."), "{}", text);
    // set_source_info: shared, which the save's answer warns about
    let p = plan(json!({ "op": "set_source_info", "connection": "acme-platform", "sign_in": "shared", "url": "https://mcp.acme.example" })).unwrap();
    assert!(p.files[0].after.contains("sign_in: shared") && p.files[0].after.contains("url: https://mcp.acme.example"), "{}", p.files[0].after);
    assert!(p.diagnostics.iter().any(|d| d.code == "W198"), "{:?}", p.diagnostics);
    assert!(!p.summary.contains("mcp.acme.example"), "an address is never said back: {}", p.summary);
    // a login, a key or a token is refused, and never said back
    let never = "Lorefile never keeps a key or a token: leave it out; each person signs in in their own AI app";
    for op in [
        json!({ "op": "add_source", "connection": "acme_crm", "kind": "mcp", "server": "acme-crm", "url": "https://sam:Hunter2Pass@crm.acme.example" }),
        json!({ "op": "set_source_info", "connection": "acme-platform", "url": "https://mcp.acme.example/sse?api_key=Hunter2Pass0123456789" }),
        json!({ "op": "set_source_info", "connection": "acme-platform", "connect": "Use the token ghp_Hunter2Pass0123456789abcdef" }),
    ] {
        let e = plan(op.clone()).err().unwrap().to_string();
        assert!(e.contains(never) && !e.contains("Hunter2Pass"), "{} for {}", e, op);
    }
    // a wrong word, and the settings on a source that is not an MCP server
    let e = plan(json!({ "op": "set_source_info", "connection": "acme-platform", "sign_in": "everyone" })).err().unwrap().to_string();
    assert!(e.contains("one of each_person"), "{}", e);
    let e = plan(json!({ "op": "add_source", "connection": "wh", "kind": "bigquery", "project": "acme", "sign_in": "shared" })).err().unwrap().to_string();
    assert!(e.contains("for a `kind: mcp` source"), "{}", e);
    // an empty one takes it out
    let f = acme("ops-remove", CONNECTED);
    let space = Space::load(&f.0).unwrap();
    let p = space.plan(&Change::ops([json!({ "op": "set_source_info", "connection": "acme-platform", "connect": "" })])).unwrap();
    assert!(!p.files[0].after.contains("connect:") && p.files[0].after.contains("sign_in: each_person"), "{}", p.files[0].after);
}

/// A space whose Study lives in a document database of `kind`, its source with `database` when given.
fn documents(tag: &str, kind: &str, database: Option<&str>, table: &str) -> Folder {
    let f = folder(tag);
    put(&f.0, "ontology.yaml", "name: acme\nformat: 5\n");
    put(&f.0, "sources/docs.yaml", &format!("connection: docs\nkind: {}\ndescription: The platform's own documents.\n{}", kind, database.map(|d| format!("database: {}\n", d)).unwrap_or_default()));
    put(&f.0, "types/study.yaml", &format!("entity: Study\ndescription: One forecasting study.\nproperties:\n  study_id: {{ type: string, key: true, description: Its id. }}\n  customer: {{ type: string, description: The customer's id. }}\nsource: {{ connection: docs, {}filter: {{ customer: globex }} }}\n", table));
    f
}

#[test]
fn a_document_database_is_read_in_its_own_words() {
    let f = documents("mongo", "mongodb", Some("platform"), "table: studies, ");
    let space = Space::load(&f.0).unwrap();
    let w = space.tool("where_is", json!({ "type": "Study" })).unwrap();
    let r = &w["recipe"];
    assert_eq!(r["how"], "documents", "{}", w);
    assert_eq!(r["words"], "Read collection `studies` in database `platform`, matching {\"customer\":\"globex\"}, with your document-database MCP (read-only). This ontology says what the fields mean. Keep only the rows where customer is globex.");
    assert_eq!((r["collection"].as_str(), r["database"].as_str(), r["read_only"].as_bool()), (Some("studies"), Some("platform"), Some(true)));
    assert_eq!(r["match"], json!({ "customer": "globex" }));
    assert_eq!(w["hint"], r["words"]);
    // no database named: left out
    let f = documents("firestore", "firestore", None, "table: studies, ");
    let space = Space::load(&f.0).unwrap();
    let r = &space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"];
    assert_eq!(r["words"], "Read collection `studies`, matching {\"customer\":\"globex\"}, with your document-database MCP (read-only). This ontology says what the fields mean. Keep only the rows where customer is globex.");
    assert!(r.get("database").is_none());
    // DynamoDB keeps tables; a database that could be a secret is never said
    let f = documents("dynamo", "dynamodb", Some("\"mongodb+srv://sam:Hunter2Pass@db.acme.example\""), "table: studies, ");
    let space = Space::load(&f.0).unwrap();
    let r = &space.tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"];
    assert!(r["words"].as_str().unwrap().starts_with("Read table `studies`, matching"), "{}", r);
    assert!(!r.to_string().contains("Hunter2Pass"));
    // "any of" in each database's own terms (0.4.37 review, ontology S6): MongoDB's `$in`, Firestore's `in`, DynamoDB's `IN`
    let any_of = |kind: &str| {
        let f = documents(&format!("any-{}", kind), kind, None, "table: studies, ");
        let study = std::fs::read_to_string(f.0.join("types/study.yaml")).unwrap().replace("filter: { customer: globex }", "filter: { customer: globex, status: [finished, failed] }");
        put(&f.0, "types/study.yaml", &study);
        Space::load(&f.0).unwrap().tool("where_is", json!({ "type": "Study" })).unwrap()["recipe"].clone()
    };
    let r = any_of("mongodb");
    assert_eq!(r["match"], json!({ "customer": "globex", "status": { "$in": ["finished", "failed"] } }), "{}", r);
    let w = r["words"].as_str().unwrap();
    assert!(w.contains("matching {\"customer\":\"globex\",\"status\":{\"$in\":[\"finished\",\"failed\"]}}") && !w.contains("A list in the match"), "{}", w);
    assert!(w.ends_with("Keep only the rows where customer is globex and status is finished or failed."), "{}", w);
    let r = any_of("firestore");
    assert_eq!(r["match"]["status"], json!(["finished", "failed"]), "{}", r);
    assert!(r["words"].as_str().unwrap().contains("A list in the match means any of its values: Firestore's `in` operator."), "{}", r);
    let r = any_of("dynamodb");
    assert!(r["words"].as_str().unwrap().contains("A list in the match means any of its values: `IN` in DynamoDB's filter expression."), "{}", r);
    // E012 as before: no table, no recipe to give
    let f = documents("no-table", "mongodb", Some("platform"), "");
    let space = Space::load(&f.0).unwrap();
    assert!(space.validate().errors().any(|d| d.code == "E012" && d.message.contains("binds to `docs` but names no `table`")), "{:?}", space.validate().diagnostics());
}

/// A customer key reads its own space and the base it builds on: their MCP sources come with a `connect` block, and an
/// internal space's never reach it.
#[cfg(feature = "serve")]
mod customer_keys {
    use super::*;
    use lorefile::{ServeOptions, Server, TokenSpec, Tokens, Workspace};
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    const LOGIN: &str = "mcp-sources-login-0123456789abcdefghijklmnopq";
    const AGENT: &str = "mcp-sources-agent-0123456789abcdefghijklmnopq";

    fn http(addr: SocketAddr, method: &str, path: &str, bearer: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let req = format!("{} {} HTTP/1.1\r\nConnection: close\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{}", method, path, addr.port(), bearer, body.len(), body);
        s.write_all(req.as_bytes()).unwrap();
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
        (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), String::from_utf8_lossy(&whole).into_owned())
    }

    /// One tool call over `/mcp`: the answer's JSON, or its text when it isn't JSON.
    fn call(addr: SocketAddr, key: &str, tool: &str, args: Json) -> Json {
        let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": tool, "arguments": args } });
        let (status, body) = http(addr, "POST", "/mcp", key, &msg.to_string());
        assert_eq!(status, 200, "{}", body);
        let j: Json = serde_json::from_str(&body).unwrap();
        let text = j["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
        serde_json::from_str(&text).unwrap_or(Json::String(text))
    }

    /// Acme's workspace: `acme`, its own business, marked internal, with its books on an MCP of its own; `customer-base`,
    /// with the platform's source and Study; `customer-globex`, built on the base.
    fn workspace(tag: &str) -> Folder {
        let f = folder(tag);
        let top = &f.0;
        put(top, "acme/ontology.yaml", "name: acme\nformat: 5\ndescription: Acme's own business.\n");
        put(top, "acme/sources/acme_books.yaml", "connection: acme-books\nkind: mcp\nserver: acme-books\ndescription: Acme's own books.\nurl: https://books-internal.acme.example\nsign_in: each_person\n");
        put(top, "acme/types/retainer.yaml", "entity: Retainer\ndescription: What a customer pays every month.\nproperties:\n  retainer_id: { type: string, key: true, description: Its id. }\nsource: { connection: acme-books, tool: list_retainers }\n");
        put(top, "customer-base/ontology.yaml", "name: customer-base\nformat: 5\ndescription: What every customer may read.\n");
        put(top, "customer-base/sources/acme_platform.yaml", &platform(CONNECTED));
        put(top, "customer-base/types/study.yaml", STUDY);
        put(top, "customer-globex/ontology.yaml", "name: customer-globex\nformat: 5\ndescription: Globex's numbers.\nuses:\n  - { space: customer-base }\n");
        put(top, "customer-globex/types/forecast.yaml", "entity: Forecast\ndescription: One Globex forecast.\nproperties:\n  forecast_id: { type: string, key: true, description: Its id. }\nsource: { connection: acme-platform, tool: list_forecasts, params: { customer: globex } }\n");
        Workspace::open(top).unwrap().set_internal("acme", true, "Dana").unwrap();
        f
    }

    #[test]
    fn a_customer_key_gets_connect_for_its_own_sources_never_an_internal_spaces() {
        let f = workspace("keys");
        let server = Server::start(&f.0, &ServeOptions::new().login_token(LOGIN).agent_token(AGENT)).unwrap();
        let addr = server.addr();
        let maker = Tokens::open(&f.0).unwrap().add("acme-onboarding", &TokenSpec::makes_keys()).unwrap();
        let (status, made) = http(addr, "POST", "/api/keys", &maker, &json!({ "name": "globex", "space": "customer-globex" }).to_string());
        assert_eq!(status, 200, "{}", made);
        let key = serde_json::from_str::<Json>(&made).unwrap()["key"].as_str().unwrap().to_string();
        // its own space's binding, and the base's: each with the platform's connect block
        for entity in ["Forecast", "Study"] {
            let w = call(addr, &key, "where_is", json!({ "type": entity }));
            assert_eq!(w["recipe"]["connect"]["url"], "https://mcp.acme.example", "{}", w);
            let d = call(addr, &key, "describe", json!({ "name": entity }));
            assert_eq!(d["source"]["connect"]["sign_in"], "each_person", "{}", d);
        }
        // the internal space's source and binding never reach it, in any answer
        let mut all = Vec::new();
        for (tool, args) in [
            ("where_is", json!({ "type": "Retainer" })),
            ("describe", json!({ "name": "Retainer" })),
            ("describe", json!({ "name": "acme-books" })),
            ("describe", json!({ "name": "Retainer", "space": "acme" })),
            ("list", json!({ "kind": "source" })),
            ("search", json!({ "q": "books" })),
            ("summary", json!({})),
        ] {
            all.push(call(addr, &key, tool, args).to_string());
        }
        let all = all.join("\n");
        assert!(!all.contains("books-internal.acme.example") && !all.contains("Acme's own books"), "{}", all);
        assert!(!call(addr, &key, "list", json!({ "kind": "source" })).to_string().contains("acme-books"));
        // a person who reads `acme` gets its connect block: the limit is the key's, not the source's
        let w = call(addr, AGENT, "where_is", json!({ "type": "Retainer", "space": "acme" }));
        assert_eq!(w["recipe"]["connect"]["url"], "https://books-internal.acme.example", "{}", w);
    }
}
