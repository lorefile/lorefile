//! An AI's suggested move, merge or split (Part 10, decision 14): kept at the workspace's level as
//! `suggested-<id>.json`, it changes nothing until a person accepts it onto their own branch, which is when any
//! new space is made.

use super::records::Records;
use serde_json::{json, Value as Json};

/// One suggestion an AI made, waiting for a person.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suggestion {
    pub id: String,
    /// `move`, `merge_space`, `split_space`
    pub op: String,
    /// The space it was made in: what moves out, merges away or splits.
    pub space: String,
    /// Where it moves to, or merges into.
    #[serde(default)]
    pub to: String,
    /// A split's new space.
    #[serde(default)]
    pub new_space: String,
    /// (kind, name)
    #[serde(default)]
    pub names: Vec<(String, String)>,
    #[serde(default)]
    pub reason: String,
    /// A split's new space, in one line (0.4.31): its description when it is made. Without one, its `reason`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// A split whose new space is a shared base the old one builds on (0.4.32).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub as_base: bool,
    /// A new space (`make_space`, 0.4.38): what it builds on, by id, the template it starts from, and whether it is to be
    /// marked internal. `new_space` is its name and `space` is empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub builds_on: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub template: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub internal: bool,
    /// The AI, as History names it.
    pub by: String,
    /// The person whose AI it is, when it has one: they see it.
    #[serde(default)]
    pub person: Option<String>,
    pub at: String,
}

impl Suggestion {
    /// "ChatGPT suggests: split client-globex into globex-eu with 12 definitions".
    pub fn words(&self) -> String {
        let what = match self.op.as_str() {
            "make_space" => format!("make the space {}{}", self.new_space, if self.builds_on.is_empty() { String::new() } else { format!(", building on {}", self.builds_on.join(", ")) }),
            "merge_space" => format!("merge {} into {}", self.space, self.to),
            "split_space" if self.as_base => format!("split a shared base {} out of {} with {}, which {} then builds on", self.new_space, self.space, super::count(self.names.len(), "definition"), self.space),
            "split_space" => format!("split {} into {} with {}", self.space, self.new_space, super::count(self.names.len(), "definition")),
            _ => format!("move {} from {} to {}", self.names.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", "), self.space, self.to),
        };
        format!("{} suggests: {}", crate::mine::who(&self.by), what)
    }

    pub fn json(&self) -> Json {
        json!({ "id": self.id, "op": self.op, "space": self.space, "to": self.to, "new_space": self.new_space, "names": self.names.iter().map(|(k, n)| json!({ "kind": k, "name": n })).collect::<Vec<_>>(), "reason": self.reason, "by": self.by, "person": self.person, "at": self.at, "words": self.words(), "description": self.description, "builds_on": self.builds_on, "template": self.template, "internal": self.internal })
    }

    pub fn name(&self) -> String {
        format!("suggested-{}.json", self.id)
    }
}

/// Every suggestion waiting.
pub fn all(records: &dyn Records) -> Vec<Suggestion> {
    records.list("suggested-").unwrap_or_default().into_iter().filter_map(|n| records.read(&n).ok().flatten()).filter_map(|(t, _)| serde_json::from_str(&t).ok()).collect()
}

/// Keep a suggestion for a person.
pub fn keep(records: &dyn Records, s: &Suggestion) -> Result<(), String> {
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())? + "\n";
    records.write(&s.name(), &text, None).map(|_| ()).map_err(|e| e.to_string())
}
