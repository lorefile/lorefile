//! Embeds `examples/` and `packs/` into the binary so every install ships the
//! same read-only example spaces. Generates `$OUT_DIR/builtin.rs` holding one
//! `(group, "name/relative/path", bytes)` entry per file; `spaces.rs` writes
//! them out under `.lorefile/examples/` at start-up.
//!
//! `templates/` (the business templates a new space starts from) goes to `$OUT_DIR/templates.rs`,
//! `(group, "part/relative/path", bytes)` for each file, in every build: the library's too, and an
//! app's with `choose-packs`, since a template suggests packs and never uses one.
//!
//! The program (`cli`) carries every example and every pack. The library alone
//! carries no example (no library function reads them), and every pack unless
//! the app turns on `choose-packs`: then only the packs it names with a
//! `pack-<name>` feature. `ALL_PACKS` names every pack folder, carried or not.

use std::env;
use std::fs;
use std::path::Path;

fn walk(base: &Path, dir: &Path, group: &str, out: &mut String) {
    let mut entries: Vec<_> = match fs::read_dir(dir) {
        Ok(rd) => rd.filter_map(|e| e.ok()).collect(),
        Err(_) => return,
    };
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue; // .lorefile, .DS_Store, .gitignore
        }
        if p.is_dir() {
            walk(base, &p, group, out);
        } else {
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            out.push_str(&format!("    ({:?}, {:?}, include_bytes!({:?})),\n", group, rel, p.display().to_string()));
        }
    }
}

/// A Cargo feature is on: Cargo sets `CARGO_FEATURE_<NAME>` for the build script.
fn feature(name: &str) -> bool {
    env::var_os(format!("CARGO_FEATURE_{}", name.to_uppercase().replace('-', "_"))).is_some()
}

fn main() {
    let manifest = env::var("CARGO_MANIFEST_DIR").unwrap();
    let out_dir = env::var("OUT_DIR").unwrap();
    let (cli, choose) = (feature("cli"), feature("choose-packs"));
    let mut body = String::new();
    let examples = Path::new(&manifest).join("examples");
    let packs = Path::new(&manifest).join("packs");
    println!("cargo:rerun-if-changed={}", examples.display());
    println!("cargo:rerun-if-changed={}", packs.display());
    // the examples: the program's only
    if cli {
        walk(&examples, &examples, "example", &mut body);
    }
    // the packs: every one, unless an app chose a short list (never in the program)
    let mut all: Vec<String> = fs::read_dir(&packs).map(|rd| rd.filter_map(|e| e.ok()).filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect()).unwrap_or_default();
    all.sort();
    for name in &all {
        if cli || !choose || feature(&format!("pack-{}", name)) {
            walk(&packs, &packs.join(name), "pack", &mut body);
        }
    }
    let code = format!(
        "/// (group, \"space-name/relative/path\", bytes) for every file shipped inside the binary.\npub static FILES: &[(&str, &str, &[u8])] = &[\n{}];\n/// Every pack folder's name, carried in this build or not, sorted.\npub static ALL_PACKS: &[&str] = &{:?};\n",
        body, all
    );
    fs::write(Path::new(&out_dir).join("builtin.rs"), code).unwrap();
    // the templates: always, whatever packs the build carries
    let templates = Path::new(&manifest).join("templates");
    println!("cargo:rerun-if-changed={}", templates.display());
    let mut tbody = String::new();
    walk(&templates, &templates, "template", &mut tbody);
    let tcode = format!("/// (group, \"part/relative/path\", bytes) for every file under templates/.\npub static FILES: &[(&str, &str, &[u8])] = &[\n{}];\n", tbody);
    fs::write(Path::new(&out_dir).join("templates.rs"), tcode).unwrap();
}
