//! What format 4 (Lorefile 0.4.0) added, found in a file's YAML text: a save that brings in the
//! first of them writes `format: 4` into `ontology.yaml` in the same commit, so Lorefile 0.3
//! refuses the space in words instead of stopping at an unknown key.

use serde_yaml::Value as Yaml;

/// The items of a file: the one object it holds, or each item of its list (`types:`, `actions:` …).
fn items<'a>(v: &'a Yaml, one: &str, many: &str) -> Vec<&'a Yaml> {
    if v.get(one).is_some() {
        return vec![v];
    }
    v.get(many).and_then(|l| l.as_sequence()).map(|l| l.iter().collect()).unwrap_or_default()
}

fn has(m: &Yaml, key: &str) -> bool {
    m.get(key).map(|x| !x.is_null()).unwrap_or(false)
}

/// Does this mapping's `links` (an inline type's `relationships:`) say something format 4 added?
fn link_needs_4(r: &Yaml) -> bool {
    has(r, "via")
}

/// Does this file's text use something format 4 added?
pub fn needs_4(_file: &str, v: &Yaml) -> bool {
    // a type's links
    for t in items(v, "type", "types") {
        if let Some(rels) = t.get("relationships").and_then(|r| r.as_mapping()) {
            if rels.values().any(link_needs_4) {
                return true;
            }
        }
    }
    // a link in its own file
    for r in items(v, "relationship", "relationships") {
        if r.get("relationship").is_some() && link_needs_4(r) {
            return true;
        }
    }
    false
}
