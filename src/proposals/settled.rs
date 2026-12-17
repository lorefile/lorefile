//! Settled suggestions, kept out of the way (0.4.24).
//!
//! Every suggestion used to stay in `.lorefile/proposals/` as a card of its own, with the whole text of each file
//! it touched before and after, and every page load and MCP answer read all of them. A space with 10,000
//! settled ones took 2.4 s for each MCP answer, and a new server of a bucket downloaded 10,000 cards before it
//! could answer at all (the 16 Dec context-at-scale report).
//!
//! Now a card waits in `proposals/` while it waits, and a while after it was decided. Once 50 decided ones are
//! there, they move together into `settled/`:
//!
//! ```text
//! .lorefile/
//!   proposals/p-20261217-101010-9.json      waiting, or decided a moment ago: a card each, as before
//!   settled/index.jsonl                     one line for each settled suggestion, newest first: the piece
//!                                           that holds it whole, and its card without the files' texts
//!   settled/20261217-101500-3fa9c2e01b7d.jsonl
//!                                           a piece: up to 200 whole cards, one a line, never changed again
//! ```
//!
//! What waits is read from `proposals/` alone (`super::waiting`). What lists settled ones too (Agents, History,
//! the Picture) reads the index; only a suggestion's own page, Take it back, Sync and a store read a piece. A card
//! written again after it moved (Look again, Take it back, a name put on it) is a card in `proposals/` again, and
//! that one counts: `proposals/` always wins over `settled/`.
//!
//! A bucket keeps the index and each piece by a plain name (`settled.jsonl`, `settled-<piece>.jsonl`), which a
//! Lorefile from before 0.4.24 leaves alone. A new server of the bucket fetches the index with the rest, and a
//! piece only when something asks for one of its cards (`crate::bucket::bring_settled`).
//!
//! Like `proposals/`, this folder is Lorefile's own and not part of the file format.

use super::{approvals_given_here, given_here, Proposal, ProposedFile, Unread};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};

/// The folder in `.lorefile/` that holds the settled suggestions.
pub(crate) const DIR: &str = "settled";
/// The index's name in that folder.
pub(crate) const INDEX: &str = "index.jsonl";
/// Decided cards wait in `proposals/` until there are this many of them; then they move together, as one piece.
pub(crate) const SWEEP_AT: usize = 50;
/// The most cards one piece holds, and about the most bytes: a piece is fetched whole for one card of it.
const PIECE_CARDS: usize = 200;
const PIECE_BYTES: usize = 4 * 1024 * 1024;

/// A piece's name: when it was made and the start of what it holds, `20261217-101500-3fa9c2e01b7d`. Nothing
/// else is ever read as one.
pub(crate) fn piece_ok(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 28
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'-'
        && b[16..].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

/// One line of the index: the piece that holds the card whole, and the card without the texts of its files.
#[derive(Serialize, Deserialize)]
struct Line {
    piece: String,
    card: Proposal,
}

/// A settled card as the index keeps it: everything a list shows (who, when, what, its state, its commit), without
/// what only its own page shows (the texts before and after, the diagnostics, a run's steps, how to make it again).
/// Each file keeps its name and summary, so a list knows which files it touched, as `review::big::slim` does.
pub(crate) fn slim(p: &Proposal) -> Proposal {
    Proposal {
        content: String::new(),
        before: String::new(),
        files: p.files.iter().map(|f| ProposedFile { file: f.file.clone(), summary: f.summary.clone(), ..Default::default() }).collect(),
        diagnostics: Vec::new(),
        snapshot: None,
        replay: None,
        run: None,
        errors_before: Vec::new(),
        names: Vec::new(),
        slim: true,
        ..p.clone()
    }
}

// --- what waits: the cards in proposals/ ------------------------------------------------------------

/// What this process knows of one card in `proposals/`: its size and time when it was read, and whether it waits.
#[derive(Clone, Copy)]
struct Seen {
    len: u64,
    at: SystemTime,
    waits: bool,
}

/// By folder, then by file name. Only a card whose time was a second old when it was read is kept here: one written
/// again within the same tick of the disk's clock, at the same size, is never taken for the one read.
static SEEN: LazyLock<Mutex<HashMap<PathBuf, HashMap<String, Seen>>>> = LazyLock::new(Default::default);

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Want {
    /// The waiting cards, read; a decided one this process knows is not read again.
    Waiting,
    /// Only how many wait and how many are decided.
    Count,
    /// Every card, read.
    All,
}

/// The cards in `proposals/`: each with its file's name and text, as read and normalized (approvals not yet looked
/// at), and how many wait and how many were decided.
#[derive(Default)]
pub(super) struct Loose {
    pub cards: Vec<(String, String, Proposal)>,
    pub waiting: usize,
    pub decided: usize,
}

pub(super) fn loose(root: &Path, want: Want) -> Loose {
    let mut out = Loose::default();
    let dir = root.join(".lorefile").join("proposals");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        SEEN.lock().unwrap_or_else(|e| e.into_inner()).remove(root);
        return out;
    };
    let known = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(root).cloned().unwrap_or_default();
    let mut now_known: HashMap<String, Seen> = HashMap::new();
    let second_ago = SystemTime::now().checked_sub(Duration::from_secs(1));
    for e in rd.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().to_string();
        if Path::new(&name).extension().is_none_or(|x| x != "json") {
            continue;
        }
        // (on a link: `read_own` refuses it below, as `list` always has)
        let meta = e.metadata().ok().filter(|m| m.is_file());
        let stamp = meta.as_ref().map(|m| (m.len(), m.modified().ok()));
        let was = known.get(&name).filter(|s| stamp == Some((s.len, Some(s.at))));
        if let Some(s) = was {
            now_known.insert(name.clone(), *s);
            match (s.waits, want) {
                (false, Want::Waiting | Want::Count) => {
                    out.decided += 1;
                    continue;
                }
                (true, Want::Count) => {
                    out.waiting += 1;
                    continue;
                }
                _ => {}
            }
        }
        let Ok(text) = crate::spaces::read_own(root, &format!("proposals/{}", name)) else { continue };
        let Ok(p) = serde_json::from_str::<Proposal>(&text).map(Proposal::normalize) else { continue };
        let waits = p.status == "pending";
        if let Some((len, Some(at))) = stamp.filter(|_| was.is_none()) {
            if second_ago.is_some_and(|s| at <= s) {
                now_known.insert(name.clone(), Seen { len, at, waits });
            }
        }
        if waits {
            out.waiting += 1;
        } else {
            out.decided += 1;
        }
        if want == Want::All || (want == Want::Waiting && waits) {
            out.cards.push((name, text, p));
        }
    }
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).insert(root.to_path_buf(), now_known);
    out
}

// --- moving decided cards out of the way ----------------------------------------------------------------

/// Whether this process may move decided cards here now: never in a space kept in a store (#72), whose state is the
/// store's; in a bucket's working copy only inside a request that saves (`crate::bucket::writing`), so what moved
/// goes into the bucket with that save, or goes back with it; and never where git could see the move (a
/// `.lorefile` that git doesn't leave out, or one that is a repository of its own).
fn may_sweep(root: &Path) -> bool {
    if crate::store::is_bound(root) {
        return false;
    }
    let own = root.join(".lorefile");
    if std::fs::symlink_metadata(own.join("bucket").join("known.json")).is_ok() && !crate::bucket::writing() {
        return false;
    }
    let hidden = std::fs::read_to_string(own.join(".gitignore")).is_ok_and(|t| {
        let mut lines = t.lines().map(str::trim_end).filter(|l| !l.is_empty() && !l.starts_with('#') && *l != "!.gitignore").peekable();
        lines.peek().is_some() && lines.all(|l| l == "*")
    });
    hidden && std::fs::symlink_metadata(own.join(".git")).is_err()
}

/// When 50 or more decided cards are in `proposals/`, move them into pieces (`sweep`: a piece at a time, at most
/// `SWEEP_PIECES` now), when this process may (`may_sweep`), and nobody is deciding anything just now. Never fails
/// loudly: what could not move stays where it was, and counts as it did. How many moved. A bucket's save calls it; a
/// build without buckets moves cards only as a read finds them (`tidy_at`).
#[cfg_attr(not(feature = "bucket"), allow(dead_code))]
pub(crate) fn tidy(root: &Path) -> usize {
    tidy_at(root, loose(root, Want::Count).decided)
}

/// Whether `tidy_at` would move cards now.
pub(super) fn due(root: &Path, decided: usize) -> bool {
    decided >= SWEEP_AT && may_sweep(root)
}

/// `tidy`, when a look at `proposals/` just now counted `decided` decided cards.
pub(super) fn tidy_at(root: &Path, decided: usize) -> usize {
    if !due(root, decided) {
        return 0;
    }
    match sweep(root) {
        Ok(n) => n,
        Err(e) => {
            crate::notice(&format!("warn  the settled suggestions of {} stay where they are for now: {}", root.display(), e));
            0
        }
    }
}

/// The most pieces one move writes (0.4.24's review): a backlog moves a piece at a time, at most this many in one
/// call (2,000 cards, 40 MB), and the rest on a later one. So a request never has more than one piece's cards on disk
/// twice, nor moves a whole backlog against its time limit, and what moved stays moved if a later step fails.
const SWEEP_PIECES: usize = 10;

/// The move: under the lock a decision holds, so no card changes while it moves. One piece at a time: the piece is
/// written, then the index names it, and only then do its cards leave `proposals/`, each only when it is still what was
/// read. A reader in between finds a card in both places, and the one in `proposals/` counts. A step that fails takes
/// its piece back, so no piece is left that no index names. One piece is held in memory, never the whole backlog (a
/// space from before 0.4.24 may have 10,000 decided cards the first time), and at most `SWEEP_PIECES` move per call.
fn sweep(root: &Path) -> Result<usize, String> {
    let Some(lock) = crate::edit::SpaceLock::try_take(root, crate::edit::DECIDE_LOCK) else { return Ok(0) };
    // said to be held while it moves, so a move longer than 30 seconds is never taken for one left behind (0.4.24's review)
    let lock = [lock];
    let _fresh = crate::edit::Fresh::keep(&lock);
    // which cards are decided: each read once, and only its name, its time, its id and its text's print kept
    struct Decided {
        name: String,
        created_at: String,
        id: String,
        print: (u64, usize),
    }
    let print = |text: &str| {
        use std::hash::BuildHasher;
        static SEED: LazyLock<std::collections::hash_map::RandomState> = LazyLock::new(Default::default);
        (SEED.hash_one(text), text.len())
    };
    let read = |name: &str| crate::spaces::read_own(root, &format!("proposals/{}", name)).ok();
    let mut decided: Vec<Decided> = Vec::new();
    let dir = root.join(".lorefile").join("proposals");
    for e in std::fs::read_dir(&dir).map_err(|e| format!("reading {}: {}", dir.display(), e))?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if Path::new(&name).extension().is_none_or(|x| x != "json") {
            continue;
        }
        let Some(text) = read(&name) else { continue };
        let Ok(p) = serde_json::from_str::<Proposal>(&text).map(Proposal::normalize) else { continue };
        if p.status != "pending" {
            decided.push(Decided { print: print(&text), name, created_at: p.created_at, id: p.id });
        }
    }
    if decided.len() < SWEEP_AT {
        return Ok(0);
    }
    decided.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    let pieces = crate::spaces::own_path(root, DIR).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&pieces).map_err(|e| format!("creating {}: {}", pieces.display(), e))?;
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let (mut had, damaged) = read_index(root).map_err(|e| format!("reading the index of settled suggestions: {}", e))?;
    // one step: a piece written, the index naming it, its cards gone from `proposals/`; how many cards left
    let step = |piece: &mut Vec<(String, Proposal, usize)>, had: &mut Vec<Line>| -> Result<usize, String> {
        if piece.is_empty() {
            return Ok(0);
        }
        let text: String = piece.iter().map(|(l, _, _)| format!("{}\n", l)).collect();
        let mark: String = <sha2::Sha256 as sha2::Digest>::digest(text.as_bytes()).iter().take(6).map(|b| format!("{:02x}", b)).collect();
        let name = format!("{}-{}", stamp, mark);
        let path = crate::spaces::own_path(root, &format!("{}/{}.jsonl", DIR, name)).map_err(|e| e.to_string())?;
        if let Err(e) = crate::edit::write_beside(&path, text.as_bytes(), crate::edit::Perms::New) {
            let _ = std::fs::remove_file(&path);
            return Err(format!("writing {}: {}", path.display(), e));
        }
        let mut ats = Vec::new();
        let mut lines = Vec::new();
        for (_, card, at) in piece.drain(..) {
            lines.push(Line { piece: name.clone(), card });
            ats.push(at);
        }
        // the index: what it had, less the cards that moved again, with these; newest first, as a list is
        let moved: HashSet<String> = lines.iter().map(|l| l.card.id.clone()).collect();
        let mut all: Vec<Line> = std::mem::take(had).into_iter().filter(|l| !moved.contains(&l.card.id)).collect();
        all.extend(lines);
        all.sort_by(|a, b| b.card.created_at.cmp(&a.card.created_at).then(b.card.id.cmp(&a.card.id)));
        if let Err(e) = write_index(root, &all, &damaged) {
            // no index names the piece: it goes, and its cards stay where they are
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
        *had = all;
        let mut n = 0;
        for d in ats.into_iter().map(|at| &decided[at]) {
            if read(&d.name).is_some_and(|now| print(&now) == d.print) {
                if let Ok(p) = crate::spaces::own_path(root, &format!("proposals/{}", d.name)) {
                    if std::fs::remove_file(p).is_ok() {
                        n += 1;
                    }
                }
            }
        }
        Ok(n)
    };
    // one piece at a time: its lines, and each card's slim one and its place in `decided`
    let mut piece: Vec<(String, Proposal, usize)> = Vec::new();
    let (mut bytes, mut n, mut written) = (0, 0, 0);
    for (at, d) in decided.iter().enumerate() {
        // read again: one that changed since waits for the next time
        let Some(text) = read(&d.name).filter(|t| print(t) == d.print) else { continue };
        let Ok(p) = serde_json::from_str::<Proposal>(&text).map(Proposal::normalize) else { continue };
        // what a list showed of it, approvals included: a piece never says more than the card did
        let p = approvals_given_here(root, &format!(".lorefile/proposals/{}", d.name), p);
        let line = serde_json::to_string(&p).map_err(|e| e.to_string())?;
        if !piece.is_empty() && (piece.len() >= PIECE_CARDS || bytes + line.len() > PIECE_BYTES) {
            n += step(&mut piece, &mut had).map_err(|e| format!("{} ({} moved before it)", e, n))?;
            bytes = 0;
            written += 1;
            if written >= SWEEP_PIECES {
                // the rest moves on a later call
                return Ok(n);
            }
        }
        bytes += line.len() + 1;
        piece.push((line, slim(&p), at));
    }
    n += step(&mut piece, &mut had).map_err(|e| format!("{} ({} moved before it)", e, n))?;
    Ok(n)
}

/// Writes the index whole: its lines, then any line that didn't read, kept as it was (its piece still holds the card).
fn write_index(root: &Path, all: &[Line], damaged: &[String]) -> Result<(), String> {
    let mut text = String::new();
    for l in all {
        text.push_str(&serde_json::to_string(l).map_err(|e| e.to_string())?);
        text.push('\n');
    }
    for d in damaged {
        text.push_str(d);
        text.push('\n');
    }
    let path = crate::spaces::own_path(root, &format!("{}/{}", DIR, INDEX)).map_err(|e| e.to_string())?;
    crate::edit::write_beside(&path, text.as_bytes(), crate::edit::Perms::New).map_err(|e| format!("writing {}: {}", path.display(), e))
}

// --- reading what settled ------------------------------------------------------------------------------

fn index_rel() -> String {
    format!("{}/{}", DIR, INDEX)
}

/// The index's text; `None` when there is none.
fn index_text(root: &Path) -> io::Result<Option<String>> {
    match crate::spaces::read_own(root, &index_rel()) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The index's lines, each card once (a later line of the same card wins), and the lines that don't read.
fn read_index(root: &Path) -> io::Result<(Vec<Line>, Vec<String>)> {
    let Some(text) = index_text(root)? else { return Ok((Vec::new(), Vec::new())) };
    let mut lines: Vec<Line> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut damaged = Vec::new();
    for raw in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Line>(raw) {
            Ok(l) if piece_ok(&l.piece) && super::plain_id(&l.card.id) => match at.get(&l.card.id) {
                Some(i) => lines[*i] = l,
                None => {
                    at.insert(l.card.id.clone(), lines.len());
                    lines.push(l);
                }
            },
            _ => damaged.push(raw.to_string()),
        }
    }
    Ok((lines, damaged))
}

/// Every settled card the index names, without its texts (`slim`), as a list shows it. A card that says it still
/// waits is none of these: only `proposals/` holds what waits.
pub(super) fn slims(root: &Path) -> Vec<Proposal> {
    let Ok((lines, _)) = read_index(root) else { return Vec::new() };
    let mine = mine(root, format!(".lorefile/{}", index_rel()));
    lines.into_iter().map(|l| Proposal { slim: true, ..l.card.normalize() }).filter(|p| p.status != "pending").map(|p| given_here(p, &mine)).collect()
}

/// How many cards the index names, as its lines count them.
pub(super) fn count(root: &Path) -> usize {
    index_text(root).ok().flatten().map(|t| t.lines().filter(|l| !l.trim().is_empty()).count()).unwrap_or(0)
}

/// Whether this computer wrote the file `rel` (git holds it neither tracked nor as a version), asked of git once, when
/// a card of it first needs to know (`super::given_here`).
fn mine(root: &Path, rel: String) -> impl Fn() -> bool + '_ {
    let asked = std::cell::OnceCell::new();
    move || *asked.get_or_init(|| matches!(crate::history::held(root, &rel), Ok(false)))
}

/// The start of a card's line in the index, after its piece: `"card":{"id":"p-1",`.
fn card_mark(id: &str) -> String {
    format!("\"card\":{{\"id\":{},", serde_json::to_string(id).unwrap_or_default())
}

/// Whether the index names a card of this id.
pub(super) fn has(root: &Path, id: &str) -> bool {
    index_text(root).ok().flatten().is_some_and(|t| t.contains(&card_mark(id)))
}

/// The piece that holds the card `id`, by the index's last line of it.
fn piece_of(root: &Path, id: &str) -> io::Result<Option<String>> {
    #[derive(Deserialize)]
    struct Only {
        piece: String,
    }
    let Some(text) = index_text(root)? else { return Ok(None) };
    let mark = card_mark(id);
    Ok(text.lines().rev().filter(|l| l.contains(&mark)).filter_map(|l| serde_json::from_str::<Only>(l).ok()).map(|o| o.piece).find(|p| piece_ok(p)))
}

/// A piece's text: in the folder, else brought from the bucket this folder is a working copy of.
fn piece_text(root: &Path, piece: &str) -> Result<String, Unread> {
    let rel = format!("{}/{}.jsonl", DIR, piece);
    let read = || crate::spaces::read_own(root, &rel);
    let unread = |e: io::Error| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::InvalidData => Unread::Damaged(format!("{}: {}", rel, e)),
        _ => Unread::NoAnswer(format!("{}: {}", rel, e)),
    };
    match read() {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => match crate::bucket::bring_settled(root, piece) {
            Some(Ok(())) => read().map_err(unread),
            Some(Err(why)) => Err(Unread::NoAnswer(why)),
            None => Err(unread(e)),
        },
        Err(e) => Err(unread(e)),
    }
}

/// The card `id` whole, from its piece; `Ok(None)` when the index names none.
pub(super) fn card(root: &Path, id: &str) -> Result<Option<Proposal>, Unread> {
    let Some(piece) = piece_of(root, id).map_err(|e| Unread::NoAnswer(e.to_string()))? else { return Ok(None) };
    let text = piece_text(root, &piece)?;
    let mark = format!("{{\"id\":{},", serde_json::to_string(id).unwrap_or_default());
    let Some(line) = text.lines().find(|l| l.starts_with(&mark)) else {
        return Err(Unread::Damaged(format!("{}/{}.jsonl has no line for {}", DIR, piece, id)));
    };
    let p = serde_json::from_str::<Proposal>(line).map(Proposal::normalize).map_err(|e| Unread::Damaged(e.to_string()))?;
    if p.status == "pending" {
        return Ok(None);
    }
    Ok(Some(approvals_given_here(root, &format!(".lorefile/{}/{}.jsonl", DIR, piece), p)))
}

/// Every settled card whole, each from the piece the index names for it: what Sync and a store read. An error, the
/// file and why, when a piece can't be read.
pub(super) fn every(root: &Path) -> Result<Vec<Proposal>, (String, String)> {
    every_of(root, true)
}

/// `every`; with `strict` false, a piece that can't be read is left out and the rest are read.
fn every_of(root: &Path, strict: bool) -> Result<Vec<Proposal>, (String, String)> {
    let (lines, _) = read_index(root).map_err(|e| (format!(".lorefile/{}", index_rel()), e.to_string()))?;
    let mut want: HashMap<String, HashSet<String>> = HashMap::new();
    for l in &lines {
        want.entry(l.piece.clone()).or_default().insert(l.card.id.clone());
    }
    let mut out = Vec::new();
    let mut names: Vec<&String> = want.keys().collect();
    names.sort();
    for piece in names {
        let text = match piece_text(root, piece) {
            Ok(t) => t,
            Err(_) if !strict => continue,
            Err(Unread::NoAnswer(why) | Unread::Damaged(why)) => return Err((format!(".lorefile/{}/{}.jsonl", DIR, piece), why)),
        };
        let mine = mine(root, format!(".lorefile/{}/{}.jsonl", DIR, piece));
        for line in text.lines() {
            let Ok(p) = serde_json::from_str::<Proposal>(line).map(Proposal::normalize) else { continue };
            if p.status != "pending" && want[piece].contains(&p.id) {
                out.push(given_here(p, &mine));
            }
        }
    }
    Ok(out)
}

/// Every settled card's JSON text as its piece keeps it, by id: what a folder's store lists (#72).
pub(crate) fn texts(root: &Path) -> Vec<(String, String)> {
    every_of(root, false).unwrap_or_default().into_iter().filter_map(|p| serde_json::to_string_pretty(&p).ok().map(|t| (p.id, t))).collect()
}

/// One settled card's JSON text, by id: what a folder's store reads (#72).
pub(crate) fn text(root: &Path, id: &str) -> Option<String> {
    card(root, id).ok().flatten().and_then(|p| serde_json::to_string_pretty(&p).ok())
}

/// Whether the index names a card of this id: a new one never takes its id (#72).
pub(crate) fn names(root: &Path, id: &str) -> bool {
    has(root, id)
}

#[cfg(test)]
#[path = "settled_tests.rs"]
mod tests;
