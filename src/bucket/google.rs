//! Google's part (#110): Cloud Storage's JSON API, and signing in to it.
//!
//! The key is the server's, never the space's. It is read where Google's own tools look: the file
//! `GOOGLE_APPLICATION_CREDENTIALS` names, or, with none, the account a Google Cloud server has of its
//! own. The file is read each time a new hour's pass is asked for and kept nowhere, and neither it nor
//! the pass is in any file, line, page or answer of Lorefile's. Both go to Google's own addresses, fixed
//! here: an address in the key file is not looked at. `STORAGE_EMULATOR_HOST` points at a stand-in for
//! Cloud Storage (a test's); then no key is read and none is sent.
//!
//! Or the app lends the pass (#115, `ServeOptions::bucket_pass`): then no key is looked for at all. The
//! app's function is called when there is no pass or it ends within a minute, and at no other time; the
//! pass it gives is kept in memory only, and goes to Cloud Storage only, or to a stand-in on this
//! computer: never to a stand-in elsewhere, which a `STORAGE_EMULATOR_HOST` left over could name.

use super::{most, time_for, Bucket, Fail, Got};
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const STORAGE: &str = "https://storage.googleapis.com";
const SIGN_IN: &str = "https://oauth2.googleapis.com/token";
/// Answered only on Google's own servers, from the server itself.
const OWN_ACCOUNT: &str = "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token";
const SCOPE: &str = "https://www.googleapis.com/auth/devstorage.read_write";
const KEY_FILE: &str = "GOOGLE_APPLICATION_CREDENTIALS";
const STAND_IN: &str = "STORAGE_EMULATOR_HOST";

/// Where the server's key is. Never the key itself.
enum Key {
    File(PathBuf),
    OwnAccount,
    /// The app lends a pass when one is needed (#115).
    Lent(Lender),
    /// A stand-in takes no key.
    None,
}

/// A pass while it lasts, and when to ask for the next.
type Kept = Arc<Mutex<Option<(String, Instant)>>>;

/// The app's function for a pass, as all the spaces of one `Opening` share it.
#[derive(Clone)]
struct Lender {
    lend: super::Pass,
    /// One call of the function at a time, for all of them: the others wait for its pass.
    asking: Arc<Mutex<()>>,
    /// A call that was given up on still runs: no other is started until it ends.
    running: Arc<AtomicBool>,
}

/// What every space one server opens shares (#115): the pass the app lends, if it lends one, with that pass
/// while it lasts, so that a thousand spaces ask the app once and not a thousand times; and one pool of
/// connections to Google, so that each space doesn't keep its own.
///
/// A server of many spaces (`lorefile::Host`) makes one when it starts, from its `ServeOptions`
/// (`Opening::new(options.bucket_pass.clone())`), and opens each space with `Home::open_with(folder,
/// address, &opening)`. A clone shares all of it. `Server::start` makes one for its one space
/// (`api::setup_of`), and `Home::open` one of its own, as in 0.4.10.
#[derive(Clone)]
pub struct Opening {
    lent: Option<Lender>,
    agent: ureq::Agent,
    kept: Kept,
}

impl Opening {
    pub fn new(lent: Option<super::Pass>) -> Opening {
        let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).proxy(None).user_agent(format!("lorefile/{}", env!("CARGO_PKG_VERSION"))).tls_config(tls).build().into();
        let lent = lent.map(|lend| Lender { lend, asking: Arc::default(), running: Arc::default() });
        Opening { lent, agent, kept: Kept::default() }
    }

    /// The app lends the pass: no key is looked for.
    pub(super) fn lends(&self) -> bool {
        self.lent.is_some()
    }
}

pub(super) struct Google {
    agent: ureq::Agent,
    storage: String,
    /// `SIGN_IN` and `OWN_ACCOUNT`, or a test's.
    sign_in: String,
    own_account: String,
    bucket: String,
    /// `hr/`, or empty for the bucket's top.
    folder: String,
    key: Key,
    /// The hour's pass, and when to ask for the next: the `Opening`'s, for a pass the app lends.
    pass: Kept,
}

/// `gs://restaurant/hr` as the bucket and the folder in it: `("restaurant", "hr/")`.
pub(super) fn address(text: &str) -> Result<(String, String), String> {
    let say = |why: &str| format!("--bucket `{}`: {}. Give it as gs://<bucket>/<folder>, e.g. gs://restaurant/hr", text, why);
    let text = text.trim();
    if text.starts_with("s3://") {
        return Err(say("Lorefile keeps a space in Google Cloud Storage only, so far"));
    }
    let rest = text.strip_prefix("gs://").ok_or_else(|| say("that is no Google Cloud Storage address"))?;
    let (bucket, folder) = rest.split_once('/').unwrap_or((rest, ""));
    if !(3..=222).contains(&bucket.len()) || !bucket.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.')) {
        return Err(say("that is no bucket's name"));
    }
    let folder = folder.trim_end_matches('/');
    let part_ok = |p: &str| !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '));
    if !folder.is_empty() && (folder.len() > 300 || !folder.split('/').all(part_ok)) {
        return Err(say("that folder's name can't be used (letters, digits, dots, dashes and underscores)"));
    }
    Ok((bucket.to_string(), if folder.is_empty() { String::new() } else { format!("{}/", folder) }))
}

/// What the environment says, as both the sign-in and the check of the key's place read it.
fn set(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// The key file is not in the folder that is saved: there it would go into the history, and with it to the
/// bucket and to GitHub. Looked at where the file really is, and where it is when that is a link.
pub(super) fn key_is_elsewhere(dir: &Path) -> Result<(), String> {
    match set(KEY_FILE).map(PathBuf::from).filter(|k| is_in(k, dir)) {
        Some(k) => Err(format!("the key file {} names, {}, is in the folder {}, which is saved to the bucket with its history. Move the key out of the folder, set {} to where it is then, and start again. Was it there when somebody committed or pushed? Then make a new key and delete this one in Google Cloud", KEY_FILE, k.display(), dir.display(), KEY_FILE)),
        None => Ok(()),
    }
}

fn is_in(file: &Path, dir: &Path) -> bool {
    let place = |p: &Path| {
        let m = std::fs::metadata(p).ok()?;
        #[cfg(unix)]
        return Some((std::os::unix::fs::MetadataExt::dev(&m), std::os::unix::fs::MetadataExt::ino(&m)));
        #[cfg(not(unix))]
        return Some(m).and(p.canonicalize().ok());
    };
    let Some(dir) = place(dir) else { return false };
    let parent = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    [file, parent].iter().filter_map(|p| p.canonicalize().ok()).any(|p| p.ancestors().any(|a| place(a).as_ref() == Some(&dir)))
}

impl Google {
    pub(super) fn open(bucket: &str, folder: &str, opening: &Opening) -> Google {
        let stand_in = set(STAND_IN).map(|host| if host.contains("://") { host } else { format!("http://{}", host) }.trim_end_matches('/').to_string());
        // with a pass the app lends, no key file is read and no Google server asked for its account
        let key = match (&opening.lent, &stand_in) {
            (Some(lent), _) => Key::Lent(lent.clone()),
            (None, Some(_)) => Key::None,
            (None, None) => set(KEY_FILE).map(|file| Key::File(file.into())).unwrap_or(Key::OwnAccount),
        };
        let pass = if matches!(key, Key::Lent(_)) { opening.kept.clone() } else { Kept::default() };
        Google { agent: opening.agent.clone(), storage: stand_in.unwrap_or_else(|| STORAGE.to_string()), sign_in: SIGN_IN.into(), own_account: OWN_ACCOUNT.into(), bucket: bucket.to_string(), folder: folder.to_string(), key, pass }
    }

    /// A stand-in's, in tests: no key, and nothing read from the environment.
    #[cfg(test)]
    pub(super) fn at(storage: &str, folder: &str) -> Google {
        Google { storage: storage.into(), key: Key::None, ..Google::open("restaurant", folder, &Opening::new(None)) }
    }

    /// The pass for the next hour or what is left of this one; `None` for a stand-in.
    fn pass(&self, limit: Duration) -> Result<Option<String>, Fail> {
        if let Key::Lent(lender) = &self.key {
            return self.lent_pass(lender, limit).map(Some);
        }
        let mut kept = self.pass.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((pass, _)) = kept.as_ref().filter(|(_, until)| Instant::now() < *until) {
            return Ok(Some(pass.clone()));
        }
        let answer = match &self.key {
            Key::None => return Ok(None),
            // (asked for in `lent_pass`, above)
            Key::Lent(_) => return Err(Fail::Refused("the pass the app lends is asked for on its own".into())),
            Key::OwnAccount => {
                // it answers at once, but not in the first seconds of a server that just started; anywhere but
                // on Google's servers nobody does
                let none = |why: &str| format!("no key to sign in to Google Cloud Storage with: {} names no key file, and {}", KEY_FILE, why);
                let asked = self.agent.get(&self.own_account).header("Metadata-Flavor", "Google").config().timeout_global(Some(limit.min(Duration::from_secs(2)))).build().call();
                let answer = asked.map_err(|_| Fail::Unreachable(none("no account of this server's own answers, as it does on a Google Cloud server")))?;
                let google = answer.headers().get("metadata-flavor").is_some_and(|v| v == "Google");
                match answer.status().as_u16() {
                    _ if !google => return Err(Fail::Refused(none("this is no Google Cloud server with an account of its own"))),
                    404 => return Err(Fail::Refused(none("this Google Cloud server has no account of its own: give it one"))),
                    _ => answer,
                }
            }
            Key::File(path) => {
                let form = sign_in_form(path).map_err(Fail::Refused)?;
                self.agent.post(&self.sign_in).header("Content-Type", "application/x-www-form-urlencoded").config().timeout_global(Some(limit)).build().send(form.as_bytes()).map_err(|e| Fail::Unreachable(format!("Google's sign-in can't be reached ({})", e)))?
            }
        };
        let (code, said) = (answer.status().as_u16(), read(answer).map_err(Fail::Unreachable)?);
        let said: Json = serde_json::from_slice(&said).unwrap_or(Json::Null);
        match (said["access_token"].as_str(), code) {
            (Some(pass), 200) => {
                // asked for again a minute early, so none runs out on the way
                let lasts = said["expires_in"].as_u64().unwrap_or(0).saturating_sub(60).min(3600);
                *kept = Some((pass.to_string(), Instant::now() + Duration::from_secs(lasts)));
                Ok(Some(pass.to_string()))
            }
            (_, 429) => Err(Fail::Busy("Google's sign-in is busy (HTTP 429)".into())),
            (_, 500..) => Err(Fail::Unreachable(format!("Google's sign-in has a problem (HTTP {})", code))),
            // Google's own code for it (`invalid_grant`), and nothing else it said
            _ => Err(Fail::Refused(format!("Google refused this server's key ({})", said["error"].as_str().filter(|e| e.len() < 60 && e.chars().all(|c| c.is_ascii_lowercase() || c == '_')).unwrap_or("no reason given")))),
        }
    }

    /// The pass the app lends, while it lasts; else the app's function is asked, once for all the spaces of
    /// the `Opening`, for no longer than `limit`. A call it doesn't answer in time goes on by itself, and
    /// keeps its pass for the next one; no other call starts meanwhile, so a function that hangs holds up
    /// nobody and ties up one thread at most.
    fn lent_pass(&self, lender: &Lender, limit: Duration) -> Result<String, Fail> {
        if self.storage != STORAGE && !on_this_computer(&self.storage) {
            return Err(Fail::Refused(format!("the pass the app lends goes only to Google Cloud Storage or to a stand-in on this computer, and {} names {}: unset it, or point it at this computer", STAND_IN, self.elsewhere().unwrap_or_default())));
        }
        let fresh = || self.pass.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(_, until)| Instant::now() < *until).map(|(p, _)| p.clone());
        if let Some(pass) = fresh() {
            return Ok(pass);
        }
        let _turn = lender.asking.lock().unwrap_or_else(|e| e.into_inner());
        // whoever asked while this one waited for its turn may have it by now
        if let Some(pass) = fresh() {
            return Ok(pass);
        }
        if lender.running.load(SeqCst) {
            return Err(Fail::Unreachable("the app's function for a pass has not answered the last time it was asked".into()));
        }
        lender.running.store(true, SeqCst);
        let (tx, rx) = std::sync::mpsc::channel();
        let (lend, kept, running) = (lender.lend.clone(), self.pass.clone(), lender.running.clone());
        let started = std::thread::Builder::new().name("lorefile-bucket-pass".into()).spawn(move || {
            let got = lent(&lend);
            if let Ok((pass, ends)) = &got {
                // asked for again a minute before it ends, so none runs out on the way
                let lasts = ends.duration_since(SystemTime::now()).unwrap_or_default().saturating_sub(Duration::from_secs(60));
                *kept.lock().unwrap_or_else(|e| e.into_inner()) = Some((pass.clone(), Instant::now() + lasts));
            }
            running.store(false, SeqCst);
            let _ = tx.send(got);
        });
        if let Err(e) = started {
            lender.running.store(false, SeqCst);
            return Err(Fail::Unreachable(format!("the app's function for a pass could not be called ({})", e)));
        }
        match rx.recv_timeout(limit) {
            Ok(got) => got.map(|(pass, _)| pass),
            Err(_) => Err(Fail::Unreachable(format!("the app's function for a pass took longer than {} s", limit.as_secs_f64()))),
        }
    }

    fn ask(&self, url: &str, body: Option<(&[u8], &str)>, limit: Duration) -> Result<(u16, Option<u64>, Vec<u8>), Fail> {
        self.ask_to(url, body, false, limit)
    }

    /// `ask`, or with no body and `delete` a DELETE.
    fn ask_to(&self, url: &str, body: Option<(&[u8], &str)>, delete: bool, mut limit: Duration) -> Result<(u16, Option<u64>, Vec<u8>), Fail> {
        let mut again = false;
        loop {
            let pass = self.pass(limit)?;
            let signed = pass.map(|p| format!("Bearer {}", p));
            let sent = match body {
                None if delete => {
                    let r = self.agent.delete(url);
                    signed.iter().fold(r, |r, s| r.header("Authorization", s)).config().timeout_global(Some(limit)).build().call()
                }
                None => {
                    let r = self.agent.get(url).header("Cache-Control", "no-store");
                    signed.iter().fold(r, |r, s| r.header("Authorization", s)).config().timeout_global(Some(limit)).build().call()
                }
                Some((bytes, kind)) => {
                    let r = self.agent.post(url).header("Content-Type", kind);
                    signed.iter().fold(r, |r, s| r.header("Authorization", s)).config().timeout_global(Some(limit)).build().send(bytes)
                }
            };
            let answer = sent.map_err(|e| Fail::Unreachable(e.to_string()))?;
            let code = answer.status().as_u16();
            if code == 401 && !again {
                // the pass ran out early or was taken back: ask for another, once
                *self.pass.lock().unwrap_or_else(|e| e.into_inner()) = None;
                again = true;
                continue;
            }
            let generation = answer.headers().get("x-goog-generation").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
            // (up to eight files come at once)
            let needs = answer.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).filter(|n| *n <= most()).map(|n: u64| time_for(n * 8)).unwrap_or_default();
            match read(answer) {
                Ok(bytes) => return Ok((code, generation, bytes)),
                // it did answer, and the file is long: once more, with the time that takes
                Err(_) if body.is_none() && needs > limit => limit = needs,
                Err(e) => return Err(Fail::Unreachable(e)),
            }
        }
    }

    /// What signs in, in words.
    fn whose(&self) -> &'static str {
        match self.key {
            Key::Lent(_) => "the pass the app lends",
            _ => "this server's key",
        }
    }

    fn name(&self, name: &str) -> String {
        encode(&format!("{}{}", self.folder, name))
    }

    /// What an answer that is no success means.
    fn failed(&self, code: u16, said: &[u8]) -> Fail {
        match code {
            409 | 429 => Fail::Busy(format!("the bucket is busy (HTTP {})", code)),
            401 if matches!(self.key, Key::Lent(_)) => Fail::Refused("Google turned down the pass the app lends, a new one too (HTTP 401): give one for Cloud Storage that has not ended".into()),
            401 | 403 => Fail::Refused(format!("Google doesn't let {} use the bucket {}: give its account the role Storage Object User there", self.whose(), self.bucket)),
            404 => Fail::Refused(format!("there is no bucket {}", self.bucket)),
            408 | 500.. => Fail::Unreachable(format!("Google Cloud Storage has a problem (HTTP {})", code)),
            _ => Fail::Refused(format!("Google Cloud Storage said no (HTTP {}: {})", code, serde_json::from_slice::<Json>(said).ok().and_then(|j| j["error"]["message"].as_str().map(|m| m.chars().take(200).collect::<String>())).unwrap_or_default())),
        }
    }
}

impl Bucket for Google {
    fn get(&self, name: &str, unless: Option<u64>, limit: Duration) -> Result<Got, Fail> {
        let not = unless.map(|g| format!("&ifGenerationNotMatch={}", g)).unwrap_or_default();
        let (code, generation, bytes) = self.ask(&format!("{}/storage/v1/b/{}/o/{}?alt=media{}", self.storage, self.bucket, self.name(name), not), None, limit)?;
        match (code, generation) {
            (200, Some(generation)) => Ok(Got::File { generation, bytes }),
            (200, None) => Err(Fail::Refused("the bucket's answer says no generation, so Lorefile can't tell one version from the next".into())),
            (304, _) => Ok(Got::Same),
            (404, _) if String::from_utf8_lossy(&bytes).contains("No such object") => Ok(Got::Nothing),
            _ => Err(self.failed(code, &bytes)),
        }
    }

    fn put(&self, name: &str, bytes: &[u8], only_if: u64, limit: Duration) -> Result<u64, Fail> {
        let url = format!("{}/upload/storage/v1/b/{}/o?uploadType=media&name={}&ifGenerationMatch={}", self.storage, self.bucket, self.name(name), only_if);
        let (code, _, said) = self.ask(&url, Some((bytes, if name.ends_with(".json") { "application/json" } else { "application/octet-stream" })), limit)?;
        match code {
            200 => serde_json::from_slice::<Json>(&said).ok().and_then(|j| j["generation"].as_str().and_then(|g| g.parse().ok()).or(j["generation"].as_u64())).ok_or_else(|| Fail::Unreachable("the bucket's answer to a save can't be read".into())),
            412 => Err(Fail::Moved),
            _ => Err(self.failed(code, &said)),
        }
    }

    fn list(&self, limit: Duration) -> Result<Vec<String>, Fail> {
        let (code, _, said) = self.ask(&format!("{}/storage/v1/b/{}/o?maxResults=1000&fields=items(name)&prefix={}", self.storage, self.bucket, encode(&self.folder)), None, limit)?;
        if code != 200 {
            return Err(self.failed(code, &said));
        }
        let said: Json = serde_json::from_slice(&said).map_err(|e| Fail::Unreachable(format!("the bucket's list can't be read ({})", e)))?;
        Ok(said["items"].as_array().into_iter().flatten().filter_map(|i| i["name"].as_str()).filter_map(|n| n.strip_prefix(&self.folder)).map(str::to_string).collect())
    }

    #[cfg(feature = "team-tools")]
    fn names(&self, folder: &str, after: &str, most: usize, limit: Duration) -> Result<Vec<String>, Fail> {
        let from = if after.is_empty() { folder } else { after };
        let (code, _, said) = self.ask(&format!("{}/storage/v1/b/{}/o?maxResults={}&fields=items(name)&prefix={}&startOffset={}", self.storage, self.bucket, most.clamp(1, 1000), self.name(folder), self.name(from)), None, limit)?;
        if code != 200 {
            return Err(self.failed(code, &said));
        }
        let said: Json = serde_json::from_slice(&said).map_err(|e| Fail::Unreachable(format!("the bucket's list can't be read ({})", e)))?;
        Ok(said["items"].as_array().into_iter().flatten().filter_map(|i| i["name"].as_str()).filter_map(|n| n.strip_prefix(&self.folder)).filter(|n| n.starts_with(folder)).map(str::to_string).collect())
    }

    #[cfg(feature = "team-tools")]
    fn delete(&self, name: &str, limit: Duration) -> Result<(), Fail> {
        let (code, _, said) = self.ask_to(&format!("{}/storage/v1/b/{}/o/{}", self.storage, self.bucket, self.name(name)), None, true, limit)?;
        match code {
            200 | 204 | 404 => Ok(()),
            _ => Err(self.failed(code, &said)),
        }
    }

    fn signed_in(&self) -> &'static str {
        match self.key {
            Key::File(_) => "with the key file on this server",
            Key::OwnAccount => "with this Google Cloud server's own account",
            Key::Lent(_) => "with a pass the app lends",
            Key::None => "with no key: STORAGE_EMULATOR_HOST points at a stand-in",
        }
    }

    fn elsewhere(&self) -> Option<String> {
        let (scheme, rest) = self.storage.split_once("://").filter(|_| self.storage != STORAGE)?;
        // a name and a password in front of the host are nobody's to see
        let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        Some(format!("{}://{}", scheme, host.rsplit('@').next().unwrap_or(host)))
    }
}

/// Whether an address is this computer: 127.x.x.x, ::1 or localhost.
fn on_this_computer(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let at = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let at = at.rsplit('@').next().unwrap_or(at);
    let host = match at.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(v6),
        None => at.rsplit_once(':').map_or(at, |(h, _)| h),
    };
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// A pass from the app's function, with when it ends; the app's own sentence when it has none. A pass that has
/// ended, or has characters no pass has, is refused, and never repeated.
fn lent(lend: &super::Pass) -> Result<(String, SystemTime), Fail> {
    let given = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lend())).unwrap_or_else(|_| Err("its function for a pass stopped by itself".into()));
    let (pass, ends) = given.map_err(|why| Fail::Unreachable(format!("the app gave no pass for Google Cloud Storage: {}", why.trim().chars().take(300).collect::<String>())))?;
    if pass.is_empty() || !pass.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Fail::Refused("the pass the app gave for Google Cloud Storage has characters no pass has".into()));
    }
    if ends <= SystemTime::now() {
        return Err(Fail::Unreachable("the pass the app gave for Google Cloud Storage had ended when Lorefile got it: give one that lasts a few minutes at least".into()));
    }
    Ok((pass, ends))
}

fn read(answer: ureq::http::Response<ureq::Body>) -> Result<Vec<u8>, String> {
    answer.into_body().into_with_config().limit(most()).read_to_vec().map_err(|e| e.to_string())
}

/// `drafts/sam` as it goes into an address: `drafts%2Fsam`.
fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect()
}

/// What Google's sign-in is sent for the key in `path`: a service account's, as a request signed with it,
/// or the one `gcloud auth application-default login` keeps for a person. An error never has a word of the file.
fn sign_in_form(path: &Path) -> Result<String, String> {
    let at = format!("{} names {}, which", KEY_FILE, path.display());
    let text = std::fs::read(path).map_err(|e| format!("{} can't be read ({})", at, e.kind()))?;
    let key: Json = serde_json::from_slice(&text).map_err(|_| format!("{} is no key file of Google's", at))?;
    let part = |name: &str| key[name].as_str().filter(|v| !v.is_empty()).ok_or_else(|| format!("{} has no `{}`", at, name));
    match key["type"].as_str() {
        Some("service_account") => {
            let now = chrono::Utc::now().timestamp();
            let head = json!({ "alg": "RS256", "typ": "JWT", "kid": key["private_key_id"] });
            let asks = json!({ "iss": part("client_email")?, "scope": SCOPE, "aud": SIGN_IN, "iat": now, "exp": now + 3600 });
            let words = format!("{}.{}", crate::serve::base64url(head.to_string().as_bytes()), crate::serve::base64url(asks.to_string().as_bytes()));
            let signed = sign(part("private_key")?, words.as_bytes()).ok_or_else(|| format!("{} holds a private key that can't be used: download the key again", at))?;
            Ok(format!("grant_type={}&assertion={}.{}", encode("urn:ietf:params:oauth:grant-type:jwt-bearer"), words, crate::serve::base64url(&signed)))
        }
        Some("authorized_user") => Ok(format!("grant_type=refresh_token&client_id={}&client_secret={}&refresh_token={}", encode(part("client_id")?), encode(part("client_secret")?), encode(part("refresh_token")?))),
        _ => Err(format!("{} is a kind of key Lorefile can't use: give it a service account's key, or the file `gcloud auth application-default login` makes", at)),
    }
}

/// RS256 with a key as Google's file has it (PKCS #8 in PEM).
fn sign(pem: &str, words: &[u8]) -> Option<Vec<u8>> {
    let inside: String = pem.trim().strip_prefix("-----BEGIN PRIVATE KEY-----")?.strip_suffix("-----END PRIVATE KEY-----")?.split_whitespace().collect();
    let pair = ring::signature::RsaKeyPair::from_pkcs8(&from_base64(&inside)?).ok()?;
    let mut out = vec![0; pair.public().modulus_len()];
    pair.sign(&ring::signature::RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), words, &mut out).ok()?;
    Some(out)
}

fn from_base64(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut held, mut bits) = (Vec::with_capacity(s.len() / 4 * 3), 0u32, 0);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = held << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::home::Home;
    use super::super::stand_in::StandIn;
    use super::*;
    use crate::bucket::Moved;

    fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        walkdir::WalkDir::new(dir).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| (e.path().to_path_buf(), std::fs::read(e.path()).unwrap())).collect()
    }


    /// A key as Google's files have one, from the numbers in tests/support.
    fn made_up_key() -> String {
        let hex: String = include_str!("../../tests/support/made-up-rsa.hex").lines().filter(|l| !l.starts_with('#')).collect();
        let der: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        let lines: Vec<String> = base64_of(&der).as_bytes().chunks(64).map(|l| String::from_utf8(l.to_vec()).unwrap()).collect();
        let mark = |w: &str| format!("-----{} PRIVATE {}-----\n", w, "KEY");
        format!("{}{}\n{}", mark("BEGIN"), lines.join("\n"), mark("END"))
    }

    fn base64_of(bytes: &[u8]) -> String {
        let s = crate::serve::base64url(bytes).replace('-', "+").replace('_', "/");
        let pad = (4 - s.len() % 4) % 4;
        s + &"=".repeat(pad)
    }

    /// Answers each call with the next of these: a head and a body, or nothing for one that is cut off. Then
    /// with the last for good. Returns its address and the calls it heard.
    fn answers(all: Vec<Option<(&'static str, &'static str)>>) -> (String, std::sync::Arc<Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (url, heard) = (format!("http://{}/token", door.local_addr().unwrap()), std::sync::Arc::new(Mutex::new(Vec::new())));
        let kept = heard.clone();
        std::thread::spawn(move || {
            for (n, s) in door.incoming().flatten().enumerate() {
                let (mut s, mut head) = (s, Vec::new());
                let mut part = [0; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut part) {
                        Ok(n @ 1..) => head.extend_from_slice(&part[..n]),
                        _ => break,
                    }
                }
                kept.lock().unwrap().push(String::from_utf8_lossy(&head).to_ascii_lowercase());
                if let Some((top, body)) = all[n.min(all.len() - 1)] {
                    let _ = write!(s, "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", top, body.len(), body);
                }
            }
        });
        (url, heard)
    }

    /// A Google Cloud server's own account. Its address gives no answer in the first seconds of some servers:
    /// that is waited for. An answer that isn't Google's, or that there is no account, is not.
    #[test]
    fn a_google_servers_own_account_signs_in_also_when_it_takes_a_moment() {
        const PASS: &str = "200 OK\r\nMetadata-Flavor: Google";
        let at = std::env::temp_dir().join(format!("lorefile-bucket-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(at.join("hr")).unwrap();
        std::fs::write(at.join("hr/ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
        let b = StandIn::start();
        let start = |own: &str| Home::with(&at.join("hr"), "gs://restaurant/hr".into(), Box::new(Google { storage: b.url.clone(), own_account: own.into(), key: Key::OwnAccount, ..Google::open("restaurant", "hr/", &Opening::new(None)) }));
        // the first start stops at once, with the reason, when waiting doesn't help
        for (said, words) in [("200 OK", "this is no Google Cloud server"), ("404 Not Found\r\nMetadata-Flavor: Google", "has no account of its own: give it one")] {
            let (own, heard) = answers(vec![Some((said, "<html>a hotel's sign-in page</html>"))]);
            let e = start(&own).err().unwrap();
            assert!(e.contains(words) && e.contains("names no key file") && !e.contains("can't be reached"), "{}", e);
            assert_eq!(heard.lock().unwrap().len(), 1, "{}", words);
        }
        assert!(b.files().is_empty());
        // no answer, an error, and then the pass, which is asked for once an hour
        let (own, heard) = answers(vec![None, Some(("503 Service Unavailable\r\nMetadata-Flavor: Google", "")), None, Some((PASS, r#"{"access_token":"the-pass","expires_in":3599}"#))]);
        let home = start(&own).unwrap();
        home.write(&|_: Moved| {}, |_| std::fs::write(at.join("hr/.lorefile/earlier.jsonl"), "{}\n").unwrap()).unwrap();
        let heard = heard.lock().unwrap().clone();
        assert!(heard.len() == 4 && heard.iter().all(|h| h.contains("metadata-flavor: google")), "{:?}", heard);
        assert!(b.heard().iter().all(|(h, _)| h.to_ascii_lowercase().contains("authorization: bearer the-pass")));
        assert!(home.line().contains("with this Google Cloud server's own account"));
        drop(home);
        // a server that knows its space starts without: people can read
        let (own, _) = answers(vec![None]);
        let line = start(&own).unwrap().line();
        assert!(line.contains("can't be reached") && line.contains("no account of this server's own answers"), "{}", line);
        let _ = std::fs::remove_dir_all(&at);
    }

    /// A file that needs longer than a small one may take still comes, as long as it does come.
    #[test]
    fn a_long_file_gets_the_time_its_size_needs() {
        use std::io::{Read, Write};
        assert_eq!((time_for(2_000), time_for(150_000_000)), (Duration::from_secs(5), Duration::from_secs(1505)));
        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", door.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut s in door.incoming().flatten() {
                let _ = s.read(&mut [0; 4096]);
                let _ = write!(s, "HTTP/1.1 200 OK\r\nX-Goog-Generation: 7\r\nContent-Length: 400000\r\nConnection: close\r\n\r\n");
                // 400 KB in two seconds
                for _ in 0..20 {
                    let _ = s.write_all(&[b'x'; 20_000]);
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
        match Google::at(&url, "hr/").get("main/x.pack", None, Duration::from_millis(700)) {
            Ok(Got::File { generation: 7, bytes }) => assert_eq!(bytes.len(), 400_000),
            other => panic!("{:?}", other.err()),
        }
    }

    #[test]
    fn a_key_file_in_the_folder_is_found_there_however_it_is_named() {
        let at = std::env::temp_dir().join(format!("lorefile-key-in-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(at.join("hr/private")).unwrap();
        std::fs::create_dir_all(at.join("hr-keys")).unwrap();
        for f in ["hr/key.json", "hr/private/key.json", "hr-keys/key.json"] {
            std::fs::write(at.join(f), "{}").unwrap();
        }
        let dir = at.join("hr");
        for (file, inside) in [("hr/key.json", true), ("hr/private/key.json", true), ("hr-keys/../hr/key.json", true), ("hr/not-there-yet.json", true), ("hr-keys/key.json", false), ("hr/../hr-keys/key.json", false), ("hr-keys/none.json", false), ("none/none.json", false)] {
            assert_eq!(is_in(&at.join(file), &dir), inside, "{}", file);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(at.join("hr/key.json"), at.join("hr-keys/to-it")).unwrap();
            symlink(&dir, at.join("other-name")).unwrap();
            symlink(at.join("hr-keys/key.json"), dir.join("link")).unwrap();
            assert!(is_in(&at.join("hr-keys/to-it"), &dir) && is_in(&at.join("other-name/key.json"), &dir) && is_in(&at.join("hr/link"), &dir));
            assert!(is_in(&at.join("hr/key.json"), &at.join("other-name")));
        }
        std::fs::remove_dir_all(&at).unwrap();
    }

    /// The app lends the pass (#115). Two spaces opened with one `Opening` ask the app once while the pass
    /// lasts, and send it to the bucket and nowhere else. A pass Google turns down is asked for again, once,
    /// and the other space has the new one too.
    #[test]
    fn spaces_opened_together_ask_the_app_for_one_pass() {
        let at = std::env::temp_dir().join(format!("lorefile-bucket-lent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let b = StandIn::start();
        b.passes(&["lent-one"]);
        let (asked, next) = (Arc::new(Mutex::new(0)), Arc::new(Mutex::new("lent-one".to_string())));
        let (n, given) = (asked.clone(), next.clone());
        let opening = Opening::new(Some(Arc::new(move || {
            *n.lock().unwrap() += 1;
            Ok((given.lock().unwrap().clone(), SystemTime::now() + Duration::from_secs(3600)))
        })));
        let open = |space: &str| {
            std::fs::create_dir_all(at.join(space)).unwrap();
            std::fs::write(at.join(space).join("ontology.yaml"), format!("name: {}\nformat: 5\n", space)).unwrap();
            Home::with(&at.join(space), format!("gs://restaurant/{}", space), Box::new(Google { storage: b.url.clone(), ..Google::open("restaurant", &format!("{}/", space), &opening) })).unwrap()
        };
        let (hr, kitchen) = (open("hr"), open("kitchen"));
        assert_eq!(*asked.lock().unwrap(), 1, "one pass while it lasts");
        assert!(hr.line().contains("with a pass the app lends") && hr.line().contains("not at Google"), "{}", hr.line());
        b.passes(&["lent-two"]);
        *next.lock().unwrap() = "lent-two".into();
        kitchen.write(&|_: Moved| {}, |_| ()).unwrap();
        hr.write(&|_: Moved| {}, |_| ()).unwrap();
        assert_eq!(*asked.lock().unwrap(), 2);
        assert!(b.heard().iter().all(|(h, _)| h.to_ascii_lowercase().contains("authorization: bearer lent-") && !h.starts_with("POST /token")));
        drop((hr, kitchen));
        let _ = std::fs::remove_dir_all(&at);
    }

    /// What the app's function gives that is no pass is said in words, and the pass is never repeated.
    #[test]
    fn what_is_no_pass_is_said_and_never_repeated() {
        fn lend(f: impl Fn() -> Result<(String, SystemTime), String> + Send + Sync + 'static) -> Result<(String, SystemTime), Fail> {
            lent(&(Arc::new(f) as super::super::Pass))
        }
        let later = SystemTime::now() + Duration::from_secs(600);
        match lend(move || Ok(("secret\r\nX-Evil: yes".to_string(), later))) {
            Err(Fail::Refused(e)) => assert!(e.contains("characters no pass has") && !e.contains("secret") && !e.contains("Evil"), "{}", e),
            other => panic!("{:?}", other),
        }
        match lend(|| Ok(("secret".to_string(), SystemTime::now() - Duration::from_secs(1)))) {
            Err(Fail::Unreachable(e)) => assert!(e.contains("had ended") && !e.contains("secret"), "{}", e),
            other => panic!("{:?}", other),
        }
        match lend(|| Err("the token service is down".to_string())) {
            Err(Fail::Unreachable(e)) => assert_eq!(e, "the app gave no pass for Google Cloud Storage: the token service is down"),
            other => panic!("{:?}", other),
        }
        match lend(|| panic!("a bug in the app")) {
            Err(Fail::Unreachable(e)) => assert!(e.contains("stopped by itself"), "{}", e),
            other => panic!("{:?}", other),
        }
        assert_eq!(lend(move || Ok(("ya29.a-b_c".to_string(), later))), Ok(("ya29.a-b_c".to_string(), later)));
    }

    /// A pass the app lends goes to Google, or to a stand-in on this computer, and never to a stand-in
    /// elsewhere, which a `STORAGE_EMULATOR_HOST` left over could name: the app isn't even asked then.
    #[test]
    fn a_lent_pass_goes_to_no_stand_in_on_another_computer() {
        let here = [("http://127.0.0.1:4443", true), ("http://localhost:9000/x", true), ("http://[::1]:80", true), ("http://sam:pw@127.0.0.2:1", true), ("http://files.example:4443", false), ("http://10.0.0.7", false), ("https://127.0.0.1.files.example", false), ("http://[::2]:80", false), ("http://localhost.files.example", false), ("http://127.0.0.1@files.example", false)];
        for (url, local) in here {
            assert_eq!(on_this_computer(url), local, "{}", url);
        }
        let asked = Arc::new(Mutex::new(0));
        let n = asked.clone();
        let opening = Opening::new(Some(Arc::new(move || {
            *n.lock().unwrap() += 1;
            Ok(("lent-x".to_string(), SystemTime::now() + Duration::from_secs(3600)))
        })));
        let elsewhere = Google { storage: "http://files.example:4443".into(), ..Google::open("restaurant", "hr/", &opening) };
        match elsewhere.get("current.json", None, Duration::from_secs(1)) {
            Err(Fail::Refused(why)) => assert!(why.contains("only to Google Cloud Storage or to a stand-in on this computer") && why.contains("files.example") && !why.contains("lent-x"), "{}", why),
            other => panic!("{:?}", other.err()),
        }
        assert_eq!(*asked.lock().unwrap(), 0, "the app was asked for a pass");
    }

    /// The app's function for a pass that takes too long holds nobody up past the call's own time, and is
    /// not asked again while it runs; the pass it gives in the end is kept for the next call.
    #[test]
    fn a_slow_pass_function_holds_nobody_up() {
        let asked = Arc::new(Mutex::new(0));
        let n = asked.clone();
        let opening = Opening::new(Some(Arc::new(move || {
            *n.lock().unwrap() += 1;
            std::thread::sleep(Duration::from_millis(800));
            Ok(("lent-late".to_string(), SystemTime::now() + Duration::from_secs(3600)))
        })));
        let g = Google { storage: "http://127.0.0.1:9".into(), ..Google::open("restaurant", "hr/", &opening) };
        let began = Instant::now();
        assert!(matches!(g.pass(Duration::from_millis(100)), Err(Fail::Unreachable(e)) if e.contains("took longer")));
        assert!(matches!(g.pass(Duration::from_millis(100)), Err(Fail::Unreachable(e)) if e.contains("has not answered")));
        assert!(began.elapsed() < Duration::from_millis(600), "{:?}", began.elapsed());
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(g.pass(Duration::from_millis(100)).unwrap().as_deref(), Some("lent-late"));
        assert_eq!(*asked.lock().unwrap(), 1);
    }

    #[test]
    fn the_stand_ins_host_is_shown_without_a_password() {
        let at = |s: &str| Google::at(s, "hr/").elsewhere();
        assert_eq!(at("http://127.0.0.1:4443").as_deref(), Some("http://127.0.0.1:4443"));
        assert_eq!(at("https://sam:secret@files.example/x?y=secret").as_deref(), Some("https://files.example"));
        assert_eq!(Google { key: Key::OwnAccount, ..Google::at(STORAGE, "hr/") }.elsewhere(), None);
    }

    /// The key signs in, at Google's address and nowhere the file says, and is in no file, no answer, no
    /// line and no request but that one.
    #[test]
    fn the_key_signs_in_and_is_nowhere_else() {
        let pem = made_up_key();
        let at = std::env::temp_dir().join(format!("lorefile-bucket-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(at.join("hr")).unwrap();
        let key = at.join("key.json");
        std::fs::write(&key, json!({ "type": "service_account", "client_email": "hr@restaurant.test", "private_key_id": "k1", "private_key": pem, "token_uri": "http://127.0.0.1:1/elsewhere" }).to_string()).unwrap();
        let b = StandIn::start();
        let google = || Google { storage: b.url.clone(), sign_in: format!("{}/token", b.url), key: Key::File(key.clone()), ..Google::open("restaurant", "hr/", &Opening::new(None)) };
        std::fs::write(at.join("hr/ontology.yaml"), "name: hr\nformat: 5\n").unwrap();
        let home = Home::with(&at.join("hr"), "gs://restaurant/hr".into(), Box::new(google())).unwrap();
        let dir = crate::edit::canon(&at.join("hr"));
        home.write(&|_: Moved| {}, |_| crate::proposals::log(&dir, "Sam via page", "a line", "")).unwrap(); // event: none (a test)
        let said = format!("{} {}", home.json(), home.line());
        assert!(said.contains("with the key file on this server"), "{}", said);

        let heard = b.heard();
        let asks: Vec<&(String, Vec<u8>)> = heard.iter().filter(|(h, _)| h.starts_with("POST /token ")).collect();
        assert_eq!(asks.len(), 1, "one pass for the hour");
        assert!(heard.iter().filter(|(h, _)| !h.starts_with("POST /token ")).all(|(h, _)| h.to_ascii_lowercase().contains("authorization: bearer the-pass")));
        // what went to the sign-in is signed with the key, for Google's address
        let form = String::from_utf8(asks[0].1.clone()).unwrap();
        let jwt = form.split("assertion=").nth(1).unwrap();
        let (words, signed) = jwt.rsplit_once('.').unwrap();
        let plain = |s: &str| from_base64(&s.replace('-', "+").replace('_', "/")).unwrap();
        let asked: Json = serde_json::from_slice(&plain(words.split('.').nth(1).unwrap())).unwrap();
        assert_eq!((asked["aud"].as_str(), asked["iss"].as_str()), (Some(SIGN_IN), Some("hr@restaurant.test")));
        let pair = ring::signature::RsaKeyPair::from_pkcs8(&from_base64(&pem.lines().filter(|l| !l.starts_with("--")).collect::<String>()).unwrap()).unwrap();
        let public = ring::signature::RsaPublicKeyComponents::<Vec<u8>>::from(pair.public());
        public.verify(&ring::signature::RSA_PKCS1_2048_8192_SHA256, words.as_bytes(), &plain(signed)).unwrap();

        // nothing of the key or the pass is left anywhere
        let secrets: Vec<String> = pem.lines().filter(|l| l.len() > 40 && !l.starts_with("--")).map(str::to_string).chain(["the-pass".to_string()]).collect();
        let clean = |what: &str, bytes: &[u8]| {
            let text = String::from_utf8_lossy(bytes);
            assert!(secrets.iter().all(|s| !text.contains(s)), "{}", what);
        };
        clean("the page and the start-up line", said.as_bytes());
        files_under(&at.join("hr")).iter().for_each(|(p, bytes)| clean(&p.display().to_string(), bytes));
        b.files().iter().for_each(|(n, bytes)| clean(n, bytes));
        heard.iter().for_each(|(h, body)| {
            let h = h.replace("the-pass", "");
            clean("a request", format!("{}{}", h, String::from_utf8_lossy(body)).as_bytes())
        });
        drop(home);

        // a file that is no key, half a key, or another kind: said in words, with nothing of what is in it
        let broken = pem.replace("PRIVATE KEY-----\n", "PRIVATE KEY-----\nAAAA");
        for (text, words) in [
            (pem.clone(), "is no key file of Google's"),
            (json!({ "type": "service_account", "private_key": pem }).to_string(), "has no `client_email`"),
            (json!({ "type": "service_account", "client_email": "x", "private_key": broken }).to_string(), "can't be used"),
            (json!({ "type": "external_account", "private_key": pem }).to_string(), "a kind of key Lorefile can't use"),
        ] {
            std::fs::write(&key, text).unwrap();
            let said = Home::with(&at.join("hr"), "gs://restaurant/hr".into(), Box::new(google())).map(|h| h.line()).unwrap();
            assert!(said.contains(words), "{}", said);
            clean("an error", said.as_bytes());
        }
        // the file `gcloud auth application-default login` makes
        std::fs::write(&key, json!({ "type": "authorized_user", "client_id": "c", "client_secret": "s/1", "refresh_token": "r" }).to_string()).unwrap();
        assert_eq!(sign_in_form(&key).unwrap(), "grant_type=refresh_token&client_id=c&client_secret=s%2F1&refresh_token=r");
        let _ = std::fs::remove_dir_all(&at);
    }
}
