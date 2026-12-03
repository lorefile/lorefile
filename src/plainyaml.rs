//! Plain YAML (format 5 spec, D7): tags, anchors, aliases, merge keys and a second document in a
//! file's text (E043), and how each plain value is read. Filled by build step 5g.
//!
//! Format 5 files are plain YAML: one document per file, no tag (`!x`, `!!str`), no anchor or
//! alias (`&a`, `*a`), no merge key (`<<:`). Each is found here in the text, before parsing, so a
//! file is refused with its line whatever a parser would make of it. The finder reads only as much
//! YAML as it needs to know where a value starts: never inside a quoted string, a comment or a
//! block scalar (`|`, `>`), and never a `&`, `*` or `!` in the middle of a value (`a & b`, `5 * 3`,
//! `Hi!`). A `---` at the top of a file is fine.
//!
//! How each plain value is read (`yes`, `0x1F`, `12:30`, …) is the table in
//! `tests/fixtures/plain-yaml/scalars.yaml`: what today's parser does, which a new parser must
//! give too. The test that holds the parser to it is at the bottom of this file.

/// The code for YAML that format 5 doesn't read.
pub const CODE: &str = "E043";

/// What format 5 doesn't read, as found in a file's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Construct {
    /// A tag, as written: `!x`, `!!str`, `!<tag:yaml.org,2002:str>`, or a lone `!`.
    Tag(String),
    /// An anchor, as written: `&base`.
    Anchor(String),
    /// An alias, as written: `*base`.
    Alias(String),
    /// A merge key: `<<:`.
    MergeKey,
    /// A second document, by the marker it is said at: a `---` after content or after `...`, or
    /// `...` (the end of the document) followed by content with no `---`.
    SecondDocument(&'static str),
}

/// One E043: the file, the line (from 1) and what is on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotPlain {
    pub file: String,
    pub line: usize,
    pub construct: Construct,
}

impl NotPlain {
    /// The sentence: "types/order.yaml line 12 uses an anchor (`&base`). Format 5 files are plain
    /// YAML: write the value out."
    pub fn sentence(&self) -> String {
        let at = format!("{} line {}", self.file, self.line);
        match &self.construct {
            Construct::Anchor(a) => format!("{} uses an anchor (`{}`). Format 5 files are plain YAML: write the value out.", at, a),
            Construct::Alias(a) => format!("{} uses an alias (`{}`). Format 5 files are plain YAML: write the value out.", at, a),
            Construct::Tag(t) => format!("{} uses a tag (`{}`). Format 5 files are plain YAML: take the tag off, and quote the value if it should stay text.", at, t),
            Construct::MergeKey => format!("{} uses a merge key (`<<`). Format 5 files are plain YAML: write the merged keys out.", at),
            Construct::SecondDocument("---") => format!("{} starts a second document (`---`). Format 5 files are plain YAML, one document each: move it to a file of its own.", at),
            Construct::SecondDocument(m) => format!("{} ends the document (`{}`) and more follows. Format 5 files are plain YAML, one document each: move the rest to a file of its own.", at, m),
        }
    }
}

/// E043 over one file: every tag, anchor, alias and merge key in `text`, and a second document,
/// each with its line, in the order they come.
pub fn e043(rel: &str, text: &str) -> Vec<NotPlain> {
    find(text)
        .into_iter()
        .map(|(line, construct)| NotPlain { file: rel.to_string(), line, construct })
        .collect()
}

/// E043 as the loader keeps a coded problem (`Raw::coded`): `(code, file, sentence)`.
pub fn coded(rel: &str, text: &str) -> Vec<(&'static str, String, String)> {
    e043(rel, text).iter().map(|p| (CODE, p.file.clone(), p.sentence())).collect()
}

/// What `text` holds that format 5 doesn't read: (line from 1, what).
pub fn find(text: &str) -> Vec<(usize, Construct)> {
    scan(text).out
}

/// The whole text scanned, line by line.
fn scan(text: &str) -> Scan {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut scan = Scan::default();
    // a line ends at `\n`, `\r\n` or a lone `\r`, as YAML counts them
    let lines = text.split('\n').flat_map(|l| l.strip_suffix('\r').unwrap_or(l).split('\r'));
    for (i, line) in lines.enumerate() {
        scan.line(i + 1, line.as_bytes());
    }
    scan
}

/// How deep a file's lists and maps written in brackets (`[ ]`, `{ }`) may sit inside each other
/// (0.4.0 review, S7). The parser spends time that grows with the square of the depth before it
/// gives up, so a few kilobytes of `[` held a server for half a minute. No Lorefile file comes near
/// it: the deepest shipped one is a few levels.
pub const MAX_NESTING: usize = 64;

/// The deepest `[ ]` and `{ }` nest in `text`, read as the finder reads it (never inside a quoted
/// string, a comment or a block scalar). One pass, so it costs no more than reading the text.
pub fn nesting(text: &str) -> usize {
    scan(text).deepest
}

/// The one sentence a file is refused in, before any parser reads it, when its brackets nest past
/// `MAX_NESTING`: `None` when they don't. Every place Lorefile parses YAML text it was handed (a
/// file, a proposal, a draft, an import) asks this first.
pub fn too_deep(rel: &str, text: &str) -> Option<String> {
    let deep = nesting(text);
    (deep > MAX_NESTING).then(|| {
        let at = if rel.is_empty() { "This YAML".to_string() } else { rel.to_string() };
        format!("{} nests lists or maps in brackets ([ ], {{ }}) more than {} deep, so Lorefile did not read it: write it flatter.", at, MAX_NESTING)
    })
}

/// Where the scan is in a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum At {
    /// Where a value (or a key) may start: a tag, anchor or alias here is one.
    #[default]
    Value,
    /// Inside a plain value: nothing in it is a tag, an anchor or an alias.
    Plain,
    /// After a whole value (a quoted string, an alias, a flow list or map): a `:` or `,` may follow.
    After,
}

/// Where the scan is in the file's documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Doc {
    /// Nothing yet but blank lines, comments and directives.
    #[default]
    Fresh,
    /// A `---` or some content has been read.
    Open,
    /// The document ended with `...` on this line; more after it is a second document.
    Ended(usize),
}

/// The scan's state, carried from line to line.
#[derive(Debug, Default)]
struct Scan {
    out: Vec<(usize, Construct)>,
    at: At,
    doc: Doc,
    /// How deep inside `[ ]` and `{ }` the scan is: 0 is block context.
    flow: usize,
    /// The deepest `flow` has been (`nesting`).
    deepest: usize,
    /// A quoted string that goes on to the next line: its quote mark.
    quote: Option<u8>,
    /// A block scalar's parent's indent: blank lines and lines indented more are its text.
    block: Option<i64>,
    /// A plain value ended the last line (block context): lines indented more than this go on with it.
    plain_open: Option<i64>,
    /// The last line ended waiting for a value (`key:`, `-`): lines indented more than this hold it.
    pending: Option<i64>,
    /// The column of the collection that owns this line's value: a block scalar's lines, or a plain
    /// value's next lines, are indented more than this. -1 at the top of a document.
    owner: i64,
    /// A `:` has been passed on this line, so `owner` is the key's column and stays.
    locked: bool,
    /// Where the node at this place started (its first tag, anchor or character): the key's column
    /// if a `:` follows.
    cand: Option<i64>,
}

fn space(b: Option<u8>) -> bool {
    matches!(b, None | Some(b' ' | b'\t'))
}

fn flow_indicator(b: u8) -> bool {
    matches!(b, b',' | b'[' | b']' | b'{' | b'}')
}

/// `---` or `...` at the start of a line, followed by a space or nothing.
fn doc_marker(t: &[u8]) -> Option<&'static str> {
    let m = match t.get(..3)? {
        b"---" => "---",
        b"..." => "...",
        _ => return None,
    };
    space(t.get(3).copied()).then_some(m)
}

impl Scan {
    fn line(&mut self, n: usize, t: &[u8]) {
        // a quoted string from the line above goes on: nothing here starts until it closes
        if self.quote.is_some() {
            if let Some(j) = self.close_quote(t, 0) {
                self.rest(n, t, j);
            }
            return;
        }
        let start = t.iter().position(|b| !matches!(b, b' ' | b'\t')).unwrap_or(t.len());
        let blank = start == t.len();
        let marker = doc_marker(t);
        // a block scalar's text: blank lines and lines indented more than its parent
        if let Some(parent) = self.block {
            if marker.is_none() && (blank || start as i64 > parent) {
                return;
            }
            self.block = None;
        }
        if let Some(m) = marker {
            self.marker(n, m, t);
            return;
        }
        if blank {
            return;
        }
        if t[start] == b'#' {
            // a comment line ends a plain value that runs over lines
            self.plain_open = None;
            return;
        }
        // a directive (`%YAML 1.2`) comes before a document's `---`
        if self.flow == 0 && start == 0 && t[0] == b'%' && self.doc != Doc::Open {
            return;
        }
        if let Doc::Ended(l) = self.doc {
            self.out.push((l, Construct::SecondDocument("...")));
        }
        self.doc = Doc::Open;
        if self.flow == 0 {
            let column = start as i64;
            let goes_on = self.plain_open.filter(|&o| column > o);
            let parent = self.pending.filter(|&p| column > p);
            self.plain_open = None;
            self.pending = None;
            self.owner = goes_on.or(parent).unwrap_or(-1);
            self.locked = false;
            self.cand = None;
            self.at = if goes_on.is_some() { At::Plain } else { At::Value };
        }
        self.rest(n, t, start);
    }

    /// A `---` or `...` line.
    fn marker(&mut self, n: usize, m: &'static str, t: &[u8]) {
        self.flow = 0;
        self.block = None;
        self.plain_open = None;
        self.pending = None;
        self.at = At::Value;
        if m == "---" {
            // after `...` too, the second document starts here
            if self.doc != Doc::Fresh {
                self.out.push((n, Construct::SecondDocument("---")));
            }
            self.doc = Doc::Open;
            // the rest of the line is the document's first value: `--- |`, `--- {a: 1}`
            self.owner = -1;
            self.locked = true;
            self.cand = None;
            self.rest(n, t, 3);
        } else if self.doc == Doc::Open {
            // only a comment may follow `...` on its line
            self.doc = Doc::Ended(n);
        }
    }

    /// Scan a line from byte `i` on, then note what the line ended in.
    fn rest(&mut self, n: usize, t: &[u8], mut i: usize) {
        while i < t.len() {
            i = match self.at {
                At::Value => self.value(n, t, i),
                At::Plain => self.plain(t, i),
                At::After => self.after(t, i),
            };
        }
        if self.flow == 0 && self.quote.is_none() {
            match self.at {
                At::Plain => self.plain_open = Some(self.owner),
                At::Value if self.block.is_none() => self.pending = Some(self.owner),
                _ => {}
            }
        }
    }

    /// At a place where a value may start.
    fn value(&mut self, n: usize, t: &[u8], i: usize) -> usize {
        let c = t[i];
        let next = t.get(i + 1).copied();
        let in_flow = self.flow > 0;
        match c {
            b' ' | b'\t' => i + 1,
            b'#' => t.len(),
            b'&' | b'*' => {
                let end = self.token_end(t, i + 1);
                if end == i + 1 {
                    // `&` or `*` with no name is no anchor or alias; the parser says what it is
                    self.at = At::Plain;
                    return i + 1;
                }
                self.node_at(i);
                let name = String::from_utf8_lossy(&t[i..end]).into_owned();
                if c == b'&' {
                    // an anchor comes before its value, so a value may still start here
                    self.out.push((n, Construct::Anchor(name)));
                } else {
                    self.out.push((n, Construct::Alias(name)));
                    self.at = At::After;
                }
                end
            }
            b'!' => {
                let end = if next == Some(b'<') {
                    t[i..].iter().position(|&b| b == b'>').map_or(t.len(), |p| i + p + 1)
                } else {
                    self.token_end(t, i + 1)
                };
                self.node_at(i);
                self.out.push((n, Construct::Tag(String::from_utf8_lossy(&t[i..end]).into_owned())));
                end
            }
            b'\'' | b'"' => {
                self.node_at(i);
                self.quote = Some(c);
                self.at = At::After;
                self.close_quote(t, i + 1).unwrap_or(t.len())
            }
            b'|' | b'>' if !in_flow => {
                // a block scalar: its text is on the lines below, and nothing in it counts
                self.block = Some(self.owner);
                self.at = At::After;
                t.len()
            }
            b'-' if !in_flow && space(next) => {
                self.entry_at(i);
                i + 1
            }
            b'?' if space(next) => {
                self.entry_at(i);
                i + 1
            }
            b':' if space(next) || (in_flow && next.is_some_and(flow_indicator)) => {
                self.colon();
                i + 1
            }
            b'[' | b'{' => {
                self.node_at(i);
                self.flow += 1;
                self.deepest = self.deepest.max(self.flow);
                i + 1
            }
            b']' | b'}' if in_flow => {
                self.flow -= 1;
                self.at = At::After;
                i + 1
            }
            b',' if in_flow => i + 1,
            b'<' if self.merge_key(t, i) => {
                self.node_at(i);
                self.out.push((n, Construct::MergeKey));
                self.at = At::Plain;
                i + 2
            }
            _ => {
                self.node_at(i);
                self.at = At::Plain;
                i + 1
            }
        }
    }

    /// Inside a plain value: only its end matters.
    fn plain(&mut self, t: &[u8], i: usize) -> usize {
        let c = t[i];
        let next = t.get(i + 1).copied();
        let in_flow = self.flow > 0;
        match c {
            // ` #` ends the value and the line
            b'#' if i > 0 && matches!(t[i - 1], b' ' | b'\t') => {
                self.at = At::After;
                t.len()
            }
            // `key: value`: the plain text was a key
            b':' if space(next) || (in_flow && next.is_some_and(flow_indicator)) => {
                self.colon();
                i + 1
            }
            b',' if in_flow => {
                self.at = At::Value;
                i + 1
            }
            b']' | b'}' if in_flow => {
                self.flow -= 1;
                self.at = At::After;
                i + 1
            }
            _ => i + 1,
        }
    }

    /// After a whole value.
    fn after(&mut self, t: &[u8], i: usize) -> usize {
        let in_flow = self.flow > 0;
        match t[i] {
            b' ' | b'\t' => i + 1,
            b'#' => t.len(),
            // `"key": value`; in a flow map `"key":value` too
            b':' if in_flow || space(t.get(i + 1).copied()) => {
                self.colon();
                i + 1
            }
            b',' if in_flow => {
                self.at = At::Value;
                i + 1
            }
            b']' | b'}' if in_flow => {
                self.flow -= 1;
                i + 1
            }
            // not YAML: the parser says so, and nothing in it is read as a tag or an anchor
            _ => {
                self.at = At::Plain;
                i + 1
            }
        }
    }

    /// The end of an anchor's, alias's or tag's name: the next space, or a flow indicator.
    fn token_end(&self, t: &[u8], from: usize) -> usize {
        t[from..]
            .iter()
            .position(|&b| b == b' ' || b == b'\t' || flow_indicator(b))
            .map_or(t.len(), |p| from + p)
    }

    /// `<<` written as a key: `<<:` or `<< :`, followed by a space or the end of the line.
    fn merge_key(&self, t: &[u8], i: usize) -> bool {
        if t.get(i..i + 2) != Some(b"<<".as_slice()) {
            return false;
        }
        let mut j = i + 2;
        while matches!(t.get(j), Some(b' ' | b'\t')) {
            j += 1;
        }
        let next = t.get(j + 1).copied();
        t.get(j) == Some(&b':') && (space(next) || (self.flow > 0 && next.is_some_and(flow_indicator)))
    }

    /// The close of the quoted string open at `quote`, searched from `i`: the byte after it, or
    /// `None` if it goes on to the next line.
    fn close_quote(&mut self, t: &[u8], mut i: usize) -> Option<usize> {
        let q = self.quote?;
        while i < t.len() {
            let c = t[i];
            if q == b'"' && c == b'\\' {
                i += 2;
                continue;
            }
            if c == q {
                if q == b'\'' && t.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                self.quote = None;
                self.at = At::After;
                return Some(i + 1);
            }
            i += 1;
        }
        None
    }

    /// A node (tag, anchor, quoted or plain text, flow list or map) starts at `i`: if a `:` follows
    /// on this line, its first one is the key's column.
    fn node_at(&mut self, i: usize) {
        if self.flow == 0 && !self.locked && self.cand.is_none() {
            self.cand = Some(i as i64);
        }
    }

    /// A list entry (`- `) or an explicit key (`? `) at `i`: what follows belongs to it.
    fn entry_at(&mut self, i: usize) {
        if self.flow == 0 && !self.locked {
            self.owner = i as i64;
            self.cand = None;
        }
    }

    /// A `:` that ends a key: what follows is its value.
    fn colon(&mut self) {
        if self.flow == 0 && !self.locked {
            if let Some(c) = self.cand {
                self.owner = c;
            }
            self.locked = true;
        }
        self.at = At::Value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(usize, Construct)> {
        find(text)
    }

    fn tag(s: &str) -> Construct {
        Construct::Tag(s.into())
    }
    fn anchor(s: &str) -> Construct {
        Construct::Anchor(s.into())
    }
    fn alias(s: &str) -> Construct {
        Construct::Alias(s.into())
    }

    #[test]
    fn each_construct_is_found_with_its_line() {
        let text = "\
entity: order
base: &base
  currency: USD
copy:
  <<: *base
  total: !!float 3
  note: !x hi
---
entity: refund
";
        assert_eq!(
            found(text),
            vec![
                (2, anchor("&base")),
                (5, Construct::MergeKey),
                (5, alias("*base")),
                (6, tag("!!float")),
                (7, tag("!x")),
                (8, Construct::SecondDocument("---")),
            ]
        );
    }

    #[test]
    fn the_sentence_is_the_specs() {
        let text = "entity: order\n".repeat(11) + "fields: &base\n";
        let e = e043("types/order.yaml", &text);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].line, 12);
        assert_eq!(e[0].sentence(), "types/order.yaml line 12 uses an anchor (`&base`). Format 5 files are plain YAML: write the value out.");
        assert_eq!(coded("types/order.yaml", &text), vec![("E043", "types/order.yaml".to_string(), e[0].sentence())]);
        let words = |t: &str| e043("a.yaml", t).iter().map(NotPlain::sentence).collect::<Vec<_>>();
        assert_eq!(words("a: *x\n"), ["a.yaml line 1 uses an alias (`*x`). Format 5 files are plain YAML: write the value out."]);
        assert_eq!(words("a: !!str 5\n"), ["a.yaml line 1 uses a tag (`!!str`). Format 5 files are plain YAML: take the tag off, and quote the value if it should stay text."]);
        assert_eq!(words("<<: {a: 1}\n"), ["a.yaml line 1 uses a merge key (`<<`). Format 5 files are plain YAML: write the merged keys out."]);
        assert_eq!(words("a: 1\n---\nb: 2\n"), ["a.yaml line 2 starts a second document (`---`). Format 5 files are plain YAML, one document each: move it to a file of its own."]);
        assert_eq!(words("a: 1\n...\nb: 2\n"), ["a.yaml line 2 ends the document (`...`) and more follows. Format 5 files are plain YAML, one document each: move the rest to a file of its own."]);
    }

    #[test]
    fn lines_are_counted_as_yaml_counts_them() {
        // `\n`, `\r\n` and a lone `\r` each end a line; a byte-order mark is not text
        assert_eq!(found("a: 1\r\nb: &x 2\rc: *x\n"), vec![(2, anchor("&x")), (3, alias("*x"))]);
        assert_eq!(found("\u{feff}a: 1\nb: !t 2"), vec![(2, tag("!t"))]);
        assert_eq!(found("a: |\r\n  &no\r\nb: &x 1\r\n"), vec![(3, anchor("&x"))]);
    }

    #[test]
    fn every_kind_of_tag_is_found() {
        assert_eq!(found("a: !!str 5"), vec![(1, tag("!!str"))]);
        assert_eq!(found("a: !local x"), vec![(1, tag("!local"))]);
        assert_eq!(found("a: !<tag:yaml.org,2002:str> 5"), vec![(1, tag("!<tag:yaml.org,2002:str>"))]);
        // the non-specific tag: `! 5` is the text "5"
        assert_eq!(found("a: ! 5"), vec![(1, tag("!"))]);
        assert_eq!(found("!!map\na: 1"), vec![(1, tag("!!map"))]);
        assert_eq!(found("!k key: v"), vec![(1, tag("!k"))]);
        assert_eq!(found("- !!int 5\n- [!!str 1, {k: !t v}]"), vec![(1, tag("!!int")), (2, tag("!!str")), (2, tag("!t"))]);
        assert_eq!(found("--- !!map\na: 1"), vec![(1, tag("!!map"))]);
        assert_eq!(found("a:\n  !!seq\n  - 1"), vec![(2, tag("!!seq"))]);
        // a tag and an anchor on one value: both
        assert_eq!(found("a: !!str &x 5"), vec![(1, tag("!!str")), (1, anchor("&x"))]);
        assert_eq!(found("a: &x !!str 5"), vec![(1, anchor("&x")), (1, tag("!!str"))]);
    }

    #[test]
    fn anchors_and_aliases_are_found_wherever_a_value_starts() {
        assert_eq!(found("- &a 1\n- *a"), vec![(1, anchor("&a")), (2, alias("*a"))]);
        assert_eq!(found("&k key: v"), vec![(1, anchor("&k"))]);
        assert_eq!(found("*k : v"), vec![(1, alias("*k"))]);
        assert_eq!(found("a: [&x 1, *x]\nb: {c: &y 2, d: *y}"), vec![(1, anchor("&x")), (1, alias("*x")), (2, anchor("&y")), (2, alias("*y"))]);
        assert_eq!(found("a:\n  &x\n  b: 1\nc:\n  *x"), vec![(2, anchor("&x")), (5, alias("*x"))]);
        assert_eq!(found("a: [1,\n  &x 2,\n  *x]"), vec![(2, anchor("&x")), (3, alias("*x"))]);
        assert_eq!(found("- - &deep 1"), vec![(1, anchor("&deep"))]);
        assert_eq!(found("? &k a\n: *k"), vec![(1, anchor("&k")), (2, alias("*k"))]);
        // a value after a quoted key
        assert_eq!(found("\"a b\": &x 1\n'c': *x"), vec![(1, anchor("&x")), (2, alias("*x"))]);
        // a name runs to the next space or flow mark
        assert_eq!(found("a: [*first,*second]"), vec![(1, alias("*first")), (1, alias("*second"))]);
    }

    #[test]
    fn merge_keys_are_found() {
        assert_eq!(found("a:\n  <<: *b\n  c: 1"), vec![(2, Construct::MergeKey), (2, alias("*b"))]);
        assert_eq!(found("- << : {x: 1}"), vec![(1, Construct::MergeKey)]);
        assert_eq!(found("a: {<<: [*b, *c], d: 1}"), vec![(1, Construct::MergeKey), (1, alias("*b")), (1, alias("*c"))]);
        assert_eq!(found("<<:\n  x: 1"), vec![(1, Construct::MergeKey)]);
    }

    #[test]
    fn a_second_document_is_found() {
        assert_eq!(found("a: 1\n---\nb: 2"), vec![(2, Construct::SecondDocument("---"))]);
        // a `---` alone at the end starts an empty second document
        assert_eq!(found("a: 1\n---\n"), vec![(2, Construct::SecondDocument("---"))]);
        assert_eq!(found("---\na: 1\n--- # two\nb: 2\n---\nc: 3"), vec![(3, Construct::SecondDocument("---")), (5, Construct::SecondDocument("---"))]);
        // two `---` with nothing between: the first document is empty, the second is a second
        assert_eq!(found("---\n---\na: 1"), vec![(2, Construct::SecondDocument("---"))]);
        // `...` ends the document: a `---` after it starts a second one, and so does bare content
        // (said at the `...`, the parser's refusal not naming it)
        assert_eq!(found("a: 1\n...\nb: 2"), vec![(2, Construct::SecondDocument("..."))]);
        assert_eq!(found("a: 1\n...\n# next\nb: 2\nc: 3"), vec![(2, Construct::SecondDocument("..."))]);
        assert_eq!(found("a: 1\n...\n# next\n---\nb: 2"), vec![(4, Construct::SecondDocument("---"))]);
        assert_eq!(found("a: 1\n...\n%YAML 1.2\n---\nb: 2"), vec![(4, Construct::SecondDocument("---"))]);
        assert_eq!(found("a: 1\n...\n---\n"), vec![(3, Construct::SecondDocument("---"))]);
        // a block scalar ends at a marker, which then counts
        assert_eq!(found("a: |\n  text\n---\nb: 2"), vec![(3, Construct::SecondDocument("---"))]);
        assert_eq!(found("--- |\n  text\n--- >\n  more"), vec![(3, Construct::SecondDocument("---"))]);
    }

    #[test]
    fn a_leading_document_start_is_fine() {
        assert!(found("---\na: 1\n").is_empty());
        assert!(found("# a comment\n\n---\na: 1\n").is_empty());
        assert!(found("%YAML 1.2\n---\na: 1\n").is_empty());
        assert!(found("--- # the one document\na: 1\n").is_empty());
        assert!(found("--- {a: 1}\n").is_empty());
        assert!(found("\u{feff}---\r\na: 1\r\n").is_empty());
        // `...` with nothing after it but comments ends the one document
        assert!(found("a: 1\n...\n").is_empty());
        assert!(found("---\na: 1\n...\n# done\n\n").is_empty());
        // `---` or `...` that isn't at the start of a line, or has more on it, is text
        assert!(found("a: ---\nb: '---'\nc:  ...\n----\n").is_empty());
        assert!(found("a: |\n  ---\n  ...\n").is_empty());
    }

    #[test]
    fn nothing_is_found_in_quotes() {
        let text = r#"
a: "&x *y !z <<: 1"
b: '&x'
c: 'it''s &x *y'
d: "a \" &x"
"<<": 1
'<<': 2
e: "line one
  &x *y !z
  <<: 3
---
  ...
  done"
f: 'one
  &x' # &y
g: ["&x", '*y', "!z"]
h: {"k": "&v", 'k2':'*w'}
i: "\\" # &no
j: "\\"
"#;
        assert!(found(text).is_empty(), "{:?}", found(text));
        // what follows a quoted string that ran over lines is read again
        assert_eq!(found("a: 'one\n two'\nb: &x 1"), vec![(3, anchor("&x"))]);
    }

    #[test]
    fn nothing_is_found_in_comments() {
        let text = "# &x *y !z\n#<<: *a\na: 1 # &x *y !z <<: 1\nb: [1, 2] # *y\n  # ---\nc: x #&y\n# ---\n";
        assert!(found(text).is_empty(), "{:?}", found(text));
    }

    #[test]
    fn nothing_is_found_in_block_scalars() {
        let text = "\
a: |
  &x *y !z
  <<: *a
  ---
  ...
  # not a comment
b: >-
  &x
    *y
c: |+2
  !z

  <<: 1
d: >
  text

  text after a blank line
steps:
  - |
    &x
  - name: x
    sql: |
      select *b from t
      where &c
    other: 1
";
        assert!(found(text).is_empty(), "{:?}", found(text));
        // a block scalar ends at the first line indented no more than its key
        assert_eq!(found("a: |\n  &x\nb: &y 1"), vec![(3, anchor("&y"))]);
        assert_eq!(found("- name: x\n  sql: |\n    *x\n  other: &y 1"), vec![(4, anchor("&y"))]);
        assert_eq!(found("steps:\n  - |\n    &x\n  - &y 1"), vec![(4, anchor("&y"))]);
        assert_eq!(found("a: &x |\n  &no\nb: *x"), vec![(1, anchor("&x")), (3, alias("*x"))]);
        assert_eq!(found("a:\n  |\n    &no\nb: *x"), vec![(4, alias("*x"))]);
        // a block scalar at the top of a document runs to the next marker
        assert_eq!(found("--- |\n&no\n*no\n---\na: *x"), vec![(4, Construct::SecondDocument("---")), (5, alias("*x"))]);
    }

    #[test]
    fn nothing_is_found_in_the_middle_of_a_value() {
        let text = "\
a: a & b
b: 5 * 3
c: Hi!
d: select * from orders
e: http://example.com/#&a
f: a#b *c
g: don't &x
h: x<<y
<<a: 1
i: a << b
j: [a & b, 5 * 3, Hi!]
k: {x: a & b}
l: -&x
m: 3*x
n: ok!!str
";
        assert!(found(text).is_empty(), "{:?}", found(text));
        // a plain value that runs over lines: its next lines are the middle of it
        for text in ["sql: select a,\n  *b from t\n  &c\n", "- one\n  *two\n- three\n", "- name: x\n    !not a tag\n  other: 1\n", "a:\n  one\n   &two\n"] {
            assert!(found(text).is_empty(), "{}: {:?}", text, found(text));
        }
        // and a line indented no more than its key is not
        assert_eq!(found("a: one\n  two\nb: *x"), vec![(3, alias("*x"))]);
        // a comment line ends a value that runs over lines
        assert_eq!(found("a: one\n# c\nb: &x 1"), vec![(3, anchor("&x"))]);
        // in a flow list a plain value runs over lines too
        assert!(found("a: [one\n  &two, three]").is_empty());
        // `&` or `*` alone, with no name, is no anchor (the parser refuses it)
        assert!(found("a: & b\nc: *\n").is_empty());
    }

    /// Each kind of text above means to serde_yaml what the finder says: a tag, an anchor, an
    /// alias or a merge key is a node's property or key, and text that holds none parses to plain
    /// strings and numbers.
    #[test]
    fn serde_yaml_reads_the_plain_texts_as_plain() {
        use serde_yaml::Value;
        fn plain(v: &Value) -> bool {
            match v {
                Value::String(_) | Value::Number(_) => true,
                Value::Sequence(s) => s.iter().all(plain),
                Value::Mapping(m) => m.iter().all(|(k, v)| plain(k) && plain(v)),
                _ => false,
            }
        }
        for text in [
            "a: a & b\nb: 5 * 3\nc: Hi!\nd: don't &x\nf: a#b *c\ng: x<<y\n<<a: 1\n",
            "sql: select a,\n  *b from t\n  &c\n",
            "- one\n  *two\n- three\n",
            "- name: x\n    !not a tag\n  other: 1\n",
            "a:\n  one\n   &two\n",
            "a: [one\n  &two, three]\n",
            "a: \"&x *y !z <<: 1\"\nb: 'it''s &x'\n\"<<\": 1\n",
            "a: |\n  &x *y !z\n  <<: *a\n  ---\n",
            "steps:\n  - |\n    &x\n  - name: x\n    sql: |\n      select *b from t\n    other: 1\n",
            "---\na: 1\n...\n# done\n",
        ] {
            assert!(found(text).is_empty(), "{}", text);
            let v: Value = serde_yaml::from_str(text).unwrap_or_else(|e| panic!("{}: {}", text, e));
            assert!(plain(&v), "{}: {:?}", text, v);
        }
        let v: Value = serde_yaml::from_str("sql: select a,\n  *b from t\n  &c\n").unwrap();
        assert_eq!(v["sql"], Value::from("select a, *b from t &c"));
        // today a second document is refused by the parser too, `...` or `---`
        for text in ["a: 1\n---\nb: 2\n", "a: 1\n---\n", "a: 1\n...\nb: 2\n"] {
            assert!(!found(text).is_empty(), "{}", text);
            assert!(serde_yaml::from_str::<Value>(text).is_err(), "{}", text);
        }
        // and the rest it reads without a word: an alias is its anchor's value, a tag is kept
        let v: Value = serde_yaml::from_str("a: &x 1\nb: *x\nc: !t 2\n").unwrap();
        assert_eq!(v["b"], Value::from(1));
        assert!(matches!(v["c"], Value::Tagged(_)));
    }

    /// The examples and packs built into the binary are plain YAML, and the finder says nothing
    /// about any of them: a few hundred real files of every shape Lorefile writes.
    #[test]
    fn the_examples_and_packs_are_plain_yaml() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut hits = Vec::new();
        let mut files = 0;
        for dir in ["examples", "packs"] {
            for e in walkdir::WalkDir::new(root.join(dir)).into_iter().filter_map(Result::ok) {
                let p = e.path();
                if !matches!(p.extension().and_then(|x| x.to_str()), Some("yaml" | "yml")) {
                    continue;
                }
                files += 1;
                let text = std::fs::read_to_string(p).unwrap();
                let rel = p.strip_prefix(root).unwrap_or(p).to_string_lossy();
                hits.extend(e043(&rel, &text).iter().map(NotPlain::sentence));
            }
        }
        assert!(files > 100, "only {} files", files);
        assert!(hits.is_empty(), "{}", hits.join("\n"));
    }

    // ---- nesting (0.4.0 review, S7) ----

    #[test]
    fn s7_nesting_counts_the_brackets_a_parser_would_open() {
        assert_eq!(nesting("a: 1\n"), 0);
        assert_eq!(nesting("a: [1, [2, {b: [3]}]]\n"), 4);
        assert_eq!(nesting("- { a: { b: 1 } }\n- [x]\n"), 2);
        // a flow collection over several lines goes on counting
        assert_eq!(nesting("a: [1,\n  [2,\n   [3]]]\n"), 3);
        // never in a quoted string, a comment, a block scalar, or the middle of a plain value
        assert_eq!(nesting("a: \"[[[[\"\nb: '{{{'\nc: x # [[[[\nd: see [1] and [[2\ne: |\n  [[[[[[\nf: [ok]\n"), 1);
        // the brackets of an unclosed list add up, as the parser's do
        assert_eq!(nesting(&format!("a: {}\n", "[".repeat(500))), 500);
    }

    #[test]
    fn s7_too_deep_refuses_past_64_in_one_sentence_and_fast() {
        let at = |n: usize| format!("k: {}1{}\n", "[".repeat(n), "]".repeat(n));
        assert_eq!(too_deep("types/x.yaml", &at(MAX_NESTING)), None);
        assert_eq!(
            too_deep("types/x.yaml", &at(MAX_NESTING + 1)).unwrap(),
            "types/x.yaml nests lists or maps in brackets ([ ], { }) more than 64 deep, so Lorefile did not read it: write it flatter."
        );
        assert!(too_deep("", &at(100)).unwrap().starts_with("This YAML nests"));
        // a megabyte of `[` is read once, in a straight line: no square
        let big = format!("k: {}\n", "[".repeat(1_000_000));
        let started = std::time::Instant::now();
        assert!(too_deep("x.yaml", &big).is_some());
        assert!(started.elapsed() < std::time::Duration::from_secs(3), "{:?}", started.elapsed());
    }

    /// Every file Lorefile ships nests far less deep than the limit.
    #[test]
    fn s7_the_examples_and_packs_nest_far_below_the_limit() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut deepest = (0, String::new());
        for dir in ["examples", "packs", "tests/fixtures"] {
            for e in walkdir::WalkDir::new(root.join(dir)).into_iter().filter_map(Result::ok) {
                let p = e.path();
                if !matches!(p.extension().and_then(|x| x.to_str()), Some("yaml" | "yml")) {
                    continue;
                }
                let n = nesting(&std::fs::read_to_string(p).unwrap_or_default());
                if n > deepest.0 {
                    deepest = (n, p.display().to_string());
                }
            }
        }
        assert!(deepest.0 <= MAX_NESTING / 4, "{:?}", deepest);
    }

    // ---- the scalar table (spec D7) ----

    /// One row of `tests/fixtures/plain-yaml/scalars.yaml`.
    #[derive(Debug, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Row {
        yaml: String,
        reads: String,
        #[serde(default)]
        value: Option<String>,
    }

    /// How the parser reads `value: <yaml>`, as the loader reads a file (into a `Value`): (kind,
    /// value). A float is written as Rust's `{:?}` prints an f64 (`1000.0`, `0.5`, `-0.0`, `inf`,
    /// `NaN`); null and a refused file have no value (a parser's own words for a refusal differ).
    fn reading(yaml: &str) -> (String, Option<String>) {
        use serde_yaml::Value;
        let Ok(doc) = serde_yaml::from_str::<Value>(&format!("value: {}\n", yaml)) else {
            return ("error".into(), None);
        };
        match &doc["value"] {
            Value::Null => ("null".into(), None),
            Value::Bool(b) => ("bool".into(), Some(b.to_string())),
            Value::String(s) => ("string".into(), Some(s.clone())),
            Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
                (Some(i), _, _) => ("int".into(), Some(i.to_string())),
                (None, Some(u), _) => ("int".into(), Some(u.to_string())),
                (None, None, Some(f)) => ("float".into(), Some(format!("{:?}", f))),
                _ => ("number".into(), Some(n.to_string())),
            },
            other => ("other".into(), Some(format!("{:?}", other))),
        }
    }

    #[test]
    fn the_scalar_table_is_what_the_parser_reads() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/plain-yaml/scalars.yaml");
        let text = std::fs::read_to_string(path).unwrap();
        // the table itself is plain YAML, every cell quoted, so any parser reads it the same
        assert!(find(&text).is_empty(), "{:?}", find(&text));
        let rows: Vec<Row> = serde_yaml::from_str(&text).unwrap();
        assert!(rows.len() >= 30, "{} rows", rows.len());
        let mut wrong = Vec::new();
        for r in &rows {
            let (reads, value) = reading(&r.yaml);
            if (reads.as_str(), value.as_deref()) != (r.reads.as_str(), r.value.as_deref()) {
                let value = value.map(|v| format!(", value: '{}'", v.replace('\'', "''"))).unwrap_or_default();
                wrong.push(format!("- {{ yaml: '{}', reads: '{}'{} }}   # the table says {} {:?}", r.yaml.replace('\'', "''"), reads, value, r.reads, r.value));
            }
        }
        assert!(wrong.is_empty(), "the parser reads these values differently from the table (spec D7):\n{}", wrong.join("\n"));
        // the plain values D7 names are all in it
        for v in ["yes", "no", "on", "off", "y", "n", "true", "True", "TRUE", "~", "null", "Null", "", "0x1F", "0o17", "017", "1e3", "1_000", ".5", "+1", "-0", ".inf", ".nan", "12:30", "12:30:45", "2026-12-01", "2026-12-01T10:00:00Z", "1.0", "001", "\"yes\""] {
            assert!(rows.iter().any(|r| r.yaml == v), "the table has no row for `{}`", v);
        }
    }
}
