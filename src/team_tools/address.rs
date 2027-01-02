//! Whether a tool takes an address: then it can reach other places than the MCP it belongs to, whatever it says of itself.
//! MongoDB's own server says that its `connect` only reads, and `connect` opens any database that is named to it.

use serde_json::Value;

/// A word of an argument's name that says it takes an address.
const NAMES: [&str; 15] = ["address", "domain", "dsn", "endpoint", "host", "hostname", "href", "ip", "jdbc", "proxy", "server", "uri", "url", "webhook", "website"];
/// How such a name ends when its words aren't told apart: `baseurl`, `connection_string`.
const ENDS: [&str; 5] = ["connectionstring", "connstr", "connstring", "uri", "url"];
/// `address` after one of these is a person's or a shop's, not a server's.
const AT_HOME: [&str; 6] = ["billing", "email", "mail", "postal", "shipping", "street"];
/// What JSON Schema calls an address (`format`).
const FORMATS: [&str; 11] = ["hostname", "idn-hostname", "ipv4", "ipv6", "iri", "iri-reference", "uri", "uri-reference", "uri-template", "url", "ip"];

/// The first argument of a tool, at any depth, that takes an address, by its name, its format or what is said of it. An
/// address under another name isn't seen: this warns the owner, who reads the tool in full before it is on.
pub fn taken(args: &Value) -> Option<&str> {
    match args {
        Value::Object(o) => ["properties", "patternProperties"]
            .iter()
            .filter_map(|k| o.get(*k)?.as_object())
            .flatten()
            .find(|(name, what)| is_one(name, what))
            .map(|(name, _)| name.as_str())
            .or_else(|| o.values().find_map(taken)),
        Value::Array(a) => a.iter().find_map(taken),
        _ => None,
    }
}

fn is_one(name: &str, what: &Value) -> bool {
    // a number, or yes and no, holds no address: `include_url`
    if matches!(what["type"].as_str(), Some("boolean" | "integer" | "number" | "null")) {
        return false;
    }
    let words = words(name);
    let named = words.iter().enumerate().any(|(i, w)| NAMES.contains(&w.as_str()) && !(w == "address" && i > 0 && AT_HOME.contains(&words[i - 1].as_str())));
    let whole = one(&name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase());
    named || ENDS.iter().any(|e| whole.ends_with(e)) || formatted(what) || said(what["description"].as_str().unwrap_or_default())
}

/// The value itself, or each of a list of them, is an address by its format.
fn formatted(what: &Value) -> bool {
    match what {
        Value::Object(o) => o.get("format").and_then(Value::as_str).is_some_and(|f| FORMATS.contains(&f)) || o.iter().any(|(k, v)| !matches!(k.as_str(), "properties" | "patternProperties") && formatted(v)),
        Value::Array(a) => a.iter().any(formatted),
        _ => false,
    }
}

/// What is said of it starts by naming an address ("The URL of the page"), or shows one that isn't a link to read on
/// (`mongodb://`). One that is only mentioned doesn't count: every tool of MongoDB's mentions a connection string.
fn said(words: &str) -> bool {
    let starts = words.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(5).any(|w| matches!(one(&w.to_lowercase()).as_str(), "url" | "uri" | "hostname"));
    starts || words.match_indices("://").any(|(i, _)| {
        let kind = words[..i].rsplit(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))).next().unwrap_or_default();
        !kind.is_empty() && !matches!(kind.to_ascii_lowercase().as_str(), "http" | "https")
    })
}

/// `connectionString`, `connection_string`, `baseURL`, `IPAddress`: the words of a name, each as one of its kind.
fn words(name: &str) -> Vec<String> {
    let letters: Vec<char> = name.chars().collect();
    let (mut words, mut word) = (Vec::new(), String::new());
    for (i, c) in letters.iter().enumerate() {
        let before = i.checked_sub(1).map(|b| letters[b]);
        let starts = c.is_uppercase() && before.is_some_and(|b| !b.is_uppercase() || letters.get(i + 1).is_some_and(|n| n.is_lowercase()));
        if (starts || !c.is_alphanumeric()) && !word.is_empty() {
            words.push(one(&std::mem::take(&mut word)));
        }
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
    }
    if !word.is_empty() {
        words.push(one(&word));
    }
    words
}

/// `urls` and `addresses` as `url` and `address`.
fn one(word: &str) -> String {
    word.strip_suffix("sses").map(|w| format!("{}ss", w)).or_else(|| word.strip_suffix('s').filter(|w| w.len() > 1 && !w.ends_with('s')).map(str::to_string)).unwrap_or_else(|| word.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(name: &str, what: Value) -> Value {
        json!({ "type": "object", "properties": { "limit": { "type": "integer" }, name: what } })
    }

    #[test]
    fn an_address_is_known_by_its_name() {
        for name in ["connectionString", "connection_string", "url", "URL", "baseUrl", "base-url", "baseurl", "imageURLs", "urls", "uri", "host", "hosts", "hostName", "hostname", "endpoint", "apiEndpoint", "IPAddress", "ip", "server", "server_address", "addresses", "dsn", "jdbcUrl", "webhook", "proxy", "domain"] {
            assert_eq!(taken(&of(name, json!({ "type": "string" }))), Some(name));
        }
        for name in ["connectionId", "database", "collection", "filter", "query", "pipeline", "exportTitle", "sampleSize", "emailAddress", "shipping_address", "zip", "description", "hosted", "recurring", "sheriff", "ghost", "columns", "is", "s", ""] {
            assert_eq!(taken(&of(name, json!({ "type": "string" }))), None, "{}", name);
        }
        // a number, or yes and no, can't hold one
        for kind in ["boolean", "integer", "number"] {
            assert_eq!(taken(&of("include_url", json!({ "type": kind }))), None);
        }
    }

    #[test]
    fn or_by_its_format_or_what_is_said_of_it() {
        for what in [
            json!({ "type": "string", "format": "uri" }),
            json!({ "type": "array", "items": { "type": "string", "format": "hostname" } }),
            json!({ "anyOf": [{ "type": "string", "format": "url" }, { "type": "null" }] }),
            json!({ "type": "string", "description": "The URL of the page to read" }),
            json!({ "type": "string", "description": "The ID or URL of the page" }),
            json!({ "type": "string", "description": "Where the data is (in the mongodb:// or mongodb+srv:// format)" }),
            json!({ "type": "string", "description": "Where to read, like s3://bucket/key" }),
        ] {
            assert_eq!(taken(&of("target", what.clone())), Some("target"), "{}", what);
        }
        for what in [
            // word for word as MongoDB's server says it of every tool it has
            json!({ "type": "string", "description": "The connection to run the operation against. Use the id returned by one of the connect tools, or \"preconfigured\" to use the connection string the server was configured with." }),
            json!({ "type": "string", "description": "A filter. See https://docs.acme.example/filters for its URL parameters." }),
            json!({ "type": "string", "format": "date-time" }),
        ] {
            assert_eq!(taken(&of("target", what.clone())), None, "{}", what);
        }
    }

    #[test]
    fn it_is_found_at_any_depth() {
        let deep = of("host", json!({ "type": "string" }));
        for args in [
            of("options", deep.clone()),
            of("targets", json!({ "type": "array", "items": deep.clone() })),
            json!({ "type": "object", "oneOf": [{ "type": "object" }, deep.clone()] }),
            json!({ "type": "object", "$defs": { "Place": deep.clone() }, "properties": { "place": { "$ref": "#/$defs/Place" } } }),
            json!({ "type": "object", "additionalProperties": deep.clone() }),
            json!({ "type": "object", "patternProperties": { "^url_": { "type": "string" } } }),
        ] {
            assert!(taken(&args).is_some(), "{}", args);
        }
        for args in [json!({ "type": "object" }), json!({}), Value::Null, json!({ "type": "object", "$schema": "https://json-schema.org/draft/2020-12/schema", "properties": {} })] {
            assert_eq!(taken(&args), None);
        }
    }
}
