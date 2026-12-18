//! A workspace kept in a bucket (slice B, `specs/2026-12-18-workspace-in-a-bucket.md`): one company's spaces in one
//! folder of the bucket, each saving by itself.
//!
//! ```text
//! gs://restaurant/acme/
//!   current.json                    the first space, as a bucket of one space keeps it, with the workspace's people,
//!                                   tokens and connections, and "spaces.json": the list of the others
//!   spaces/5d2f0a…/current.json     another space, as a bucket of one space keeps it, with none of those
//! ```
//!
//! Each space is a `Book`: #110's order of things, once per space. On a server the books share one lock (decision 11),
//! as a read of one space reads the spaces it builds on. A request saves one space (decision 12); the first space's
//! `current.json` carries the lists and the list of spaces, so a change to who may come in, a new space and a save in
//! the first space go in with one swap of that file. A folder that is one space, as before workspaces, is a workspace
//! of one space here (`alone`), and nothing changes for it.

use super::*;

/// What a save that would change two spaces says (decision 12).
const TWO: &str = "This would change two spaces at once, and a workspace kept in a bucket saves one space at a time, so nothing was saved. Make the change in each space by itself.";

/// Makes the bucket of a folder inside the workspace's: `""` for the first space, `"spaces/<number>/"` for another.
type Maker = Arc<dyn Fn(&str) -> Box<dyn Bucket> + Send + Sync>;

/// What `spaces.json` says: the first space's id; each space with its folder in the bucket (none for the first, which is
/// at the address's own), its name and its state; and the folders of spaces deleted for good, never used again.
///
/// ```json
/// { "first": "acme",
///   "spaces": { "acme": {}, "client-globex": { "folder": "spaces/5d2f0a1b2c3d4e5f", "name": "Client Globex" },
///               "launch": { "folder": "spaces/…", "state": "branch", "by": "Sam" },
///               "old-client": { "folder": "spaces/…", "state": "archived" } },
///   "retired": ["spaces/0011223344556677"] }
/// ```
///
/// A key or a state this Lorefile doesn't know makes the list unreadable, so nothing it says is passed over: who sees a
/// space may hang on it.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Spaces {
    pub first: String,
    #[serde(default)]
    pub spaces: BTreeMap<String, Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired: Vec<String>,
}

/// One space on the list.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    /// Where it is in the bucket: `spaces/<number>`. None for the first space; none, too, for a space the request that
    /// makes it lists before its folder is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The name it is shown by, when it isn't its id: a rename changes this, never the id or the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "State::is_live")]
    pub state: State,
    /// Whose branch it is on, for a space in `State::Branch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

use super::super::{Listed, Listing, State};

/// Whether a space's id can be one: as a folder of spaces names its spaces.
fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 60 && crate::spaces::slug(id) == id && id.starts_with(|c: char| c.is_ascii_alphabetic())
}

/// Whether a folder of the bucket can be a space's: `spaces/` and 16 small hex digits.
fn folder_ok(f: &str) -> bool {
    f.strip_prefix("spaces/").is_some_and(|n| n.len() == 16 && n.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
}

/// Whether a name a space is shown by, or a person's name, can be one: a line of at most 60 characters.
fn words_ok(w: &str) -> bool {
    !w.trim().is_empty() && w.chars().count() <= 60 && !w.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

impl Spaces {
    /// A list with the first space alone.
    fn of(first: &str) -> Spaces {
        Spaces { first: first.to_string(), spaces: BTreeMap::from([(first.to_string(), Entry::default())]), retired: Vec::new() }
    }

    /// The list, once each id is a space's and each folder one of the bucket's: it comes from outside.
    fn read(bytes: &[u8]) -> Result<Spaces, String> {
        let mut s: Spaces = serde_json::from_slice(bytes).map_err(|e| format!("its list of spaces can't be read: a newer Lorefile may have written it ({})", e))?;
        s.spaces.entry(s.first.clone()).or_default();
        let bad = s.spaces.keys().find(|id| !id_ok(id)).map(|id| format!("the id {}", id.escape_debug()));
        let folders: Vec<&String> = s.spaces.values().filter_map(|e| e.folder.as_ref()).chain(&s.retired).collect();
        let bad = bad.or_else(|| folders.iter().find(|f| !folder_ok(f)).map(|f| format!("the folder {}", f.escape_debug())));
        let bad = bad.or_else(|| s.spaces.iter().find(|(_, e)| e.name.as_ref().is_some_and(|n| !words_ok(n)) || e.by.as_ref().is_some_and(|b| !words_ok(b)) || (e.state == State::Branch) != e.by.is_some()).map(|(id, _)| format!("{} with a name, a state or a person it can't have", id)));
        let first_moved = s.spaces.get(&s.first).is_some_and(|e| e.folder.is_some());
        let twice = { let mut f = folders.clone(); f.sort(); f.windows(2).any(|w| w[0] == w[1]) };
        match bad {
            Some(what) => Err(format!("its list of spaces names {}, which can't be one of Lorefile's", what)),
            None if first_moved => Err("its list of spaces gives the first space a folder, and the first space is at the address's own".into()),
            None if twice => Err("its list of spaces names one folder twice".into()),
            None => Ok(s),
        }
    }

    /// The spaces in folders of their own, by id.
    fn others(&self) -> BTreeMap<&String, &String> {
        self.spaces.iter().filter_map(|(id, e)| Some((id, e.folder.as_ref()?))).collect()
    }
}

/// A number nobody else has, for a space's folder in the bucket: never one the list has, or had.
fn new_folder(list: &Spaces) -> Result<String, String> {
    loop {
        let mut n = [0u8; 8];
        getrandom::getrandom(&mut n).map_err(|e| e.to_string())?;
        let f = format!("spaces/{}", n.iter().map(|b| format!("{:02x}", b)).collect::<String>());
        if !list.retired.contains(&f) && !list.others().values().any(|o| **o == f) {
            return Ok(f);
        }
    }
}

/// The first space's id while the bucket has no list: the last part of the address (`gs://restaurant/acme` → `acme`).
fn first_id_of(bucket: &str, folder: &str) -> String {
    let last = folder.trim_end_matches('/').rsplit('/').next().filter(|l| !l.is_empty()).unwrap_or(bucket);
    match crate::spaces::slug(last) {
        s if id_ok(&s) => s,
        _ => "ontology".into(),
    }
}

/// The spaces in a workspace's folder: each folder in it that holds one, by its name.
fn space_folders(dir: &Path) -> BTreeSet<String> {
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
    all.filter(|e| crate::spaces::has_manifest(&e.path())).filter_map(|e| e.file_name().to_str().filter(|n| !n.starts_with('.')).map(str::to_string)).collect()
}

/// What a folder's notes say of the bucket it is a working copy of.
fn known_bucket(dir: &Path) -> Option<String> {
    super::super::kept_in(dir)
}

/// Another space of the workspace, open here.
struct Other {
    folder: String,
    book: Arc<Book>,
}

/// A workspace kept in a bucket, or one space alone as before workspaces: what a server with `--bucket` keeps.
pub struct Home {
    /// The folder the server was started on.
    dir: PathBuf,
    shown: String,
    /// The folder is one space, as before workspaces (decision 9): it is all this server serves.
    alone: bool,
    gate: Arc<RwLock<()>>,
    /// The first space: where a bucket of one space keeps it, with the lists of who may come in.
    first: Book,
    first_id: String,
    others: RwLock<BTreeMap<String, Other>>,
    maker: Maker,
    /// The workspace's folder for this server alone (a workspace's; none for a space alone, whose book has it).
    _mine: Option<std::fs::File>,
}

impl Drop for Home {
    fn drop(&mut self) {
        // the books first: they let go of their folders
        std::mem::take(&mut *self.others.write().unwrap_or_else(|e| e.into_inner()));
        if !self.alone {
            crate::rules::forget_alone(&self.dir);
        }
    }
}

impl Home {
    /// The folder `dir` and the bucket at `address` (`gs://restaurant/hr`), made one. A folder that is one space is
    /// that space, as before workspaces; any other folder, an empty one too, is a workspace's working copy: the first
    /// space in `<id>/`, each other space the bucket lists in a folder of its own, and every space in the folder that
    /// the bucket hasn't yet goes into it.
    pub fn open(dir: &Path, address: &str) -> Result<Home, String> {
        Home::open_with(dir, address, &google::Opening::new(None))
    }

    /// [`Home::open`], for one of the many workspaces a server opens (#115): the spaces opened with one `opening` share
    /// its connections to Google, and the pass the app lends, if it lends one. Dropping the `Home` closes what it keeps
    /// open, the folders' locks, and the folder is free for another.
    pub fn open_with(dir: &Path, address: &str, opening: &google::Opening) -> Result<Home, String> {
        let (bucket, folder) = google::address(address)?;
        // with a pass the app lends, there is no key file to look for
        if !opening.lends() {
            google::key_is_elsewhere(dir)?;
        }
        let shown = format!("gs://{}/{}", bucket, folder).trim_end_matches('/').to_string();
        let first_id = first_id_of(&bucket, &folder);
        let opening = opening.clone();
        let maker: Maker = Arc::new(move |sub: &str| Box::new(google::Google::open(&bucket, &format!("{}{}", folder, sub), &opening)) as Box<dyn Bucket>);
        Home::laid_out(dir, shown, first_id, maker)
    }

    /// One space alone, on a bucket of a test's: the space keeps its lists, as before workspaces.
    #[cfg(test)]
    pub(in crate::bucket) fn with(dir: &Path, shown: String, bucket: Box<dyn Bucket>) -> Result<Home, String> {
        Home::with_faults(dir, shown, bucket, Faults::from_env())
    }

    #[cfg(test)]
    pub(in crate::bucket) fn with_faults(dir: &Path, shown: String, bucket: Box<dyn Bucket>, faults: Faults) -> Result<Home, String> {
        let first = Book::with_faults(dir, shown.clone(), bucket, faults)?;
        let maker: Maker = Arc::new(|_: &str| -> Box<dyn Bucket> { unreachable!("a space alone opens no other") });
        Ok(Home { dir: first.dir.clone(), shown, alone: true, gate: first.gate.clone(), first, first_id: String::new(), others: RwLock::default(), maker, _mine: None })
    }

    /// A workspace on the stand-in bucket of a test, as `open` lays it out.
    #[cfg(test)]
    pub(in crate::bucket) fn on_stand_in(dir: &Path, url: &str, folder: &str) -> Result<Home, String> {
        let (url, f) = (url.to_string(), folder.to_string());
        let maker: Maker = Arc::new(move |sub: &str| Box::new(google::Google::at(&url, &format!("{}{}", f, sub))) as Box<dyn Bucket>);
        Home::laid_out(dir, format!("gs://restaurant/{}", folder.trim_end_matches('/')), first_id_of("restaurant", folder), maker)
    }

    fn laid_out(dir: &Path, shown: String, first_id: String, maker: Maker) -> Result<Home, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {}", dir.display(), e))?;
        let dir = edit::canon(dir);
        if crate::spaces::has_manifest(&dir) {
            let first = Book::shaped(&dir, shown.clone(), maker(""), Faults::from_env(), Shape::alone())?;
            return Ok(Home { dir, shown, alone: true, gate: first.gate.clone(), first, first_id, others: RwLock::default(), maker, _mine: None });
        }
        if let Some(other) = known_bucket(&dir).filter(|b| *b != shown) {
            return Err(format!("{} is the working copy of {}, not of {}: give --dir an empty folder", dir.display(), other, shown));
        }
        let mine = take_folder(&dir)?;
        // its spaces read each other, and nothing beside the workspace
        crate::rules::alone(&dir);
        let opened = Home::workspace(&dir, &shown, first_id, maker, mine);
        if opened.is_err() {
            crate::rules::forget_alone(&dir);
        }
        opened
    }

    fn workspace(dir: &Path, shown: &str, first_id: String, maker: Maker, mine: std::fs::File) -> Result<Home, String> {
        let first_id = Home::first_of(dir, &maker, first_id)?;
        // the folder says whose working copy it is, so a command in a terminal keeps off it (`refuse_elsewhere`), and
        // which space is first: also while a first fill that was cut off is put right
        keep(&crate::spaces::own_path(dir, KNOWN).map_err(|e| e.to_string())?, &serde_json::to_vec(&json!({ "bucket": shown, "workspace": true, "first": first_id })).unwrap_or_default())?;
        let gate: Arc<RwLock<()>> = Arc::default();
        let first = Book::shaped(&dir.join(&first_id), shown.to_string(), maker(""), Faults::from_env(), Shape { lists: Lists::At(dir.to_path_buf()), gate: gate.clone() })?;
        let home = Home { dir: dir.to_path_buf(), shown: shown.to_string(), alone: false, gate, first, first_id, others: RwLock::default(), maker, _mine: Some(mine) };
        {
            let _alone = home.gate.write().unwrap_or_else(|e| e.into_inner());
            let mut fk = locked(&home.first.known);
            home.learn(&mut fk, &|_| {}, true)?;
        }
        Ok(home)
    }

    /// Which space is first: what this folder's list says, else the bucket's, else the address's last part. An empty
    /// bucket and a folder of spaces: the one named so, else the first by name.
    fn first_of(dir: &Path, maker: &Maker, by_address: String) -> Result<String, String> {
        if let Ok(bytes) = std::fs::read(dir.join(".lorefile").join(SPACES)) {
            return Spaces::read(&bytes).map(|s| s.first).map_err(|e| format!("{}: {}", dir.display(), e));
        }
        let b = maker("");
        match ask(&*b, CURRENT)? {
            Some(bytes) => {
                let named = serde_json::from_slice::<Json>(&bytes).ok().and_then(|c| c["files"][SPACES].as_str().filter(|f| file_ok(f)).map(str::to_string));
                match named {
                    Some(file) => {
                        let list = ask(&*b, &file)?.filter(|l| is_whole(&file, l)).ok_or_else(|| format!("the bucket's list of spaces ({}) is not there whole", file))?;
                        Spaces::read(&list).map(|s| s.first)
                    }
                    None => Ok(by_address),
                }
            }
            None => {
                let here = space_folders(dir);
                Ok(if here.is_empty() || here.contains(&by_address) { by_address } else { here.into_iter().next().unwrap_or_default() })
            }
        }
    }

    // --- what the server asks -------------------------------------------------------------------

    /// A request that only reads: with the bucket's news in for the space it is in, the spaces that space builds on,
    /// and the first space (the lists and the list of spaces). `space`: the space the request names, if it is known.
    pub fn read_in<T>(&self, space: Option<&str>, moved: &dyn Fn(Moved), run: impl FnOnce(Moved) -> T) -> T {
        if self.alone {
            return self.first.read(moved, run);
        }
        let mut seen = self.first.look(LOOK, moved);
        if self.new_on_the_list() {
            seen |= self.learn_now(moved);
        }
        for b in self.books_for(space) {
            seen |= b.look(LOOK, moved);
        }
        let _shared = self.gate.read().unwrap_or_else(|e| e.into_inner());
        run(seen)
    }

    /// Somebody shows a sign-in this server doesn't know: it may be one that another server made a moment ago.
    pub fn look_soon(&self, moved: &dyn Fn(Moved)) -> Moved {
        self.first.look_soon(moved)
    }

    /// An app's sign-in, or a Sign out: the lists are the first space's.
    pub fn access<T>(&self, moved: &dyn Fn(Moved), run: impl FnOnce(Moved) -> T) -> T {
        self.first.access(moved, run)
    }

    /// Somebody signs in: the lists are the first space's.
    pub fn sign_in<T>(&self, moved: &dyn Fn(Moved), run: impl FnOnce(bool) -> T) -> T {
        self.first.sign_in(moved, run)
    }

    /// A request that may write: answered with the bucket's news in, saved, and only then given back. It saves one
    /// space (decision 12): the one it changed, with one swap of that space's `current.json`; a change to who may come
    /// in, or a new space, with one swap of the first space's. When somebody saved the same thing first, the folder
    /// goes back and it is answered again. An error in words when it was not saved; then the folder is as it was.
    ///
    /// Every space's news comes in first, and every space can go back: a save also writes down what AIs read in each
    /// space (0.4.23), which is no change of a space's own. Those counts go into the bucket with that space's next look.
    pub fn write<T>(&self, moved: &dyn Fn(Moved), mut run: impl FnMut(Moved) -> T) -> Result<T, String> {
        if self.alone {
            return self.first.write(moved, run);
        }
        // it was silent the last time: ask before anybody who reads has to wait for this
        if self.first.problem().is_some() {
            self.first.bucket.get(CURRENT, None, LOOK_LIMIT).map_err(|e| self.first.down(e)).inspect_err(|e| self.first.say(Some(e.clone())))?;
        }
        let _alone = self.gate.write().unwrap_or_else(|e| e.into_inner());
        let mut seen = Moved::default();
        for again in 0..TRIES {
            // who may come in, and which spaces there are; then the request's space and what it builds on
            let mut fk = locked(&self.first.known);
            seen |= self.first.settle_and_tell(&mut fk, moved)?;
            seen |= self.learn(&mut fk, moved, true)?;
            let books = self.books_for(None);
            let mut ks: Vec<MutexGuard<'_, Known>> = books.iter().map(|b| locked(&b.known)).collect();
            for (b, k) in books.iter().zip(ks.iter_mut()) {
                seen |= b.settle_and_tell(k, moved)?;
            }
            self.first.begins(&fk.current, Step::All)?;
            for (b, k) in books.iter().zip(ks.iter()) {
                b.begins(&k.current, Step::All)?;
            }
            let before = space_folders(&self.dir);
            let told = crate::events::mark();
            let out = super::super::inside(|| {
                let out = run(seen);
                // decided suggestions move out of the way with a save, once there are enough of them (0.4.24)
                for d in std::iter::once(&self.first.dir).chain(books.iter().map(|b| &b.dir)) {
                    crate::proposals::settled::tidy(d);
                }
                out
            });
            // what it changed: a new space, the first space or the lists, another space
            let known: BTreeSet<String> = self.others.read().unwrap_or_else(|e| e.into_inner()).keys().cloned().chain([self.first_id.clone()]).collect();
            let made: Vec<String> = space_folders(&self.dir).into_iter().filter(|id| !before.contains(id) && !known.contains(id)).collect();
            // (what AIs read is counted in every space, and is no change of one)
            let own = |c: &Changes, also: &dyn Fn(&str) -> bool| !c.branches.is_empty() || c.log || !c.cant.is_empty() || c.files.keys().any(|f| f != USAGE && !also(f));
            let first_space = self.first.changes(&fk.current).is_ok_and(|c| own(&c, &of_workspace));
            let changed: Vec<usize> = (0..books.len()).filter(|i| books[*i].changes(&ks[*i].current).is_ok_and(|c| own(&c, &|_| false))).collect();
            // a space the request listed (its state, its name) and didn't make
            let unmade = self.list().map(|l| l.spaces.iter().any(|(id, e)| e.folder.is_none() && *id != l.first && !made.contains(id))).unwrap_or(false);
            let done: Result<bool, Stop> = match (made.len() + changed.len() + first_space as usize, made.first(), changed.first()) {
                _ if unmade => Err(Stop::Said("This was not saved: it lists a space whose folder it didn't make.".into())),
                (n, _, _) if n > 1 => Err(Stop::Said(TWO.into())),
                (_, Some(id), _) => self.make_book(id).map_err(Stop::Said).and_then(|_| self.first.save(&mut fk, How::Request { pack: again == 0 })),
                (_, _, Some(&i)) => self.lists_unmoved(&fk).and_then(|_| books[i].save(&mut ks[i], How::Request { pack: again == 0 })),
                _ => self.first.save(&mut fk, How::Request { pack: again == 0 }),
            };
            let stop = match done {
                Ok(swept) => {
                    for b in &books {
                        b.try_ends();
                    }
                    // what the request left in the lists (when somebody was last here) and in the other spaces (what AIs
                    // read) goes into the bucket with the next look there
                    self.first.try_ends();
                    if swept {
                        moved(Moved { space: false, access: true });
                    }
                    if !made.is_empty() {
                        moved(Moved { space: true, access: false });
                    }
                    return Ok(out);
                }
                Err(stop) => stop,
            };
            drop(out);
            // every space this try began on goes back, and a space it made is made no more here
            self.unmake(&made);
            let mut back = self.first.go_back(&mut fk, false);
            for (b, k) in books.iter().zip(ks.iter_mut()) {
                back = back.and(b.go_back(k, false));
            }
            let all = Moved { space: true, access: true };
            moved(all);
            crate::events::back_to(told);
            seen |= all;
            back.inspect_err(|e| self.first.say(Some(e.clone())))?;
            if let Stop::Said(why) = stop {
                return Err(why);
            }
            drop((fk, ks));
            pause(AGAIN);
        }
        Err(OTHERS.into())
    }

    /// Settings > Storage.
    pub fn json(&self) -> Json {
        let mut j = self.first.json();
        let others = self.others.read().unwrap_or_else(|e| e.into_inner());
        if j["problem"].is_null() {
            j["problem"] = others.values().find_map(|o| o.book.problem()).map(Json::String).unwrap_or(Json::Null);
        }
        j["spaces"] = json!(1 + others.len());
        if let Some(more) = self.elsewhere_too() {
            j["note"] = json!(more);
        }
        j
    }

    /// What the program's first lines say.
    #[cfg_attr(not(feature = "cli"), allow(dead_code))]
    pub fn line(&self) -> String {
        let n = 1 + self.others.read().unwrap_or_else(|e| e.into_inner()).len();
        let spaces = if self.alone { String::new() } else { format!(", a workspace of {} space{}", n, if n == 1 { "" } else { "s" }) };
        let more = self.elsewhere_too().map(|m| format!("\n        {}", m)).unwrap_or_default();
        format!("{}{}{}", self.first.line(), spaces, more)
    }

    /// The page's cookie name ends with this: one for all the servers of a bucket, whatever port each is on, and one
    /// for every space of its workspace.
    pub fn mark(&self) -> String {
        self.first.mark()
    }

    /// A folder that is one space, on a bucket that lists more: how to serve them all (decision 9).
    fn elsewhere_too(&self) -> Option<String> {
        if !self.alone {
            return None;
        }
        let list = Spaces::read(&std::fs::read(self.dir.join(".lorefile").join(SPACES)).ok()?).ok()?;
        let n = 1 + list.others().len();
        (n > 1).then(|| format!("{} holds {} spaces, and this server's folder holds the first one. To serve all of them, start it on an empty folder: lorefile serve --dir <empty folder> --bucket {}", self.shown, n, self.shown))
    }

    // --- the spaces here ----------------------------------------------------------------------

    /// The other spaces a request in `space` reads or writes: that space and the spaces it builds on, but the first;
    /// every other space when the request names none.
    fn books_for(&self, space: Option<&str>) -> Vec<Arc<Book>> {
        let others = self.others.read().unwrap_or_else(|e| e.into_inner());
        let Some(id) = space else { return others.values().map(|o| o.book.clone()).collect() };
        let bases = crate::compose::base_dirs(&self.dir.join(id));
        let ids: BTreeSet<String> = std::iter::once(id.to_string()).chain(bases.iter().filter_map(|d| d.file_name()?.to_str().map(str::to_string))).collect();
        ids.iter().filter_map(|id| others.get(id)).map(|o| o.book.clone()).collect()
    }

    /// The list of spaces, as this folder has it (the first space brings it in with its news).
    fn list(&self) -> Result<Spaces, String> {
        match std::fs::read(self.dir.join(".lorefile").join(SPACES)) {
            Ok(bytes) => Spaces::read(&bytes).map_err(|e| format!("{}: {}", self.shown, e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Spaces::of(&self.first_id)),
            Err(e) => Err(format!("reading the list of spaces: {}", e)),
        }
    }

    fn write_list(&self, list: &Spaces) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?;
        keep(&crate::spaces::own_path(&self.dir, SPACES).map_err(|e| e.to_string())?, &[text, b"\n".to_vec()].concat())
    }

    /// Whether the list and the spaces open here differ (a space made or deleted elsewhere): cheap, nothing locked for
    /// long.
    fn new_on_the_list(&self) -> bool {
        let Ok(list) = self.list() else { return false };
        let others = self.others.read().unwrap_or_else(|e| e.into_inner());
        let listed = list.others();
        listed.len() != others.len() || listed.iter().any(|(id, f)| others.get(*id).is_none_or(|o| o.folder != **f))
    }

    /// `learn`, from a read: with the folder to itself for as long.
    fn learn_now(&self, moved: &dyn Fn(Moved)) -> Moved {
        let _alone = self.gate.write().unwrap_or_else(|e| e.into_inner());
        let mut fk = locked(&self.first.known);
        self.learn(&mut fk, moved, false).inspect_err(|e| self.first.say(Some(e.clone()))).unwrap_or_default()
    }

    /// The spaces the list names are open here, each in a folder of its own, filled from the bucket a few at a time.
    /// `making`: a space in the folder that the bucket doesn't list goes into it (Part 3). The folder is this
    /// server's alone while it runs.
    fn learn(&self, fk: &mut Known, moved: &dyn Fn(Moved), making: bool) -> Result<Moved, String> {
        let mut seen = Moved::default();
        let list = self.list()?;
        if list.first != self.first_id {
            return Err(format!("{} lists {} as its first space, and this folder has {} there: start the server with an empty folder", self.shown, list.first, self.first_id));
        }
        // listed and not open here; open and listed at another folder of the bucket (a space whose id somebody else made
        // first), or listed no more (deleted for good): closed, and its folder moved aside
        let listed = list.others();
        let to_open: Vec<(String, String)> = {
            let mut others = self.others.write().unwrap_or_else(|e| e.into_inner());
            let stale: Vec<String> = others.iter().filter(|(id, o)| listed.get(*id).is_none_or(|f| **f != o.folder)).map(|(id, _)| id.clone()).collect();
            for id in &stale {
                others.remove(id);
            }
            drop(others);
            for id in &stale {
                self.aside(id)?;
            }
            if !stale.is_empty() {
                seen.space = true;
            }
            let others = self.others.read().unwrap_or_else(|e| e.into_inner());
            listed.iter().filter(|(id, _)| !others.contains_key(id.as_str())).map(|(id, f)| (id.to_string(), f.to_string())).collect()
        };
        for some in to_open.chunks(4) {
            let opened: Vec<Result<Book, String>> = std::thread::scope(|s| {
                let going: Vec<_> = some.iter().map(|(id, folder)| s.spawn(move || self.open_book(id, folder))).collect();
                going.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("opening a space stopped by itself".into()))).collect()
            });
            let mut others = self.others.write().unwrap_or_else(|e| e.into_inner());
            for ((id, folder), book) in some.iter().zip(opened) {
                others.insert(id.clone(), Other { folder: folder.clone(), book: Arc::new(book?) });
                seen.space = true;
            }
        }
        if making {
            let others: BTreeSet<String> = self.others.read().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect();
            for id in space_folders(&self.dir).into_iter().filter(|id| *id != self.first_id && !others.contains(id)) {
                self.make_and_list(fk, moved, &id)?;
                seen.space = true;
            }
        }
        if seen.space {
            moved(Moved { space: true, access: false });
        }
        Ok(seen)
    }

    /// A listed space, opened in its folder here: filled from the bucket when it is empty. A folder of another space
    /// of that id (one that lost a race for it) is moved aside first.
    fn open_book(&self, id: &str, folder: &str) -> Result<Book, String> {
        let shown = format!("{}/{}", self.shown, folder);
        let dir = self.dir.join(id);
        if known_bucket(&dir).is_some_and(|b| b != shown) {
            self.aside(id)?;
        }
        Book::shaped(&dir, shown, (self.maker)(&format!("{}/", folder)), Faults::from_env(), Shape { lists: Lists::None, gate: self.gate.clone() })
    }

    /// Part 3, step 1: the new space's first save, into a new folder of the bucket; it goes on the list here, and into
    /// the bucket with the first space's next save (step 2).
    fn make_book(&self, id: &str) -> Result<(), String> {
        if !id_ok(id) {
            return Err(format!("{} can't be a space's id in a bucket: letters, digits and dashes, starting with a letter", id));
        }
        let mut list = self.list()?;
        if list.spaces.get(id).is_some_and(|e| e.folder.is_some()) || id == list.first {
            return Err(format!("{} is a space of this workspace already", id));
        }
        let folder = new_folder(&list)?;
        let book = self.open_book(id, &folder)?;
        // (a request may have listed it already, with its state, before its folder was made)
        list.spaces.entry(id.to_string()).or_default().folder = Some(folder.clone());
        self.write_list(&list)?;
        self.others.write().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), Other { folder, book: Arc::new(book) });
        Ok(())
    }

    /// A space that was in the folder and not in the bucket, made and listed, with no request to answer again: the
    /// first space's save is tried until it goes in. A space of that id somebody made first elsewhere wins, and this
    /// one is moved aside.
    fn make_and_list(&self, fk: &mut Known, moved: &dyn Fn(Moved), id: &str) -> Result<(), String> {
        // a folder whose notes say it is in the bucket already (a start that stopped between the two steps) keeps
        // its folder there
        let was = known_bucket(&self.dir.join(id)).and_then(|b| b.strip_prefix(&format!("{}/", self.shown)).map(str::to_string)).filter(|f| folder_ok(f));
        let folder = match was {
            Some(f) => f,
            None => new_folder(&self.list()?)?,
        };
        let book = Arc::new(self.open_book(id, &folder)?);
        for _ in 0..TRIES {
            self.first.settle_and_tell(fk, moved)?;
            let mut list = self.list()?;
            match list.spaces.get(id).and_then(|e| e.folder.as_ref()) {
                Some(f) if *f == folder => {
                    self.others.write().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), Other { folder, book });
                    return Ok(());
                }
                Some(_) => {
                    drop(book);
                    self.aside(id)?;
                    crate::notice(&format!("Bucket  {} was made on another server a moment before this one, which is moved aside", id));
                    return Ok(());
                }
                None => {}
            }
            self.first.begins(&fk.current, Step::All)?;
            list.spaces.entry(id.to_string()).or_default().folder = Some(folder.clone());
            let done = self.write_list(&list).map_err(Stop::Said).and_then(|_| self.first.save(fk, How::Left { alone: false }));
            match done {
                Ok(_) => self.first.try_ends(),
                Err(stop) => {
                    self.first.go_back(fk, false)?;
                    if let Stop::Said(why) = stop {
                        return Err(why);
                    }
                    pause(AGAIN);
                }
            }
        }
        Err(OTHERS.into())
    }

    /// Spaces a request made, made no more here: their books closed and their folders moved aside.
    fn unmake(&self, made: &[String]) {
        for id in made {
            self.others.write().unwrap_or_else(|e| e.into_inner()).remove(id);
            if let Err(e) = self.aside(id) {
                crate::notice(&format!("Bucket  {}", e));
            }
        }
    }

    /// The folder of the space `id`, moved aside into `.lorefile/bucket/kept-<time>/`: never deleted.
    fn aside(&self, id: &str) -> Result<(), String> {
        let from = self.dir.join(id);
        if std::fs::symlink_metadata(&from).is_err() {
            return Ok(());
        }
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        let mut n = 1;
        let to = loop {
            let to = crate::spaces::own_path(&self.dir, &format!("bucket/kept-{}-{}/{}", stamp, n, id)).map_err(|e| e.to_string())?;
            if std::fs::symlink_metadata(&to).is_err() {
                break to;
            }
            n += 1;
        };
        std::fs::create_dir_all(to.parent().unwrap_or(&self.dir)).and_then(|_| std::fs::rename(&from, &to)).map_err(|e| format!("moving {} aside to {}: {}", from.display(), to.display(), e))?;
        crate::notice(&format!("Bucket  {} is not the bucket's space of that name; it was moved aside to {}", from.display(), to.display()));
        Ok(())
    }

    /// Decision 5: right before another space's swap, the lists this request was answered with are still the bucket's.
    /// Somebody removed on another server meanwhile is refused when the request is answered again.
    fn lists_unmoved(&self, fk: &Known) -> Result<(), Stop> {
        let bytes = match self.first.bucket.get(CURRENT, fk.generation, LOOK_LIMIT) {
            Ok(Got::File { bytes, .. }) => bytes,
            // unchanged; or the bucket doesn't answer now, which the save finds out for itself
            Ok(Got::Same) | Err(_) => return Ok(()),
            Ok(Got::Nothing) => return Err(Stop::Said(format!("This was not saved: {} has no current.json any more.", self.shown))),
        };
        let Some(who) = Who::read(&bytes) else { return Err(Stop::Moved) };
        let ours: BTreeMap<&str, &String> = ACCESS.iter().filter_map(|at| Some((*at, fk.current.files.get(*at)?))).collect();
        let theirs: BTreeMap<&str, &String> = who.files.iter().filter(|(at, _)| ACCESS.contains(at)).map(|(at, f)| (*at, f)).collect();
        if ours == theirs && who.gone == fk.current.gone { Ok(()) } else { Err(Stop::Moved) }
    }
}

// --- what the other parts of Lorefile ask of a workspace's list ----------------------------------------------------

/// What a request that doesn't save says when it would change the list.
#[cfg_attr(not(test), allow(dead_code))] // for rename, archive, spaces on a branch and delete (the access lane)
const ONLY_IN_A_SAVE: &str = "the list of a workspace kept in a bucket changes only inside a request that saves";

/// The workspace's first space, as the working copy's own note says; `None` when `root` is no workspace kept in a bucket.
#[cfg_attr(not(test), allow(dead_code))] // for rename, archive, spaces on a branch and delete (the access lane)
fn first_here(root: &Path) -> Option<String> {
    let note: Json = serde_json::from_slice(&std::fs::read(root.join(".lorefile").join(KNOWN)).ok()?).ok()?;
    (note["workspace"] == true).then(|| note["first"].as_str().map(str::to_string)).flatten()
}

/// The list as the working copy `root` has it; `None` when it is no workspace kept in a bucket.
#[cfg_attr(not(test), allow(dead_code))] // for rename, archive, spaces on a branch and delete (the access lane)
fn list_at(root: &Path) -> Result<Option<Spaces>, String> {
    let Some(first) = first_here(root) else { return Ok(None) };
    match std::fs::read(root.join(".lorefile").join(SPACES)) {
        Ok(bytes) => Spaces::read(&bytes).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Some(Spaces::of(&first))),
        Err(e) => Err(format!("reading the list of spaces: {}", e)),
    }
}

#[cfg_attr(not(test), allow(dead_code))] // for rename, archive, spaces on a branch and delete (the access lane)
fn put_list(root: &Path, list: &Spaces) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?;
    // what goes out passes what comes in
    Spaces::read(&text)?;
    keep(&crate::spaces::own_path(root, SPACES).map_err(|e| e.to_string())?, &[text, b"\n".to_vec()].concat())
}

/// Each space of the workspace kept in a bucket whose working copy is `root`, with its name and state; `None` when
/// `root` is none (a plain folder, or a space alone in a bucket), and the caller keeps these where it does elsewhere.
#[cfg_attr(not(test), allow(dead_code))] // for rename, archive, spaces on a branch and delete (the access lane)
pub(crate) fn listed(root: &Path) -> Option<Vec<Listed>> {
    let list = list_at(root).ok()??;
    Some(list.spaces.iter().map(|(id, e)| Listed { id: id.clone(), name: e.name.clone(), state: e.state, by: e.by.clone(), first: *id == list.first }).collect())
}

/// Change how the space `id` is listed (its name, its state, whose branch it is on), inside a request that saves: the
/// change goes into the bucket with that request's save, with one swap of the first space's `current.json`, and a
/// clash with another server answers the request again. A space this request is making may be listed before its folder
/// is made. Nothing moves in the bucket.
#[cfg_attr(not(test), allow(dead_code))] // for rename, archive, spaces on a branch and delete (the access lane)
pub(crate) fn relist(root: &Path, id: &str, change: impl FnOnce(&mut Listing)) -> Result<(), String> {
    if !super::super::writing() {
        return Err(ONLY_IN_A_SAVE.into());
    }
    let mut list = list_at(root)?.ok_or_else(|| format!("{} is no workspace kept in a bucket", root.display()))?;
    if !id_ok(id) {
        return Err(format!("{} can't be a space's id in a bucket", id));
    }
    let e = list.spaces.entry(id.to_string()).or_default();
    let mut l = Listing { name: e.name.clone(), state: e.state, by: e.by.clone() };
    change(&mut l);
    (e.name, e.state, e.by) = (l.name, l.state, l.by);
    put_list(root, &list)
}

/// Delete the space `id` for good, inside a request that saves: it leaves the list, and its folder in the bucket is never
/// used again (`retired`). Only an archived space, and never the first. Its files stay in the bucket, to be taken away by
/// a step of their own; every server closes it, and moves its folder here aside, with its next look.
#[cfg_attr(not(test), allow(dead_code))] // for rename, archive, spaces on a branch and delete (the access lane)
pub(crate) fn unlist(root: &Path, id: &str) -> Result<(), String> {
    if !super::super::writing() {
        return Err(ONLY_IN_A_SAVE.into());
    }
    let mut list = list_at(root)?.ok_or_else(|| format!("{} is no workspace kept in a bucket", root.display()))?;
    if id == list.first {
        return Err(format!("{} is the workspace's first space, which keeps its people, tokens and connections: it can't be deleted", id));
    }
    match list.spaces.get(id) {
        Some(e) if e.state == State::Archived => {}
        Some(_) => return Err(format!("{} is not archived: archive it first, then delete it", id)),
        None => return Err(format!("no space named '{}'", id)),
    }
    if let Some(folder) = list.spaces.remove(id).and_then(|e| e.folder) {
        list.retired.push(folder);
    }
    put_list(root, &list)
}

/// A file of the bucket, asked for patiently; `None` when there is none.
fn ask(b: &dyn Bucket, name: &str) -> Result<Option<Vec<u8>>, String> {
    let began = Instant::now();
    let mut wait = Duration::from_millis(150);
    loop {
        match b.get(name, None, DOWN) {
            Ok(Got::File { bytes, .. }) => return Ok(Some(bytes)),
            Ok(_) => return Ok(None),
            Err(Fail::Busy(_) | Fail::Unreachable(_)) if began.elapsed() + wait < START => pause(wait),
            Err(Fail::Busy(e) | Fail::Unreachable(e)) => return Err(format!("the bucket can't be reached ({})", e)),
            Err(Fail::Refused(e)) => return Err(format!("the bucket can't be used: {}", e)),
            Err(Fail::Moved) => return Ok(None),
        }
        wait = (wait * 2).min(Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_of_spaces_from_outside_names_only_spaces_and_folders_of_lorefiles() {
        let good = json!({ "first": "acme", "spaces": { "acme": { "name": "Acme Co" }, "client-globex": { "folder": "spaces/5d2f0a1b2c3d4e5f", "name": "Client Globex" }, "acme-dev": { "folder": "spaces/a8137c0011223344", "state": "archived" }, "launch": { "folder": "spaces/0123456789abcdef", "state": "branch", "by": "Sam" } }, "retired": ["spaces/ffeeddccbbaa9988"] });
        let read = Spaces::read(good.to_string().as_bytes()).unwrap();
        assert_eq!(read.others().len(), 3);
        assert_eq!(serde_json::to_value(&read).unwrap(), good, "written back as it was read");
        let entry = |k: &str, v: Json| {
            let mut bad = good.clone();
            bad["spaces"][k] = v;
            bad
        };
        let folder = |f: &str| json!({ "folder": f });
        let bads = [
            entry("../x", folder("spaces/1111111111111111")),
            entry("Globex", folder("spaces/1111111111111111")),
            entry("x", folder("spaces/../../etc")),
            entry("x", folder("spaces/5D2F0A1B2C3D4E5F")),
            entry("x", folder("main/5d2f0a1b2c3d4e5f")),
            entry("x", folder("spaces/5d2f")),
            entry("acme", folder("spaces/0011223344556677")),
            entry("y", folder("spaces/a8137c0011223344")),
            entry("y", folder("spaces/ffeeddccbbaa9988")),
            entry("y", json!({ "folder": "spaces/1111111111111111", "state": "deleted" })),
            entry("y", json!({ "folder": "spaces/1111111111111111", "state": "branch" })),
            entry("y", json!({ "folder": "spaces/1111111111111111", "by": "Sam" })),
            entry("y", json!({ "folder": "spaces/1111111111111111", "name": "a\nb" })),
            entry("y", json!({ "folder": "spaces/1111111111111111", "areas": {} })),
        ];
        for bad in bads {
            assert!(Spaces::read(bad.to_string().as_bytes()).is_err(), "{}", bad);
        }
        let mut later = good.clone();
        later["deleting"] = json!(["x"]);
        assert!(Spaces::read(later.to_string().as_bytes()).unwrap_err().contains("newer Lorefile"));
        assert!(Spaces::read(br#"{ "first": "../x", "spaces": {} }"#).is_err());
        assert_eq!(first_id_of("restaurant", "acme/"), "acme");
        assert_eq!(first_id_of("restaurant", "teams/Acme Co/"), "acme-co");
        assert_eq!(first_id_of("restaurant", ""), "restaurant");
    }
}
