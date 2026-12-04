//! What tests/library.rs (the library beside the program) and tests/library_alone.rs (the library
//! alone, with no program) share: scratch folders, a folder's bytes, the private fixture's names
//! and the spaces built for the tests. It holds no test of its own.
#![allow(dead_code)]

use lorefile::Change;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The private fixture's names (tests/private.rs): none may reach an answer without include_private.
pub const PRIVATE_NAMES: [&str; 8] = ["Patron", "hourly_secret", "patrons must be vetted", "rate stays under the cap", "bill_quietly", "margin_secret", "secret_quote", "for_payer"];

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A scratch folder, removed when dropped.
pub struct Scratch(pub PathBuf);
impl Scratch {
    pub fn new(tag: &str) -> Scratch {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("lorefile-library-{}-{}-{}", tag, std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
    /// A copy of a folder of the repository at `<scratch>/<name>`.
    pub fn copy(tag: &str, from: &str, name: &str) -> (Scratch, PathBuf) {
        let s = Scratch::new(tag);
        let dir = s.0.join(name);
        copy_dir(&root().join(from), &dir);
        (s, dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name == ".lorefile" || name == ".git" {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dst.join(&name));
        } else {
            fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
}

/// Every file under a folder with its bytes.
pub fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.insert(p.strip_prefix(dir).unwrap().to_path_buf(), fs::read(&p).unwrap());
            }
        }
    }
    out
}

/// A summary without its "History: …" line and the blank lines it stood between, and without
/// trailing space: what MCP answers on a server that keeps no history, as the library does.
pub fn without_history(text: &str) -> String {
    let mut out = text.lines().filter(|l| !l.starts_with("History: ")).collect::<Vec<_>>().join("\n").trim_end().to_string();
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out
}

pub fn leaks(text: &str) -> Vec<&'static str> {
    PRIVATE_NAMES.iter().copied().filter(|n| text.contains(n)).collect()
}

/// The ecommerce example's card row, as an agent fetches it from the payments warehouse.
pub fn card() -> Json {
    json!({ "payment_method_id": "PM-88213", "customer_id": "CUS-0107", "kind": "card", "brand": "visa", "last4": "4242", "expires": "2028-09", "status": "active" })
}

pub fn shopper() -> Change {
    Change::ops([json!({ "op": "add_term", "term": "shopper", "means": "Customer", "description": "What the storefront team calls a customer." })])
}

/// The private fixture with a private area, a private source and a source that writes its password,
/// a token and an address with a password in it (all made up): what `plan` must hold back.
pub fn private_with_sources(tag: &str) -> (Scratch, PathBuf) {
    let (s, dir) = Scratch::copy(tag, "tests/fixtures/private", "consultant");
    let manifest = fs::read_to_string(dir.join("ontology.yaml")).unwrap();
    fs::write(dir.join("ontology.yaml"), format!("{}  - name: Hideout\n    description: Where the quiet work goes.\n    private: true\n", manifest)).unwrap();
    fs::create_dir_all(dir.join("sources")).unwrap();
    fs::write(dir.join("sources/books.yaml"), "connection: books\nkind: csv\npath: data\ndescription: The books, as files.\n").unwrap();
    fs::write(dir.join("sources/vault.yaml"), "connection: vault\nkind: postgres\ndescription: Where the quiet numbers are.\nprivate: true\n").unwrap();
    fs::write(dir.join("sources/wh.yaml"), "connection: wh\nkind: postgres\ndescription: The warehouse.\nhost: db.example.invalid\npassword: MADEUP-PW-4417\ntoken: MADEUP-TOKEN-5528\nurl: postgres://user:MADEUP-URLPW-6639@db.example.invalid/x\n").unwrap();
    (s, dir)
}
