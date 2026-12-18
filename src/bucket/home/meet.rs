//! A folder and a bucket that don't know each other yet: an empty bucket is filled from the folder, an empty
//! folder from the bucket, and one space on both sides goes on where the further one is. Anything else stops
//! the start, and the folder and the bucket are as they were.

use super::*;

/// What a save says that came second to another server's first one. (It is followed by the bucket's name.)
const FILLED: &str = "Another server was faster and has just filled ";

/// What a start may change before it knows that it can go on.
struct Before {
    lists: Vec<(&'static str, Option<Vec<u8>>)>,
    known: Option<Vec<u8>>,
    git: bool,
    /// Its history has a commit.
    born: bool,
    ignore: Option<Vec<u8>>,
}

impl Book {
    /// What an earlier start of this folder knew of this bucket, with a step that was cut off put back;
    /// `None` when the two don't know each other.
    pub(super) fn recall(&self) -> Result<Option<Known>, String> {
        let mut was: Option<Known> = std::fs::read(self.own(KNOWN)?).ok().and_then(|t| serde_json::from_slice(&t).ok());
        if self.own(TRYING)?.exists() {
            packs::old_locks(&self.dir);
            match (self.trying()?, &mut was) {
                // a fill that never ended: what it wrote goes, and the folder is an empty one again, whatever it
                // wrote down of the bucket on the way
                (Some(t), _) if t.step == Step::Fill => {
                    self.empty_again(&t.had).map_err(|why| format!("{} is still half filled by a start that was cut off, and could not be emptied again ({}). Start again in a moment: a start empties it first. If this comes back, give --dir an empty folder.", self.dir.display(), why))?;
                    was = None;
                }
                (Some(_), Some(k)) => self.go_back(k, true)?,
                // nothing was changed yet, or all of it was
                _ => self.try_ends(),
            }
        }
        // a folder that was emptied since is an empty one
        let Some(mut k) = was.filter(|k| k.bucket == self.shown && self.dir.join(".git").exists()) else { return Ok(None) };
        if k.first {
            // its one save may have gone in, whatever came after it
            let id = k.current.saves.last().cloned().unwrap_or_default();
            let went_in = matches!(self.ask_first()?, Got::File { bytes, .. } if Current::read(&bytes).is_ok_and(|c| c.saves.contains(&id)));
            if !went_in {
                return std::fs::remove_file(self.own(KNOWN)?).map(|_| None).map_err(|e| e.to_string());
            }
            k.first = false;
        }
        Ok(Some(k))
    }

    fn ask_first(&self) -> Result<Got, String> {
        self.patiently(START, || self.bucket.get(CURRENT, None, DOWN)).map_err(|e| self.down(e))
    }

    /// The first time this folder and this bucket meet. After an error both are as they were.
    pub(super) fn meet(&self, k: &mut Known) -> Result<(), String> {
        if let Some(why) = packs::locked(&self.dir, DOWN) {
            return Err(why);
        }
        loop {
            let before = self.before()?;
            let Err(mut e) = self.meet_once(k) else { return Ok(()) };
            let mut stays = self.own(TRYING)?.exists();
            if e == UNSURE {
                e = format!("{} stopped answering in the middle of the first save, so Lorefile can't say whether it went in. Start again when it answers: that finds out, and goes on from there.", self.shown);
                stays |= k.generation == Some(0);
            }
            // whether the first save went in, or a folder that is yet to be put back: that is for the next start
            if stays {
                return Err(e);
            }
            self.as_before(before).map_err(|back| format!("{} {}", sentence(&e), back))?;
            *k = Known::new(&self.shown);
            if !e.starts_with(FILLED) {
                return Err(e);
            }
        }
    }

    fn meet_once(&self, k: &mut Known) -> Result<(), String> {
        let (space, git) = (crate::spaces::has_manifest(&self.dir), std::fs::symlink_metadata(self.dir.join(".git")).is_ok());
        match self.ask_first()? {
            Got::File { generation, bytes } => {
                let theirs = Current::read(&bytes).map_err(|e| format!("{} can't be used: {}", self.shown, e))?;
                match (space, git) {
                    (true, true) => self.join(k, &theirs),
                    (true, false) => Err(self.differ("this folder's has no history yet")),
                    (false, true) => Err(format!("{} has a history but no space: give --dir an empty folder, and {} is brought into it", self.dir.display(), self.shown)),
                    (false, false) => self.fill(k, theirs, generation),
                }
            }
            _ if !space => Err(format!("{} and {} are both empty: make a space in the folder first (lorefile init {}), then start again", self.dir.display(), self.shown, self.dir.display())),
            _ => self.first_save(k),
        }
    }

    fn before(&self) -> Result<Before, String> {
        let read = |p: PathBuf| std::fs::read(p).ok();
        // (one that is a link is refused before anything changes)
        let lists = ACCESS.into_iter().filter_map(|at| Some((at, self.at(at).ok()?.and_then(read)))).collect();
        Ok(Before { lists, known: read(self.own(KNOWN)?), git: self.dir.join(".git").exists(), born: packs::heads(&self.dir).is_ok_and(|h| !h.is_empty()), ignore: read(self.dir.join(".gitignore")) })
    }

    fn as_before(&self, b: Before) -> Result<(), String> {
        for (at, bytes) in b.lists {
            self.access_file(at, |_| Ok(bytes))?;
        }
        let put = |path: PathBuf, bytes: Option<Vec<u8>>| match bytes {
            Some(bytes) if std::fs::read(&path).ok().as_ref() != Some(&bytes) => std::fs::write(&path, bytes),
            None if path.exists() => std::fs::remove_file(&path),
            _ => Ok(()),
        };
        put(self.own(KNOWN)?, b.known).map_err(|e| e.to_string())?;
        // the history this start began, or its first commit: everything in it is still in the folder
        let done = match b.born || !self.dir.join(".git").exists() {
            true => return Ok(()),
            false if b.git => packs::heads(&self.dir)?.keys().try_for_each(|name| packs::point(&self.dir, name, None)),
            false => std::fs::remove_dir_all(self.dir.join(".git")).map_err(|e| e.to_string()),
        };
        done.and_then(|_| put(self.dir.join(".gitignore"), b.ignore).map_err(|e| e.to_string())).map_err(|e| format!("putting {} back as it was: {}", self.dir.display(), e))
    }

    /// An empty bucket: the space goes in with one save, only if there is still nothing.
    fn first_save(&self, k: &mut Known) -> Result<(), String> {
        let files = self.patiently(DOWN, || self.bucket.list(LOOK_LIMIT)).map_err(|e| self.down(e))?;
        if files.iter().any(|f| f == CURRENT) {
            return Err(format!("{}{}.", FILLED, self.shown));
        }
        if let Some(other) = files.iter().find(|f| !file_ok(f)) {
            return Err(format!("{} holds files that are not Lorefile's ({}): give the space a folder of its own in the bucket", self.shown, other));
        }
        self.own_history()?;
        self.all_committed()?;
        // the key of the apps that sign in is the workspace's: only the space that keeps the lists has one
        if let Some(root) = &self.lists {
            crate::oauth::make_key(root).map_err(|e| format!("writing oauth.key: {}", e))?;
        }
        k.current = Current::new(&number()?, &self.branch()?);
        k.generation = Some(0);
        match self.save(k, How::Left { alone: false }) {
            Ok(_) => Ok(()),
            Err(Stop::Said(why)) => Err(why),
            Err(Stop::Moved) => Err(format!("{}{}.", FILLED, self.shown)),
        }
    }

    /// An empty folder: everything the bucket has, or nothing.
    fn fill(&self, k: &mut Known, theirs: Current, generation: u64) -> Result<(), String> {
        k.current = Current::new(&theirs.space, &theirs.main);
        k.current.log = self.log_known(&theirs)?;
        let mine = self.all_fit(self.here()?)?;
        let mut own = None;
        for (at, path) in &mine {
            let theirs_too = match is_who(at) {
                true => !LISTED.contains(&at.as_str()) || self.strangers(&theirs, at)?.is_empty(),
                false => self.print(path).ok().map(|p| file_for(at, &p)).as_ref() == theirs.files.get(at),
            };
            own = own.or((!theirs_too).then_some(at.as_str()));
        }
        if let Some(at) = own.or((self.log_bytes() > k.current.log_bytes()).then_some(LOG)) {
            return Err(format!("{} has no space in it, but something that belongs to one ({}): give --dir an empty folder, and {} is brought into it", self.dir.display(), at, self.shown));
        }
        let top = std::fs::read_dir(&self.dir).map_err(|e| format!("reading {}: {}", self.dir.display(), e))?.flatten().map(|e| e.file_name().to_string_lossy().into_owned());
        let had: BTreeSet<String> = top.chain(mine.into_keys()).chain((self.log_bytes() > 0).then(|| LOG.to_string())).collect();
        // what an emptied folder still knew of a bucket is not about this one
        let _ = std::fs::remove_file(self.own(KNOWN)?);
        let note = Trying { step: Step::Fill, had, left: BTreeMap::new() };
        keep(&self.own(TRYING)?, &serde_json::to_vec(&note).unwrap_or_default())?;
        self.lists_step(true);
        self.faults.filling.store(true, Relaxed);
        let step = || self.faults.fill_step().map_err(|e| format!("filling {}: {}", self.dir.display(), e));
        let done = step().and_then(|_| packs::start(&self.dir, &theirs.main)).and_then(|_| step()).and_then(|_| self.bring(k, theirs, generation)).and_then(|_| step()).and_then(|_| match crate::spaces::has_manifest(&self.dir) {
            true => Ok(()),
            false => Err(format!("{} holds no space: it has no ontology.yaml", self.shown)),
        });
        self.faults.filling.store(false, Relaxed);
        let Err(e) = done else {
            self.try_ends();
            return Ok(());
        };
        // what is wrong comes first, whether or not the folder is empty again
        match self.empty_again(&note.had) {
            Ok(()) => {
                let more = if note.had.iter().any(|f| f != ".lorefile" && !f.contains('/')) { " This folder has files of its own: give --dir an empty one." } else { "" };
                Err(format!("{}{}", if more.is_empty() { e } else { sentence(&e) }, more))
            }
            Err(why) => Err(format!("{} {} could not be emptied again yet ({}): the next start empties it first.", sentence(&e), self.dir.display(), why)),
        }
    }

    /// The folder as it was before it was being filled: `had` is all that stays. What came is taken out; a
    /// file is moved aside, not deleted, in case somebody put one here since. A process that has run out of
    /// open files may have some again a moment later, so it is tried three times; after that the reason, and
    /// `trying.json` stays, so that the next start empties the folder first.
    fn empty_again(&self, had: &BTreeSet<String>) -> Result<(), String> {
        let mut why = String::new();
        for wait in [0, 50, 250] {
            std::thread::sleep(Duration::from_millis(wait));
            match self.empty_once(had) {
                Ok(()) => {
                    self.try_ends();
                    return Ok(());
                }
                Err(e) => why = e,
            }
        }
        Err(why)
    }

    /// One try. Each step is taken even when one before it failed, and the first that failed is the reason.
    fn empty_once(&self, had: &BTreeSet<String>) -> Result<(), String> {
        // (a test's process that can open nothing at all)
        self.faults.empty_step().map_err(|e| format!("{}: {}", self.dir.display(), e))?;
        let mut first: Option<String> = None;
        let mut note = |path: &Path, done: std::io::Result<()>| {
            if let Err(e) = done.or_else(missing) {
                first.get_or_insert(format!("{}: {}", path.display(), e));
            }
        };
        // first of all, nothing here says what the bucket has
        let known = self.own(KNOWN)?;
        note(&known, std::fs::remove_file(&known));
        let to = self.aside()?;
        let came = match self.here() {
            Ok(h) => h.files,
            Err(e) => {
                note(&self.dir, Err(std::io::Error::other(e)));
                BTreeMap::new()
            }
        };
        // a private file goes with its folder below, unless the folder was here before
        let private_stays = had.contains("private");
        for (at, path) in came.iter().filter(|(at, _)| !had.contains(*at)) {
            match at.starts_with("private/") {
                true if private_stays => note(path, move_to(path, &to.join(at))),
                true => {}
                false => note(path, std::fs::remove_file(path)),
            }
        }
        let log = self.dir.join(".lorefile").join(LOG);
        if !had.contains(LOG) {
            note(&log, std::fs::remove_file(&log));
        }
        match std::fs::read_dir(&self.dir) {
            Err(e) => note(&self.dir, Err(e)),
            Ok(all) => {
                for e in all.flatten().filter(|e| e.file_name() != ".lorefile" && !had.contains(&*e.file_name().to_string_lossy())) {
                    let done = match e.file_name() == ".git" {
                        true => std::fs::remove_dir_all(e.path()),
                        false => move_to(&e.path(), &to.join(e.file_name())),
                    };
                    note(&e.path(), done);
                }
            }
        }
        first.map_or(Ok(()), Err)
    }

    fn differ(&self, what: &str) -> String {
        format!("{} and {} hold two different spaces ({}), and Lorefile puts neither over the other. Start with an empty folder to work on the bucket's space, or with another folder of the bucket for this one.", self.dir.display(), self.shown, what)
    }

    /// Both hold a space: the same one, or one of them is further on. What the two have in common is worked
    /// out, and from there on the folder is like one that was away for a while.
    fn join(&self, k: &mut Known, theirs: &Current) -> Result<(), String> {
        if packs::heads(&self.dir).is_ok_and(|h| h.is_empty()) {
            return Err(self.differ("this folder's has no history yet"));
        }
        self.own_history()?;
        if self.branch()? != theirs.main {
            return Err(self.differ("their main branches have different names"));
        }
        self.all_committed()?;
        let heads = packs::heads(&self.dir)?;
        self.take_packs(&theirs.branches.values().flat_map(|b| b.packs.clone()).collect::<Vec<_>>())?;
        k.current = Current::new(&theirs.space, &theirs.main);
        let before = |a: &str, b: &str| crate::history::current().is_ancestor(&self.dir, a, b);
        let mut over = BTreeSet::new();
        // main first: when it differs, that is the reason, whatever the drafts do
        let mut heads: Vec<(String, String)> = heads.into_iter().collect();
        heads.sort_by_key(|(name, _)| *name != theirs.main);
        for (name, tip) in heads {
            let older = match theirs.branches.get(&name) {
                Some(b) if before(&tip, &b.tip)? => Branch { tip, packs: Vec::new() },
                Some(b) if before(&b.tip, &tip)? => b.clone(),
                Some(_) => return Err(self.differ(&format!("{} went two ways", name))),
                // a draft or a suggestion that is in main by now is over there
                None if ["drafts/", "proposals/"].iter().any(|p| name.starts_with(p)) && before(&tip, theirs.main_tip().unwrap_or_default())? => {
                    over.extend(name.strip_prefix("drafts/").map(|d| format!("draft-reviews/{}.json", d)));
                    Branch { tip, packs: Vec::new() }
                }
                None => continue,
            };
            k.current.branches.insert(name, older);
        }
        self.nobody_new(theirs)?;
        for (at, path) in self.all_fit(self.here()?)? {
            let mine = file_for(&at, &self.print(&path).map_err(|e| format!("reading {}: {}", path.display(), e))?);
            match theirs.files.get(&at) {
                // who may come in is the bucket's to say (`nobody_new`)
                _ if LISTED.contains(&at.as_str()) => self.the_same(k, at, mine, &path)?,
                Some(_) if is_who(&at) => self.the_same(k, at, mine, &path)?,
                Some(f) if *f != mine => return Err(self.differ(&at)),
                None if !over.contains(&at) => {}
                _ => self.the_same(k, at, mine, &path)?,
            }
        }
        k.current.log = self.log_known(theirs)?;
        self.remember(k)?;
        self.settle(k, &mut Moved::default(), Ok(()))
    }

    /// Who is on this folder's own list `at`, and the bucket never heard of.
    fn strangers(&self, theirs: &Current, at: &str) -> Result<Vec<String>, String> {
        let Some(here) = self.at(at)?.and_then(|p| std::fs::read(p).ok()) else { return Ok(Vec::new()) };
        let there = theirs.files.get(at).map(|f| self.fetch(std::slice::from_ref(f))).transpose()?.unwrap_or_default().concat();
        Ok(only_here(&here, &there, &theirs.gone))
    }

    /// Who may come in is the bucket's to say when a folder comes to it: somebody who is only on the folder's
    /// own list could be a person who was removed long ago, or a stranger in a folder somebody sent. They are
    /// not let in, and not dropped without a word either. (Whom the bucket knows to be gone, is.)
    fn nobody_new(&self, theirs: &Current) -> Result<(), String> {
        let (people, tokens) = (self.strangers(theirs, "team.json")?, self.strangers(theirs, "tokens.json")?);
        if people.is_empty() && tokens.is_empty() {
            return Ok(());
        }
        let dir = quoted(&self.dir.to_string_lossy());
        let names = people.iter().cloned().chain(tokens.iter().map(|t| format!("the token {}", t))).collect::<Vec<_>>();
        let commands = people.iter().map(|p| ("team remove", p)).chain(tokens.iter().map(|t| ("token revoke", t))).map(|(op, n)| format!("lorefile {} {} --dir {}", op, quoted(n), dir)).collect::<Vec<_>>();
        Err(format!("{} {} on this folder's own lists and not on the ones in {}, which say who may come in. To start, take them off here: {}  They come back by themselves if another server has them and saves them; add them again only if none does.", listed(&names), if names.len() == 1 { "is" } else { "are" }, self.shown, commands.join(" && ")))
    }

    /// The folder's history is its own and whole, started now if it has none.
    fn own_history(&self) -> Result<(), String> {
        packs::bury(&self.dir);
        if edit::home(&self.dir, &self.dir) == edit::Home::Nowhere {
            edit::init_space_with(&self.dir, &self.dir, "Lorefile", "Start history");
        }
        match edit::home(&self.dir, &self.dir) {
            edit::Home::Own(top) if top == self.dir => {}
            edit::Home::Unreadable(why) => return Err(why),
            h => return Err(format!("--bucket saves the space's history, and here history is {}: give the space a folder that is in no other repository", h.word())),
        }
        if packs::heads(&self.dir)?.is_empty() {
            // begun, and nothing in it yet
            edit::join_history(&self.dir, "Lorefile", "Start history")?;
        }
        packs::whole(&self.dir)
    }

    fn branch(&self) -> Result<String, String> {
        let head = crate::history::current().symbolic_head(&self.dir).ok().and_then(|h| h.strip_prefix("refs/heads/").map(str::to_string));
        head.ok_or_else(|| format!("the folder {} has no branch checked out, and the bucket keeps branches: run git switch main there (or git switch -c with a new name), then start again", self.dir.display()))
    }
}

/// A file or folder, at its new place.
fn move_to(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to.parent().unwrap_or(to)).and_then(|_| std::fs::rename(from, to))
}

/// What is not there any more needs no taking away.
fn missing(e: std::io::Error) -> std::io::Result<()> {
    if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }
}

/// An error, as a sentence that another can follow.
fn sentence(e: &str) -> String {
    match e.trim_end().ends_with(['.', '!', '?']) {
        true => e.trim_end().to_string(),
        false => format!("{}.", e.trim_end()),
    }
}

/// `a, b and c`.
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {}", first.join(", "), last),
    }
}

/// A word as a shell takes it whole, spaces and all.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// The lists, and when somebody was last here.
pub(super) fn is_who(at: &str) -> bool {
    ACCESS.contains(&at) || SEEN.iter().any(|(name, _)| *name == at)
}
