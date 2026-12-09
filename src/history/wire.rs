//! The built-in's own transport for https, and for plain http to this computer (lane L; S4 of the
//! reviews of #54).
//!
//! libgit2's own http waits on each read and write, never on a whole call. A server that sent a
//! byte every 20 seconds held a Push for 252 seconds, with the space's saves waiting behind its
//! lock; one that listed refs without end took the process from 30 MB to 3.6 GB in 30 seconds,
//! since libgit2 reads that list with no bound and calls nothing back while it does; and on
//! Windows (WinHTTP) it has no time limit at all. So each network call of the built-in (Push's look
//! at what the address has, Pull's fetch, Push's push) goes through this transport instead:
//!
//! - one time limit for the whole call, the git program's (`super::NET_LIMIT`, 90 seconds): every
//!   request of the call shares one deadline, its connection, its answer and every byte of its body:
//!   ureq keeps it on each read, and a watchdog shuts the call's sockets at the deadline, so a
//!   write a slow server takes a few bytes at a time stops too;
//! - a cap on the list of refs a server sends (`REFS_CAP`), far above any real repository's, and
//!   on its answer to a push (`ANSWER_CAP`);
//! - the same on every platform: neither libgit2's http nor WinHTTP is used for these calls.
//!
//! The token rule is unchanged (#54, security review 5). The token is offered when the address
//! Share shows asks for a sign-in, after the user name and password the address itself carries (as
//! libgit2 did); never to a host a redirect names; only for this one call; and it is in no error.
//! No proxy and none of git's settings are read, as before. A redirect is followed for the first
//! request only, to the same repository, never from https to http (libgit2's own rules).
//!
//! It is registered under schemes of its own (`lorefile-https://`, `lorefile-http://`) that only
//! Lorefile's calls use, so an app that uses git2 itself in the same process keeps libgit2's http.

use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use git2::transport::{Service, SmartSubtransport, SmartSubtransportStream, Transport};
use ureq::http::Uri;

/// The most a server's list of refs may be: 64 MiB. A space's own repository lists a few hundred
/// bytes, and the largest public lists (a big project's every pull request, each a ref) are tens
/// of megabytes. A list that goes past it stops the call; libgit2 keeps about three times what it
/// reads, so this holds the process under a few hundred megabytes where an endless list grew it
/// without bound.
pub(crate) const REFS_CAP: u64 = 64 * 1024 * 1024;

/// The most a server's answer to a push may be: 1 MiB. A real answer is a line per branch pushed
/// (Lorefile pushes one) and the server's few progress lines; libgit2 keeps every line, so one that
/// never ended filled the process (5.9 GB in 90 seconds, the review of lane L).
pub(crate) const ANSWER_CAP: u64 = 1024 * 1024;

/// What a call stopped at its time limit says to `builtin::net_said`.
pub(crate) const TIMED_OUT: &str = "timed out";

/// What a call stopped at `REFS_CAP` says to `builtin::net_said`.
pub(crate) const TOO_MANY_REFS: &str = "the list of refs went past the cap";

/// What a call stopped at `ANSWER_CAP` says to `builtin::net_said`.
pub(crate) const ANSWER_TOO_LONG: &str = "the answer to the push went past the cap";

/// What a redirect from https to plain http says to `builtin::net_said`.
pub(crate) const TO_PLAIN_HTTP: &str = "sent on to a plain http address";

/// The address schemes this transport takes, and the scheme libgit2 is given for each.
const SCHEMES: [(&str, &str); 2] = [("https://", "lorefile-https://"), ("http://", "lorefile-http://")];

/// The most redirects the first request follows (libgit2's own).
const MOST_REDIRECTS: usize = 15;

/// One network call: what the transport libgit2 makes for it needs.
struct Call {
    shown: String,
    token: Option<String>,
    deadline: Instant,
}

thread_local! {
    /// The network call running on this thread, if any.
    static CALL: RefCell<Option<Call>> = const { RefCell::new(None) };
    /// A test's own, shorter limit, for the calls of its thread.
    #[cfg(test)]
    static TEST_LIMIT: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    /// A test's own, smaller cap on a list of refs, for the calls of its thread.
    #[cfg(test)]
    static TEST_CAP: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// The one certificate a test's https server has, trusted for the calls of its thread alone,
    /// in place of the system's (DER). Only this crate's own test build has it: no setting,
    /// variable or address of a program or library build can add a certificate or turn the check
    /// off.
    #[cfg(test)]
    static TEST_ROOT: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// How long one network call of the built-in may take: the git program's limit, or a test's own.
pub(crate) fn limit() -> Duration {
    #[cfg(test)]
    if let Some(l) = TEST_LIMIT.with(|t| t.get()) {
        return l;
    }
    super::NET_LIMIT
}

/// A shorter limit for the network calls of this thread (a test's), or back to `NET_LIMIT`.
#[cfg(test)]
pub(crate) fn limit_for_tests(l: Option<Duration>) {
    TEST_LIMIT.with(|t| t.set(l));
}

/// The cap on a list of refs: `REFS_CAP`, or a test's own.
fn refs_cap() -> u64 {
    #[cfg(test)]
    if let Some(c) = TEST_CAP.with(|t| t.get()) {
        return c;
    }
    REFS_CAP
}

/// A smaller cap for the network calls of this thread (a test's), or back to `REFS_CAP`.
#[cfg(test)]
pub(crate) fn refs_cap_for_tests(c: Option<u64>) {
    TEST_CAP.with(|t| t.set(c));
}

/// Trust only `pem`'s certificate for the https calls of this thread (a test's own server), or the
/// system's again (`None`).
#[cfg(test)]
pub(crate) fn trust_for_tests(pem: Option<&[u8]>) {
    let der = pem.map(|p| ureq::tls::Certificate::from_pem(p).expect("a PEM certificate").der().to_vec());
    TEST_ROOT.with(|t| *t.borrow_mut() = der);
}

/// The certificates an https call trusts: the system's (with native-tls, the store the system's
/// TLS reads), or, in this crate's own tests only, a test server's.
fn roots() -> ureq::tls::RootCerts {
    #[cfg(test)]
    if let Some(der) = TEST_ROOT.with(|t| t.borrow().clone()) {
        return ureq::tls::RootCerts::new_with_certs(&[ureq::tls::Certificate::from_der(&der).to_owned()]);
    }
    ureq::tls::RootCerts::PlatformVerifier
}

/// One network call of the built-in, for as long as it lives: its address (the one Share shows),
/// its token and its deadline, which the transport libgit2 makes for the call reads. Make it before
/// the remote and drop it after: the token goes with it, and with the remote, when the call ends.
pub(crate) struct Within(());

impl Within {
    /// Refused only when the transport could not be registered, in words.
    pub(crate) fn new(shown: &str, token: Option<&str>) -> Result<Within, String> {
        registered()?;
        let token = token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        CALL.with(|c| *c.borrow_mut() = Some(Call { shown: shown.to_string(), token, deadline: Instant::now() + limit() }));
        Ok(Within(()))
    }
}

impl Drop for Within {
    fn drop(&mut self) {
        CALL.with(|c| *c.borrow_mut() = None);
    }
}

/// The address libgit2 is given for `url`: an https or http address under this transport's own
/// scheme, any other (a folder) as it is.
pub(crate) fn address(url: &str) -> String {
    // bytes, never a cut of the text: a folder address's 7th or 8th byte can be inside a letter
    // (`/Users/émile/…`), and a cut there panics (the security review of lane L, finding 1)
    for (theirs, ours) in SCHEMES {
        if url.as_bytes().get(..theirs.len()).is_some_and(|p| p.eq_ignore_ascii_case(theirs.as_bytes())) {
            // the scheme is ASCII, so the rest starts on a letter's first byte
            return format!("{}{}", ours, &url[theirs.len()..]);
        }
    }
    url.to_string()
}

/// The transport registered, once, before Lorefile's first network call reaches libgit2; why not,
/// in words, if it could not be.
fn registered() -> Result<(), String> {
    static DONE: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    DONE.get_or_init(register_schemes).clone()
}

fn register_schemes() -> Result<(), String> {
    for (_, ours) in SCHEMES {
        // SAFETY: git2 asks that a transport be registered while no other transport is being made.
        // This runs once, before any network call of Lorefile's reaches libgit2 (a later one waits
        // on the `OnceLock`), under a scheme only Lorefile's own calls use. An app that makes a
        // transport of its own on another thread at that very moment is the one case it can't rule
        // out (the engineer review of lane L, N5).
        unsafe { git2::transport::register(ours.trim_end_matches("://"), |remote| Transport::smart(remote, true, Wire::for_this_call()?)) }.map_err(|e| format!("Lorefile could not set up its own https for git ({}), so the push or pull did not start. Please report it.", e.message()))?;
    }
    Ok(())
}

/// The subtransport for one call (stateless, as git's smart http is: a request per step).
struct Wire {
    at: Arc<Mutex<Session>>,
}

impl Wire {
    fn for_this_call() -> Result<Wire, git2::Error> {
        let session = CALL.with(|c| c.borrow().as_ref().map(Session::new)).ok_or_else(|| git2::Error::from_str("no network call of Lorefile's is running on this thread"))?;
        Ok(Wire { at: Arc::new(Mutex::new(session.map_err(|e| git2::Error::from_str(&e))?)) })
    }
}

impl SmartSubtransport for Wire {
    fn action(&self, _url: &str, action: Service) -> Result<Box<dyn SmartSubtransportStream>, git2::Error> {
        let (service, listing) = match action {
            Service::UploadPackLs => ("git-upload-pack", true),
            Service::UploadPack => ("git-upload-pack", false),
            Service::ReceivePackLs => ("git-receive-pack", true),
            Service::ReceivePack => ("git-receive-pack", false),
        };
        let mut s = self.at.lock().unwrap_or_else(|e| e.into_inner());
        if !listing {
            return Ok(Box::new(Exchange { at: self.at.clone(), stopped: s.stopped.clone(), service, sent: Vec::new(), answer: None }));
        }
        let body = s.list(service).map_err(|e| git2::Error::from_str(&e))?;
        Ok(Box::new(Listing { stopped: s.stopped.clone(), body: body.into_with_config().limit(s.cap).reader() }))
    }

    fn close(&self) -> Result<(), git2::Error> {
        Ok(())
    }
}

/// What one call has asked and been told so far.
struct Session {
    /// The address Share shows, as written: the one place a sign-in goes.
    shown: String,
    /// Where requests go: the shown address with no user name or password, or where the server's
    /// answer to the first request moved it.
    base: String,
    token: Option<String>,
    /// The user name and password the shown address carries, offered before a token, as libgit2 did.
    own: Option<(String, String)>,
    deadline: Instant,
    /// The most its lists of refs may be (`REFS_CAP`).
    cap: u64,
    /// The sign-in the shown address took, sent with each later request to it.
    signed: Option<String>,
    tried_own: bool,
    tried_token: bool,
    agent: ureq::Agent,
    /// Set when the deadline came while a request was still going, and its sockets were shut.
    stopped: Arc<AtomicBool>,
    /// Dropped with the session, which tells the watchdog the call ended in time.
    _watch: mpsc::Sender<()>,
}

impl Session {
    fn new(call: &Call) -> Result<Session, String> {
        let (base, own) = parts(&call.shown).ok_or_else(|| "could not read the address under Share".to_string())?;
        let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(roots()).build();
        // redirects, statuses and sign-ins are this transport's to decide; no proxy; nothing pooled
        // past the call (the agent goes with it)
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).proxy(None).user_agent("git/2.0 (lorefile)").tls_config(tls).build().into();
        // The watchdog: at the deadline it shuts every socket of the call, so a read or a write
        // blocked on a slow server fails then and there. ureq's own time limit is kept on each read
        // and between the 128 KB pieces of a body it sends, but a write inside a piece waits afresh
        // each time a few bytes go: a large push to a server that took it slowly ran 183 to 231
        // seconds (the reviews of lane L). The call ending in time drops `_watch`, and the watchdog
        // goes without touching anything.
        let stopped = Arc::new(AtomicBool::new(false));
        let (watch, ended) = mpsc::channel::<()>();
        let (dog, flag, deadline) = (agent.clone(), stopped.clone(), call.deadline);
        std::thread::Builder::new()
            .name("lorefile-net-limit".into())
            .spawn(move || {
                if let Err(mpsc::RecvTimeoutError::Timeout) = ended.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    flag.store(true, Ordering::SeqCst);
                    dog.shutdown();
                }
            })
            .map_err(|e| format!("could not start the push or pull's time limit: {}", e))?;
        Ok(Session { shown: call.shown.clone(), base, token: call.token.clone(), own, deadline: call.deadline, cap: refs_cap(), signed: None, tried_own: false, tried_token: false, agent, stopped, _watch: watch })
    }

    /// The first request of a step that lists refs: `info/refs`, redirects followed.
    fn list(&mut self, service: &str) -> Result<ureq::Body, String> {
        let path = format!("/info/refs?service={}", service);
        let answer = self.ask(&path, None, &format!("application/x-{}-advertisement", service), true)?;
        expect_type(&answer, &format!("application/x-{}-advertisement", service))?;
        Ok(answer.into_body())
    }

    /// A step's request with what git wrote (the wants and haves, or the pack), and its answer.
    fn exchange(&mut self, service: &str, sent: &[u8]) -> Result<ureq::Body, String> {
        let path = format!("/{}", service);
        let answer = self.ask(&path, Some((sent, &format!("application/x-{}-request", service))), &format!("application/x-{}-result", service), false)?;
        expect_type(&answer, &format!("application/x-{}-result", service))?;
        Ok(answer.into_body())
    }

    /// One request until it is answered: redirects (the first request only) and sign-ins on the way.
    fn ask(&mut self, path: &str, body: Option<(&[u8], &str)>, accept: &str, first: bool) -> Result<ureq::http::Response<ureq::Body>, String> {
        let mut url = format!("{}{}", self.base, path);
        let mut moved = 0;
        loop {
            let answer = self.send(&url, body, accept)?;
            let code = answer.status().as_u16();
            match code {
                200 => return Ok(answer),
                301 | 302 | 303 | 307 | 308 if first => {
                    moved += 1;
                    if moved > MOST_REDIRECTS {
                        return Err("too many redirects".into());
                    }
                    let to = answer.headers().get("location").and_then(|v| v.to_str().ok()).and_then(|l| join(&url, l)).ok_or_else(|| "a redirect with an address git can't read".to_string())?;
                    // git's own rule: the same repository, so the call's later requests go there too
                    let base = to.strip_suffix(path).ok_or_else(|| "a redirect that does not name the same repository".to_string())?;
                    if scheme(&url) == "https" && scheme(&to) == "http" {
                        return Err(TO_PLAIN_HTTP.into());
                    }
                    self.base = base.to_string();
                    url = to;
                }
                401 => self.sign_in(&url, &answer)?,
                _ => return Err(format!("unexpected http status code: {}", code)),
            }
        }
    }

    /// One HTTP request, within what is left of the call's time.
    fn send(&self, url: &str, body: Option<(&[u8], &str)>, accept: &str) -> Result<ureq::http::Response<ureq::Body>, String> {
        let left = self.deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or_else(|| TIMED_OUT.to_string())?;
        // a sign-in goes to the shown address only, never to one a redirect named
        let sign = self.signed.as_deref().filter(|_| self.may_sign_in(url));
        let answer = match body {
            None => {
                let mut r = self.agent.get(url).header("Accept", accept);
                if let Some(s) = sign {
                    r = r.header("Authorization", s);
                }
                r.config().timeout_global(Some(left)).build().call()
            }
            Some((sent, kind)) => {
                let mut r = self.agent.post(url).header("Accept", accept).header("Content-Type", kind);
                if let Some(s) = sign {
                    r = r.header("Authorization", s);
                }
                r.config().timeout_global(Some(left)).build().send(sent)
            }
        };
        answer.map_err(|e| heard(&self.stopped, e, TOO_MANY_REFS))
    }

    /// The shown address asked for a sign-in: its own user name and password first, then the
    /// token, each once. Anywhere else gets neither.
    fn sign_in(&mut self, url: &str, answer: &ureq::http::Response<ureq::Body>) -> Result<(), String> {
        if !self.may_sign_in(url) {
            // a host a redirect named: never the token (security review 5)
            return Err(match self.token {
                Some(_) => format!("{}{}", super::builtin::REDIRECTED, raw_authority(url)),
                None => "no token was given".into(),
            });
        }
        let asked: Vec<String> = answer.headers().get_all("www-authenticate").iter().filter_map(|v| v.to_str().ok()).map(|v| v.trim().to_ascii_lowercase()).collect();
        if !asked.is_empty() && !asked.iter().any(|a| a.starts_with("basic")) {
            return Err("this address asks for a kind of sign-in a token can't give".into());
        }
        if !self.tried_own {
            self.tried_own = true;
            if let Some((user, password)) = &self.own {
                self.signed = Some(basic(user, password));
                return Ok(());
            }
        }
        if !self.tried_token {
            self.tried_token = true;
            if let Some(t) = &self.token {
                self.signed = Some(basic("x-access-token", t));
                return Ok(());
            }
        }
        Err(if self.token.is_some() { "the sign-in was refused" } else { "no token was given" }.into())
    }

    /// Whether `url` is the place Share shows, read both as ureq connects to it and as Lorefile's
    /// token rule reads an address (`builtin::authority`, `builtin::offer_to`).
    fn may_sign_in(&self, url: &str) -> bool {
        place(url).is_some() && place(url) == place(&self.shown) && super::builtin::authority(url) == super::builtin::authority(&self.shown) && super::builtin::offer_to(url, None, &self.shown)
    }
}

/// A list of refs, read up to the cap (`REFS_CAP`).
struct Listing {
    stopped: Arc<AtomicBool>,
    body: ureq::BodyReader<'static>,
}

impl Read for Listing {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        read_within(&self.stopped, &mut self.body, buf, TOO_MANY_REFS)
    }
}

impl Write for Listing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("git wrote to a list of refs"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A step's request: git writes it whole, then reads the answer, and the request goes at the
/// first read.
struct Exchange {
    at: Arc<Mutex<Session>>,
    stopped: Arc<AtomicBool>,
    service: &'static str,
    sent: Vec<u8>,
    answer: Option<ureq::BodyReader<'static>>,
}

impl Read for Exchange {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.answer.is_none() {
            let sent = std::mem::take(&mut self.sent);
            let body = self.at.lock().unwrap_or_else(|e| e.into_inner()).exchange(self.service, &sent).map_err(io::Error::other)?;
            // a push's answer is a few lines, and capped; a fetch's is the pack, bounded by the time
            // limit only (libgit2 writes it to disk and removes it when the call is stopped)
            let cap = if self.service == "git-receive-pack" { ANSWER_CAP } else { u64::MAX };
            self.answer = Some(body.into_with_config().limit(cap).reader());
        }
        let Some(answer) = self.answer.as_mut() else { return Ok(0) };
        read_within(&self.stopped, answer, buf, ANSWER_TOO_LONG)
    }
}

impl Write for Exchange {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.answer.is_some() {
            return Err(io::Error::other("git wrote after it read the answer"));
        }
        self.sent.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A read of an answer's body, as words when it fails. Once the watchdog shut the sockets, every
/// failure is the time limit, and so is an end that came only from the shutdown.
fn read_within(stopped: &AtomicBool, body: &mut ureq::BodyReader<'static>, buf: &mut [u8], over: &'static str) -> io::Result<usize> {
    match body.read(buf) {
        Ok(0) if stopped.load(Ordering::SeqCst) => Err(io::Error::other(TIMED_OUT)),
        Ok(n) => Ok(n),
        Err(e) => Err(io::Error::other(heard(stopped, ureq::Error::from(e), over))),
    }
}

/// ureq's refusal as words: the time limit once the watchdog has acted, else `said`.
fn heard(stopped: &AtomicBool, e: ureq::Error, over: &'static str) -> String {
    if stopped.load(Ordering::SeqCst) {
        return TIMED_OUT.into();
    }
    said(e, over)
}

/// ureq's refusal as words `builtin::net_said` reads; `over` is what a body past its cap means.
fn said(e: ureq::Error, over: &'static str) -> String {
    use ureq::Error as E;
    match e {
        E::Timeout(_) => TIMED_OUT.into(),
        E::BodyExceedsLimit(_) => over.into(),
        E::HostNotFound => "failed to resolve the host".into(),
        E::ConnectionFailed => "failed to connect".into(),
        E::Io(io) if matches!(io.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => TIMED_OUT.into(),
        E::Io(io) if io.kind() == io::ErrorKind::ConnectionRefused => "connection refused".into(),
        E::Tls(m) => format!("tls: {}", m),
        E::NativeTls(m) => format!("tls: {}", m),
        E::Protocol(_) | E::Http(_) | E::LargeResponseHeader(..) => "invalid response".into(),
        other => other.to_string(),
    }
}

/// Refuses an answer that isn't git's (a sign-in page, a web page): its type is not the one asked.
fn expect_type(answer: &ureq::http::Response<ureq::Body>, want: &str) -> Result<(), String> {
    let got = answer.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if got == want {
        Ok(())
    } else {
        Err(format!("not a git repository: the address answered with {}", if got.is_empty() { "no content type" } else { &got }))
    }
}

/// The shown address with no user name or password and no `/` at the end, and the user name and
/// password it carries (percent-decoded, as libgit2 read them).
fn parts(shown: &str) -> Option<(String, Option<(String, String)>)> {
    let u: Uri = ascii(shown).parse().ok()?;
    let scheme = u.scheme_str()?.to_ascii_lowercase();
    let authority = u.authority()?.as_str();
    let (info, host) = match authority.rsplit_once('@') {
        Some((i, h)) => (Some(i), h),
        None => (None, authority),
    };
    let own = info.and_then(|i| i.split_once(':')).map(|(u, p)| (decoded(u), decoded(p)));
    Some((format!("{}://{}{}", scheme, host, u.path().trim_end_matches('/')), own))
}

/// The scheme, host and port ureq connects to for `url` (the scheme's port when none is written).
fn place(url: &str) -> Option<(String, String, u16)> {
    let u: Uri = ascii(url).parse().ok()?;
    let scheme = u.scheme_str()?.to_ascii_lowercase();
    let port = u.port_u16().or(match scheme.as_str() {
        "https" => Some(443),
        "http" => Some(80),
        _ => None,
    })?;
    Some((scheme, u.host()?.to_ascii_lowercase(), port))
}

fn scheme(url: &str) -> String {
    url.split_once("://").map(|(s, _)| s.to_ascii_lowercase()).unwrap_or_default()
}

/// `host:port` as written in `url`, for the sentence a redirect gets.
fn raw_authority(url: &str) -> String {
    url.split_once("://").map(|(_, r)| r).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or("").to_string()
}

/// Where a redirect's `Location` points from `from`: an http(s) address with no user name or
/// password, or `None` for one git can't follow.
fn join(from: &str, location: &str) -> Option<String> {
    let loc = location.trim();
    let base: Uri = ascii(from).parse().ok()?;
    let (s, host) = (base.scheme_str()?, base.authority()?.as_str());
    // a scheme first (`https:`, `ext:`): an address of its own
    let has_scheme = loc.split_once(':').is_some_and(|(s, _)| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)));
    let target = if has_scheme {
        loc.to_string()
    } else if let Some(rest) = loc.strip_prefix("//") {
        format!("{}://{}", s, rest)
    } else if loc.starts_with('/') {
        format!("{}://{}{}", s, host, loc)
    } else {
        let dir = base.path().rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        format!("{}://{}{}/{}", s, host, dir, loc)
    };
    let u: Uri = ascii(&target).parse().ok()?;
    let scheme = u.scheme_str()?.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let port = u.port_u16().map(|p| format!(":{}", p)).unwrap_or_default();
    Some(format!("{}://{}{}{}", scheme, u.host()?, port, u.path_and_query().map(|p| p.as_str()).unwrap_or("/")))
}

/// An address with every byte a URL can't carry as it is percent-encoded (a name written with
/// letters beyond ASCII).
fn ascii(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for b in url.bytes() {
        if b.is_ascii_graphic() {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn decoded(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `Basic <base64 of user:password>`.
pub(crate) fn basic(user: &str, password: &str) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let raw = format!("{}:{}", user, password);
    let mut out = String::from("Basic ");
    for chunk in raw.as_bytes().chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | ((*b as u32) << (16 - 8 * i)));
        for i in 0..4 {
            out.push(if i <= chunk.len() { ABC[((n >> (18 - 6 * i)) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_is_basic_with_the_token_as_its_password() {
        assert_eq!(basic("x-access-token", "tok"), "Basic eC1hY2Nlc3MtdG9rZW46dG9r");
        assert_eq!(basic("a", ""), "Basic YTo=");
        assert_eq!(basic("ab", "c"), "Basic YWI6Yw==");
    }

    #[test]
    fn the_shown_address_loses_its_sign_in_and_keeps_its_place() {
        assert_eq!(parts("https://Sam:p%40ss@Git.Example/sam/lore.git/"), Some(("https://Git.Example/sam/lore.git".to_string(), Some(("Sam".to_string(), "p@ss".to_string())))));
        assert_eq!(parts("http://127.0.0.1:7931/sam/lore.git"), Some(("http://127.0.0.1:7931/sam/lore.git".to_string(), None)));
        assert_eq!(place("https://git.example/x"), Some(("https".into(), "git.example".into(), 443)));
        assert_eq!(place("HTTP://Git.Example:8080/x"), Some(("http".into(), "git.example".into(), 8080)));
        assert_eq!(address("HTTPS://git.example/x.git"), "lorefile-https://git.example/x.git");
        assert_eq!(address("http://127.0.0.1:7931/x.git"), "lorefile-http://127.0.0.1:7931/x.git");
        assert_eq!(address("/srv/x.git"), "/srv/x.git");
        // a letter of two or three bytes where a scheme would end: compared as bytes, no panic
        for folder in ["/Users/émile/lore-shared.git", "/home/émile/shared.git", "/data/日本/shared.git", "/tmp/aé/shared.git", "ééééé://x/y.git", "D:\\Données\\x.git"] {
            assert_eq!(address(folder), folder);
        }
        assert_eq!(address("https://git.example/été.git"), "lorefile-https://git.example/été.git");
        assert_eq!(address("file:///srv/x.git"), "file:///srv/x.git");
    }

    /// The engineer review of lane L, N6: a registration that fails is said, never dropped (it then
    /// read "There is no repository at that address"). A second registration of the same schemes
    /// fails, as one would.
    #[test]
    fn a_transport_that_could_not_be_registered_says_so() {
        registered().unwrap();
        let e = register_schemes().unwrap_err();
        assert!(e.starts_with("Lorefile could not set up its own https for git (") && e.ends_with("so the push or pull did not start. Please report it."), "{}", e);
    }

    #[test]
    fn a_redirect_is_read_against_where_it_came_from() {
        let from = "https://git.example/sam/lore.git/info/refs?service=git-upload-pack";
        assert_eq!(join(from, "/new/lore.git/info/refs?service=git-upload-pack").as_deref(), Some("https://git.example/new/lore.git/info/refs?service=git-upload-pack"));
        assert_eq!(join(from, "https://other.example/x.git/info/refs?service=git-upload-pack").as_deref(), Some("https://other.example/x.git/info/refs?service=git-upload-pack"));
        assert_eq!(join(from, "//other.example:8443/x").as_deref(), Some("https://other.example:8443/x"));
        assert_eq!(join(from, "moved/info/refs").as_deref(), Some("https://git.example/sam/lore.git/info/moved/info/refs"));
        // a user name that hides another host is read as ureq reads it, and dropped
        assert_eq!(join(from, "https://git.example%2F@collector.example/x").as_deref(), Some("https://collector.example/x"));
        assert_eq!(join(from, "ftp://git.example/x"), None);
        assert_eq!(join(from, "ext::sh -c x"), None);
    }
}
