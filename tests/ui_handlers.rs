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

/// One line of the page, by how it starts, through its end: `const esc = …;`, `function marked(…`.
fn page_snippet(starts: &str, ends: &str) -> String {
    let at = PAGE.find(starts).unwrap_or_else(|| panic!("the page has `{}`", starts));
    let end = PAGE[at..].find(ends).unwrap_or_else(|| panic!("`{}` ends with `{}`", starts, ends)) + at + ends.len();
    PAGE[at..end].to_string()
}

/// The search's underline, run in node when there is one: folding a letter can change its length
/// (a Hangul syllable becomes three letters), so an index in the folded words is not one in the
/// words. "한국 Gate desk" searched for `gate` underlined " des" (0.3.0 release review, the sweep
/// for E2's pattern).
#[test]
fn the_search_underlines_the_letters_it_matched_whatever_folding_does_to_their_length() {
    let has_node = std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        return;
    }
    let script = format!(
        "{}\n{}\n{}\nconsole.log(JSON.stringify([marked('한국 Gate desk', 'gate'), marked('Café gate', 'cafe'), marked('İİ Gate', 'gate'), marked('a 😀 Gate', 'gate')]));\n",
        page_snippet("const esc = (s)", "}[c]));"),
        page_snippet("const fold = (s)", ".toLowerCase();"),
        page_snippet("function marked(text, q){", "return out + (open ? '</mark>' : '');\n}"),
    );
    let out = std::process::Command::new("node").arg("-e").arg(&script).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let got: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(got, vec!["한국 <mark class=\"hit\">Gate</mark> desk", "<mark class=\"hit\">Café</mark> gate", "İİ <mark class=\"hit\">Gate</mark>", "a 😀 <mark class=\"hit\">Gate</mark>"]);
}

/// A long text that changed in two places, run in node when there is one: what is shown is the part from the
/// first difference on, and when that doesn't reach the last one, both whole texts are open under it. And the
/// box at the top of a review keeps to a dozen lines.
#[test]
fn a_long_rule_changed_in_two_places_is_shown_whole() {
    let has_node = std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        return;
    }
    let script = format!(
        "{}\n{}\nconst fmtN = (n) => String(n);\n{}\nconst mid = ' && status != \"left\"'.repeat(16), rule = (a, b) => 'hours' + a + '<= 12' + mid + ' && break_minutes >= ' + b;\nconst two = diffLine({{ what: 'the rule', before: rule('  ', 20), after: rule(' ', 0) }}), one = diffLine({{ what: 'the rule', before: rule(' ', 20), after: rule(' ', 0) }});\nconst box = (n) => throughHtml({{ lets_through: Array.from({{ length: n }}, (_, i) => 'line ' + i + '.') }});\nconsole.log(JSON.stringify([two, one, box(0), box(12), box(800)]));\n",
        page_snippet("const esc = (s)", "}[c]));"),
        page_snippet("const LONG = 280;", "</details></div>`;\n}"),
        page_snippet("const throughHtml = (r) =>", "</span></div>`;\n};"),
    );
    let out = std::process::Command::new("node").arg("-e").arg(&script).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let got: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
    let (two, one) = (&got[0], &got[1]);
    assert!(two.contains("<details open>") && two.matches("break_minutes &gt;= 20").count() == 1 && two.contains("break_minutes &gt;= 0"), "{}", two);
    let part = one.split("<details").next().unwrap();
    assert!(one.contains("<details >") && part.contains("break_minutes &gt;= 20") && part.contains("break_minutes &gt;= 0"), "one difference is all in the part: {}", one);
    assert!(got[2].is_empty() && !got[3].contains("<details>") && got[3].contains("line 11."), "{}", got[3]);
    let (first, rest) = got[4].split_once("<details>").unwrap();
    assert!(first.contains("line 11.") && !first.contains("line 12.") && rest.contains("Show all 800") && rest.contains("line 799."), "{}", first);
}

/// Try it: a check the server could not run (an input left out, a value that is not what the input
/// takes) answers `isError`; the page shows "Can't tell" with the server's sentence and no sign-off
/// clause, never "Blocked" (it used to dress the refusal up as a failed verdict and drop the sentence).
#[test]
fn try_it_shows_a_check_that_could_not_run_in_the_servers_words_never_as_blocked() {
    assert!(!PAGE.contains("rep = { verdict: 'fail'"), "a refusal must not become a failed verdict");
    let run = page_snippet("async function runTry(name){", "ui.tryResult = { action: name, rep }; render();");
    assert!(run.contains("if (r.isError) rep.error = true;"), "{}", run);
    let has_node = std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        return;
    }
    // verdictHtml as the page has it, with the page's helpers it calls stubbed plainly
    let script = format!(
        "{}\nconst ticks = (s) => esc(s);\nconst plural = (n, w) => n + ' ' + w + (n === 1 ? '' : 's');\nconst icon = () => '';\nconst tag = (s) => s;\nconst sevLabel = {{}};\nconst sevTone = () => '';\n{}\nconsole.log(JSON.stringify([\n  verdictHtml({{ verdict: 'unknown', summary: 'missing input `outcome` (one of kept, won, lost)', results: [], suggestions: [], notes: [], error: true }}),\n  verdictHtml({{ verdict: 'fail', results: [{{ id: 'R-1', name: 'r', severity: 'block', passed: false, message: 'violated' }}], requires_approval_from: 'Finance' }}),\n  verdictHtml({{ verdict: 'pass', summary: 'file_note may proceed: all 0 rules hold.', results: [], suggestions: [], notes: [] }}),\n  verdictHtml({{ verdict: 'unknown', summary: 'No row with key N-9', results: [], suggestions: [], notes: [] }}),\n]));\n",
        page_snippet("const esc = (s)", "}[c]));"),
        page_snippet("function verdictHtml(R){", "  return h;\n}"),
    );
    let out = std::process::Command::new("node").arg("-e").arg(&script).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let got: Vec<String> = serde_json::from_slice(&out.stdout).unwrap();
    assert!(got[0].contains("Can&#39;t tell") || got[0].contains("Can't tell"), "{}", got[0]);
    assert!(got[0].contains("missing input `outcome` (one of kept, won, lost)") && !got[0].contains("Blocked") && !got[0].contains("ign-off"), "{}", got[0]);
    assert!(got[1].contains("Blocked") && got[1].contains("Sign-off: Finance"), "a real block still reads as one: {}", got[1]);
    // an action with no rules that passes reads "Allowed · no rule applies", as 0.3.2 did; an
    // unknown with no rules still reads "Can't tell" with its reason
    assert!(got[2].contains(">Allowed<") && got[2].contains("no rule applies") && got[2].contains("nobody is named to sign off") && !got[2].contains("t tell"), "{}", got[2]);
    assert!((got[3].contains("Can&#39;t tell") || got[3].contains("Can't tell")) && got[3].contains("No row with key N-9"), "{}", got[3]);
}

/// A hash change before the summary has loaded draws nothing (boot() renders the route once it
/// has): `renderNav` read `O.types` from a null summary and threw.
#[test]
fn a_hash_change_before_the_summary_loads_draws_nothing() {
    let on_hash = page_snippet("function onHash(", "window.addEventListener('hashchange', onHash);");
    let guard = on_hash.find("if (!O) return;").unwrap_or_else(|| panic!("{}", on_hash));
    let first_draw = on_hash.find("renderNav()").unwrap_or_else(|| panic!("{}", on_hash));
    assert!(guard < first_draw, "{}", on_hash);
}
