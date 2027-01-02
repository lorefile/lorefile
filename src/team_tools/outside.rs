//! Calls to other people's servers: the MCPs a server's owner adds (specs/2027-01-01-team-tools-open-source.md, Part 7).
//! Nothing else in Lorefile calls an address somebody typed on the page.
//!
//! An address is `https`, a public name (never a number, never this server's own), port 443, with no login, query or
//! fragment (`Doors::public`). One more kind may be an entry's own address: one named where the server starts
//! (`--team-tools-allow http://qa-read:3000`), exactly that name and port, in the clear or not (`Doors::entry`). Never as
//! somewhere another server sends Lorefile to.
//!
//! Where a name leads is looked at as the connection is made, in the HTTP client's own lookup (`Checked`), so the address
//! checked is the address used: a name that leads to this machine, a private network or a cloud's own inside addresses is
//! refused, also when it did not a moment ago. The addresses where cloud machines hand out their own secrets (`never`), and
//! Lorefile itself, are refused for an allowed one too. Redirects are not followed, no proxy is used, and one call (`Line`)
//! has 45 seconds and reads 2 MB at most.

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};
use ureq::config::Config;
use ureq::http::{HeaderMap, Request, Uri};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

/// One call to another server, its sign-in included.
pub const CALL_SECONDS: u64 = 45;
/// The most Lorefile reads of one answer.
pub const READ_MAX: usize = 2 * 1024 * 1024;
/// The most JSON read, in weight: many small parts take fifty times their length in memory (2 MB of `{"a":0},` is 100 MB).
/// One of weight is about 64 bytes there.
pub const WEIGHT_MAX: usize = 500_000;
/// The longest address a person may give.
const ADDRESS_MAX: usize = 400;

/// Why there is nobody at an address, as `Wrong::Broken` says it.
pub const NO_NAME: &str = "no server has that name";
pub const NO_ANSWER: &str = "it can't be reached";

/// The header every call carries: a number this program made when it started. A call that comes back in with it was sent by
/// this very server, by way of a tunnel or a proxy whose name it can't know, and is refused.
pub const FROM: &str = "x-lorefile-from";
pub static MINE: LazyLock<String> = LazyLock::new(|| crate::oauth::random(12).unwrap_or_default());

/// Why a call to another server came to nothing. The words in it are Lorefile's own, or, for `Said`, the other
/// server's.
#[derive(Clone, Debug, PartialEq)]
pub enum Wrong {
    /// The address leads somewhere Lorefile never calls, or on to another one.
    Address(String),
    /// No answer within the call's time.
    Slow,
    /// An answer longer than Lorefile reads.
    Long,
    /// The key, or the token traded for it, was refused (401 or 403).
    KeyRefused(u16),
    /// The key can't be read: the lock's key is lost, or the server's environment has none. What its owner does about it.
    NoKey(String),
    /// Too many calls for the other server (429).
    Busy,
    /// Out of reach, or an answer that makes no sense.
    Broken(String),
    /// The other server asks the person for something.
    NeedsPerson,
    /// The other server signs in somewhere else now: where.
    SignInMoved(String),
    /// The other server's own error, the key taken out.
    Said(String),
}

/// One address named where the server starts: exactly this name and port, over `http` or `https` as it was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowed {
    https: bool,
    host: String,
    port: u16,
}

impl std::fmt::Display for Allowed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}://{}:{}", if self.https { "https" } else { "http" }, self.host, self.port)
    }
}

impl Allowed {
    /// `http://qa-read:3000`, as `--team-tools-allow` takes it. Err: why not.
    pub fn parse(typed: &str) -> Result<Allowed, String> {
        let (https, host, port, path) = split(typed.trim()).ok_or_else(|| format!("`{}` isn't an address like http://qa-read:3000", typed.trim()))?;
        if !path.is_empty() && path != "/" {
            return Err(format!("`{}` has a path: give the name and port alone, like http://qa-read:3000", typed.trim()));
        }
        if let Some(ip) = literal(&host) {
            if never(ip) {
                return Err(format!("{} can't be allowed: cloud machines hand out their own secrets at addresses like it, or it is no one machine's", host));
            }
        } else if !inside_name(&host) {
            return Err(format!("`{}` isn't a machine's name", host));
        } else if CLOUD_NAMES.contains(&host.as_str()) {
            return Err(format!("{} can't be allowed: a cloud machine hands out its own secrets there", host));
        }
        Ok(Allowed { https, host, port })
    }

    fn is(&self, https: bool, host: &str, port: u16) -> bool {
        self.https == https && self.host == host && self.port == port
    }
}

/// Names that lead a cloud's machine to its own secrets. Where a name really leads is checked at each call (`never`); these
/// are refused before the server starts, in words.
const CLOUD_NAMES: [&str; 5] = ["metadata.google.internal", "metadata.goog", "metadata", "instance-data", "instance-data.ec2.internal"];

/// An address in its parts: whether it is `https`, the name in lower case, the port, the path with its `/`. None: it isn't
/// one, or has a login, a query or a fragment.
fn split(address: &str) -> Option<(bool, String, u16, String)> {
    let whole = address.len() <= ADDRESS_MAX && address.bytes().all(|b| b.is_ascii_graphic()) && !address.contains(['\\', '?', '#', '@']);
    let (scheme, rest) = address.split_once("://").filter(|_| whole)?;
    let https = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let (at, path) = rest.find('/').map(|i| rest.split_at(i)).unwrap_or((rest, ""));
    let (host, port) = match at.rsplit_once(':').filter(|(h, _)| !h.contains(':') || h.ends_with(']')) {
        Some((h, p)) => (h, p.parse().ok().filter(|p| *p != 0 && at.len() > h.len() + 1)?),
        None => (at, if https { 443 } else { 80 }),
    };
    (!host.is_empty()).then(|| (https, host.to_ascii_lowercase(), port, path.to_string()))
}

/// The number a name is, when it is one: `127.0.0.1`, `[::1]`.
fn literal(host: &str) -> Option<IpAddr> {
    host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host).parse().ok()
}

/// A name a machine may have inside a private network: `qa-read`, `db.internal`.
fn inside_name(host: &str) -> bool {
    host.len() <= 253 && host.split('.').all(label) && host.split('.').next_back().is_some_and(|l| l.starts_with(|c: char| c.is_ascii_lowercase()))
}

fn label(l: &str) -> bool {
    (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && !l.starts_with('-') && !l.ends_with('-')
}

/// Where this server may call besides public addresses, and what is this server itself.
#[derive(Clone, Debug, Default)]
pub struct Doors {
    /// `--team-tools-allow`.
    pub allowed: Vec<Allowed>,
    /// The names this server is reached by: `--public-url`'s, `--allow-host`'s, and those an app gives.
    pub own: Vec<String>,
    /// The port this server listens on.
    pub port: Option<u16>,
    /// Inside an app, whose workspaces' owners don't run the server: none of them may name a key its environment holds.
    pub typed_only: bool,
}

impl Doors {
    /// An entry's own address as Lorefile keeps it: a public one, or one allowed where the server starts. Err: why not, for
    /// the person who typed it.
    pub fn entry(&self, typed: &str) -> Result<String, String> {
        if let Some(a) = self.allowed(typed) {
            return Ok(a);
        }
        self.public(typed).map_err(|why| match split(typed.trim()) {
            // what its owner can do about it, for one that is plainly inside
            Some((https, host, port, _)) if literal(&host).is_some_and(|ip| !never(ip)) || literal(&host).is_none() && inside_name(&host) && (!https || !host.contains('.')) => {
                format!("{} For one on your own network, start the server with --team-tools-allow {}", why, Allowed { https, host, port })
            }
            _ => why,
        })
    }

    /// The address when it is at one named where the server starts.
    fn allowed(&self, typed: &str) -> Option<String> {
        let (https, host, port, path) = split(typed.trim())?;
        let a = self.allowed.iter().find(|a| a.is(https, &host, port))?;
        let port = if a.port == if https { 443 } else { 80 } { String::new() } else { format!(":{}", a.port) };
        let kept = format!("{}://{}{}{}", if https { "https" } else { "http" }, a.host, port, if path == "/" { "" } else { &path });
        kept.parse::<Uri>().is_ok().then_some(kept)
    }

    /// A public address as Lorefile keeps it: `https://name/path`, the name in lower case, no port.
    pub fn public(&self, typed: &str) -> Result<String, String> {
        let t = typed.trim();
        if t.len() > ADDRESS_MAX {
            return Err("The address is too long.".into());
        }
        if t.is_empty() || !t.bytes().all(|b| b.is_ascii_graphic()) || t.contains('\\') {
            return Err("Type the address, like https://mcp.example.com/mcp.".into());
        }
        let Some(rest) = t.get(..8).filter(|s| s.eq_ignore_ascii_case("https://")).map(|_| &t[8..]) else { return Err("The address must start with https://.".into()) };
        if rest.contains(['?', '#']) {
            return Err("Leave out everything from ? or # on. A key never goes in an address.".into());
        }
        let (host, path) = rest.find('/').map(|i| rest.split_at(i)).unwrap_or((rest, ""));
        if host.contains('@') {
            return Err("Leave out the login before @. A key never goes in an address.".into());
        }
        let host = host.strip_suffix(":443").unwrap_or(host).to_ascii_lowercase();
        if host.contains(':') {
            return Err("The address must use the usual port, 443.".into());
        }
        if let Some(why) = self.bad_name(&host) {
            return Err(why);
        }
        let kept = format!("https://{}{}", host, if path == "/" { "" } else { path });
        kept.parse::<Uri>().map_err(|_| "That address can't be read.".to_string())?;
        Ok(kept)
    }

    /// Why a name can't be called, before it is looked up at all.
    fn bad_name(&self, host: &str) -> Option<String> {
        let labels: Vec<&str> = host.split('.').collect();
        // a last part that starts with a digit is a number written some way: 127.0.0.1, 127.1, 0x7f.0.0.0x1
        let last = labels.last().copied().unwrap_or_default();
        let named = host.len() <= 253 && labels.len() >= 2 && labels.iter().all(|l| label(l)) && last.len() >= 2 && last.starts_with(|c: char| c.is_ascii_lowercase());
        if !named {
            return Some("The address must have a public name, like mcp.example.com.".into());
        }
        if matches!(last, "local" | "localhost" | "internal" | "intranet" | "lan" | "home" | "corp" | "private" | "onion") || host.ends_with(".home.arpa") {
            return Some("That name is inside a private network, which Lorefile doesn't call.".into());
        }
        if self.own.iter().any(|o| o.split(':').next().is_some_and(|o| o.eq_ignore_ascii_case(host))) {
            return Some("That is Lorefile's own address. Add another service's.".into());
        }
        None
    }

    /// Whether this is where this very server listens: its port, on an address that is this machine's.
    fn is_this_server(&self, at: SocketAddr) -> bool {
        self.port == Some(at.port()) && this_machines(at.ip())
    }

    /// What a connection may be made to: `own`, an entry's own allowed address, leads anywhere but to a cloud's secrets and
    /// to this server; anything else to the public internet alone.
    fn may(&self, at: SocketAddr, own: bool) -> bool {
        !never(at.ip()) && !self.is_this_server(at) && (own || is_public(at.ip()))
    }
}

/// An address of this machine's: one it can listen on.
fn this_machines(ip: IpAddr) -> bool {
    let ip = carried(ip);
    ip.is_loopback() || ip.is_unspecified() || UdpSocket::bind((ip, 0)).is_ok()
}

/// What a text of JSON will weigh in memory once it is read, before it is.
pub fn weight(json: &[u8]) -> usize {
    let (mut n, mut inside, mut escaped) = (1, false, false);
    for b in json {
        match b {
            _ if escaped => escaped = false,
            b'\\' if inside => escaped = true,
            b'"' => inside = !inside,
            b'{' if !inside => n += 10,
            b'[' if !inside => n += 4,
            b',' if !inside => n += 1,
            _ => {}
        }
    }
    n
}

/// A page of JSON; Null when it isn't JSON.
pub fn json_of(text: &[u8]) -> Result<serde_json::Value, Wrong> {
    if weight(text) > WEIGHT_MAX {
        return Err(Wrong::Long);
    }
    Ok(serde_json::from_slice(text).unwrap_or_default())
}

/// Where an address is, without its path: `https://mcp.example.com`, `http://qa-read:3000`.
pub fn origin_of(address: &str) -> &str {
    let from = address.find("://").map(|i| i + 3).unwrap_or(0);
    address[from..].find('/').map(|i| &address[..from + i]).unwrap_or(address)
}

/// Its path: empty, or starting with `/`.
pub fn path_of(address: &str) -> &str {
    &address[origin_of(address).len()..]
}

/// The name in an address Lorefile keeps, as the pages say it, with its port when that isn't the usual one.
pub fn host_of(address: &str) -> &str {
    let at = origin_of(address);
    at.split_once("://").map(|(_, h)| h).unwrap_or(at)
}

/// The address an IPv6 one carries inside, when it is a form that does; else itself.
fn carried(ip: IpAddr) -> IpAddr {
    let IpAddr::V6(v6) = ip else { return ip };
    let s = v6.segments();
    let v4 = |a: u16, b: u16| IpAddr::V4(Ipv4Addr::new((a >> 8) as u8, a as u8, (b >> 8) as u8, b as u8));
    match s {
        // ::ffff:a.b.c.d, and the old ::a.b.c.d (not :: and ::1, which are this machine)
        [0, 0, 0, 0, 0, 0xffff, a, b] => v4(a, b),
        [0, 0, 0, 0, 0, 0, a, b] if a != 0 => v4(a, b),
        [0x64, 0xff9b, 0, 0, 0, 0, a, b] => v4(a, b),
        [0x2002, a, b, ..] => v4(a, b),
        _ => ip,
    }
}

/// Addresses that are never called, allowed or not: where cloud machines hand out their own secrets (link-local ones, and
/// those Alibaba, Azure, Oracle, Amazon and Google use besides), and those that are no one machine's.
fn never(ip: IpAddr) -> bool {
    match carried(ip) {
        IpAddr::V4(v4) => v4.is_link_local() || v4.is_multicast() || v4.is_broadcast() || v4.is_unspecified() || matches!(v4.octets(), [100, 100, 100, 200] | [168, 63, 129, 16] | [192, 0, 0, 192]),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            v6.is_unspecified() || v6.is_multicast() || (s[0] & 0xffc0) == 0xfe80 || (s[0], s[1]) == (0xfd00, 0xec2) || (s[0], s[1]) == (0xfd20, 0xce)
        }
    }
}

/// Whether an address is on the public internet. What isn't is refused, also where nothing is known of it: this
/// machine, private and shared networks, link-local ones (where cloud machines keep their own secrets), those kept
/// for examples, tests and many at once, and the IPv6 forms that carry an IPv4 address inside.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => public_v6(v6),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !matches!(
        (a, b, c),
        (0, ..) | (10, ..) | (127, ..) | (100, 64..=127, _) | (169, 254, _) | (172, 16..=31, _) | (192, 0, 0 | 2) | (192, 88, 99) | (192, 168, _) | (198, 18 | 19, _) | (198, 51, 100) | (203, 0, 113) | (224.., ..)
    )
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // only 2000::/3 is given out; of it, not the parts that wrap other addresses or are for examples
    (s[0] & 0xe000) == 0x2000 && !(s[0] == 0x2001 && s[1] < 0x0200) && !(s[0] == 0x2001 && s[1] == 0x0db8) && s[0] != 0x2002 && !(s[0] == 0x3fff && s[1] < 0x1000)
}

/// The refusal as the HTTP client carries it out of the lookup.
#[derive(Debug)]
struct NotAllowed {
    /// It was an entry's own, allowed address.
    own: bool,
}

impl std::fmt::Display for NotAllowed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not an address Lorefile calls")
    }
}

impl std::error::Error for NotAllowed {}

/// The lookup every connection to another server goes through: the system's own, then every address it found must be one
/// this server may call.
#[derive(Debug)]
struct Checked {
    doors: Arc<Doors>,
    /// The entry's own address, when it is one named where the server starts.
    own: Option<Allowed>,
}

impl Resolver for Checked {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let host = uri.host().unwrap_or_default();
        #[cfg(test)]
        if let Some(at) = stand_ins::at(host) {
            let mut one = self.empty();
            one.push(at);
            return Ok(one);
        }
        let https = uri.scheme_str() == Some("https");
        let port = uri.port_u16().unwrap_or(if https { 443 } else { 80 });
        let own = self.own.as_ref().is_some_and(|a| a.is(https, &host.to_ascii_lowercase(), port));
        let refused = || ureq::Error::Other(Box::new(NotAllowed { own }));
        // a number is no name, except an allowed one's own
        if literal(host).is_some() && !own {
            return Err(refused());
        }
        #[cfg(test)]
        let found = match stand_ins::looked_up(host) {
            Some(ips) => {
                let mut all = self.empty();
                ips.into_iter().for_each(|ip| all.push((ip, port).into()));
                all
            }
            None => DefaultResolver::default().resolve(uri, config, timeout)?,
        };
        #[cfg(not(test))]
        let found = DefaultResolver::default().resolve(uri, config, timeout)?;
        if found.is_empty() || found.iter().any(|a| !self.doors.may(*a, own)) {
            return Err(refused());
        }
        Ok(found)
    }
}

/// One call to another server, with every request it takes: 45 seconds for all of them together, and connections of
/// its own, shared with no other call.
pub struct Line {
    doors: Arc<Doors>,
    /// The entry's own address, when it is one named where the server starts.
    own: Option<Allowed>,
    agent: ureq::Agent,
    until: Instant,
}

impl Line {
    /// For a call to the entry at `address`.
    pub fn open(doors: &Arc<Doors>, address: &str) -> Line {
        Line::lasting(doors, address, Duration::from_secs(CALL_SECONDS))
    }

    pub fn lasting(doors: &Arc<Doors>, address: &str, time: Duration) -> Line {
        let own = split(address).and_then(|(https, host, port, _)| doors.allowed.iter().find(|a| a.is(https, &host, port)).cloned());
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            // (an entry's own allowed address may be in the clear: `send` lets no other)
            .https_only(own.is_none())
            .proxy(None)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent(concat!("lorefile/", env!("CARGO_PKG_VERSION")))
            .accept_encoding("identity")
            .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::Rustls).root_certs(ureq::tls::RootCerts::WebPki).build())
            .build();
        let lookup = Checked { doors: doors.clone(), own: own.clone() };
        Line { doors: doors.clone(), own, agent: ureq::Agent::with_parts(config, DefaultConnector::new(), lookup), until: Instant::now() + time }
    }

    /// Another for the same entry, with a time of its own.
    pub fn aside(&self, time: Duration) -> Line {
        let own = self.own.as_ref().map(|a| a.to_string()).unwrap_or_default();
        Line::lasting(&self.doors, &own, time)
    }

    /// What is left of the call's time; None: nothing.
    pub fn left(&self) -> Option<Duration> {
        self.until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero())
    }

    /// A public address, as `Doors::public` says it: all that another server may send Lorefile to.
    pub fn public(&self, to: &str) -> Result<String, Wrong> {
        self.doors.public(to).map_err(Wrong::Address)
    }

    /// An entry's own address, as `Doors::entry` says it.
    pub fn entry(&self, at: &str) -> Result<String, String> {
        self.doors.entry(at)
    }

    /// The address when it is at the entry's own, allowed one; else when it is a public one.
    fn checked(&self, to: &str) -> Result<String, Wrong> {
        match split(to) {
            Some((https, host, port, _)) if self.own.as_ref().is_some_and(|a| a.is(https, &host, port)) => Ok(to.to_string()),
            _ => self.public(to),
        }
    }

    /// Send one request. `to` is an address Lorefile let through before, checked here again. An answer of any status but a
    /// redirect is an answer.
    pub fn send(&self, method: &str, to: &str, headers: &[(String, String)], body: Option<Vec<u8>>) -> Result<Answer, Wrong> {
        let to = self.checked(to)?;
        let left = self.left().ok_or(Wrong::Slow)?;
        #[cfg(test)]
        let (to, in_clear) = match stand_ins::at(host_of(&to)) {
            Some(_) => (to.replacen("https://", "http://", 1), true),
            None => (to, false),
        };
        let mut request = Request::builder().method(method).uri(&to).header(FROM, MINE.as_str());
        for (k, v) in headers {
            request = request.header(k.as_str(), v.as_str());
        }
        // what a header holds may be the key: an error about one says nothing of it
        let unfit = |_| Wrong::Broken("a header can't be sent".into());
        let sent = match body {
            Some(b) => {
                let request = self.agent.configure_request(request.body(b).map_err(unfit)?).timeout_global(Some(left));
                #[cfg(test)]
                let request = if in_clear { request.https_only(false) } else { request };
                self.agent.run(request.build())
            }
            None => {
                let request = self.agent.configure_request(request.body(()).map_err(unfit)?).timeout_global(Some(left));
                #[cfg(test)]
                let request = if in_clear { request.https_only(false) } else { request };
                self.agent.run(request.build())
            }
        };
        let response = sent.map_err(|e| self.why(e))?;
        let (parts, body) = response.into_parts();
        if parts.status.is_redirection() {
            return Err(Wrong::Address("it sends on to another address, which Lorefile doesn't follow".into()));
        }
        Ok(Answer { status: parts.status.as_u16(), headers: parts.headers, until: self.until, body: Box::new(body.into_reader()), read: 0 })
    }

    fn why(&self, e: ureq::Error) -> Wrong {
        let refused = |own: bool| {
            if own {
                "its name leads to this server itself, or to an address where a cloud keeps its own secrets, and Lorefile never calls those"
            } else {
                "its name leads to a private address, or to this server itself, which Lorefile doesn't call"
            }
        };
        match e {
            ureq::Error::Timeout(_) => Wrong::Slow,
            ureq::Error::Other(ref o) if o.is::<NotAllowed>() => Wrong::Address(refused(o.downcast_ref::<NotAllowed>().is_some_and(|n| n.own)).into()),
            ureq::Error::HostNotFound => Wrong::Broken(NO_NAME.into()),
            _ if self.left().is_none() => Wrong::Slow,
            ureq::Error::Tls(_) | ureq::Error::Rustls(_) => Wrong::Broken("its certificate isn't right".into()),
            _ => Wrong::Broken(NO_ANSWER.into()),
        }
    }
}

/// An answer, its body not read yet.
pub struct Answer {
    pub status: u16,
    pub headers: HeaderMap,
    until: Instant,
    body: Box<dyn Read>,
    read: usize,
}

impl Answer {
    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default()
    }

    /// How much of its body was read.
    pub fn read(&self) -> usize {
        self.read
    }

    /// Whether it is a stream of events rather than one body.
    pub fn is_stream(&self) -> bool {
        self.header("content-type").trim_start().to_ascii_lowercase().starts_with("text/event-stream")
    }

    /// The next piece of the body; None at its end. Never more than `READ_MAX` in all.
    fn piece(&mut self) -> Result<Option<Vec<u8>>, Wrong> {
        let mut buf = vec![0; 16 * 1024];
        let n = self.body.read(&mut buf).map_err(|e| if Instant::now() >= self.until || matches!(ureq::Error::from(e), ureq::Error::Timeout(_)) { Wrong::Slow } else { Wrong::Broken("its answer stopped part-way".into()) })?;
        self.read += n;
        if self.read > READ_MAX {
            return Err(Wrong::Long);
        }
        buf.truncate(n);
        Ok((n > 0).then_some(buf))
    }

    /// The whole body.
    pub fn whole(&mut self) -> Result<Vec<u8>, Wrong> {
        let mut all = Vec::new();
        while let Some(p) = self.piece()? {
            all.extend_from_slice(&p);
        }
        Ok(all)
    }

    /// Each event's data as it comes, until `take` has what it wants; None when the stream ends first.
    pub fn events<T>(&mut self, mut take: impl FnMut(&str) -> Option<T>) -> Result<Option<T>, Wrong> {
        let (mut held, mut data): (Vec<u8>, Vec<String>) = Default::default();
        // how much of `held` has no end of a line in it: not looked through again with each piece that comes
        let mut looked = 0;
        loop {
            let piece = self.piece()?;
            let ended = piece.is_none();
            held.extend_from_slice(&piece.unwrap_or(if ended { b"\n\n".to_vec() } else { Vec::new() }));
            let (mut from, mut next) = (0, looked);
            loop {
                let Some(i) = held[next..].iter().position(|b| *b == b'\n' || *b == b'\r').map(|i| next + i) else {
                    next = held.len();
                    break;
                };
                // a \r that ends what has come so far may be half of a \r\n: wait for the rest
                if held[i] == b'\r' && i + 1 == held.len() && !ended {
                    next = i;
                    break;
                }
                let line = String::from_utf8_lossy(&held[from..i]).into_owned();
                from = i + if held[i] == b'\r' && held.get(i + 1) == Some(&b'\n') { 2 } else { 1 };
                next = from;
                if let Some(d) = line.strip_prefix("data:") {
                    data.push(d.strip_prefix(' ').unwrap_or(d).to_string());
                } else if line.is_empty() && !data.is_empty() {
                    if let Some(t) = take(&std::mem::take(&mut data).join("\n")) {
                        return Ok(Some(t));
                    }
                }
            }
            held.drain(..from);
            looked = next - from;
            if ended {
                return Ok(None);
            }
        }
    }
}

/// Servers on this computer in place of real ones, for the tests: a made-up name, and where it is answered from. Reached in
/// the clear and past the public-address check, which is why no other build has it.
#[cfg(test)]
pub mod stand_ins {
    use std::collections::HashMap;
    use std::net::{IpAddr, SocketAddr};
    use std::sync::{LazyLock, Mutex};

    static AT: LazyLock<Mutex<HashMap<String, SocketAddr>>> = LazyLock::new(Default::default);

    pub fn at(host: &str) -> Option<SocketAddr> {
        AT.lock().unwrap().get(host).copied()
    }

    pub fn set(host: &str, at: Option<SocketAddr>) {
        match at {
            Some(a) => AT.lock().unwrap().insert(host.into(), a),
            None => AT.lock().unwrap().remove(host),
        };
    }

    /// What a lookup of a name finds, each time it is looked up in turn (the last one again after that).
    static LOOKUPS: LazyLock<Mutex<HashMap<String, Vec<Vec<IpAddr>>>>> = LazyLock::new(Default::default);

    pub fn leads_to(host: &str, each_time: &[&[&str]]) {
        LOOKUPS.lock().unwrap().insert(host.into(), each_time.iter().map(|ips| ips.iter().map(|ip| ip.parse().unwrap()).collect()).collect());
    }

    pub fn looked_up(host: &str) -> Option<Vec<IpAddr>> {
        let mut all = LOOKUPS.lock().unwrap();
        let turns = all.get_mut(host)?;
        Some(if turns.len() > 1 { turns.remove(0) } else { turns[0].clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    /// This server is `lorefile.acme.example`, listening on port 7070, and was started with `allowed`.
    fn doors(allowed: &[&str]) -> Arc<Doors> {
        Arc::new(Doors { allowed: allowed.iter().map(|a| Allowed::parse(a).unwrap()).collect(), own: vec!["lorefile.acme.example".into(), "127.0.0.1:4200".into()], port: Some(7070), ..Default::default() })
    }

    fn line(to: &str) -> Line {
        Line::open(&doors(&[]), to)
    }

    #[test]
    fn an_address_is_a_public_https_name() {
        let ok = |t: &str| doors(&[]).entry(t).unwrap();
        assert_eq!(ok("https://mcp.globex.example"), "https://mcp.globex.example");
        assert_eq!(ok("  HTTPS://MCP.Globex.example:443/  "), "https://mcp.globex.example");
        assert_eq!(ok("https://mcp.acme.example/v1/MCP"), "https://mcp.acme.example/v1/MCP");
        assert_eq!(host_of(&ok("https://mcp.acme.example/v1/mcp")), "mcp.acme.example");
        for (typed, why) in [
            ("http://mcp.acme.example", "https://"),
            ("mcp.acme.example", "https://"),
            ("ftp://mcp.acme.example", "https://"),
            ("", "Type the address"),
            ("https://mcp.acme.example/a b", "Type the address"),
            ("https://mcp.acme.example\\@10.0.0.1/", "Type the address"),
            ("https://sam:word@mcp.acme.example", "login"),
            ("https://mcp.acme.example/mcp?key=abc", "?"),
            ("https://mcp.acme.example/mcp#abc", "#"),
            ("https://mcp.acme.example:8443", "443"),
            ("https://lorefile.acme.example/s/acme/mcp", "Lorefile's own"),
            ("https://Lorefile.Acme.example", "Lorefile's own"),
        ] {
            let e = doors(&[]).entry(typed).expect_err(typed);
            assert!(e.contains(why), "{}: {}", typed, e);
        }
    }

    #[test]
    fn a_number_or_an_inside_name_is_no_address() {
        for host in [
            "127.0.0.1", "10.0.0.8", "169.254.169.254", "127.1", "2130706433", "0x7f000001", "0x7f.0.0.0x1", "0177.0.0.1", "8.8.8.8", "[::1]", "[fd00::1]", "[::ffff:127.0.0.1]", "localhost", "intranet", "db.internal", "metadata.google.internal", "printer.local",
            "x.localhost", "mcp.acme.example.", ".acme.example", "a..example", "-a.example", "mcp.acme.1", "router.home.arpa", "münchen.example",
        ] {
            assert!(doors(&[]).entry(&format!("https://{}/mcp", host)).is_err(), "{}", host);
        }
    }

    #[test]
    fn only_public_addresses_are_public() {
        for ip in [
            "0.0.0.0", "10.1.2.3", "100.64.0.1", "100.127.255.255", "127.0.0.1", "127.8.8.8", "169.254.169.254", "172.16.0.1", "172.31.255.255", "192.0.0.8", "192.0.2.1", "192.88.99.1", "192.168.1.1", "198.18.0.1", "198.19.9.9", "198.51.100.7", "203.0.113.7", "224.0.0.1", "239.1.1.1", "240.0.0.1",
            "255.255.255.255", "::", "::1", "::ffff:10.0.0.1", "::ffff:8.8.8.8", "::127.0.0.1", "64:ff9b::a9fe:a9fe", "64:ff9b:1::1", "100::1", "2001::1", "2001:20::1", "2001:db8::1", "2002:7f00:1::", "3fff::1", "fc00::1", "fd00:ec2::254", "fe80::1", "fec0::1", "ff02::1", "5f00::1", "4000::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{}", ip);
        }
        for ip in ["8.8.8.8", "1.1.1.1", "100.63.255.255", "100.128.0.1", "172.15.0.1", "172.32.0.1", "192.0.1.1", "198.17.0.1", "223.255.255.255", "2606:4700::1111", "2001:4860:4860::8888", "2a00:1450::1", "3ffe::1"] {
            assert!(is_public(ip.parse().unwrap()), "{}", ip);
        }
    }

    /// The check is in the lookup itself: a name that was fine a moment ago and leads inside now is refused as it is
    /// connected to, and so is one of whose addresses only one is inside.
    #[test]
    fn a_name_that_turns_private_is_refused_as_it_connects() {
        stand_ins::leads_to("turns.acme.example", &[&["8.8.8.8"], &["127.0.0.1"]]);
        let uri: Uri = "https://turns.acme.example/mcp".parse().unwrap();
        let checked = Checked { doors: doors(&[]), own: None };
        let look = || checked.resolve(&uri, &Config::default(), NextTimeout { after: Duration::from_secs(5).into(), reason: ureq::Timeout::Global, ..Default::default() });
        assert_eq!(look().unwrap()[0].ip().to_string(), "8.8.8.8");
        assert!(look().is_err());
        for inside in [&["10.0.0.1"][..], &["8.8.8.8", "169.254.169.254"], &["2606:4700::1111", "fd00::1"], &["::ffff:127.0.0.1"], &[]] {
            stand_ins::leads_to("inside.acme.example", &[inside]);
            let e = line("https://inside.acme.example").send("GET", "https://inside.acme.example/mcp", &[], None).err();
            assert!(matches!(&e, Some(Wrong::Address(w)) if w.contains("private address")), "{:?}: {:?}", inside, e);
        }
        // and the address given to `send` is looked at again, whatever was kept
        for to in ["http://mcp.acme.example", "https://127.0.0.1/mcp", "https://mcp.acme.example/?k=1"] {
            assert!(matches!(line(to).send("GET", to, &[], None), Err(Wrong::Address(_))), "{}", to);
        }
    }

    /// A server on this computer that gives each caller `says` and, after `then`, closes.
    fn serves(host: &str, says: Vec<u8>, then: Duration) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        stand_ins::set(host, Some(l.local_addr().unwrap()));
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let says = says.clone();
                std::thread::spawn(move || {
                    let mut buf = [0; 4096];
                    let _ = c.read(&mut buf);
                    let _ = c.write_all(&says);
                    std::thread::sleep(then);
                });
            }
        });
    }

    #[test]
    fn a_redirect_is_not_followed() {
        for status in [301, 302, 303, 307, 308] {
            let host = format!("moved{}.acme.example", status);
            serves(&host, format!("HTTP/1.1 {} x\r\nlocation: https://elsewhere.acme.example/\r\ncontent-length: 0\r\n\r\n", status).into_bytes(), Duration::ZERO);
            let r = line("").send("POST", &format!("https://{}/mcp", host), &[], Some(b"{}".to_vec()));
            assert!(matches!(r, Err(Wrong::Address(_))), "{}", status);
        }
    }

    #[test]
    fn a_long_answer_and_a_slow_one_are_given_up() {
        let mut long = b"HTTP/1.1 200 x\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n".to_vec();
        long.extend(std::iter::repeat_n(b'x', READ_MAX + 10));
        serves("long.acme.example", long, Duration::ZERO);
        assert_eq!(line("").send("GET", "https://long.acme.example", &[], None).unwrap().whole(), Err(Wrong::Long));

        serves("mute.acme.example", Vec::new(), Duration::from_secs(5));
        let at = Instant::now();
        assert!(matches!(Line::lasting(&doors(&[]), "", Duration::from_millis(300)).send("GET", "https://mute.acme.example", &[], None), Err(Wrong::Slow)));
        serves("halfway.acme.example", b"HTTP/1.1 200 x\r\ncontent-length: 50\r\n\r\nabc".to_vec(), Duration::from_secs(5));
        let line = Line::lasting(&doors(&[]), "", Duration::from_millis(300));
        assert_eq!(line.send("GET", "https://halfway.acme.example", &[], None).unwrap().whole(), Err(Wrong::Slow));
        // the time is the call's, not each request's
        assert!(matches!(line.send("GET", "https://halfway.acme.example", &[], None), Err(Wrong::Slow)));
        assert!(at.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn events_are_read_as_they_come_and_no_further_than_needed() {
        let body = b"HTTP/1.1 200 x\r\ncontent-type: text/event-stream\r\n\r\n: hello\r\n\r\nevent: message\r\ndata: {\"a\":\r\ndata: 1}\r\n\r\ndata:two\n\ndata: three\r\rdata: four\n\n".to_vec();
        serves("stream.acme.example", body, Duration::from_secs(5));
        let mut a = line("").send("GET", "https://stream.acme.example", &[], None).unwrap();
        assert!(a.is_stream());
        let mut seen = Vec::new();
        let at = Instant::now();
        let got = a.events(|d| {
            seen.push(d.to_string());
            (d == "three").then_some(3)
        });
        assert_eq!((got, seen), (Ok(Some(3)), vec!["{\"a\":\n1}".to_string(), "two".into(), "three".into()]));
        assert!(at.elapsed() < Duration::from_secs(2), "it didn't wait for the server to close");
        serves("ends.acme.example", b"HTTP/1.1 200 x\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: last".to_vec(), Duration::ZERO);
        let mut a = line("").send("GET", "https://ends.acme.example", &[], None).unwrap();
        assert_eq!(a.events(|d| (d == "never").then_some(())), Ok(None));
    }

    /// `--team-tools-allow` names one machine: its name and port, and nothing else.
    #[test]
    fn an_allowed_address_is_exactly_what_was_named() {
        let d = doors(&["http://qa-read:3000", "https://db.internal:8443", "http://10.0.0.8:3000", "http://[fd12::8]:3000", "http://plain"]);
        for (typed, kept) in [
            ("http://qa-read:3000", "http://qa-read:3000"),
            (" HTTP://QA-Read:3000/ ", "http://qa-read:3000"),
            ("http://qa-read:3000/mcp", "http://qa-read:3000/mcp"),
            ("https://db.internal:8443/mcp", "https://db.internal:8443/mcp"),
            ("http://10.0.0.8:3000/mcp", "http://10.0.0.8:3000/mcp"),
            ("http://[fd12::8]:3000/mcp", "http://[fd12::8]:3000/mcp"),
            ("http://plain/mcp", "http://plain/mcp"),
            ("http://plain:80", "http://plain"),
        ] {
            assert_eq!(d.entry(typed).as_deref(), Ok(kept), "{}", typed);
        }
        // another port, another scheme, another name, a login or a query: the public rules, which refuse them all
        for typed in ["http://qa-read:3001", "http://qa-read", "https://qa-read:3000", "http://qa-read.evil.example:3000", "http://sam@qa-read:3000", "http://qa-read:3000/?to=x", "http://10.0.0.9:3000", "http://db.internal:8443"] {
            assert!(d.entry(typed).is_err(), "{}", typed);
        }
        // what its owner does about one that is inside
        let why = d.entry("http://qa-change:3000/mcp").unwrap_err();
        assert!(why.ends_with("start the server with --team-tools-allow http://qa-change:3000"), "{}", why);
        assert!(!d.entry("http://169.254.169.254").unwrap_err().contains("--team-tools-allow"));
        // and never as what another server sends Lorefile to
        for typed in ["http://qa-read:3000", "https://db.internal:8443", "http://10.0.0.8:3000"] {
            assert!(d.public(typed).is_err(), "{}", typed);
        }
        for bad in ["qa-read:3000", "http://qa-read:3000/mcp", "ftp://qa-read", "http://", "http://qa read:3000", "http://qa-read:0", "http://qa-read:99999", "http://qa-read:", "http://*:3000", "http://sam@qa-read:3000", "http://169.254.169.254", "http://metadata.google.internal", "http://metadata:80", "http://[fd00:ec2::254]", "http://100.100.100.200", "http://[::ffff:169.254.169.254]:80", "http://0.0.0.0:3000", "http://[fe80::1]:3000", "http://127.1:3000"] {
            assert!(Allowed::parse(bad).is_err(), "{}", bad);
        }
    }

    /// An allowed name may lead inside, and never to a cloud's secrets or to this very server, whatever its name.
    #[test]
    fn an_allowed_name_never_leads_to_a_clouds_secrets_or_to_this_server() {
        for (n, secret) in ["169.254.169.254", "169.254.170.2", "fd00:ec2::254", "fd00:ec2::23", "fd20:ce::254", "100.100.100.200", "168.63.129.16", "192.0.0.192", "::ffff:169.254.169.254", "64:ff9b::a9fe:a9fe", "fe80::1", "0.0.0.0"].iter().enumerate() {
            let host = format!("qa-secret-{}", n);
            stand_ins::leads_to(&host, &[&[secret], &["10.0.0.8", secret]]);
            let at = format!("http://{}:3000", host);
            let d = doors(&[&at]);
            assert!(d.entry(&at).is_ok());
            for _ in 0..2 {
                let e = Line::open(&d, &at).send("GET", &at, &[], None).err();
                assert!(matches!(&e, Some(Wrong::Address(w)) if w.contains("a cloud keeps its own secrets")), "{}: {:?}", secret, e);
            }
        }
        // (168.63.129.16 is a public number: refused all the same, allowed or not)
        stand_ins::leads_to("azure.acme.example", &[&["168.63.129.16"]]);
        assert!(matches!(line("").send("GET", "https://azure.acme.example", &[], None), Err(Wrong::Address(_))));
        // this server itself: its own port on any address of this machine's. Another program's port is another program
        let d = Doors { port: Some(7070), ..Default::default() };
        for (at, own) in [("127.0.0.1:7070", true), ("127.9.9.9:7070", true), ("[::1]:7070", true), ("[::ffff:127.0.0.1]:7070", true), ("127.0.0.1:3000", false), ("10.255.255.1:7070", false)] {
            assert_eq!(d.may(at.parse().unwrap(), true), !own, "{}", at);
        }
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let at = format!("http://localhost:{}", port);
        let d = Arc::new(Doors { allowed: vec![Allowed::parse(&at).unwrap()], port: Some(port), ..Default::default() });
        assert!(matches!(Line::open(&d, &at).send("GET", &at, &[], None), Err(Wrong::Address(_))));
    }

    /// A call for one entry reaches that entry's own address, and no other allowed one.
    #[test]
    fn a_line_reaches_its_own_allowed_address_alone() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let _ = c.read(&mut [0; 4096]);
                let _ = c.write_all(b"HTTP/1.1 200 x\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok");
            }
        });
        let d = doors(&[&at, "http://qa-change:3000"]);
        assert_eq!(Line::open(&d, &at).send("GET", &format!("{}/mcp", at), &[], None).unwrap().whole().unwrap(), b"ok");
        for other in ["http://qa-change:3000", "https://public.acme.example"] {
            assert!(matches!(Line::open(&d, other).send("GET", &at, &[], None), Err(Wrong::Address(_))), "{}", other);
        }
        // one that is allowed answers with a redirect: not followed either
        assert!(matches!(Line::open(&d, &at).send("GET", "http://qa-change:3000", &[], None), Err(Wrong::Address(_))));
    }

    /// An https call goes over TLS, and a server whose certificate no public authority signed is refused.
    #[test]
    fn a_server_in_the_clear_is_no_https_one() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("https://localhost:{}", l.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let _ = c.read(&mut [0; 4096]);
                let _ = c.write_all(b"HTTP/1.1 200 x\r\ncontent-length: 2\r\n\r\nok");
            }
        });
        let d = doors(&[&at]);
        assert!(matches!(Line::open(&d, &at).send("GET", &at, &[], None), Err(Wrong::Broken(_))));
    }
}
