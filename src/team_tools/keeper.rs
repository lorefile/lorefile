//! The keys of a team's other tools (specs/2027-01-01-team-tools-open-source.md, Part 2): typed on the page and locked on
//! this server's disk, or given by the server's environment, which then names the address they go to as well.
//!
//! A locked key is tied to one place (`Place`): the workspace, the entry's name, its address and where it signs in are part
//! of the lock, so the same text in another entry or at another address doesn't open. The lock's own key comes from
//! `LOREFILE_LOCK_KEY_FILE` or `LOREFILE_LOCK_KEY`, else Lorefile makes one on first use, in `.lorefile/lock.key`. It is
//! never kept in a bucket, so a server with one has to be given it. An app that runs Lorefile inside it may bring a lock of
//! its own (`TeamToolsLock`).

use super::bytes::{b64, b64_decode};
use super::outside::Doors;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// A key, a secret or a token in the clear. It has no way to be printed: what shows it says so.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: String) -> Secret {
        Secret(s)
    }

    /// The thing itself, to send it to the one server it is for.
    pub fn open(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("(a key)")
    }
}

/// Where a key belongs, and the only place its locked text opens.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub ws: String,
    pub name: String,
    pub address: String,
    /// Where a client secret is sent to be traded for a token; empty for a key.
    pub sign_in: String,
}

impl Place {
    /// What the lock is tied to. Never changed: a key locked before would not open any more, here or in an app that runs
    /// Lorefile inside it. (A door for changing things will start `lorefile-team-tool-change:v1:`.)
    pub fn tie(&self) -> String {
        // (an address holds no space)
        let sign_in = if self.sign_in.is_empty() { String::new() } else { format!(" {}", self.sign_in) };
        format!("lorefile-team-tool:v1:{}:{}:{}{}", self.ws, self.name, self.address, sign_in)
    }
}

/// What the server gives at its start.
pub const LOCK_KEY: &str = "LOREFILE_LOCK_KEY";
pub const LOCK_KEY_FILE: &str = "LOREFILE_LOCK_KEY_FILE";
/// What every key given from outside is named with: nothing else of the server's environment can be named on the page.
pub const GIVEN: &str = "LOREFILE_MCP_";
/// The lock's own key, when Lorefile made it (`signin`).
pub const LOCK_FILE: &str = "lock.key";
/// A lock's key is this long at least, as `openssl rand -base64 32` makes one.
const LOCK_KEY_MIN: usize = 32;

/// One setting of the server's environment.
#[cfg(not(test))]
fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// The same for the unit tests, which share one process: what a test set on its own thread.
#[cfg(test)]
fn var(name: &str) -> Option<String> {
    SET.with(|s| s.borrow().get(name).cloned()).filter(|v| !v.trim().is_empty())
}

#[cfg(test)]
thread_local! {
    pub static SET: std::cell::RefCell<std::collections::HashMap<String, String>> = Default::default();
}

/// A setting, or what the file holds that `<name>_FILE` names, as Docker's secrets do. Err: why the file can't be read,
/// never with anything of it.
fn var_or_file(name: &str, name_file: &str) -> Result<Option<String>, String> {
    if let Some(at) = var(name_file) {
        let text = std::fs::read_to_string(at.trim()).map_err(|e| format!("the file {} names can't be read ({})", name_file, plain(&e)))?;
        return Ok(Some(text.trim().to_string()).filter(|t| !t.is_empty()));
    }
    Ok(var(name).map(|t| t.trim().to_string()))
}

/// What went wrong with a file, without its name.
fn plain(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::NotFound => "it isn't there",
        std::io::ErrorKind::PermissionDenied => "this server's user may not read it",
        std::io::ErrorKind::InvalidData => "it isn't text",
        _ => "the read failed",
    }
}

/// The open-source lock: AES-256-GCM, with the lock's key from outside or from `.lorefile/lock.key`.
pub struct OwnLock {
    root: PathBuf,
    /// The lists are kept in a bucket, so a key made here would be on this computer alone.
    bucket: bool,
}

/// Where the lock's key is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Outside,
    Beside,
}

impl OwnLock {
    pub fn new(root: &Path, bucket: bool) -> OwnLock {
        OwnLock { root: root.to_path_buf(), bucket }
    }

    /// The lock's key as it is now. None: nobody gave one, and none was made yet.
    fn text(&self) -> Result<Option<(String, From)>, String> {
        let long = |t: String, from: &str| if t.chars().count() >= LOCK_KEY_MIN { Ok(t) } else { Err(format!("{} is too short for a lock's key: {} characters at least (openssl rand -base64 32 makes a good one)", from, LOCK_KEY_MIN)) };
        if let Some(t) = var_or_file(LOCK_KEY, LOCK_KEY_FILE)? {
            return Ok(Some((long(t, if var(LOCK_KEY_FILE).is_some() { "the file LOREFILE_LOCK_KEY_FILE names" } else { LOCK_KEY })?, From::Outside)));
        }
        if var(LOCK_KEY_FILE).is_some() {
            return Err(format!("the file {} names is empty", LOCK_KEY_FILE));
        }
        if self.bucket {
            return Ok(None);
        }
        match crate::signin::place(&self.root, LOCK_FILE, false).read() {
            Ok(t) => Ok(Some((long(t.trim().to_string(), ".lorefile/lock.key")?, From::Beside))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!(".lorefile/lock.key can't be read ({})", plain(&e))),
        }
    }

    /// The same, made when there is none.
    fn text_or_new(&self) -> Result<String, String> {
        if let Some((t, _)) = self.text()? {
            return Ok(t);
        }
        if self.bucket {
            return Err(NOT_IN_A_BUCKET.into());
        }
        // two at once would each make one, and the keys locked with the first would not open
        let _held = crate::bucket::list_lock(&self.root, "lock-key.lock")?;
        if let Some((t, _)) = self.text()? {
            return Ok(t);
        }
        let made = crate::oauth::random(32).ok_or("the operating system gave no random bytes for the lock's key")?;
        let at = crate::signin::place(&self.root, LOCK_FILE, true);
        let path = at.to_write().map_err(|e| format!("the lock's key can't be saved ({})", plain(&e)))?;
        crate::oauth::write_private(&path, &format!("{}\n", made)).map_err(|e| format!("the lock's key can't be saved ({})", plain(&e)))?;
        Ok(made)
    }

    fn key(text: &str) -> Result<LessSafeKey, String> {
        let mut h = Sha256::new();
        h.update(b"lorefile-lock-key:v1:");
        h.update(text.as_bytes());
        Ok(LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &h.finalize()).map_err(|_| "the lock's key can't be used")?))
    }

    /// Lock `secret` for the one place `tie` says.
    pub fn lock(&self, tie: &str, secret: &str) -> Result<String, String> {
        let key = OwnLock::key(&self.text_or_new()?)?;
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::getrandom(&mut nonce).map_err(|_| "the operating system gave no random bytes")?;
        let mut text = secret.as_bytes().to_vec();
        key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(tie.as_bytes()), &mut text).map_err(|_| "the key can't be locked")?;
        Ok(format!("1:{}", b64(&[&nonce[..], &text[..]].concat())))
    }

    /// Open what `lock` gave for the same place.
    pub fn unlock(&self, tie: &str, locked: &str) -> Result<String, String> {
        let Some((text, _)) = self.text()? else { return Err("the lock's key is gone".into()) };
        let mut all = locked.strip_prefix("1:").and_then(b64_decode).filter(|b| b.len() > NONCE_LEN).ok_or("its locked key can't be read")?;
        let mut sealed = all.split_off(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(&all).map_err(|_| "its locked key can't be read")?;
        let open = OwnLock::key(&text)?.open_in_place(nonce, Aad::from(tie.as_bytes()), &mut sealed).map_err(|_| "the lock's key is another one now, or this was changed by hand")?;
        String::from_utf8(open.to_vec()).map_err(|_| "its locked key can't be read".into())
    }

    /// Whether a typed key can be locked here, and where the lock's key is from. Err: what to do first.
    pub fn ready(&self) -> Result<Option<From>, String> {
        match self.text()? {
            Some((_, from)) => Ok(Some(from)),
            None if self.bucket => Err(NOT_IN_A_BUCKET.into()),
            None => Ok(None),
        }
    }
}

/// A server's own lock, which needs no word on whose it is: `tie` says it.
impl super::places::TeamToolsLock for OwnLock {
    fn lock(&self, _workspace: &str, tie: &str, key: &str) -> Result<String, String> {
        OwnLock::lock(self, tie, key)
    }

    fn unlock(&self, _workspace: &str, tie: &str, locked: &str) -> Result<String, String> {
        OwnLock::unlock(self, tie, locked)
    }
}

/// What the page says when keys were typed here and the lock's own key isn't there any more.
pub const LOST: &str = "The lock's key is gone: .lorefile/lock.key isn't there, so no key typed here can be opened, and no tool that needs one works. Put that file back from a backup, or type each key again";

/// Why no key can be typed on a server that keeps its lists in a bucket and was given no lock's key.
pub const NOT_IN_A_BUCKET: &str = "This server keeps its lists in a bucket, and the lock's key is never kept there. Set LOREFILE_LOCK_KEY_FILE (or LOREFILE_LOCK_KEY) where the server starts, the same on every server that uses this bucket, then type the key";

/// Why an owner in an app can't name a key the server's environment holds: it is the app's, not theirs.
pub const NOT_IN_AN_APP: &str = "A key the server holds can't be used here. Type the key itself";

/// The name of a key the server gives, as the owner typed it: `ACME_QA`, or the whole `LOREFILE_MCP_ACME_QA`.
pub fn given_name(typed: &str) -> Result<String, String> {
    let t = typed.trim();
    let n = t.strip_prefix(GIVEN).unwrap_or(t);
    let fine = (1..=60).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') && !["_FILE", "_ADDRESS", "_SIGN_IN"].iter().any(|e| n.ends_with(e));
    if fine { Ok(n.to_string()) } else { Err(format!("The name is capital letters, digits and _, like ACME_QA for {}ACME_QA.", GIVEN)) }
}

/// A key the server's environment gives, when it is given for this very address (and, for a client secret, this sign-in):
/// otherwise somebody on the page could name it in an entry with an address of their own, and receive it.
pub fn given(doors: &Doors, name: &str, address: &str, sign_in: &str) -> Result<Secret, String> {
    if doors.typed_only {
        return Err(NOT_IN_AN_APP.into());
    }
    let full = format!("{}{}", GIVEN, given_name(name)?);
    let for_it = |end: &str, is: &str, what: &str| -> Result<(), String> {
        let at = var(&format!("{}{}", full, end)).ok_or_else(|| format!("{}{} isn't set where this server starts: it says {}", full, end, what))?;
        // (a sign-in is a public address, an entry's own may be an allowed one)
        let at = if end == "_ADDRESS" { doors.entry(&at) } else { doors.public(&at) }.map_err(|e| format!("{}{} can't be used: {}", full, end, e))?;
        if at == is { Ok(()) } else { Err(format!("{} is for another address, which {}{} names", full, full, end)) }
    };
    for_it("_ADDRESS", address, "which address the key is for")?;
    if !sign_in.is_empty() {
        for_it("_SIGN_IN", sign_in, "where the secret is sent")?;
    }
    let key = var_or_file(&full, &format!("{}_FILE", full))?.ok_or_else(|| format!("neither {} nor {}_FILE is set where this server starts", full, full))?;
    Ok(Secret::new(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    pub fn set(k: &str, v: &str) {
        SET.with(|s| s.borrow_mut().insert(k.into(), v.into()));
    }

    fn unset(k: &str) {
        SET.with(|s| s.borrow_mut().remove(k));
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lorefile-keeper-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn place(ws: &str, name: &str, address: &str) -> String {
        Place { ws: ws.into(), name: name.into(), address: address.into(), sign_in: String::new() }.tie()
    }

    #[test]
    fn a_secret_is_never_printed() {
        assert_eq!(format!("{:?}", Some(Secret::new("made-up-word".into()))), "Some((a key))");
    }

    /// To the letter: what was locked before opens with this text alone (an app's own records, and every later version).
    #[test]
    fn what_a_lock_is_tied_to_never_changes() {
        let p = Place { ws: "acme".into(), name: "acme-mongodb".into(), address: "https://mcp.acme.example/mcp".into(), sign_in: String::new() };
        assert_eq!(p.tie(), "lorefile-team-tool:v1:acme:acme-mongodb:https://mcp.acme.example/mcp");
        let q = p.clone();
        assert_eq!(Place { sign_in: "https://login.acme.example/tokens".into(), ..p }.tie(), "lorefile-team-tool:v1:acme:acme-mongodb:https://mcp.acme.example/mcp https://login.acme.example/tokens");
        // and the lock itself: this one was made by 0.4.39 with this key
        set(LOCK_KEY, "made-up-lock-key-made-up-lock-key");
        let made = "1:M0yhYL/YAYCI93klMd3EhMjnN/klfKEdEq1boVWM+64a0ly7Kzgmgw==";
        assert_eq!(OwnLock::new(&folder("letter"), false).unlock(&q.tie(), made).as_deref(), Ok("made-up-word"));
        unset(LOCK_KEY);
    }

    /// The locked text opens in its own place alone: not in another workspace, under another name, at another address, and
    /// not when a letter of it changed.
    #[test]
    fn a_locked_key_opens_in_its_own_place_only() {
        let root = folder("place");
        let lock = OwnLock::new(&root, false);
        assert_eq!(lock.ready(), Ok(None), "none is made before it is needed");
        let tie = place("acme", "acme-mongodb", "https://mcp.acme.example");
        let sealed = lock.lock(&tie, "made-up-word").unwrap();
        assert!(!sealed.contains("made-up-word") && !String::from_utf8_lossy(&b64_decode(&sealed[2..]).unwrap()).contains("made-up-word"));
        assert_ne!(sealed, lock.lock(&tie, "made-up-word").unwrap(), "never the same twice");
        assert_eq!(lock.unlock(&tie, &sealed).as_deref(), Ok("made-up-word"));
        assert_eq!(lock.ready(), Ok(Some(From::Beside)));
        for other in [place("globex", "acme-mongodb", "https://mcp.acme.example"), place("acme", "acme-sql", "https://mcp.acme.example"), place("acme", "acme-mongodb", "https://mcp.evil.example"), format!("{} https://login.evil.example", tie)] {
            let e = lock.unlock(&other, &sealed).unwrap_err();
            assert!(!e.contains("made-up"), "{}", e);
        }
        for i in 2..sealed.len() {
            let mut changed = sealed.clone().into_bytes();
            changed[i] = if changed[i] == b'q' { b'r' } else { b'q' };
            let changed = String::from_utf8(changed).unwrap();
            // (the last letter may hold bits that no byte has)
            assert!(lock.unlock(&tie, &changed).is_err() || b64_decode(&changed[2..]) == b64_decode(&sealed[2..]), "{}", i);
        }
        for odd in ["", "1:", "1:AAAA", "2:AAAA", "made-up-word"] {
            assert!(lock.unlock(&tie, odd).is_err(), "{}", odd);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(root.join(".lorefile/lock.key")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // the folder moved: the lock's key moved with it
        let moved = folder("place-moved");
        std::fs::remove_dir_all(&moved).unwrap();
        std::fs::rename(&root, &moved).unwrap();
        assert_eq!(OwnLock::new(&moved, false).unlock(&tie, &sealed).as_deref(), Ok("made-up-word"));
        std::fs::remove_dir_all(&moved).unwrap();
    }

    #[test]
    fn a_lost_wrong_or_unreadable_lock_key_says_so_and_makes_no_other() {
        let root = folder("lost");
        let (lock, tie, at) = (OwnLock::new(&root, false), place("a", "b", "https://c.example"), root.join(".lorefile/lock.key"));
        let sealed = lock.lock(&tie, "made-up-word").unwrap();
        let text = std::fs::read_to_string(&at).unwrap();
        std::fs::remove_file(&at).unwrap();
        assert_eq!(lock.unlock(&tie, &sealed), Err("the lock's key is gone".into()));
        assert!(!at.exists(), "opening a key makes no lock's key");
        // typed again: a new one, which doesn't open what the old one locked
        let again = lock.lock(&tie, "made-up-word").unwrap();
        assert!(lock.unlock(&tie, &again).is_ok() && lock.unlock(&tie, &sealed).is_err());
        // what was there is never written over
        for bad in ["", "short", "\u{0}"] {
            std::fs::write(&at, bad).unwrap();
            assert!(lock.unlock(&tie, &sealed).is_err() && lock.lock(&tie, "x").is_err() && lock.ready().is_err(), "{}", bad);
            assert_eq!(std::fs::read_to_string(&at).unwrap(), bad);
        }
        std::fs::write(&at, [0xff, 0xfe]).unwrap();
        assert!(lock.lock(&tie, "x").is_err());
        // put back: what was locked before opens
        std::fs::write(&at, text).unwrap();
        assert_eq!(lock.unlock(&tie, &sealed).as_deref(), Ok("made-up-word"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_lock_key_given_from_outside_is_the_one_used() {
        let root = folder("outside");
        let (lock, tie) = (OwnLock::new(&root, false), place("a", "b", "https://c.example"));
        set(LOCK_KEY, "made-up-lock-key-made-up-lock-key");
        let sealed = lock.lock(&tie, "made-up-word").unwrap();
        assert!(!root.join(".lorefile/lock.key").exists() && lock.ready() == Ok(Some(From::Outside)));
        // a file says the same, white space at its end and all, and counts before the other
        let file = root.join("lock.txt");
        std::fs::write(&file, "made-up-lock-key-made-up-lock-key\n").unwrap();
        set(LOCK_KEY_FILE, file.to_str().unwrap());
        set(LOCK_KEY, "another-lock-key-another-lock-key");
        assert_eq!(lock.unlock(&tie, &sealed).as_deref(), Ok("made-up-word"));
        // one that can't be read, is empty or too short is no reason to make one
        for (text, says) in [(Some(""), "is empty"), (Some("short"), "too short"), (None, "it isn't there")] {
            match text {
                Some(t) => std::fs::write(&file, t).unwrap(),
                None => std::fs::remove_file(&file).unwrap(),
            }
            let e = lock.lock(&tie, "x").unwrap_err();
            assert!(e.contains(says) && !e.contains("lock.txt"), "{}", e);
            assert!(lock.unlock(&tie, &sealed).is_err() && !root.join(".lorefile/lock.key").exists());
        }
        unset(LOCK_KEY_FILE);
        unset(LOCK_KEY);
        // with a bucket it has to be given
        let lock = OwnLock::new(&root, true);
        assert_eq!((lock.ready(), lock.lock(&tie, "x")), (Err(NOT_IN_A_BUCKET.into()), Err(NOT_IN_A_BUCKET.into())));
        assert!(!root.join(".lorefile/lock.key").exists());
        set(LOCK_KEY, "made-up-lock-key-made-up-lock-key");
        assert_eq!(lock.unlock(&tie, &sealed).as_deref(), Ok("made-up-word"), "another server with the same bucket and key");
        unset(LOCK_KEY);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_given_key_goes_to_its_own_address_alone() {
        let doors = Arc::new(Doors::default());
        let at = "https://mongodb.acme.example/mcp";
        let ask = |address: &str, sign_in: &str| given(&doors, "ACME_QA", address, sign_in).map(|k| k.open().to_string());
        set("LOREFILE_MCP_ACME_QA", " made-up-word\n");
        assert!(ask(at, "").unwrap_err().contains("LOREFILE_MCP_ACME_QA_ADDRESS isn't set"));
        set("LOREFILE_MCP_ACME_QA_ADDRESS", "https://MongoDB.acme.example:443/mcp/");
        let same = doors.entry("https://MongoDB.acme.example:443/mcp/").unwrap();
        set("LOREFILE_MCP_ACME_QA_ADDRESS", "https://MongoDB.acme.example:443/mcp");
        assert_ne!(same, at, "a path is taken as it was given");
        assert_eq!(ask(at, "").as_deref(), Ok("made-up-word"));
        for other in ["https://mongodb.evil.example/mcp", "https://mongodb.acme.example/other", "https://mongodb.acme.example", "http://mongodb.acme.example/mcp"] {
            let e = ask(other, "").unwrap_err();
            assert!(e.contains("another address") && !e.contains("made-up"), "{}", e);
        }
        // a client secret's sign-in is named too
        assert!(ask(at, "https://login.evil.example").unwrap_err().contains("_SIGN_IN isn't set"));
        set("LOREFILE_MCP_ACME_QA_SIGN_IN", "https://login.acme.example/tokens");
        assert!(ask(at, "https://login.evil.example").is_err() && ask(at, "https://login.acme.example/tokens").is_ok());
        // from a file, read at each use
        let root = folder("given");
        let file = root.join("qa.txt");
        std::fs::write(&file, "another-made-up-word\n").unwrap();
        set("LOREFILE_MCP_ACME_QA_FILE", file.to_str().unwrap());
        assert_eq!(ask(at, "").as_deref(), Ok("another-made-up-word"));
        std::fs::write(&file, "a-third-made-up-word\n").unwrap();
        assert_eq!(ask(at, "").as_deref(), Ok("a-third-made-up-word"));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(ask(at, "").is_err(), "a file that is gone is never made up for");
        // nothing but what starts LOREFILE_MCP_ can be named
        set("LOREFILE_TOKEN", "made-up-login");
        set("LOREFILE_TOKEN_ADDRESS", at);
        for (typed, name) in [("ACME_QA", Some("ACME_QA")), (" LOREFILE_MCP_ACME_QA ", Some("ACME_QA")), ("LOREFILE_TOKEN", Some("LOREFILE_TOKEN")), ("acme", None), ("", None), ("A-B", None), ("A_FILE", None), ("A_ADDRESS", None), ("A_SIGN_IN", None), ("../X", None), ("A=B", None)] {
            assert_eq!(given_name(typed).ok().as_deref(), name, "{}", typed);
        }
        assert!(given(&doors, "LOREFILE_TOKEN", at, "").unwrap_err().contains("LOREFILE_MCP_LOREFILE_TOKEN_ADDRESS isn't set"));
    }
}
