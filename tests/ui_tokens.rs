//! The web page keeps to its design system (specs/2026-11-28-design-system.md, Part 11): colours,
//! sizes, corners and shadows come from the token block at the top of the `<style>`, the layout
//! changes at three widths only, and inline `style="…"` attributes only ever go down.
//!
//! It reads `src/ui/index.html` as text; nothing runs.

use regex::Regex;

const PAGE: &str = include_str!("../src/ui/index.html");

/// Inline `style="` attributes allowed in the page. A ratchet: lower it as screens are converted,
/// never raise it. All that is left are values computed in JS (area colours).
const INLINE_STYLE_CEILING: usize = 8;

fn style_block() -> &'static str {
    let a = PAGE.find("<style>").expect("the page has a <style>") + "<style>".len();
    let b = PAGE.find("</style>").expect("the page has a </style>");
    &PAGE[a..b]
}

/// The `:root{…}` token block: byte range within the whole page.
fn root_block() -> (usize, usize) {
    let css_at = PAGE.find("<style>").unwrap();
    let a = css_at + PAGE[css_at..].find(":root{").expect("the <style> starts with a :root token block");
    let b = a + PAGE[a..].find("\n}").expect("the token block ends with a } on its own line") + 2;
    (a, b)
}

fn line_of(at: usize) -> usize {
    PAGE[..at].matches('\n').count() + 1
}

/// The CSS without comments, so a value named in a comment is not taken for a rule.
fn css_rules() -> String {
    Regex::new(r"(?s)/\*.*?\*/").unwrap().replace_all(style_block(), "").into_owned()
}

#[test]
fn hex_colours_live_only_in_the_token_block() {
    let (ra, rb) = root_block();
    let hex = Regex::new(r"#([0-9a-fA-F]{3,8})(?:[^0-9A-Za-z_-]|$)").unwrap();
    let mut found = Vec::new();
    for m in hex.captures_iter(PAGE) {
        let g = m.get(1).unwrap();
        if ![3, 4, 6, 8].contains(&g.as_str().len()) {
            continue;
        }
        let at = g.start() - 1;
        if at >= ra && at < rb {
            continue;
        }
        found.push(format!("line {}: #{}", line_of(at), g.as_str()));
    }
    assert!(found.is_empty(), "raw hex colours outside :root (use a var(--…) token):\n{}", found.join("\n"));
}

#[test]
fn sizes_corners_and_shadows_are_tokens() {
    let css = css_rules();
    let root_end = css.find("\n}").unwrap() + 2;
    let decl = Regex::new(r"(?:^|[;{\s])(font-size|border-radius|box-shadow|font)\s*:\s*([^;}]+)").unwrap();
    let var = Regex::new(r"var\(--[\w-]+\)").unwrap();
    let raw = Regex::new(r"\d*\.?\d+(px|em|rem|%|pt|vh|vw|lh)\b").unwrap();
    let mut found = Vec::new();
    for c in decl.captures_iter(&css[root_end..]) {
        let (prop, value) = (&c[1], c[2].trim());
        let left = var.replace_all(value, "");
        if raw.is_match(&left) {
            found.push(format!("{}: {}", prop, value));
        }
    }
    assert!(found.is_empty(), "raw sizes in the CSS (use --fs-*, --r-*, --shadow-* tokens):\n{}", found.join("\n"));
}

#[test]
fn media_queries_use_the_three_tier_widths() {
    let css = css_rules();
    let media = Regex::new(r"@media[^{]*").unwrap();
    let num = Regex::new(r"(\d+(?:\.\d+)?)px").unwrap();
    let mut found = Vec::new();
    for m in media.find_iter(&css) {
        for n in num.captures_iter(m.as_str()) {
            if !["720", "1024", "1280"].contains(&&n[1]) {
                found.push(m.as_str().trim().to_string());
            }
        }
    }
    assert!(found.is_empty(), "media queries may only use 720, 1024 and 1280 px:\n{}", found.join("\n"));
    // the JS knows the same three widths, in one place
    assert!(
        PAGE.contains("const TIERS = { tablet: 720, laptop: 1024, desktop: 1280 };"),
        "the JS's TIERS must match the CSS's breakpoints"
    );
    assert!(!PAGE.contains("innerWidth < 760") && !PAGE.contains("innerWidth < 1100"), "an old breakpoint is back in the JS");
}

#[test]
fn every_var_used_is_a_token() {
    let (ra, rb) = root_block();
    let def = Regex::new(r"(--[\w-]+)\s*:").unwrap();
    let defined: std::collections::HashSet<&str> = def.captures_iter(&PAGE[ra..rb]).map(|c| c.get(1).unwrap().as_str()).collect();
    let used = Regex::new(r"var\((--[\w-]+)").unwrap();
    let mut missing: Vec<String> = used
        .captures_iter(PAGE)
        .map(|c| c.get(1).unwrap().as_str())
        .filter(|n| !defined.contains(n))
        .map(|n| n.to_string())
        .collect();
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "var(--…) names that the token block doesn't define (retired or misspelt): {:?}", missing);
}

#[test]
fn inline_styles_only_go_down() {
    let n = PAGE.matches("style=\"").count();
    assert!(
        n <= INLINE_STYLE_CEILING,
        "{} inline style=\"…\" attributes, over the ceiling of {}: use a class (design system Part 11)",
        n,
        INLINE_STYLE_CEILING
    );
}

// ---- the server's own small pages: sign in, connect an app, a sign-in problem ----

const PAGES_CSS: &str = include_str!("../src/ui/pages.css");
const SERVE_RS: &str = include_str!("../src/serve.rs");
const OAUTH_RS: &str = include_str!("../src/oauth.rs");

/// `--name: value` pairs of a `:root{…}` block.
fn tokens_of(root: &str) -> Vec<(String, String)> {
    let without_comments = Regex::new(r"(?s)/\*.*?\*/").unwrap().replace_all(root, "").into_owned();
    Regex::new(r"(--[\w-]+)\s*:\s*([^;]+);")
        .unwrap()
        .captures_iter(&without_comments)
        .map(|c| (c[1].to_string(), c[2].trim().to_string()))
        .collect()
}

fn pages_root() -> &'static str {
    let a = PAGES_CSS.find(":root{").expect("pages.css starts with a :root token block");
    let b = a + PAGES_CSS[a..].find("\n}").expect("its token block ends with a } on its own line") + 2;
    &PAGES_CSS[a..b]
}

/// One `const NAME: &str = r##"…"##;` from a source file.
fn html_const<'a>(src: &'a str, name: &str) -> &'a str {
    let head = format!("const {}: &str = r##\"", name);
    let a = src.find(&head).unwrap_or_else(|| panic!("{} is defined", name)) + head.len();
    let b = a + src[a..].find("\"##;").expect("the raw string ends");
    &src[a..b]
}

#[test]
fn the_small_pages_use_the_pages_tokens_with_the_same_values() {
    let (ra, rb) = root_block();
    let page: std::collections::HashMap<String, String> = tokens_of(&PAGE[ra..rb]).into_iter().collect();
    let mine = tokens_of(pages_root());
    assert!(mine.len() >= 20, "pages.css carries the tokens it uses: {}", mine.len());
    let mut wrong = Vec::new();
    for (name, value) in &mine {
        match page.get(name) {
            Some(v) if v == value => {}
            Some(v) => wrong.push(format!("{}: {} here, {} in index.html", name, value, v)),
            None => wrong.push(format!("{}: not a token of index.html", name)),
        }
    }
    assert!(wrong.is_empty(), "pages.css tokens drifted from the page's:\n{}", wrong.join("\n"));
}

#[test]
fn the_small_pages_keep_colours_and_sizes_in_tokens() {
    let root_end = PAGES_CSS.find(pages_root()).unwrap() + pages_root().len();
    let rules = Regex::new(r"(?s)/\*.*?\*/").unwrap().replace_all(&PAGES_CSS[root_end..], "").into_owned();
    let hex = Regex::new(r"#[0-9a-fA-F]{3,8}\b").unwrap();
    assert!(!hex.is_match(&rules), "a raw hex colour in pages.css outside :root: {:?}", hex.find(&rules).map(|m| m.as_str()));
    let decl = Regex::new(r"(?:^|[;{\s])(font-size|border-radius|box-shadow|font)\s*:\s*([^;}]+)").unwrap();
    let var = Regex::new(r"var\(--[\w-]+\)").unwrap();
    let raw = Regex::new(r"\d*\.?\d+(px|em|rem|%|pt|vh|vw|lh)\b").unwrap();
    let found: Vec<String> = decl
        .captures_iter(&rules)
        .filter(|c| raw.is_match(&var.replace_all(c[2].trim(), "")))
        .map(|c| format!("{}: {}", &c[1], c[2].trim()))
        .collect();
    assert!(found.is_empty(), "raw sizes in pages.css (use --fs-*, --r-*, --shadow-* tokens):\n{}", found.join("\n"));
}

#[test]
fn the_small_pages_take_their_look_only_from_pages_css() {
    let pages = [
        ("LOGIN_HTML", html_const(SERVE_RS, "LOGIN_HTML")),
        ("APPROVE_HTML", html_const(OAUTH_RS, "APPROVE_HTML")),
        ("ERROR_HTML", html_const(OAUTH_RS, "ERROR_HTML")),
    ];
    let hex = Regex::new(r"#[0-9a-fA-F]{3,8}\b").unwrap();
    for (name, html) in pages {
        assert!(html.contains("<style>{{style}}</style>"), "{} takes the shared stylesheet and nothing else", name);
        assert!(!html.contains("style=\""), "{} has an inline style attribute", name);
        assert!(!hex.is_match(html), "{} has a raw colour", name);
        assert!(html.contains("{{logo}}"), "{} writes Lorefile's name with the shared wordmark", name);
    }
    // the markup the approval page fills in has no inline styles either
    let approve_fn = &OAUTH_RS[OAUTH_RS.find("let propose = if").expect("the approval page's choices")..];
    let approve_fn = &approve_fn[..approve_fn.find("let html = fill(").unwrap()];
    assert!(!approve_fn.contains("style=\\\""), "the approval page's choices carry an inline style");
    assert!(SERVE_RS.contains("include_str!(\"ui/pages.css\")"), "the server serves pages.css as the small pages' style");
}
