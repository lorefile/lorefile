//! The page's business templates (experimental, specs/2026-12-18-starting-templates.md): the New space
//! form shows the four template cards, and picking two shows what they start with together; an empty
//! space's home shows "Start from a template"; a space made from templates shows its suggested packs,
//! and an agency's "Add a client space". The page's own functions, run in node on the templates this
//! copy of Lorefile carries (the list `GET /api/space_templates` answers with).

use lorefile::Template;

const PAGE: &str = include_str!("../src/ui/index.html");

fn page_snippet(starts: &str, ends: &str) -> String {
    let at = PAGE.find(starts).unwrap_or_else(|| panic!("the page has `{}`", starts));
    let end = PAGE[at..].find(ends).unwrap_or_else(|| panic!("`{}` ends with `{}`", starts, ends)) + at + ends.len();
    PAGE[at..end].to_string()
}

/// What node printed, as JSON; `None` when there is no node on this computer (CI has one).
fn node(body: &str) -> Option<serde_json::Value> {
    let has_node = std::process::Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false);
    if !has_node {
        assert!(std::env::var_os("CI").is_none(), "node is needed to run the page's template checks, and CI has it");
        return None;
    }
    let list = serde_json::to_string(&Template::list()).unwrap();
    let stubs = format!(
        r#"
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, c => ({{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}}[c]));
const jq = (s) => esc(JSON.stringify(String(s ?? '')));
const plural = (n, word, many) => `${{n}} ${{n === 1 ? word : (many || word + 's')}}`;
const ui = {{}};
const B = '';
const el = {{ innerHTML: '' }};
const $ = (id) => id === 'tpl-home' ? el : null;
let PL = null, O = null, SPACES = {{ single: false, editable: true }};
const route = {{ screen: 'new-space' }};
"#
    );
    let script = format!(
        "{}\n{}\nSPACE_TEMPLATES = {};\nPACK_PREFIXES = {{ stripe: 'Stripe' }};\n{}\n{}\n{}\n{}\n{}",
        stubs,
        page_snippet("let SPACE_TEMPLATES = null", "\n"),
        list,
        page_snippet("function templatesUnion(picks){", "\n}"),
        page_snippet("function templateCardsHtml(first){", "\n}"),
        page_snippet("function drawTemplatesHome(){", "\n}"),
        page_snippet("const packPrefix = (p) =>", "\n"),
        body
    );
    let out = std::process::Command::new("node").arg("-e").arg(&script).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    Some(serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{}: {}", e, String::from_utf8_lossy(&out.stdout))))
}

#[test]
fn the_new_space_form_shows_four_cards_and_two_picked_say_what_they_start_with() {
    let Some(got) = node(
        r#"
ui.ns = { name: '', from: 'blank', picks: [] };
const none = templateCardsHtml(false);
ui.ns.picks = ['saas', 'services'];
const two = templateCardsHtml(false);
console.log(JSON.stringify([none, two]));
"#,
    ) else {
        return;
    };
    let (none, two) = (got[0].as_str().unwrap(), got[1].as_str().unwrap());
    for title in ["D2C brand", "SaaS", "Services", "Agency"] {
        assert!(none.contains(&format!("<b>{}</b>", title)), "{} card: {}", title, none);
    }
    assert_eq!(none.matches("type=\"checkbox\"").count(), 4, "{}", none);
    assert!(!none.contains("You start with"), "nothing picked, no counts: {}", none);
    assert!(two.contains("You start with: 13 entities · 6 guardrails · 10 questions · no rows"), "{}", two);
    assert!(two.contains("Suggested packs: stripe · amplitude · crm (add them after, one click each)"), "{}", two);
    assert_eq!(two.matches("checked").count(), 2, "{}", two);
}

#[test]
fn an_empty_spaces_home_offers_the_templates_and_a_made_one_its_packs_and_client_spaces() {
    let Some(got) = node(
        r#"
PL = { space: { empty: true, editable: true } };
O = { manifest: { extra: {}, uses: [] }, space: { builtin: false } };
drawTemplatesHome();
const empty = el.innerHTML;
PL = { space: { empty: false, editable: true } };
O = { manifest: { extra: { started_from: ['agency@1'] }, uses: [{ pack: 'crm' }] }, space: { builtin: false } };
drawTemplatesHome();
const agency = el.innerHTML;
O = { manifest: { extra: { started_from: ['saas@1'] }, uses: [] }, space: { builtin: false } };
drawTemplatesHome();
const saas = el.innerHTML;
O = { manifest: { extra: {} }, space: { builtin: false } };
drawTemplatesHome();
console.log(JSON.stringify([empty, agency, saas, el.innerHTML]));
"#,
    ) else {
        return;
    };
    let (empty, agency, saas, plain) = (got[0].as_str().unwrap(), got[1].as_str().unwrap(), got[2].as_str().unwrap(), got[3].as_str().unwrap());
    assert!(empty.contains("This space is empty.") && empty.contains("Start from a template:") && empty.contains("suggest a structure for my business"), "{}", empty);
    assert_eq!(empty.matches("class=\"chip pick").count(), 4, "{}", empty);
    // an agency: the pack it uses is not offered again, the other is; and a client space of its own
    assert!(agency.contains("Add a client space") && agency.contains("Use google-sheets") && !agency.contains("Use crm"), "{}", agency);
    assert!(saas.contains("Use stripe") && saas.contains("prefix") && !saas.contains("Add a client space"), "{}", saas);
    assert!(plain.is_empty(), "a space with definitions and no template: nothing: {}", plain);
}

/// The tiny "Starter" card left the New space form (decision 11); `lorefile init` with no flag still writes it.
#[test]
fn the_starter_card_left_the_page_and_a_copy_of_an_example_stays_below() {
    let form = page_snippet("function newSpaceHtml(first){", "\n}");
    assert!(!form.contains("'starter'") && !form.contains("Starter"), "{}", form);
    assert!(form.contains("Or copy an example") && form.contains("templateCardsHtml(first)"), "{}", form);
    assert!(form.contains("Make space"), "{}", form);
}
