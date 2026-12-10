//! One name for one file. `constraints/rules.yaml` and `Constraints/Rules.yaml` are two files to Linux
//! and one to a Mac or Windows disk, where a save under the second would replace the first unseen. So
//! would two ways to write one accent (é as one character, or as e and a mark). A change that brings
//! such a name is refused everywhere, so a space means the same on every computer. A space that holds
//! two such files already still opens, and each is saved under its own name.

use crate::loader::Overrides;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Marks written after their letter: Latin, Greek and Cyrillic accents, Arabic's, an Indic dot, and the
/// two of Japanese.
fn mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{653}'..='\u{655}' | '\u{93c}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{3099}' | '\u{309a}' | '\u{fe20}'..='\u{fe2f}')
}

/// Korean letters written one by one, as the syllable they make.
fn syllables(s: &str) -> String {
    let (mut out, mut last): (Vec<char>, Option<u32>) = (Vec::new(), None);
    for c in s.chars() {
        let (n, top) = (c as u32, out.last().map(|c| *c as u32).filter(|_| last.is_some()));
        let joined = match (top, n) {
            (Some(l @ 0x1100..=0x1112), 0x1161..=0x1175) => Some(0xac00 + ((l - 0x1100) * 21 + (n - 0x1161)) * 28),
            (Some(s @ 0xac00..=0xd7a3), 0x11a8..=0x11c2) if (s - 0xac00) % 28 == 0 => Some(s + (n - 0x11a7)),
            _ => None,
        };
        match joined.and_then(char::from_u32) {
            Some(j) => *out.last_mut().unwrap_or(&mut ' ') = j,
            None => out.push(c),
        }
        last = Some(n);
    }
    out.into_iter().collect()
}

/// A name with its capitals gone, as the disks that ignore them compare it.
fn small(s: &str) -> String {
    syllables(s).chars().flat_map(char::to_uppercase).flat_map(char::to_lowercase).collect()
}

/// A name with every accented letter as one sign, however it is written.
fn shape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if mark(c) {
            if !out.ends_with('\u{1}') {
                out.pop();
                out.push('\u{1}');
            }
        } else {
            out.push(if c.is_ascii() { c } else { '\u{1}' });
        }
    }
    out
}

/// Two names some disk takes for one.
pub(crate) fn alike(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    let (a, b) = (small(a), small(b));
    // a letter and its mark on one side only: the same letters elsewhere, and an accent in the same place
    a == b || (a.chars().any(mark) != b.chars().any(mark) && shape(&a) == shape(&b))
}

/// Refuse a change whose files some disk would take for others: those in the folder (or the store), in
/// the draft it is laid over, or in the change itself. `files` are the space's own paths.
pub(crate) fn check<'a>(root: &Path, draft: &Overrides, files: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    let files: Vec<&str> = files.into_iter().collect();
    // each folder of the space: the names in it
    let mut known: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut add = |rel: &str| {
        let mut at = String::new();
        for part in rel.split('/') {
            known.entry(at.clone()).or_default().insert(part.to_string());
            at = if at.is_empty() { part.to_string() } else { format!("{}/{}", at, part) };
        }
    };
    let bound = crate::store::binding(root);
    if let Some(b) = &bound {
        crate::store::listed(b)?.iter().for_each(|f| add(f));
    }
    draft.keys().for_each(|f| add(f));
    let mut brought = BTreeMap::new();
    for rel in &files {
        let mut at = String::new();
        for part in rel.split('/') {
            let here = known.entry(at.clone()).or_default();
            // the folder's own names, read once for each folder the change touches
            if bound.is_none() && brought.insert(at.clone(), ()).is_none() {
                here.extend(std::fs::read_dir(root.join(&at)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()));
            }
            let path = if at.is_empty() { part.to_string() } else { format!("{}/{}", at, part) };
            if !here.contains(part) {
                let other = here.iter().find(|n| alike(n, part)).cloned();
                // a disk may take more names for one than is worked out here: then the name is there, and not listed
                if other.is_some() || (bound.is_none() && std::fs::symlink_metadata(root.join(&path)).is_ok()) {
                    let real = other.map(|n| if at.is_empty() { n } else { format!("{}/{}", at, n) });
                    return Err(match real {
                        Some(real) => format!("`{}` and `{}` differ only in capitals or in how an accent is written, and some computers take the two for one file. Use `{}`, or another name.", path, real, real),
                        None => format!("`{}` is another way to write the name of a file that is there, and this computer takes the two for one. Use that file's own name, or another.", path),
                    });
                }
                here.insert(part.to_string());
            }
            at = path;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_disk_takes_for_one_are_alike_and_others_are_not() {
        for (a, b) in [("Rules.yaml", "rules.yaml"), ("R\u{c9}SUM\u{c9}.yaml", "r\u{e9}sum\u{e9}.yaml"), ("r\u{e9}sum\u{e9}.yaml", "re\u{301}sume\u{301}.yaml"), ("Re\u{301}sume\u{301}.yaml", "r\u{e9}sum\u{e9}.yaml"), ("stra\u{df}e.yaml", "STRASSE.yaml"), ("\u{3c3}\u{3c2}.yaml", "\u{3a3}\u{3a3}.yaml"), ("\u{ac00}\u{ac01}.yaml", "\u{1100}\u{1161}\u{1100}\u{1161}\u{11a8}.yaml"), ("\u{304c}.yaml", "\u{304b}\u{3099}.yaml"), ("\u{1eed}.yaml", "u\u{31b}\u{309}.yaml"), ("\u{419}.yaml", "\u{438}\u{306}.yaml")] {
            assert!(alike(a, b) && alike(b, a), "{} {}", a, b);
        }
        for (a, b) in [("rules.yaml", "rule.yaml"), ("r\u{e9}sum\u{e9}.yaml", "resume.yaml"), ("\u{e9}.yaml", "\u{e8}.yaml"), ("\u{6771}.yaml", "\u{897f}.yaml"), ("re\u{301}sume.yaml", "resume.yaml"), ("a.yaml", "a.yml"), ("\u{ac00}.yaml", "\u{ac01}.yaml")] {
            assert!(!alike(a, b) && !alike(b, a), "{} {}", a, b);
        }
    }

    /// The folder, the draft and the change itself, the same on a disk that ignores capitals and on one
    /// that doesn't.
    #[test]
    fn a_change_never_brings_a_second_spelling() {
        let d = std::env::temp_dir().join(format!("lorefile-onename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("constraints")).unwrap();
        std::fs::write(d.join("constraints/rules.yaml"), "constraints: []\n").unwrap();
        let draft: Overrides = [("types/tip.yaml".to_string(), Some("entity: Tip\n".to_string())), ("types/gone.yaml".to_string(), None)].into_iter().collect();
        let say = |files: &[&str]| check(&d, &draft, files.iter().copied());
        for fine in [&["constraints/rules.yaml"][..], &["constraints/more.yaml", "types/tip.yaml", "types/gone.yaml", "new/a.yaml", "new/b.yaml"], &["new/a.yaml", "new/a.yml"]] {
            assert_eq!(say(fine), Ok(()), "{:?}", fine);
        }
        for (files, real) in [(&["Constraints/Rules.yaml"][..], "constraints"), (&["constraints/RULES.yaml"], "constraints/rules.yaml"), (&["Constraints/other.yaml"], "constraints"), (&["types/Tip.yaml"], "types/tip.yaml"), (&["Types/x.yaml"], "types"), (&["types/GONE.yaml"], "types/gone.yaml"), (&["new/a.yaml", "new/A.yaml"], "new/a.yaml"), (&["new/a.yaml", "New/b.yaml"], "new"), (&["new/\u{e9}.yaml", "new/e\u{301}.yaml"], "new/\u{e9}.yaml")] {
            let e = say(files).unwrap_err();
            assert!(e.contains(&format!("Use `{}`", real)), "{:?}: {}", files, e);
        }
        // two that are there already (a disk that tells them apart): each is itself
        if std::fs::write(d.join("constraints/Rules.yaml"), "constraints: []\n").is_ok() && std::fs::read_dir(d.join("constraints")).unwrap().count() == 2 {
            assert!(say(&["constraints/rules.yaml", "constraints/Rules.yaml"]).is_ok() && say(&["constraints/RULES.yaml"]).is_err());
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
