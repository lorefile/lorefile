//! The web page writes a value into a click (or input, change …) handler only through `jq()`.
//!
//! A handler is JavaScript inside an HTML attribute, and the browser undoes the HTML escaping
//! before it runs the script: `onclick="go('${esc(name)}')"` turns `&#39;` back into a quote, so a
//! name with a quote in it (an entity from a sheet, an accepted agent proposal) ends the string
//! and runs as code. `jq()` writes the value as a JSON string first, then escapes it. A ratchet:
//! it reads `src/ui/index.html` as text; nothing runs.

const PAGE: &str = include_str!("../src/ui/index.html");

fn line_of(at: usize) -> usize {
    PAGE[..at].matches('\n').count() + 1
}

/// Every `on…="…"` attribute in the page's templates: (line, attribute name, its value). The value
/// ends at the first `"` outside a `${…}` (which may hold quotes of its own).
fn handlers() -> Vec<(usize, String, String)> {
    let b = PAGE.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 < b.len() {
        // ` on` + letters + `="`, at a word boundary
        let boundary = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'-');
        if boundary && b[i] == b'o' && b[i + 1] == b'n' && b[i + 2].is_ascii_lowercase() {
            let mut j = i + 2;
            while j < b.len() && b[j].is_ascii_lowercase() {
                j += 1;
            }
            if j + 1 < b.len() && b[j] == b'=' && b[j + 1] == b'"' {
                let name = PAGE[i..j].to_string();
                let start = j + 2;
                let (mut k, mut depth) = (start, 0usize);
                while k < b.len() {
                    if depth == 0 && b[k] == b'"' {
                        break;
                    }
                    if b[k] == b'$' && k + 1 < b.len() && b[k + 1] == b'{' {
                        depth += 1;
                        k += 2;
                        continue;
                    }
                    if depth > 0 && b[k] == b'{' {
                        depth += 1;
                    } else if depth > 0 && b[k] == b'}' {
                        depth -= 1;
                    }
                    k += 1;
                }
                out.push((line_of(i), name, PAGE[start..k.min(b.len())].to_string()));
                i = k;
                continue;
            }
        }
        i += 1;
    }
    out
}

#[test]
fn the_scan_finds_the_handlers() {
    let h = handlers();
    assert!(h.len() > 300, "the scan found only {} handlers: it has stopped reading the page", h.len());
    assert!(h.iter().any(|(_, n, v)| n == "onclick" && v.contains("jq(")), "it reads handlers that use jq()");
}

#[test]
fn no_handler_writes_an_esc_value_inside_a_js_string() {
    let mut found = Vec::new();
    for (line, name, value) in handlers() {
        // `esc(JSON.stringify(x))` is jq() written out: a JSON value, then escaped, safe as code
        let bad = value.match_indices("${esc(").any(|(at, _)| !value[at..].starts_with("${esc(JSON.stringify("));
        if bad || value.contains("'${esc(") {
            found.push(format!("line {}: {}=\"{}\"", line, name, value.chars().take(160).collect::<String>()));
        }
    }
    assert!(found.is_empty(), "a handler writes a value with esc(); use ${{jq(value)}} (a JSON string, then escaped):\n{}", found.join("\n"));
}

#[test]
fn no_template_quotes_an_esc_value_as_a_js_string() {
    // a string of code built first and put in a handler later (`onclick="${js}"`) has the same rule
    let mut found = Vec::new();
    for (at, _) in PAGE.match_indices("'${esc(") {
        let line_start = PAGE[..at].rfind('\n').map(|n| n + 1).unwrap_or(0);
        let line = &PAGE[line_start..PAGE[at..].find('\n').map(|n| at + n).unwrap_or(PAGE.len())];
        // the page's own comment that names the rule
        if line.trim_start().starts_with("//") {
            continue;
        }
        found.push(format!("line {}: {}", line_of(at), line.trim().chars().take(160).collect::<String>()));
    }
    assert!(found.is_empty(), "'${{esc(…)}}' builds a JS string from HTML-escaped text; use ${{jq(…)}}:\n{}", found.join("\n"));
}
