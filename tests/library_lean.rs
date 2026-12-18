//! #33: a library built with `choose-packs` carries only the packs it names. Run as
//! `cargo test --no-default-features --features choose-packs,pack-personal --test library_lean`
//! (CI does): the personal pack is in, every other pack is out, and no example is carried. A space
//! that uses a pack this build left out is refused at load in one sentence, never read without it.
#![cfg(all(feature = "choose-packs", feature = "pack-personal", not(feature = "cli")))]

use lorefile::{Error, Space};
use std::fs;
use std::path::{Path, PathBuf};

/// A scratch folder, removed when dropped.
struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Scratch {
        let d = std::env::temp_dir().join(format!("lorefile-lean-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A space at `<root>/<name>` whose manifest says `uses:` with these entries.
fn space_using(root: &Path, name: &str, uses: &str) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("ontology.yaml"), format!("name: {}\nformat: 5\nuses:\n{}", name, uses)).unwrap();
    dir
}

fn left_out(pack: &str) -> String {
    format!("`uses: {{pack: {}}}`: this build of Lorefile left the pack `{}` out (it was built with the `choose-packs` feature). Add the Cargo feature `pack-{}`, or build without `choose-packs`. Packs in this build: personal.", pack, pack, pack)
}

#[test]
fn a_pack_in_the_short_list_loads_clean() {
    let s = Scratch::new("in");
    let dir = space_using(&s.0, "me", "  - pack: personal\n");
    let space = Space::load(&dir).unwrap();
    let report = space.validate();
    assert!(report.diagnostics().is_empty(), "no error and no warning: {:?}", report.diagnostics());
}

#[test]
fn a_pack_left_out_is_refused_in_one_sentence() {
    let s = Scratch::new("out");
    let dir = space_using(&s.0, "shop", "  - pack: stripe\n");
    match Space::load(&dir) {
        Err(Error::Refused { message }) => assert_eq!(message, left_out("stripe")),
        other => panic!("a space must not load without a pack it uses: {:?}", other.map(|s| s.dir().to_path_buf())),
    }
}

#[test]
fn a_pack_left_out_under_a_used_space_is_refused_too() {
    let s = Scratch::new("under");
    space_using(&s.0, "base", "  - pack: stripe\n");
    let dir = space_using(&s.0, "shop", "  - space: base\n");
    match Space::load(&dir) {
        Err(Error::Refused { message }) => assert_eq!(message, left_out("stripe")),
        other => panic!("{:?}", other.map(|s| s.dir().to_path_buf())),
    }
}

#[test]
fn a_name_that_is_no_pack_keeps_todays_error() {
    let s = Scratch::new("nope");
    let dir = space_using(&s.0, "shop", "  - pack: nope\n");
    let space = Space::load(&dir).expect("a misspelt pack loads, with E001, as before");
    let e001: Vec<_> = space.validate().errors().filter(|d| d.code == "E001").map(|d| d.message.clone()).collect();
    assert!(e001.iter().any(|m| m.contains("`uses: {pack: nope}`: no pack of that name ships with this Lorefile (packs: personal)")), "{:?}", e001);
}

#[test]
fn the_pack_folder_on_disk_still_loads() {
    let space = Space::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("packs/stripe")).unwrap();
    assert!(space.validate().diagnostics().is_empty(), "{:?}", space.validate().diagnostics());
}

// ---------------- the same refusal for McpSession and Server (the combined 0.4.2, eng S7.1) ----------------

#[test]
fn an_mcp_session_refuses_a_space_whose_pack_was_left_out() {
    let s = Scratch::new("mcp");
    let dir = space_using(&s.0, "shop", "  - pack: stripe\n");
    match lorefile::McpSession::open(&dir, &lorefile::McpOptions::new()) {
        Err(Error::Refused { message }) => assert_eq!(message, left_out("stripe")),
        Err(other) => panic!("{:?}", other),
        Ok(_) => panic!("a session must not open on a space without a pack it uses"),
    }
    space_using(&s.0, "base", "  - pack: stripe\n");
    let top = space_using(&s.0, "top", "  - space: base\n");
    assert!(matches!(lorefile::McpSession::open(&top, &lorefile::McpOptions::new()), Err(Error::Refused { .. })), "through a used space too");
    // a pack the build carries opens as before
    let me = space_using(&s.0, "me", "  - pack: personal\n");
    assert!(lorefile::McpSession::open(&me, &lorefile::McpOptions::new()).is_ok());
}

/// `cargo test --no-default-features --features choose-packs,pack-personal,serve --test library_lean`
#[cfg(feature = "serve")]
#[test]
fn a_server_refuses_to_start_on_a_space_whose_pack_was_left_out() {
    let s = Scratch::new("serve");
    let dir = space_using(&s.0, "shop", "  - pack: stripe\n");
    match lorefile::Server::start(&dir, &lorefile::ServeOptions::new()) {
        Err(Error::Refused { message }) => assert_eq!(message, left_out("stripe")),
        Err(other) => panic!("{:?}", other),
        Ok(server) => {
            let _ = server.stop();
            panic!("a server must not start on a space without a pack it uses");
        }
    }
    // a folder of spaces with one such space among them: refused as well
    let root = s.0.join("spaces");
    space_using(&root, "me", "  - pack: personal\n");
    space_using(&root, "shop", "  - pack: stripe\n");
    assert!(matches!(lorefile::Server::start(&root, &lorefile::ServeOptions::new()), Err(Error::Refused { .. })));
    // and a space that uses a pack the build carries starts
    let me = space_using(&s.0, "me", "  - pack: personal\n");
    lorefile::Server::start(&me, &lorefile::ServeOptions::new()).unwrap().stop().unwrap();
}

/// Business templates (experimental) are compiled into every build, `choose-packs` too: a template
/// suggests packs and never uses one, so a space made from one loads with no pack carried.
#[test]
fn a_build_with_chosen_packs_still_has_the_templates() {
    let names: Vec<String> = lorefile::Template::list().into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["d2c", "saas", "services", "agency"]);
    let s = Scratch::new("templates");
    let space = Space::create_from_templates(s.0.join("sam-co"), "sam-co", &["saas", "services", "agency", "d2c"]).unwrap();
    assert!(space.validate().ok() && space.validate().diagnostics().is_empty(), "{:?}", space.validate().diagnostics());
}
