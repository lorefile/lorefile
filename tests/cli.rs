//! The command line against the shipped folders: every example and pack must
//! compile clean, and the documented commands must answer.
// it runs the `lorefile` program, which the `cli` feature builds
#![cfg(feature = "cli")]

use std::path::Path;
use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lorefile"))
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn every_example_and_pack_validates_with_no_errors_or_warnings() {
    for folder in ["examples", "packs"] {
        for e in std::fs::read_dir(root().join(folder)).unwrap() {
            let dir = e.unwrap().path();
            if !dir.join("ontology.yaml").exists() {
                continue;
            }
            let out = bin().args(["validate", "--no-examples", "--dir"]).arg(&dir).output().unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{} has errors:\n{}", dir.display(), err);
            assert!(err.contains("0 warnings"), "{} has warnings:\n{}", dir.display(), err);
        }
    }
}

#[test]
fn a_folder_of_spaces_validates_each_space() {
    let out = bin().args(["validate", "--no-examples", "--dir"]).arg(root().join("examples")).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{}", err);
    assert!(err.contains("── ecommerce") && err.contains("── supply-chain"), "{}", err);
}

#[test]
fn the_documented_commands_answer() {
    let sc = root().join("examples/supply-chain");
    let out = bin().args(["describe", "Supplier", "--no-examples", "--dir"]).arg(&sc).output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("# Supplier"));
    let out = bin().args(["check", "switch_supplier", "part=BRK-220", "from=V-10001", "to=V-10105", "--no-examples", "--dir"]).arg(&sc).output().unwrap();
    let code = out.status.code().unwrap_or(-1);
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(code == 0 || code == 2, "check exits 0 (allowed) or 2 (blocked), got {}: {}", code, String::from_utf8_lossy(&out.stderr));
    assert!(shown.contains("SC-") || shown.contains("ok"), "it lists the rules it ran: {}", shown);
    let out = bin().args(["summary", "--no-examples", "--dir"]).arg(root().join("examples/ecommerce")).output().unwrap();
    let md = String::from_utf8_lossy(&out.stdout);
    assert!(md.contains("## Metrics") && md.contains("## Functions") && md.contains("## Glossary"), "{}", md);
    let out = bin().args(["--json", "describe", "success", "--no-examples", "--dir"]).arg(root().join("examples/ecommerce")).output().unwrap();
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(j["kind"], "metric");
    assert!(j["source"]["measure"].as_str().unwrap().starts_with("count distinct order_id"), "{}", j);
    let out = bin().args(["check", "cancel_order", "order=ORD-99999", "--no-examples", "--dir"]).arg(root().join("examples/ecommerce")).output().unwrap();
    assert_eq!(out.status.code(), Some(3), "a key no row matched answers unknown, exit 3");
    assert!(String::from_utf8_lossy(&out.stdout).contains("could not be checked"));
}

fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with('.') {
            continue;
        }
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(&n)) } else { std::fs::copy(e.path(), dst.join(&n)).unwrap(); }
    }
}

#[test]
fn a_hand_edit_behind_a_grade_is_w113_until_a_person_accepts_again() {
    let dir = std::env::temp_dir().join(format!("lorefile-cli-trust-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&root().join("examples/ecommerce"), &dir);
    let run = |args: &[&str]| bin().args(args).args(["--no-examples", "--dir"]).arg(&dir).output().unwrap();
    assert!(run(&["trust", "accept", "success", "--by", "Priya"]).status.success());
    let file = dir.join("logic/measurement.yaml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("payment_status = 'paid'", "payment_status = 'captured'")).unwrap();
    let out = run(&["validate"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "a warning, not an error: {}", err);
    assert!(err.contains("W113: metric success changed since it was accepted (Priya, "), "{}", err);
    let listed = String::from_utf8_lossy(&run(&["trust"]).stdout).to_string();
    assert!(listed.contains("changed since a person graded it (1)"), "{}", listed);
    let out = run(&["trust", "accept", "success"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!String::from_utf8_lossy(&run(&["validate"]).stderr).contains("W113"));
    // a basis is one of four words
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replacen("basis: transactional", "basis: guessed", 1)).unwrap();
    let err = String::from_utf8_lossy(&run(&["validate"]).stderr).to_string();
    assert!(err.contains("unknown variant `guessed`") && err.contains("transactional") && err.contains("experimental"), "{}", err);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A code said more than 20 times shows its first 5 and a count; the errors that follow from a
/// file that did not load are counted under that file's error. `--all` prints every line, and
/// `--json` is the full list either way (specs/2026-11-28-readiness-build-spec.md, Part 3).
#[test]
fn validate_groups_a_flood_and_what_follows_from_a_broken_file() {
    let dir = std::env::temp_dir().join(format!("lorefile-cli-flood-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let write = |rel: &str, text: &str| {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    write("ontology.yaml", "name: flood\nformat: 5\n");
    for i in 0..25 {
        write(&format!("types/t{:02}.yaml", i), &format!("entity: T{:02}\nproperties: {{ id: {{ type: string, key: true, description: id }} }}\n", i));
    }
    // a colon in plain words: the whole file does not load, and everything that reads `brk` fails
    write("sources/broken.yaml", "connection: brk\nkind: postgres\ndescription: Same reason: it moved\n");
    for i in 0..3 {
        write(&format!("types/b{}.yaml", i), &format!("entity: B{}\ndescription: b\nproperties: {{ id: {{ type: string, key: true, description: id }} }}\nsource: {{ connection: brk, table: b{}, key: id }}\n", i, i));
    }
    let run = |extra: &[&str]| {
        let out = bin().args(["validate", "--no-examples", "--dir"]).arg(&dir).args(extra).output().unwrap();
        (String::from_utf8_lossy(&out.stderr).to_string(), String::from_utf8_lossy(&out.stdout).to_string())
    };
    let (text, _) = run(&[]);
    assert_eq!(text.lines().filter(|l| l.starts_with("warn  W101:")).count(), 5, "{}", text);
    assert!(text.contains("warn  W101 × 25 · first 5 shown · --all for the rest"), "{}", text);
    assert!(text.contains("3 more errors come from this file: it would define `brk`. --all lists them"), "{}", text);
    assert!(!text.contains("unknown connection `brk`"), "{}", text);
    assert!(text.contains("4 errors · 25 warnings"), "the counts are of everything: {}", text);
    let (all, _) = run(&["--all"]);
    assert_eq!(all.lines().filter(|l| l.starts_with("warn  W101:")).count(), 25, "{}", all);
    assert_eq!(all.lines().filter(|l| l.contains("unknown connection `brk`")).count(), 3, "{}", all);
    let (_, json) = run(&["--json"]);
    let j: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(j["diagnostics"].as_array().unwrap().len(), 29, "{}", json);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #42: `lorefile mcp --as` takes a caller's name; a bad one is a command written wrong, refused
/// before anything runs (exit 2), so no server starts with it.
#[test]
fn mcp_as_with_a_bad_name_exits_2() {
    let sc = root().join("examples/supply-chain");
    for (bad, said) in [("nobody", "`nobody` means no agent at all"), ("a@b.c", "is an address"), ("", "--as needs a name, like support-agent"), ("  ", "--as needs a name")] {
        let out = bin().args(["mcp", "--no-examples", "--as", bad, "--dir"]).arg(&sc).stdin(std::process::Stdio::null()).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "--as {:?}: {}", bad, err);
        assert!(err.contains(said), "--as {:?}: {}", bad, err);
        assert!(!err.contains("ready on stdio"), "no server started: {}", err);
        // the command line's words, never the page's "Acts as" field (review ont S9)
        assert!(!err.contains("Acts as"), "--as {:?}: {}", bad, err);
    }
    let out = bin().args(["mcp", "--no-examples", "--as", "nobody", "--dir"]).arg(&sc).stdin(std::process::Stdio::null()).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("`nobody` means no agent at all. Leave out --as to act as no caller."), "{}", String::from_utf8_lossy(&out.stderr));
}

/// #43: `lorefile token add`, `list` and `revoke` on a folder: the printed token is the only copy,
/// `list` shows no token and no hash, and a name or level written wrong exits 2.
#[test]
fn token_add_list_revoke() {
    let dir = std::env::temp_dir().join(format!("lorefile-cli-token-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |args: &[&str]| bin().arg("token").args(args).arg("--dir").arg(&dir).output().unwrap();
    let out = run(&["add", "nightly", "--level", "propose", "--as", "words-bot"]);
    let shown = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(shown.starts_with("Made the token nightly: propose (may suggest) · acts as words-bot · private definitions off\n"), "{}", shown);
    let token = shown.lines().map(str::trim).find(|l| l.starts_with("lft_")).unwrap().to_string();
    assert_eq!(token.len(), 47);
    assert!(shown.contains("Shown once: Lorefile keeps only its hash") && shown.contains("A server already running on this folder takes it from its next request."), "{}", shown);
    let out = run(&["add", "open-webui", "--tools", "core"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("open-webui: read (read only) · acts as no caller · private definitions off · tools: core\n"), "{}", String::from_utf8_lossy(&out.stdout));
    // the list: a table, and JSON, never a token or a hash
    let table = String::from_utf8_lossy(&run(&["list"]).stdout).to_string();
    assert!(table.starts_with("Name") && table.contains("Tools") && table.contains("nightly") && table.contains("propose (may suggest)") && table.contains("words-bot") && table.contains("core") && table.contains("never"), "{}", table);
    let listed = String::from_utf8_lossy(&bin().args(["token", "list", "--json", "--dir"]).arg(&dir).output().unwrap().stdout).to_string();
    let j: serde_json::Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(j["tokens"].as_array().unwrap().len(), 2);
    for text in [&table, &listed, &std::fs::read_to_string(dir.join(".lorefile/tokens.json")).unwrap()] {
        assert!(!text.contains(&token) && !text.contains("lft_"), "{}", text);
    }
    assert!(!table.contains("sha256") && !listed.contains("sha256"));
    // twice, and an unknown revoke: exit 1 with the sentence
    let out = run(&["add", "nightly"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("a token named nightly exists. Revoke it first: lorefile token revoke nightly"));
    let out = run(&["revoke", "nobody-here"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no token named nobody-here. lorefile token list shows them."));
    // written wrong: exit 2 before anything runs
    for args in [vec!["add", "Open"], vec!["add", "x", "--level", "write"], vec!["add", "x", "--as", "nobody"], vec!["add", "-x"]] {
        let out = run(&args);
        assert_eq!(out.status.code(), Some(2), "{:?}: {}", args, String::from_utf8_lossy(&out.stderr));
    }
    let err = String::from_utf8_lossy(&run(&["add", "x", "--as", "nobody"]).stderr).to_string();
    assert!(err.contains("Leave out --as to act as no caller.") && !err.contains("Acts as"), "{}", err);
    // `direct` writes only on a server with edits on, and says so (review ont S9)
    let out = run(&["add", "editor", "--level", "direct"]);
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("Made the token editor: direct (writes straight in when the server allows edits) · "), "{}", String::from_utf8_lossy(&out.stdout));
    // and that it stands for the owner, unless it is kept to some spaces (0.4.38, security review N4)
    let says = "It acts as the workspace's owner";
    assert!(String::from_utf8_lossy(&out.stdout).contains(says) && !shown.contains(says), "{}", String::from_utf8_lossy(&out.stdout));
    let listed = String::from_utf8_lossy(&run(&["list"]).stdout).to_string();
    assert!(listed.contains("direct (writes straight in when the server allows edits)") && listed.contains(&format!("editor: {}", says)) && !listed.contains(&format!("nightly: {}", says)), "{}", listed);
    assert!(run(&["revoke", "editor"]).status.success());
    let out = run(&["revoke", "nightly"]);
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("Revoked nightly."));
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&bin().args(["token", "list", "--json", "--dir"]).arg(&dir).output().unwrap().stdout).unwrap()["tokens"].as_array().unwrap().len(), 1);
    // an empty folder: the list says how to make one
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    assert!(String::from_utf8_lossy(&run(&["list"]).stdout).contains("No named tokens. Make one: lorefile token add <name> --level read"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// #57: `--examples` puts the built-in examples back for `--tools core`; with `--no-examples` it is
/// a command written wrong.
#[test]
fn examples_and_no_examples_together_exit_2() {
    let o = bin().args(["mcp", "--tools", "core", "--examples", "--no-examples", "--dir"]).arg(root().join("examples/ecommerce")).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("--examples") && err.contains("--no-examples") && err.contains("cannot be used with"), "{}", err);
}

/// #56: a token the library makes is listed by `lorefile token list`, and one the program makes is
/// listed by the library: one file, one lock.
#[cfg(feature = "serve")]
#[test]
fn a_token_made_by_the_library_is_the_programs_and_the_other_way_round() {
    let dir = std::env::temp_dir().join(format!("lorefile-cli-token-lib-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let t = lorefile::Tokens::open(&dir).unwrap();
    t.add("from-app", &lorefile::TokenSpec::read().tools(lorefile::ToolSet::Core).acts_as("support-agent")).unwrap();
    let out = bin().args(["token", "add", "from-cli", "--level", "propose", "--tools", "summary,validate", "--dir"]).arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let listed: serde_json::Value = serde_json::from_slice(&bin().args(["token", "list", "--json", "--dir"]).arg(&dir).output().unwrap().stdout).unwrap();
    let names: Vec<&str> = listed["tokens"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["from-app", "from-cli"]);
    assert_eq!((listed["tokens"][0]["tools"].as_str(), listed["tokens"][0]["acts_as"].as_str(), listed["tokens"][0]["level"].as_str()), (Some("core"), Some("support-agent"), Some("read")));
    let rows = t.list().unwrap();
    assert_eq!(rows[1].name, "from-cli");
    assert_eq!((rows[1].level, rows[1].tools.clone()), (lorefile::TokenLevel::Propose, Some(lorefile::ToolSet::Only(vec!["summary".into(), "validate".into()]))));
    // the library's revoke is the program's
    t.revoke("from-cli").unwrap();
    let table = String::from_utf8_lossy(&bin().args(["token", "list", "--dir"]).arg(&dir).output().unwrap().stdout).to_string();
    assert!(table.contains("from-app") && !table.contains("from-cli"), "{}", table);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Review eng S3: `token add` and `revoke` read, change and write `tokens.json` under a lock, so
/// eight adds and a revoke at once lose nothing: every token printed is stored, and the revoked
/// one doesn't come back.
#[test]
fn tokens_made_at_once_are_all_kept() {
    let dir = std::env::temp_dir().join(format!("lorefile-cli-token-race-{}", std::process::id()));
    for round in 0..3 {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(bin().args(["token", "add", "old"]).arg("--dir").arg(&dir).output().unwrap().status.success());
        let mut kids: Vec<std::process::Child> = (0..8).map(|i| bin().args(["token", "add", &format!("t{}", i)]).arg("--dir").arg(&dir).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap()).collect();
        kids.push(bin().args(["token", "revoke", "old"]).arg("--dir").arg(&dir).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap());
        let mut made = 0;
        for k in kids {
            let out = k.wait_with_output().unwrap();
            assert!(out.status.success(), "round {}: {}", round, String::from_utf8_lossy(&out.stderr));
            made += String::from_utf8_lossy(&out.stdout).matches("Made the token").count();
        }
        let stored: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join(".lorefile/tokens.json")).unwrap()).unwrap();
        let names: Vec<&str> = stored["tokens"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!((made, names.len()), (8, 8), "round {}: {:?}", round, names);
        assert!(!names.contains(&"old"), "round {}: the revoked token came back: {:?}", round, names);
        assert!(!dir.join(".lorefile/tokens.lock").exists(), "round {}: the lock was left behind", round);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #40: `--tools` written wrong is a command written wrong, refused before anything runs (exit 2),
/// on `mcp`, `serve` and `token add`.
#[test]
fn tools_written_wrong_exits_2() {
    let sc = root().join("examples/supply-chain");
    let scratch = std::env::temp_dir().join(format!("lorefile-cli-tools-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    for (bad, said) in [("", "--tools needs a set"), ("serch", "no tool is called `serch`"), ("core,search", "`core` is a whole set")] {
        for (cmd, dir) in [(vec!["mcp", "--no-examples"], &sc), (vec!["serve", "--no-examples", "--port", "7959"], &sc), (vec!["token", "add", "small"], &scratch)] {
            let out = bin().args(&cmd).args(["--tools", bad, "--dir"]).arg(dir).stdin(std::process::Stdio::null()).output().unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(2), "{:?} --tools {:?}: {}", cmd, bad, err);
            assert!(err.contains(said), "{:?} --tools {:?}: {}", cmd, bad, err);
        }
    }
    assert!(!scratch.join(".lorefile/tokens.json").exists(), "no token was made");
    let _ = std::fs::remove_dir_all(&scratch);
}

/// Business templates (experimental): `lorefile templates` lists four; `init --template saas,services`
/// writes a space that validates clean; `init` with no flag still writes the small starter; an
/// unknown template is refused with the list, and nothing is written.
#[test]
fn templates_list_four_and_init_starts_from_them_or_from_the_starter() {
    let top = std::env::temp_dir().join(format!("lorefile-cli-templates-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&top);
    std::fs::create_dir_all(&top).unwrap();
    let out = bin().arg("templates").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8_lossy(&out.stdout);
    for (name, title) in [("d2c", "D2C brand"), ("saas", "SaaS"), ("services", "Services"), ("agency", "Agency")] {
        assert!(said.lines().any(|l| l.starts_with(name) && l.contains(title)), "{}: {}", name, said);
    }
    let json: serde_json::Value = serde_json::from_slice(&bin().args(["templates", "--json"]).output().unwrap().stdout).unwrap();
    assert_eq!(json["templates"].as_array().unwrap().len(), 4);
    // from two templates
    let sam = top.join("sam-co");
    let out = bin().args(["init", sam.to_str().unwrap(), "--template", "saas,services"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("started from saas@1, services@1: 14 entities, 7 guardrails, 14 words, 12 questions"), "{}", err);
    assert!(err.contains("suggested packs (not added): stripe, amplitude, crm"), "{}", err);
    let out = bin().args(["validate", "--no-examples", "--dir", sam.to_str().unwrap()]).output().unwrap();
    let v = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && v.contains("14 types") && v.contains("0 errors · 0 warnings"), "{}", v);
    assert!(std::fs::read_to_string(sam.join("ontology.yaml")).unwrap().starts_with("name: sam-co\n"));
    // with no flag: today's starter, as the tutorial uses it
    let starter = top.join("starter");
    assert!(bin().args(["init", starter.to_str().unwrap()]).output().unwrap().status.success());
    assert!(std::fs::read_to_string(starter.join("ontology.yaml")).unwrap().starts_with("name: starter\n"));
    assert!(starter.join("actions/close_account.yaml").exists() && !starter.join("types/offer.yaml").exists());
    // an unknown template
    let shop = top.join("shop");
    let out = bin().args(["init", shop.to_str().unwrap(), "--template", "shop"]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no template called 'shop'. The templates are: d2c, saas, services, agency"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!shop.exists());
    let _ = std::fs::remove_dir_all(&top);
}
