//! Examples on request: the large examples that do not ship inside the binary.
//!
//! The list, `examples.lock` at the repository root, is compiled in: each example's id, counts,
//! address and SHA-256. `lorefile examples add <id>` runs `curl` with fixed arguments to fetch that
//! one file into the cache, checks its SHA-256 against the list, and only then unpacks it as a new
//! read-only space `@<id>` under `<spaces>/.lorefile/examples/<id>/`. A file someone hands over
//! (`add ./file.tar.gz`) goes through the same check with no network. Nothing is fetched unless a
//! person asks for an example by name; the small examples and packs stay inside the binary.
//!
//! What keeps unpacking a downloaded file safe:
//! * the address comes only from the built-in list (a mirror, `LOREFILE_DOWNLOAD_URL`, replaces
//!   the folder, never the file name or the checksum), never from a page request or a file;
//! * the SHA-256 is checked before a single byte is unpacked, and a file that does not match is
//!   deleted: nothing is written;
//! * only folders and plain files are written: an absolute path, `..`, a symlink, a hard link, a
//!   device or anything outside the example's own folder refuses the whole file;
//! * the number of files and the total size are capped; each file is created new (never following
//!   or replacing anything) and never made executable; nothing from the archive is run;
//! * it unpacks into a new folder, renamed into place only when complete and loadable, and never
//!   over an existing space.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::io::{BufRead, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// The list compiled into this binary.
const BUILT_IN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/examples.lock"));

/// A mirror: a folder URL holding the same release files (the npm launcher honours it too).
pub const MIRROR_ENV: &str = "LOREFILE_DOWNLOAD_URL";

const MB: u64 = 1024 * 1024;
/// The largest file `curl` may fetch, whatever an entry says.
const MAX_DOWNLOAD: u64 = 128 * MB;
/// The marker an added example carries: which file it came from, and what it held.
const MARK: &str = ".lorefile-example";

/// `examples.lock`: where the examples repository is, the commit the files were packed from, and
/// one entry per example.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub examples: Vec<Entry>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub entities: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guardrails: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub areas: Option<u64>,
    #[serde(default = "first_format")]
    pub format: u32,
    pub bytes: u64,
    pub url: String,
    /// Absent: not published yet, so nothing offers or fetches it.
    #[serde(default)]
    pub sha256: Option<String>,
}

fn first_format() -> u32 {
    1
}

impl Entry {
    /// The file's name: the address's last part.
    pub fn file(&self) -> &str {
        self.url.rsplit('/').next().unwrap_or("")
    }

    /// Why this binary does not offer it, if it doesn't.
    pub fn not_offered(&self) -> Option<String> {
        if self.sha256.is_none() {
            return Some(format!("{} is not published yet", self.id));
        }
        if self.format > crate::schema::FORMAT {
            return Some(format!(
                "{} needs a newer Lorefile: it is written in format {}, and Lorefile {} reads up to format {}",
                self.id, self.format, env!("CARGO_PKG_VERSION"), crate::schema::FORMAT
            ));
        }
        None
    }

    pub fn offered(&self) -> bool {
        self.not_offered().is_none()
    }

    pub fn size_words(&self) -> String {
        size_words(self.bytes)
    }
}

impl Lock {
    pub fn find(&self, id: &str) -> Option<&Entry> {
        let id = id.trim().trim_start_matches('@');
        self.examples.iter().find(|e| e.id == id)
    }

    /// The examples this binary offers: published, and in a format it reads.
    pub fn offered(&self) -> impl Iterator<Item = &Entry> {
        self.examples.iter().filter(|e| e.offered())
    }
}

pub fn size_words(bytes: u64) -> String {
    let mb = bytes as f64 / MB as f64;
    if mb < 0.1 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MB", mb)
    }
}

/// 1,512
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Read a list and check every entry: ids that are folder- and URL-safe, unique and not the name
/// of an example inside the binary; https addresses ending in a plain `.tar.gz` name; checksums of
/// 64 hex characters; sizes under the download cap.
pub fn parse(text: &str, built_in_names: &[String]) -> Result<Lock, String> {
    let lock: Lock = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
    let mut seen: Vec<&str> = Vec::new();
    for e in &lock.examples {
        let id = e.id.as_str();
        let ok_id = !id.is_empty()
            && id.len() <= 48
            && id.starts_with(|c: char| c.is_ascii_lowercase())
            && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !ok_id {
            return Err(format!("`{}`: an id is lower-case letters, digits and dashes, starting with a letter", id));
        }
        if seen.contains(&id) {
            return Err(format!("`{}` is listed twice", id));
        }
        seen.push(id);
        if built_in_names.iter().any(|n| n == id) {
            return Err(format!("`{}` is the name of an example inside the binary", id));
        }
        if e.title.trim().is_empty() {
            return Err(format!("`{}` has no title", id));
        }
        check_https(&e.url).map_err(|why| format!("`{}`: {}", id, why))?;
        let file = e.file();
        let plain = !file.starts_with('.') && file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if !plain || !(file.ends_with(".tar.gz") || file.ends_with(".tgz")) {
            return Err(format!("`{}`: the address must end in a plain file name ending .tar.gz, not `{}`", id, file));
        }
        if e.bytes == 0 || e.bytes > MAX_DOWNLOAD {
            return Err(format!("`{}`: bytes must be between 1 and {}", id, MAX_DOWNLOAD));
        }
        if let Some(sum) = &e.sha256 {
            if sum.len() != 64 || !sum.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) {
                return Err(format!("`{}`: sha256 is 64 lower-case hex characters", id));
            }
        }
    }
    Ok(lock)
}

/// The list this binary uses: the one compiled in. A debug build (the one `cargo test` runs) also
/// reads `LOREFILE_TEST_EXAMPLES_LOCK`, so tests can list an example served from this machine; a
/// release build has no such door.
pub fn catalogue() -> &'static Lock {
    static C: OnceLock<Lock> = OnceLock::new();
    C.get_or_init(|| {
        let names: Vec<String> = crate::spaces::builtin_names().into_iter().map(|(n, _)| n).collect();
        #[cfg(debug_assertions)]
        if let Some(p) = std::env::var_os("LOREFILE_TEST_EXAMPLES_LOCK") {
            let text = std::fs::read_to_string(&p).unwrap_or_default();
            return parse(&text, &names).unwrap_or_else(|e| {
                eprintln!("warn  {}: {}", PathBuf::from(&p).display(), e);
                Lock::default()
            });
        }
        parse(BUILT_IN, &names).unwrap_or_else(|e| {
            eprintln!("warn  the list of examples built into this binary does not read: {}", e);
            Lock::default()
        })
    })
}

/// Where downloads are kept, beside the npm launcher's binary: `$XDG_CACHE_HOME/lorefile/<version>/examples`,
/// else `~/.cache/…` (`%LOCALAPPDATA%\lorefile\…` on Windows). One download serves every spaces folder.
pub fn cache_dir() -> PathBuf {
    own_cache().unwrap_or_else(|| std::env::temp_dir().join("lorefile").join(env!("CARGO_PKG_VERSION"))).join("examples")
}

/// This version's folder in the user's own cache; none when the environment names no home.
pub fn own_cache() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_CACHE_HOME")
        .or_else(|| if cfg!(windows) { var("LOCALAPPDATA") } else { None })
        .or_else(|| var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| h.join(".cache")))
        .map(|root| root.join("lorefile").join(env!("CARGO_PKG_VERSION")))
}

/// Where a spaces folder keeps the examples added to it. Nothing is created.
pub fn examples_dir(root: &Path) -> PathBuf {
    root.join(".lorefile").join("examples")
}

/// `scheme` and `host` of an address. Refuses spaces, control characters and user info
/// (`https://good@evil/` is evil's address).
fn scheme_host(url: &str) -> Result<(&str, &str), String> {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("the address has a space or a control character in it".into());
    }
    let (scheme, rest) = url.split_once("://").ok_or("the address has no scheme")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err("the address carries a user name".into());
    }
    let host = if authority.starts_with('[') {
        authority.split_inclusive(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.is_empty() {
        return Err("the address has no host".into());
    }
    Ok((scheme, host))
}

/// An address in the list: https only.
pub fn check_https(url: &str) -> Result<(), String> {
    match scheme_host(url)? {
        ("https", _) => Ok(()),
        _ => Err(format!("{} is not an https address", url)),
    }
}

/// A mirror: https, or plain http on this machine only (a test server, a local mirror).
pub fn check_mirror(url: &str) -> Result<(), String> {
    match scheme_host(url)? {
        ("https", _) => Ok(()),
        ("http", "127.0.0.1" | "localhost" | "[::1]") => Ok(()),
        _ => Err(format!("{}={} must be an https address (plain http only on 127.0.0.1)", MIRROR_ENV, url)),
    }
}

/// Where to fetch an entry from: its own address, or the mirror's folder with the same file name.
pub fn address(entry: &Entry) -> Result<String, String> {
    match std::env::var(MIRROR_ENV).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
        None => Ok(entry.url.clone()),
        Some(m) => {
            check_mirror(&m)?;
            Ok(format!("{}/{}", m.trim_end_matches('/'), entry.file()))
        }
    }
}

/// `curl`'s arguments, fixed: no config file, fail on HTTP errors, no URL globbing, https only
/// (redirects too), a connect and a total time limit, a size cap, the output file, the address.
/// Plain http is only ever a mirror on this machine (`check_mirror`), and follows no redirect.
pub fn curl_args(url: &str, out: &Path, max_bytes: u64) -> Vec<OsString> {
    let mut a: Vec<OsString> = ["--disable", "--fail", "--silent", "--show-error", "--globoff", "--location"].iter().map(OsString::from).collect();
    let proto: &[&str] = if url.starts_with("https://") { &["--proto", "=https", "--proto-redir", "=https", "--max-redirs", "10"] } else { &["--proto", "=http", "--max-redirs", "0"] };
    a.extend(proto.iter().map(OsString::from));
    for (k, v) in [("--connect-timeout", "15".to_string()), ("--max-time", "60".to_string()), ("--max-filesize", max_bytes.to_string())] {
        a.push(k.into());
        a.push(v.into());
    }
    a.push("--output".into());
    a.push(out.as_os_str().to_owned());
    a.push("--url".into());
    a.push(url.into());
    a
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{:02x}", b)).collect())
}

/// Why a fetch failed; `offline` when the address could not be reached at all (no network, no
/// curl), so the page and the terminal can say "download it elsewhere and add the file".
#[derive(Debug)]
pub struct FetchError {
    /// The whole sentence, with what to do by hand when the address could not be reached.
    pub message: String,
    /// Just what went wrong, for the page, which shows the `add ./file` line on its own.
    pub reason: String,
    pub offline: bool,
}

fn unique(dir: &Path, tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    dir.join(format!(".{}-{}-{}", tag, std::process::id(), nanos))
}

/// The checked archive for `entry`: the cached file when its checksum still matches, else a fresh
/// download into the cache, kept only when it matches. `say` hears the steps as they happen.
pub fn fetch(entry: &Entry, cache: &Path, say: &mut dyn FnMut(&str)) -> Result<PathBuf, FetchError> {
    let fail = |message: String| FetchError { reason: message.clone(), message, offline: false };
    if let Some(why) = entry.not_offered() {
        return Err(fail(why));
    }
    let want = entry.sha256.clone().unwrap_or_default();
    let cached = cache.join(entry.file());
    if cached.is_file() {
        if sha256_file(&cached).map(|s| s == want).unwrap_or(false) {
            say(&format!("{} is already downloaded ({}) … checked", entry.file(), cached.display()));
            return Ok(cached);
        }
        // a damaged or older copy: fetched again below
        let _ = std::fs::remove_file(&cached);
    }
    std::fs::create_dir_all(cache).map_err(|e| fail(format!("creating {}: {}", cache.display(), e)))?;
    let url = address(entry).map_err(fail)?;
    let tmp = unique(cache, &format!("download-{}", entry.id));
    say(&format!("Downloading {} ({}) …", entry.file(), entry.size_words()));
    let max = entry.bytes.saturating_mul(2).clamp(MB, MAX_DOWNLOAD);
    let ran = std::process::Command::new("curl")
        .args(curl_args(&url, &tmp, max))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .output();
    let by_hand = format!("Download {} yourself (or get the file from someone who has it), then: lorefile examples add ./{}", url, entry.file());
    let out = match ran {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let reason = "downloading needs curl, and curl was not found".to_string();
            return Err(FetchError { message: format!("{}. {}", reason, by_hand), reason, offline: true });
        }
        Err(e) => return Err(fail(format!("could not run curl: {}", e))),
    };
    if !out.status.success() {
        let _ = std::fs::remove_file(&tmp);
        let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let code = out.status.code().unwrap_or(-1);
        let offline = matches!(code, 5 | 6 | 7 | 28 | 35 | 52 | 55 | 56);
        let reason = match code {
            22 => format!("{} answered with an error ({}). Is this release published?", url, said),
            63 => format!("{} is larger than the list says ({}); nothing was kept", url, entry.size_words()),
            _ if offline => format!("could not reach {} ({})", url, said),
            _ => format!("curl could not download {} ({})", url, said),
        };
        let message = if matches!(code, 22 | 63) { reason.clone() } else { format!("{}. {}", reason, by_hand) };
        return Err(FetchError { message, reason, offline });
    }
    let got = sha256_file(&tmp).unwrap_or_default();
    if got != want {
        let _ = std::fs::remove_file(&tmp);
        return Err(fail(format!(
            "the file from {} is not the one this Lorefile expects: its SHA-256 is {}, the list built into Lorefile {} says {}. Nothing was written.",
            url, got, env!("CARGO_PKG_VERSION"), want
        )));
    }
    say("checked");
    std::fs::rename(&tmp, &cached).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(format!("keeping {}: {}", cached.display(), e))
    })?;
    Ok(cached)
}

/// The entry a file someone handed over is, by its SHA-256 (never by its name), with that checksum.
pub fn entry_for_file<'a>(lock: &'a Lock, file: &Path) -> Result<(&'a Entry, String), String> {
    let sum = sha256_file(file).map_err(|e| format!("reading {}: {}", file.display(), e))?;
    match lock.examples.iter().find(|e| e.sha256.as_deref() == Some(sum.as_str())) {
        Some(e) => match e.not_offered() {
            Some(why) => Err(why),
            None => Ok((e, sum)),
        },
        None => Err(format!(
            "{} is not one of the examples this Lorefile knows: its SHA-256 is {}, and no entry in the list built into Lorefile {} has it ({}). Nothing was written.",
            file.display(),
            sum,
            env!("CARGO_PKG_VERSION"),
            match lock.offered().count() {
                0 => "it lists none yet".to_string(),
                n => format!("it lists {}; `lorefile examples` shows them", n),
            }
        )),
    }
}

/// Caps on what one archive may hold.
pub struct Limits {
    /// Folders and files together.
    pub entries: usize,
    /// All files together, unpacked.
    pub bytes: u64,
    /// One file.
    pub file_bytes: u64,
}

/// About seven times the airport example's file count and fifty times its size.
pub const LIMITS: Limits = Limits { entries: 20_000, bytes: 256 * MB, file_bytes: 64 * MB };

#[derive(Debug, Default)]
pub struct Unpacked {
    pub files: usize,
    pub bytes: u64,
}

/// The path inside the example's folder an archive entry names: `None` for the folder itself and
/// for hidden names (`.DS_Store`, `._x` from macOS, `.git`), which are not written. Refuses
/// anything absolute, with `..`, outside `<id>/`, not UTF-8, or with a `\` or `:` in it.
fn inside(path: &Path, id: &str) -> Result<Option<PathBuf>, String> {
    let shown = path.display().to_string();
    let Some(s) = path.to_str() else { return Err(format!("{}: the name is not UTF-8", shown)) };
    if s.contains('\\') || s.contains(':') || s.chars().any(char::is_control) {
        return Err(format!("{}: a name with \\, : or a control character", shown));
    }
    let mut parts: Vec<&str> = Vec::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::Normal(p) => parts.push(p.to_str().unwrap_or("")),
            Component::ParentDir => return Err(format!("{}: a path with .. in it", shown)),
            Component::RootDir | Component::Prefix(_) => return Err(format!("{}: an absolute path", shown)),
        }
    }
    match parts.first() {
        None => Ok(None),
        Some(top) if *top != id => Err(format!("{}: outside the folder {}/", shown, id)),
        Some(_) if parts.iter().any(|p| p.starts_with('.')) => Ok(None),
        Some(_) if parts.len() == 1 => Ok(None),
        Some(_) => Ok(Some(parts[1..].iter().collect())),
    }
}

/// Unpack a checked archive's folder `<id>/` into `into`, a folder that must not exist yet. Only
/// folders and plain files; anything else, or anything over `limits`, refuses the whole archive
/// and removes what was written.
pub fn unpack(archive: &Path, id: &str, into: &Path, limits: &Limits) -> Result<Unpacked, String> {
    std::fs::create_dir(into).map_err(|e| format!("creating {}: {}", into.display(), e))?;
    let r = unpack_into(archive, id, into, limits);
    if r.is_err() {
        let _ = std::fs::remove_dir_all(into);
    }
    r
}

fn unpack_into(archive: &Path, id: &str, into: &Path, limits: &Limits) -> Result<Unpacked, String> {
    let name = archive.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let refuse = |why: String| format!("{} is refused: {}. Nothing was unpacked.", name, why);
    let f = std::fs::File::open(archive).map_err(|e| format!("reading {}: {}", archive.display(), e))?;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(std::io::BufReader::new(f)));
    let mut done = Unpacked::default();
    let mut entries = 0usize;
    for item in ar.entries().map_err(|e| refuse(format!("not a .tar.gz ({})", e)))? {
        let mut e = item.map_err(|e| refuse(format!("not a .tar.gz ({})", e)))?;
        let kind = e.header().entry_type();
        if kind.is_pax_global_extensions() || kind.is_pax_local_extensions() {
            continue; // metadata for the entries around it, applied by the reader
        }
        let path = e.path().map_err(|e| refuse(format!("a name that does not read ({})", e)))?.into_owned();
        if !(kind.is_file() || kind.is_dir()) {
            let what = if kind.is_symlink() {
                "a symlink"
            } else if kind.is_hard_link() {
                "a hard link"
            } else if kind.is_character_special() || kind.is_block_special() {
                "a device"
            } else if kind.is_fifo() {
                "a pipe"
            } else {
                "something that is not a folder or a plain file"
            };
            return Err(refuse(format!("{} is {}; an example holds only folders and plain files", path.display(), what)));
        }
        let Some(rel) = inside(&path, id).map_err(refuse)? else { continue };
        entries += 1;
        if entries > limits.entries {
            return Err(refuse(format!("more than {} files and folders", limits.entries)));
        }
        let target = into.join(&rel);
        if !target.starts_with(into) {
            return Err(refuse(format!("{}: outside the folder", path.display())));
        }
        if kind.is_dir() {
            std::fs::create_dir_all(&target).map_err(|err| refuse(format!("{}: {}", path.display(), err)))?;
            continue;
        }
        let size = e.header().size().map_err(|err| refuse(format!("{}: {}", path.display(), err)))?;
        if size > limits.file_bytes {
            return Err(refuse(format!("{} is larger than {}", path.display(), size_words(limits.file_bytes))));
        }
        if done.bytes + size > limits.bytes {
            return Err(refuse(format!("more than {} unpacked", size_words(limits.bytes))));
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|err| refuse(format!("{}: {}", path.display(), err)))?;
        }
        // created new: never follows a link, never replaces a file (a name twice is refused)
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&target).map_err(|err| {
            if err.kind() == std::io::ErrorKind::AlreadyExists { refuse(format!("{} appears twice", path.display())) } else { refuse(format!("{}: {}", path.display(), err)) }
        })?;
        let n = std::io::copy(&mut (&mut e).take(size), &mut out).map_err(|err| refuse(format!("{}: {}", path.display(), err)))?;
        out.flush().map_err(|err| refuse(format!("{}: {}", path.display(), err)))?;
        done.bytes += n;
        done.files += 1;
    }
    if !(into.join("ontology.yaml").is_file() || into.join("ontology.yml").is_file()) {
        return Err(refuse(format!("it holds no {}/ontology.yaml", id)));
    }
    Ok(done)
}

/// Unpack into a new folder beside `target`, compile it once, then rename it into place. The
/// folder is removed again on any failure. `target` must not exist.
fn unpack_new(entry: &Entry, archive: &Path, target: &Path) -> Result<(Unpacked, Json), String> {
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| format!("creating {}: {}", parent.display(), e))?;
    // a hidden holder, so no server takes the half-made folder for a space; the folder inside it
    // has a plain name, since the loader skips hidden folders
    let holder = unique(parent, &format!("unpack-{}", entry.id));
    std::fs::create_dir(&holder).map_err(|e| format!("creating {}: {}", holder.display(), e))?;
    let r = unpack_held(entry, archive, &holder.join(&entry.id), target);
    let _ = std::fs::remove_dir_all(&holder);
    r
}

fn unpack_held(entry: &Entry, archive: &Path, tmp: &Path, target: &Path) -> Result<(Unpacked, Json), String> {
    let done = unpack(archive, &entry.id, tmp, &LIMITS)?;
    let stats = match crate::load_ontology(tmp) {
        Ok((ont, report)) => crate::spaces::stats_json(&ont, &report),
        Err(e) => return Err(format!("{} does not load: {:#}. Nothing was added.", entry.file(), e)),
    };
    // never over anything: an empty folder in the way would be replaced by a rename
    if std::fs::symlink_metadata(target).is_ok() {
        return Err(format!("{} already exists; nothing was changed", target.display()));
    }
    std::fs::rename(tmp, target).map_err(|e| format!("moving the example into {}: {}", target.display(), e))?;
    Ok((done, stats))
}

/// What `install` did.
#[derive(Debug)]
pub enum Added {
    /// Unpacked now.
    New(PathBuf),
    /// It was already here, from the same file.
    Already(PathBuf),
}

/// The marker an added example carries, if it has one.
fn mark_of(dir: &Path) -> Option<Json> {
    std::fs::read_to_string(dir.join(MARK)).ok().and_then(|t| serde_json::from_str(&t).ok())
}

/// Add a checked archive as the read-only example `<dir>/<id>`. Already there from the same file:
/// nothing to do. An older download of the same example (its marker names another file) is
/// replaced. Any other folder in the way is left alone and the add refused.
pub fn install(entry: &Entry, sha: &str, archive: &Path, dir: &Path) -> Result<Added, String> {
    let target = dir.join(&entry.id);
    if std::fs::symlink_metadata(&target).is_ok() {
        match mark_of(&target) {
            Some(m) if m["sha256"] == sha => return Ok(Added::Already(target)),
            Some(m) if m["id"] == entry.id.as_str() && target.is_dir() && !std::fs::symlink_metadata(&target).map(|t| t.file_type().is_symlink()).unwrap_or(true) => {
                std::fs::remove_dir_all(&target).map_err(|e| format!("removing the older download {}: {}", target.display(), e))?;
            }
            _ => {
                return Err(format!(
                    "{} is in the way and was not made by `lorefile examples add`; nothing was changed. Move it away and add the example again.",
                    target.display()
                ))
            }
        }
    }
    let (_, stats) = unpack_new(entry, archive, &target)?;
    let mark = json!({ "id": entry.id, "file": entry.file(), "sha256": sha, "added": chrono::Utc::now().to_rfc3339(), "stats": stats });
    // written after the rename: a folder without it is never taken for a finished download
    std::fs::write(target.join(MARK), serde_json::to_string_pretty(&mark).unwrap_or_default() + "\n").map_err(|e| format!("writing {}: {}", target.join(MARK).display(), e))?;
    Ok(Added::New(target))
}

/// `--copy-to`: a space of one's own from a checked archive, at a path that must not exist.
pub fn copy_to(entry: &Entry, archive: &Path, target: &Path) -> Result<Unpacked, String> {
    if std::fs::symlink_metadata(target).is_ok() {
        return Err(format!("{} already exists; nothing was changed. Pick a new folder.", target.display()));
    }
    unpack_new(entry, archive, target).map(|(u, _)| u)
}

/// Take an added example out of a spaces folder. Only a folder `install` made (it has the marker);
/// the download stays in the cache for other folders.
pub fn remove(dir: &Path, id: &str) -> Result<PathBuf, String> {
    let id = id.trim().trim_start_matches('@');
    let target = dir.join(id);
    let ours = !id.is_empty() && !id.contains(['/', '\\', '.']) && mark_of(&target).map(|m| m["id"] == id).unwrap_or(false);
    let is_link = std::fs::symlink_metadata(&target).map(|m| m.file_type().is_symlink()).unwrap_or(false);
    if !ours || is_link {
        return Err(format!("no example called {} was added here ({}); `lorefile examples` lists what was", id, dir.display()));
    }
    std::fs::remove_dir_all(&target).map_err(|e| format!("removing {}: {}", target.display(), e))?;
    Ok(target)
}

/// The examples added under `dir` that this binary's list still names with the same file: each
/// entry, its folder, and its picker line as worked out when it was added.
pub fn downloaded<'a>(lock: &'a Lock, dir: &Path) -> Vec<(&'a Entry, PathBuf, Option<Json>)> {
    let mut out = Vec::new();
    for e in lock.offered() {
        let d = dir.join(&e.id);
        let Some(m) = mark_of(&d) else { continue };
        let is_link = std::fs::symlink_metadata(&d).map(|m| m.file_type().is_symlink()).unwrap_or(true);
        if !is_link && m["sha256"].as_str() == e.sha256.as_deref() && (d.join("ontology.yaml").is_file() || d.join("ontology.yml").is_file()) {
            let stats = m.get("stats").filter(|s| s.is_object()).cloned();
            out.push((e, d, stats));
        }
    }
    out
}

/// The page's list: every example this binary offers, added here or not. Built-in ones are spaces
/// already and are not repeated.
pub fn page_list(root: &Path) -> Vec<Json> {
    let lock = catalogue();
    let here: Vec<String> = downloaded(lock, &examples_dir(root)).into_iter().map(|(e, _, _)| e.id.clone()).collect();
    lock.offered()
        .map(|e| {
            json!({
                "id": e.id, "space": format!("@{}", e.id), "title": e.title, "description": e.description,
                "entities": e.entities, "guardrails": e.guardrails, "areas": e.areas,
                "bytes": e.bytes, "size": e.size_words(), "file": e.file(),
                "state": if here.contains(&e.id) { "downloaded" } else { "available" },
            })
        })
        .collect()
}

/// The first-run question's answer.
#[derive(Debug, PartialEq)]
pub enum Choice {
    Blank,
    Starter,
    Example(String),
}

/// Ask the first-run question on `out` and read the answer from `input`: `1`, `2`, `3 <example>`,
/// or an example's name. `examples` are (id, the line shown for it). `None` when the input ends.
pub fn ask(input: &mut dyn BufRead, out: &mut dyn Write, examples: &[(String, String)]) -> Option<Choice> {
    let _ = writeln!(out, "No space here yet. Start with:");
    let _ = writeln!(out, "  1  A blank space");
    let _ = writeln!(out, "  2  The starter (one small example entity with a guardrail and an action)");
    let _ = writeln!(out, "  3  An example to look at:");
    for (id, line) in examples {
        let _ = writeln!(out, "       {:<22}{}", id, line);
    }
    let shown = examples.iter().find(|e| e.0 == "ecommerce").or(examples.first()).map(|e| e.0.as_str()).unwrap_or("ecommerce");
    let _ = writeln!(out, "Type 1, 2, or 3 and an example's name (3 {}).", shown);
    let find = |w: &str| examples.iter().find(|(id, _)| id == w.trim_start_matches('@')).map(|(id, _)| id.clone());
    let mut want_name = false;
    for _ in 0..5 {
        let _ = write!(out, "{}", if want_name { "Which example? " } else { "> " });
        let _ = out.flush();
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let words: Vec<String> = line.split_whitespace().map(|w| w.to_ascii_lowercase()).collect();
        let (head, rest) = match words.as_slice() {
            [] => continue,
            [h, r @ ..] => (h.as_str(), r),
        };
        let picked = match (want_name, head, rest) {
            (false, "1" | "blank", []) => return Some(Choice::Blank),
            (false, "2" | "starter", []) => return Some(Choice::Starter),
            (false, "3", []) => {
                want_name = true;
                continue;
            }
            (_, "3", [name]) => find(name).ok_or(name.clone()),
            (_, name, []) => find(name).ok_or(name.to_string()),
            _ => Err(String::new()),
        };
        match picked {
            Ok(id) => return Some(Choice::Example(id)),
            Err(name) if !name.is_empty() => {
                let _ = writeln!(out, "There is no example called {}. Pick one from the list.", name);
            }
            Err(_) => {
                let _ = writeln!(out, "Type 1, 2, or 3 and an example's name.");
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::net::TcpListener;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-examples-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const ONTOLOGY: &str = "name: tiny\nformat: 5\nversion: 0.1.0\ndescription: A tiny example for the tests.\nareas:\n  - name: Core\n    description: Everything.\n    entities: [Thing]\n";
    const THING: &str = "entities:\n  - entity: Thing\n    description: One thing.\n    properties:\n      id: { type: string, key: true, description: \"The thing's id\" }\n";

    /// (name, kind, link target, body) of one archive entry.
    type Item<'a> = (&'a str, tar::EntryType, &'a str, &'a [u8]);

    /// A raw header with any name and kind, the way a hostile archive would write it.
    fn raw(b: &mut tar::Builder<Vec<u8>>, name: &str, kind: tar::EntryType, link: &str, body: &[u8]) {
        let mut h = tar::Header::new_old();
        {
            let old = h.as_old_mut();
            old.name[..name.len()].copy_from_slice(name.as_bytes());
            old.linkname[..link.len()].copy_from_slice(link.as_bytes());
        }
        h.set_entry_type(kind);
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append(&h, body).unwrap();
    }

    /// A .tar.gz of (name, kind, link target, body) entries.
    fn archive(dir: &Path, file: &str, entries: &[Item]) -> PathBuf {
        let mut b = tar::Builder::new(Vec::new());
        for (name, kind, link, body) in entries {
            raw(&mut b, name, *kind, link, body);
        }
        let tarred = b.into_inner().unwrap();
        let p = dir.join(file);
        let mut gz = flate2::write::GzEncoder::new(std::fs::File::create(&p).unwrap(), flate2::Compression::default());
        gz.write_all(&tarred).unwrap();
        gz.finish().unwrap();
        p
    }

    fn good(dir: &Path, file: &str) -> PathBuf {
        use tar::EntryType::{Directory as D, Regular as F};
        archive(dir, file, &[("tiny/", D, "", b""), ("tiny/ontology.yaml", F, "", ONTOLOGY.as_bytes()), ("tiny/types/thing.yaml", F, "", THING.as_bytes()), ("tiny/._thing.yaml", F, "", b"\0\x05junk")])
    }

    fn entry(url: &str, sha: Option<String>, bytes: u64) -> Entry {
        Entry { id: "tiny".into(), title: "Tiny".into(), description: "A tiny example.".into(), entities: 1, guardrails: None, areas: None, format: 1, bytes, url: url.into(), sha256: sha }
    }

    #[test]
    fn the_built_in_list_reads_and_offers_nothing_until_the_examples_repository_exists() {
        let names: Vec<String> = crate::spaces::builtin_names().into_iter().map(|(n, _)| n).collect();
        let lock = parse(BUILT_IN, &names).expect("examples.lock reads");
        assert!(lock.offered().next().is_none(), "nothing is offered before the examples repository has a release");
        for e in &lock.examples {
            assert!(e.url.starts_with("https://"), "{}", e.url);
        }
    }

    #[test]
    fn the_list_refuses_entries_that_could_point_anywhere() {
        let names = vec!["ecommerce".to_string()];
        let one = |extra: &str| format!("examples:\n  - id: big\n    title: Big\n    entities: 3\n    bytes: 10\n{}", extra);
        let ok = one("    url: https://example.org/rel/lorefile-example-big-1.tar.gz\n    sha256: ");
        assert!(parse(&format!("{}{}\n", ok, "a".repeat(64)), &names).is_ok());
        for (bad, why) in [
            (one("    url: http://example.org/x.tar.gz\n"), "plain http"),
            (one("    url: https://me@example.org/x.tar.gz\n"), "user info"),
            (one("    url: https://example.org/../x.sh\n"), "not a .tar.gz"),
            (one("    url: https://example.org/.x.tar.gz\n"), "hidden file name"),
            (format!("{}{}\n", ok, "A".repeat(64)), "upper-case checksum"),
            (format!("{}{}\n", ok, "a".repeat(63)), "short checksum"),
            (one("    url: https://example.org/x.tar.gz\n    shell: rm -rf /\n"), "an unknown key"),
            (one("    url: https://example.org/x.tar.gz\n").replace("id: big", "id: ecommerce"), "a built-in name"),
            (one("    url: https://example.org/x.tar.gz\n").replace("id: big", "id: ../big"), "a path for an id"),
        ] {
            assert!(parse(&bad, &names).is_err(), "{} should be refused", why);
        }
        let unpublished = parse(&one("    url: https://example.org/x.tar.gz\n"), &names).unwrap();
        assert!(unpublished.offered().next().is_none(), "no sha256: not offered");
        let newer = parse(&format!("{}{}\n    format: 99\n", ok, "a".repeat(64)), &names).unwrap();
        assert!(newer.examples[0].not_offered().unwrap().contains("needs a newer Lorefile"));
    }

    #[test]
    fn curl_runs_with_fixed_arguments_and_https_only() {
        let a: Vec<String> = curl_args("https://example.org/x.tar.gz", Path::new("/c/out"), 2048).iter().map(|s| s.to_string_lossy().to_string()).collect();
        assert_eq!(a[0], "--disable", "the user's .curlrc is not read (it must come first)");
        for want in ["--fail", "--globoff", "--proto", "=https", "--proto-redir", "--max-time", "60", "--max-filesize", "2048"] {
            assert!(a.contains(&want.to_string()), "{} missing from {:?}", want, a);
        }
        assert_eq!(&a[a.len() - 4..], ["--output", "/c/out", "--url", "https://example.org/x.tar.gz"]);
        let local: Vec<String> = curl_args("http://127.0.0.1:7751/x.tar.gz", Path::new("o"), 1).iter().map(|s| s.to_string_lossy().to_string()).collect();
        assert!(local.windows(2).any(|w| w == ["--max-redirs", "0"]), "a local mirror follows no redirect");
        // mirrors: https anywhere, plain http on this machine only
        assert!(check_mirror("https://mirror.example.org/lorefile").is_ok());
        assert!(check_mirror("http://127.0.0.1:7751").is_ok());
        assert!(check_mirror("http://[::1]:7751/").is_ok());
        assert!(check_mirror("http://example.org/").is_err());
        assert!(check_mirror("http://127.0.0.1@example.org/").is_err(), "user info hides the real host");
        assert!(check_mirror("http://127.0.0.1.example.org/").is_err());
        assert!(check_mirror("file:///etc").is_err());
    }

    #[test]
    fn a_good_archive_unpacks_and_hidden_names_stay_behind() {
        let d = scratch("good");
        let a = good(&d, "tiny.tar.gz");
        let into = d.join("out");
        let u = unpack(&a, "tiny", &into, &LIMITS).unwrap();
        assert_eq!(u.files, 2, "the ._ file is not written");
        assert_eq!(std::fs::read_to_string(into.join("types/thing.yaml")).unwrap(), THING);
        assert!(!into.join("._thing.yaml").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(into.join("ontology.yaml")).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0, "nothing unpacked is executable");
        }
        assert!(unpack(&a, "tiny", &into, &LIMITS).is_err(), "never into a folder that exists");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn archives_that_reach_outside_or_hold_links_or_devices_are_refused_whole() {
        use tar::EntryType::{Block, Char, Fifo, Link, Regular as F, Symlink};
        let d = scratch("evil");
        let base: Item = ("tiny/ontology.yaml", F, "", ONTOLOGY.as_bytes());
        let cases: Vec<(&str, Vec<Item>, &str)> = vec![
            ("dotdot", vec![base, ("tiny/../../escaped.yaml", F, "", b"x")], ".."),
            ("absolute", vec![base, ("/tmp/lorefile-escaped.yaml", F, "", b"x")], "absolute"),
            ("outside", vec![base, ("other/x.yaml", F, "", b"x")], "outside"),
            ("symlink", vec![base, ("tiny/types", Symlink, "/etc", b""), ("tiny/types/x.yaml", F, "", b"x")], "symlink"),
            ("hardlink", vec![base, ("tiny/passwd", Link, "/etc/passwd", b"")], "hard link"),
            ("char", vec![base, ("tiny/null", Char, "", b"")], "device"),
            ("block", vec![base, ("tiny/disk", Block, "", b"")], "device"),
            ("fifo", vec![base, ("tiny/pipe", Fifo, "", b"")], "pipe"),
            ("backslash", vec![base, ("tiny/..\\..\\x.yaml", F, "", b"x")], "\\"),
            ("twice", vec![base, ("tiny/ontology.yaml", F, "", b"name: other\n")], "twice"),
            ("no-manifest", vec![("tiny/types/thing.yaml", F, "", THING.as_bytes())], "no tiny/ontology.yaml"),
        ];
        for (tag, entries, why) in cases {
            let a = archive(&d, &format!("{}.tar.gz", tag), &entries);
            let into = d.join(format!("out-{}", tag));
            let err = unpack(&a, "tiny", &into, &LIMITS).expect_err(tag);
            assert!(err.contains(why), "{}: {}", tag, err);
            assert!(!into.exists(), "{}: what was written is removed again", tag);
        }
        assert!(!d.join("escaped.yaml").exists() && !Path::new("/tmp/lorefile-escaped.yaml").exists());
        // not an archive at all
        std::fs::write(d.join("junk.tar.gz"), b"not gzip").unwrap();
        assert!(unpack(&d.join("junk.tar.gz"), "tiny", &d.join("out-junk"), &LIMITS).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_file_count_and_the_size_are_capped() {
        use tar::EntryType::Regular as F;
        let d = scratch("caps");
        let a = good(&d, "tiny.tar.gz");
        let few = Limits { entries: 1, bytes: 1 << 20, file_bytes: 1 << 20 };
        assert!(unpack(&a, "tiny", &d.join("o1"), &few).unwrap_err().contains("more than 1 files"));
        let small = Limits { entries: 100, bytes: 1 << 20, file_bytes: 10 };
        assert!(unpack(&a, "tiny", &d.join("o2"), &small).unwrap_err().contains("larger than"));
        let big = vec![0u8; 4096];
        let b = archive(&d, "big.tar.gz", &[("tiny/ontology.yaml", F, "", ONTOLOGY.as_bytes()), ("tiny/a.csv", F, "", &big), ("tiny/b.csv", F, "", &big)]);
        let total = Limits { entries: 100, bytes: 6000, file_bytes: 5000 };
        assert!(unpack(&b, "tiny", &d.join("o3"), &total).unwrap_err().contains("unpacked"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn install_never_overwrites_and_remove_takes_only_what_it_added() {
        let d = scratch("install");
        let a = good(&d, "tiny.tar.gz");
        let sha = sha256_file(&a).unwrap();
        let e = entry("https://example.org/tiny.tar.gz", Some(sha.clone()), 100);
        let dir = d.join("spaces/.lorefile/examples");
        // a folder someone else made is left alone
        std::fs::create_dir_all(dir.join("tiny")).unwrap();
        std::fs::write(dir.join("tiny/mine.txt"), "keep me").unwrap();
        assert!(install(&e, &sha, &a, &dir).unwrap_err().contains("in the way"));
        assert_eq!(std::fs::read_to_string(dir.join("tiny/mine.txt")).unwrap(), "keep me");
        assert!(remove(&dir, "tiny").is_err(), "remove takes only an added example");
        assert!(dir.join("tiny/mine.txt").exists());
        std::fs::remove_dir_all(dir.join("tiny")).unwrap();

        match install(&e, &sha, &a, &dir).unwrap() {
            Added::New(p) => assert_eq!(p, dir.join("tiny")),
            other => panic!("{:?}", other),
        }
        assert!(matches!(install(&e, &sha, &a, &dir).unwrap(), Added::Already(_)));
        let lock = Lock { examples: vec![e.clone()], ..Default::default() };
        let here = downloaded(&lock, &dir);
        assert_eq!(here.len(), 1);
        let stats = here[0].2.clone().expect("the picker line worked out when it was added");
        assert_eq!((stats["types"].as_u64(), stats["ok"].as_bool()), (Some(1), Some(true)), "{}", stats);
        // a copy of one's own: never onto a path that exists, even an empty folder
        std::fs::create_dir_all(d.join("taken")).unwrap();
        assert!(copy_to(&e, &a, &d.join("taken")).is_err());
        assert_eq!(std::fs::read_dir(d.join("taken")).unwrap().count(), 0);
        copy_to(&e, &a, &d.join("mine")).unwrap();
        assert!(d.join("mine/types/thing.yaml").is_file() && !d.join("mine").join(MARK).exists());
        assert!(remove(&dir, "../tiny").is_err() && remove(&dir, "").is_err());
        remove(&dir, "@tiny").unwrap();
        assert!(!dir.join("tiny").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_handed_over_file_is_matched_by_its_checksum_not_its_name() {
        let d = scratch("byfile");
        let a = good(&d, "lorefile-example-tiny-9.9.9.tar.gz");
        let sha = sha256_file(&a).unwrap();
        let lock = Lock { examples: vec![entry("https://example.org/lorefile-example-tiny-9.9.9.tar.gz", Some(sha.clone()), 100)], ..Default::default() };
        assert_eq!(entry_for_file(&lock, &a).unwrap().1, sha);
        // one byte changed: not in the list, whatever it is called
        let mut bytes = std::fs::read(&a).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        std::fs::write(d.join("lorefile-example-tiny-9.9.9-copy.tar.gz"), &bytes).unwrap();
        let err = entry_for_file(&lock, &d.join("lorefile-example-tiny-9.9.9-copy.tar.gz")).unwrap_err();
        assert!(err.contains("not one of the examples") && err.contains("Nothing was written"), "{}", err);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Serve `body` for every request on 127.0.0.1:`port` until `count` requests were answered.
    fn serve(port: u16, body: Vec<u8>, count: usize) -> std::thread::JoinHandle<Vec<String>> {
        let l = TcpListener::bind(("127.0.0.1", port)).expect("a free test port");
        std::thread::spawn(move || {
            let mut seen = Vec::new();
            for s in l.incoming().take(count) {
                let mut s = s.unwrap();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                seen.push(String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string());
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(&body);
            }
            seen
        })
    }

    #[test]
    fn fetch_downloads_with_curl_checks_the_checksum_and_keeps_only_a_match() {
        if std::process::Command::new("curl").arg("--version").output().is_err() {
            eprintln!("skipped: no curl here");
            return;
        }
        let d = scratch("fetch");
        let a = good(&d, "src.tar.gz");
        let bytes = std::fs::read(&a).unwrap();
        let sha = sha256_file(&a).unwrap();
        let cache = d.join("cache");
        let e = entry("http://127.0.0.1:7751/tiny.tar.gz", Some(sha.clone()), bytes.len() as u64);
        let server = serve(7751, bytes.clone(), 1);
        let mut said = Vec::new();
        let got = fetch(&e, &cache, &mut |s| said.push(s.to_string())).unwrap();
        assert_eq!(got, cache.join("tiny.tar.gz"));
        assert_eq!(sha256_file(&got).unwrap(), sha);
        assert_eq!(server.join().unwrap(), vec!["GET /tiny.tar.gz HTTP/1.1".to_string()]);
        assert!(said.iter().any(|s| s == "checked"), "{:?}", said);
        // the second time it is the cached copy, checked again, with no request
        let again = fetch(&e, &cache, &mut |_| {}).unwrap();
        assert_eq!(again, got);

        // a server that sends other bytes: refused, and nothing is kept
        let tampered = entry("http://127.0.0.1:7752/other.tar.gz", Some(sha.clone()), bytes.len() as u64);
        let mut evil = bytes.clone();
        evil[10] ^= 0xff;
        let server = serve(7752, evil, 1);
        let err = fetch(&tampered, &cache, &mut |_| {}).unwrap_err();
        server.join().unwrap();
        assert!(!err.offline && err.message.contains("is not the one this Lorefile expects"), "{}", err.message);
        assert!(!cache.join("other.tar.gz").exists());
        assert!(std::fs::read_dir(&cache).unwrap().filter_map(|x| x.ok()).all(|x| !x.file_name().to_string_lossy().starts_with(".download")), "no half file is left");

        // nobody listening: offline, with the address and the `add ./file` line
        let nobody = entry("http://127.0.0.1:7753/gone.tar.gz", Some(sha), bytes.len() as u64);
        let err = fetch(&nobody, &cache, &mut |_| {}).unwrap_err();
        assert!(err.offline, "{}", err.message);
        assert!(err.message.contains("lorefile examples add ./gone.tar.gz"), "{}", err.message);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_first_run_question_takes_a_number_or_a_name() {
        let list = vec![("ecommerce".to_string(), "12 entities   built in".to_string()), ("airport".to_string(), "1,512 entities   download · 0.6 MB".to_string())];
        let run = |typed: &str| {
            let mut out = Vec::new();
            let c = ask(&mut Cursor::new(typed.as_bytes().to_vec()), &mut out, &list);
            (c, String::from_utf8(out).unwrap())
        };
        assert_eq!(run("1\n").0, Some(Choice::Blank));
        assert_eq!(run("starter\n").0, Some(Choice::Starter));
        assert_eq!(run("3 airport\n").0, Some(Choice::Example("airport".into())));
        assert_eq!(run("@ecommerce\n").0, Some(Choice::Example("ecommerce".into())));
        let (c, said) = run("3\nnope\necommerce\n");
        assert_eq!(c, Some(Choice::Example("ecommerce".into())));
        assert!(said.contains("Which example?") && said.contains("no example called nope"), "{}", said);
        let (c, said) = run("");
        assert_eq!(c, None, "the input ended: nothing is chosen");
        assert!(said.contains("1,512 entities   download · 0.6 MB"), "{}", said);
    }

    #[test]
    fn sizes_and_counts_read_like_the_spec() {
        assert_eq!(size_words(700_000), "0.7 MB");
        assert_eq!(size_words(40_000), "40 KB");
        assert_eq!(thousands(1512), "1,512");
        assert_eq!(thousands(12), "12");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }
}
