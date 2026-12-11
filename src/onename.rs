//! One name for one file. `constraints/rules.yaml` and `Constraints/Rules.yaml` are two files to Linux
//! and one to a Mac or Windows disk, where a save under the second would replace the first unseen. So
//! would two ways to write one accent (é as one character, or as e and a mark). A change that brings
//! such a name is refused everywhere, so a space means the same on every computer. A space that holds
//! two such files already still opens, and each is saved under its own name.

use crate::loader::Overrides;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A path as the disks that take the most names for one compare it: Unicode's own rules (each letter
/// taken apart, its accents in one order, capitals gone), and no dots or spaces at a name's end, which
/// Windows drops. Capitals go by way of the upper case and twice, so that `ẞ`, `ß` and `SS` meet.
pub(crate) fn fold(path: &str) -> String {
    let ends = |p: &str| p.trim_end_matches(['.', ' ']).to_string();
    let parts = |s: &str| s.split('/').map(ends).collect::<Vec<_>>().join("/");
    if path.is_ascii() {
        return parts(&path.to_ascii_lowercase());
    }
    let nfd = icu_normalizer::DecomposingNormalizerBorrowed::new_nfd();
    let small = |s: &str| -> String { s.chars().flat_map(char::to_uppercase).flat_map(char::to_lowercase).collect() };
    let apart = nfd.normalize(path);
    parts(&nfd.normalize(&small(&small(&apart))))
}

/// Two names some disk takes for one.
#[cfg(test)]
fn alike(a: &str, b: &str) -> bool {
    a == b || fold(a) == fold(b)
}

/// A path Lorefile made up (`types/guest.yaml`), in the spelling that is there for each folder and for the
/// file: in a space kept under `Types/` it is `Types/guest.yaml`. A name somebody typed is never changed:
/// `check` refuses a second spelling of that. `draft`: the files not written yet.
pub(crate) fn there<'a>(root: &Path, draft: impl IntoIterator<Item = &'a String>, rel: &str) -> String {
    let mut listed: Vec<String> = draft.into_iter().cloned().collect();
    let bound = crate::store::binding(root);
    if let Some(b) = &bound {
        listed.extend(crate::store::listed(b).unwrap_or_default());
    }
    let mut at = String::new();
    for part in rel.split('/') {
        let under = if at.is_empty() { String::new() } else { format!("{}/", at) };
        let mut names: BTreeSet<String> = listed.iter().filter_map(|f| f.strip_prefix(&under)).filter_map(|f| f.split('/').next()).map(str::to_string).collect();
        if bound.is_none() {
            names.extend(std::fs::read_dir(root.join(&at)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()));
        }
        let name = if names.contains(part) { part.to_string() } else { names.into_iter().find(|n| fold(n) == fold(part)).unwrap_or_else(|| part.to_string()) };
        at = format!("{}{}", under, name);
    }
    at
}

/// Refuse a change whose files some disk would take for others: those in the folder (or the store), in
/// the draft it is laid over, or in the change itself. `files` are the space's own paths.
pub(crate) fn check<'a>(root: &Path, draft: &Overrides, files: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    let files: Vec<&str> = files.into_iter().collect();
    // each folder of the space: the names in it, and each by how it is compared
    #[derive(Default)]
    struct Names(BTreeSet<String>, BTreeMap<String, String>);
    impl Names {
        fn add(&mut self, n: &str) {
            if self.0.insert(n.to_string()) {
                self.1.entry(fold(n)).or_insert_with(|| n.to_string());
            }
        }
    }
    let mut known: BTreeMap<String, Names> = BTreeMap::new();
    let mut add = |rel: &str| {
        let mut at = String::new();
        for part in rel.split('/') {
            known.entry(at.clone()).or_default().add(part);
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
                std::fs::read_dir(root.join(&at)).into_iter().flatten().flatten().for_each(|e| here.add(&e.file_name().to_string_lossy()));
            }
            let path = if at.is_empty() { part.to_string() } else { format!("{}/{}", at, part) };
            if !here.0.contains(part) {
                let other = here.1.get(&fold(part)).cloned();
                // a disk may take more names for one than is worked out here: then the name is there, and not listed
                if other.is_some() || (bound.is_none() && std::fs::symlink_metadata(root.join(&path)).is_ok()) {
                    let real = other.map(|n| if at.is_empty() { n } else { format!("{}/{}", at, n) });
                    return Err(match real {
                        Some(real) => format!("`{}` and `{}` differ only in capitals or in how an accent is written, and some computers take the two for one file. Use `{}`, or another name.", path, real, real),
                        None => format!("`{}` is another way to write the name of a file that is there, and this computer takes the two for one. Use that file's own name, or another.", path),
                    });
                }
                here.add(part);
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
        for (a, b) in [("Rules.yaml", "rules.yaml"), ("R\u{c9}SUM\u{c9}.yaml", "r\u{e9}sum\u{e9}.yaml"), ("r\u{e9}sum\u{e9}.yaml", "re\u{301}sume\u{301}.yaml"), ("Re\u{301}sume\u{301}.yaml", "r\u{e9}sum\u{e9}.yaml"), ("stra\u{df}e.yaml", "STRASSE.yaml"), ("\u{3c3}\u{3c2}.yaml", "\u{3a3}\u{3a3}.yaml"), ("\u{ac00}\u{ac01}.yaml", "\u{1100}\u{1161}\u{1100}\u{1161}\u{11a8}.yaml"), ("\u{304c}.yaml", "\u{304b}\u{3099}.yaml"), ("\u{1eed}.yaml", "u\u{31b}\u{309}.yaml"), ("\u{419}.yaml", "\u{438}\u{306}.yaml"),
            // the second security review's: two accents in another order, Bengali, Tamil, Hebrew, a Chinese sign, the Greek question mark
            ("na\u{323}\u{302}p.yaml", "na\u{302}\u{323}p.yaml"), ("n\u{1ead}p.yaml", "n\u{e2}\u{323}p.yaml"), ("\u{9cb}.yaml", "\u{9c7}\u{9be}.yaml"), ("\u{bca}.yaml", "\u{bc6}\u{bbe}.yaml"), ("\u{fb2a}.yaml", "\u{5e9}\u{5c1}.yaml"), ("\u{f900}.yaml", "\u{8c48}.yaml"), ("a;b.yaml", "a\u{37e}b.yaml"), ("\u{1e9e}.yaml", "ss.yaml"), ("types./a.yaml", "Types/a.yaml"), ("types /a.yaml", "types/a.yaml")] {
            assert!(alike(a, b) && alike(b, a), "{} {}", a, b);
        }
        for (a, b) in [("rules.yaml", "rule.yaml"), ("r\u{e9}sum\u{e9}.yaml", "resume.yaml"), ("\u{e9}.yaml", "\u{e8}.yaml"), ("\u{e9}.yaml", "e\u{300}.yaml"), ("\u{6771}.yaml", "\u{897f}.yaml"), ("re\u{301}sume.yaml", "resume.yaml"), ("a.yaml", "a.yml"), ("\u{ac00}.yaml", "\u{ac01}.yaml")] {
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
        for (files, real) in [(&["Constraints/Rules.yaml"][..], "constraints"), (&["constraints/RULES.yaml"], "constraints/rules.yaml"), (&["Constraints/other.yaml"], "constraints"), (&["types/Tip.yaml"], "types/tip.yaml"), (&["Types/x.yaml"], "types"), (&["types/GONE.yaml"], "types/gone.yaml"), (&["new/a.yaml", "new/A.yaml"], "new/a.yaml"), (&["new/a.yaml", "New/b.yaml"], "new"), (&["new/\u{e9}.yaml", "new/e\u{301}.yaml"], "new/\u{e9}.yaml"), (&["new/na\u{323}\u{302}p.yaml", "new/na\u{302}\u{323}p.yaml"], "new/na\u{323}\u{302}p.yaml"), (&["new/a.yaml", "new./b.yaml"], "new")] {
            let e = say(files).unwrap_err();
            assert!(e.contains(&format!("Use `{}`", real)), "{:?}: {}", files, e);
        }
        // two that are there already (a disk that tells them apart): each is itself
        if std::fs::write(d.join("constraints/Rules.yaml"), "constraints: []\n").is_ok() && std::fs::read_dir(d.join("constraints")).unwrap().count() == 2 {
            assert!(say(&["constraints/rules.yaml", "constraints/Rules.yaml"]).is_ok() && say(&["constraints/RULES.yaml"]).is_err());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Every character with the other ways to write it, as this Mac's own disk sees them: what it takes for
    /// one file, `fold` does too. (The second security review's comparison: 1,153 of 16,938 were missed.)
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "makes some 20,000 files, one after the other"]
    fn what_a_macs_disk_takes_for_one_file_is_one_name_here() {
        let d = std::env::temp_dir().join(format!("lorefile-onename-disk-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let nfd = |s: &str| icu_normalizer::DecomposingNormalizerBorrowed::new_nfd().normalize(s).to_string();
        let nfc = |s: &str| icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(s).to_string();
        let (mut tried, mut one, mut missed) = (0, 0, Vec::new());
        for c in (0x80..0x110000u32).filter_map(char::from_u32).map(|c| c.to_string()) {
            let mut ways: BTreeSet<String> = [nfd(&c), nfc(&c), c.to_lowercase(), c.to_uppercase(), nfd(&c.to_uppercase()), nfd(&c.to_lowercase())].into();
            ways.remove(&c);
            if ways.is_empty() || std::fs::write(d.join(format!("x{}.yaml", c)), "").is_err() {
                continue;
            }
            for w in &ways {
                tried += 1;
                let (a, b) = (format!("x{}.yaml", c), format!("x{}.yaml", w));
                if d.join(&b).exists() {
                    one += 1;
                    if !alike(&a, &b) {
                        missed.push((a, b));
                    }
                }
            }
            let _ = std::fs::remove_file(d.join(format!("x{}.yaml", c)));
        }
        let _ = std::fs::remove_dir_all(&d);
        println!("{} pairs, {} one file here, {} missed", tried, one, missed.len());
        assert!(missed.is_empty(), "{:?}", &missed[..missed.len().min(20)]);
    }
}
