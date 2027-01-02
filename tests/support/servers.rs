//! Real servers of the program on one bucket, for tests/bucket.rs and tests/bucket_team.rs.
#![allow(dead_code)]

use crate::support::StandIn;
use serde_json::{json, Value as Json};
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const TOKEN: &str = "the-login-token-of-this-test-of-a-bucket";
pub const AGENT: &str = "the-agent-token-of-this-test";
pub const ADDRESS: &str = "gs://restaurant/hr";

pub fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lorefile-bucket-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

pub fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(e.file_name())); } else { fs::copy(e.path(), dst.join(e.file_name())).unwrap(); }
    }
}

/// The restaurant's space, with rows and a private definition, and no history yet.
pub fn restaurant(dir: &Path) {
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/starter"), dir);
    let _ = fs::remove_dir_all(dir.join("skeletons"));
    // (the starter's skeletons for new definitions, src/starter/skeletons since 0.4.27, are no definitions)
    let _ = fs::remove_dir_all(dir.join("skeletons"));
    fs::create_dir_all(dir.join("private")).unwrap();
    fs::write(dir.join("private/glossary.yaml"), "terms:\n  - term: golden handshake\n    means: Customer\n    description: The words for a manager who leaves.\n").unwrap();
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::write(dir.join("data/wages.csv"), "name,wage\nthe-rows-stay-here,12\n").unwrap();
}

/// Where the servers of a test keep the space.
#[derive(Clone)]
pub struct Place {
    pub address: String,
    pub env: Vec<(String, String)>,
}

impl Place {
    pub fn of(b: &StandIn) -> Place {
        Place { address: ADDRESS.into(), env: vec![("STORAGE_EMULATOR_HOST".into(), b.url.clone())] }
    }
}

pub struct Server {
    pub child: Child,
    pub port: u16,
    pub dir: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.kill();
    }
}

pub fn command(args: &[&str], place: &Place) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_lorefile"));
    c.args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").env("LOREFILE_TOKEN", TOKEN).env("LOREFILE_AGENT_TOKEN", AGENT).envs(place.env.iter().cloned());
    c
}

impl Server {
    /// A server on this folder and the bucket, once it says it listens; or what it said when it would not
    /// start. Another test may take the free port first: then another one.
    pub fn try_start(dir: &Path, place: &Place, extra: &[&str]) -> Result<Server, String> {
        let log = dir.with_extension("log");
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        loop {
            let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            let out = fs::OpenOptions::new().create(true).append(true).open(&log).unwrap();
            let before = fs::metadata(&log).unwrap().len() as usize;
            // (with no address, an ordinary server)
            let bucket = ["--bucket", &place.address];
            let mut child = command(&["serve", "--dir", dir.to_str().unwrap(), "--port", &port.to_string(), "--no-examples", "--allow-edit"], place).args(&bucket[..if place.address.is_empty() { 0 } else { 2 }]).args(extra).stdout(Stdio::null()).stderr(out).spawn().unwrap();
            let until = Instant::now() + Duration::from_secs(60);
            let said = loop {
                let ended = child.try_wait().unwrap().is_some();
                let said = fs::read_to_string(&log).unwrap_or_default().get(before..).unwrap_or("").to_string();
                if said.contains("Open    http") && !ended {
                    return Ok(Server { child, port, dir: dir.to_path_buf() });
                }
                if ended || Instant::now() > until {
                    let _ = child.kill();
                    let _ = child.wait();
                    break said;
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            if !said.contains("cannot bind") {
                return Err(said);
            }
        }
    }

    pub fn start(dir: &Path, place: &Place) -> Server {
        Server::try_start(dir, place, &[]).unwrap_or_else(|e| panic!("{}", e))
    }

    /// Where the space's own files are: the folder itself when it is one space; in a workspace's working copy (an empty
    /// folder a server filled, slice B), its first space's folder.
    pub fn space(&self) -> PathBuf {
        space_of(&self.dir)
    }

    /// As a computer that loses its power: no goodbye.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    pub fn http(&self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Json>) -> (u16, Json) {
        let Ok(mut s) = TcpStream::connect(("127.0.0.1", self.port)) else { return (0, Json::Null) };
        s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
        let text = body.map(|b| b.to_string()).unwrap_or_default();
        let mut req = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {}\r\nContent-Type: application/json\r\n", method, path, self.port, text.len());
        for (k, v) in headers {
            req.push_str(&format!("{}: {}\r\n", k, v));
        }
        let mut raw = Vec::new();
        let _ = s.write_all(format!("{}\r\n{}", req, text).as_bytes()).and_then(|_| s.read_to_end(&mut raw));
        answer(&raw)
    }

    /// A request that came through the public address: the status, and the whole answer.
    pub fn raw(&self, method: &str, path: &str, headers: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        s.write_all(format!("{} {} HTTP/1.1\r\nConnection: close\r\n{}{}Content-Length: {}\r\n\r\n{}", method, path, PUBLIC, headers, body.len(), body).as_bytes()).unwrap();
        let mut raw = Vec::new();
        let _ = s.read_to_end(&mut raw);
        let raw = String::from_utf8_lossy(&raw).into_owned();
        (raw.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), raw)
    }

    pub fn cookie(&self) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.write_all(format!("GET /?token={} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", TOKEN, self.port).as_bytes()).unwrap();
        let mut raw = String::new();
        s.read_to_string(&mut raw).unwrap();
        raw.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")).and_then(|c| c.split(';').next()).unwrap_or_else(|| panic!("{}", raw)).to_string()
    }

    /// A write from the page, as this person.
    pub fn page(&self, path: &str, who: &str, body: Json) -> (u16, Json) {
        self.http("POST", path, &[("X-Lorefile", "page"), ("X-Lorefile-Me", who), ("Cookie", &self.cookie())], Some(&body))
    }

    pub fn get(&self, path: &str, who: &str) -> Json {
        let (s, j) = self.http("GET", path, &[("X-Lorefile-Me", who), ("Cookie", &self.cookie())], None);
        assert_eq!(s, 200, "{} {}", path, j);
        j
    }

    pub fn tool(&self, bearer: &str, name: &str, args: Json) -> (u16, Json) {
        self.http("POST", "/mcp", &[("Authorization", &format!("Bearer {}", bearer))], Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })))
    }

    /// A suggestion that waits, from an AI app with this named token.
    pub fn suggest(&self, token: &str, word: &str) -> String {
        let (s, r) = self.tool(token, "propose_patch", json!({ "op": "add_term", "term": word, "means": "Customer", "description": "A guest.", "reason": "They say it." }));
        assert_eq!(s, 200, "{}", r);
        let text = r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
        serde_json::from_str::<Json>(&text).ok().and_then(|j| j["queued"].as_str().map(str::to_string)).unwrap_or_else(|| panic!("not queued: {}", text))
    }

    /// One more entity of `who`'s own, on their draft.
    pub fn draft(&self, who: &str, name: &str) -> (u16, Json) {
        self.page("/api/create", who, json!({ "kind": "type", "name": name, "content": format!("entity: {}\ndescription: Made by {}.\nproperties:\n  id: {{ type: string, key: true, description: Its number. }}\n", name, who) }))
    }

    /// The same, and published. Whether the server said so.
    pub fn publish(&self, who: &str, name: &str) -> bool {
        let (s, j) = self.draft(who, name);
        if s != 200 {
            assert!(j["written"] != true, "{}", j);
            println!("{}: the draft was refused ({}): {}", name, s, j["error"]);
            return false;
        }
        let (s, j) = self.page("/api/draft/publish", who, json!({}));
        if s != 200 {
            println!("{}: Publish was refused ({}): {}", name, s, j["error"]);
        }
        assert_eq!(s == 200, j["written"] == true, "{} {}", s, j);
        s == 200
    }

    /// The same, pressed again as often as the server says that others were faster, as a person would.
    pub fn publish_in_the_end(&self, who: &str, name: &str) {
        in_the_end(name, || self.draft(who, name));
        in_the_end(name, || self.page("/api/draft/publish", who, json!({})));
    }

    /// The entities on `main` here, as an AI app reads them, once this server had time to look.
    pub fn entities(&self) -> BTreeSet<String> {
        std::thread::sleep(Duration::from_millis(2100));
        self.http("GET", "/healthz", &[], None);
        let (s, j) = self.http("GET", "/api/list?kind=entity&limit=500", &[("Authorization", &format!("Bearer {}", TOKEN))], None);
        assert_eq!(s, 200, "{}", j);
        ["rows", "items", "entities"].iter().find_map(|k| j[*k].as_array()).unwrap_or_else(|| panic!("{}", j)).iter().filter_map(|r| r["name"].as_str().map(str::to_string)).collect()
    }

    pub fn card(&self, id: &str) -> Json {
        serde_json::from_str(&fs::read_to_string(self.space().join(format!(".lorefile/proposals/{}.json", id))).unwrap()).unwrap()
    }
}

/// `press`, again for as long as the answer is that others are saving the same thing; any other is the one.
pub fn in_the_end(what: &str, press: impl Fn() -> (u16, Json)) -> Json {
    let until = Instant::now() + Duration::from_secs(120);
    loop {
        match press() {
            (200, j) => return j,
            (503, j) if j["written"] == false && j["error"].as_str().is_some_and(|e| e.starts_with("Others are saving the same thing")) && Instant::now() < until => println!("{}: again", what),
            (st, j) => panic!("{}: {} {}", what, st, j),
        }
    }
}

/// Until it is so; a minute at most.
pub fn wait_for(what: &str, so: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(60);
    while !so() {
        assert!(Instant::now() < until, "never came: {}", what);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The status and the body of an answer, as it came.
pub fn answer(raw: &[u8]) -> (u16, Json) {
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
    let (head, rest) = (String::from_utf8_lossy(&raw[..at]), raw.get(at + 4..).unwrap_or_default());
    let chunked = head.to_ascii_lowercase().contains("transfer-encoding: chunked");
    let text = String::from_utf8_lossy(&if chunked { dechunk(rest) } else { rest.to_vec() }).into_owned();
    (head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), serde_json::from_str(&text).unwrap_or(Json::String(text)))
}

/// The bytes of an answer sent in pieces: a piece may end in the middle of a letter.
pub fn dechunk(body: &[u8]) -> Vec<u8> {
    let (mut out, mut rest) = (Vec::new(), body);
    while let Some(end) = rest.windows(2).position(|w| w == b"\r\n") {
        let n = std::str::from_utf8(&rest[..end]).ok().and_then(|size| usize::from_str_radix(size.trim(), 16).ok()).unwrap_or(0);
        let after = &rest[end + 2..];
        if n == 0 || after.len() < n {
            break;
        }
        out.extend_from_slice(&after[..n]);
        rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
    }
    out
}

/// Commands a message gave, pasted into a shell as they are, with this program as `lorefile`.
pub fn shell(commands: &str, place: &Place) -> std::process::Output {
    let bin = Path::new(env!("CARGO_BIN_EXE_lorefile")).parent().unwrap().display().to_string();
    let path = format!("{}:{}", bin, std::env::var("PATH").unwrap_or_default());
    let mut c = Command::new("sh");
    c.arg("-c").arg(commands).env("PATH", path).env("GIT_CONFIG_GLOBAL", "/dev/null").env("LOREFILE_TOKEN", TOKEN).env("LOREFILE_AGENT_TOKEN", AGENT).envs(place.env.iter().cloned());
    c.output().unwrap()
}

/// A commit of everything in the folder, by hand, with git; the history begins with it if there is none.
pub fn commit_by_hand(dir: &Path, words: &str) {
    if !dir.join(".git").exists() {
        git(dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join(".gitignore"), "/.lorefile/\n/private/\n/data/\n").unwrap();
    }
    git(dir, &["add", "-A"]);
    git(dir, &["-c", "user.name=Sam", "-c", "user.email=sam@localhost", "commit", "-qm", words]);
}

/// A named token whose suggestions wait, made in a terminal on the server's folder.
/// `Server::space` for a folder.
pub fn space_of(dir: &Path) -> PathBuf {
    if dir.join("ontology.yaml").exists() {
        return dir.to_path_buf();
    }
    let note: Json = fs::read(dir.join(".lorefile/bucket/known.json")).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or(Json::Null);
    match note["first"].as_str() {
        Some(first) => dir.join(first),
        None => dir.to_path_buf(),
    }
}

pub fn token(dir: &Path, name: &str, place: &Place) -> String {
    let o = command(&["token", "add", name, "--level", "propose", "--json", "--dir", dir.to_str().unwrap()], place).output().unwrap();
    serde_json::from_slice::<Json>(&o.stdout).unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&o.stderr)))["token"].as_str().unwrap().to_string()
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").env("GIT_CONFIG_GLOBAL", "/dev/null").arg("-C").arg(dir).args(args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// Nothing is missing from the folder's history.
pub fn whole(dir: &Path) {
    let o = Command::new("git").env("GIT_CONFIG_GLOBAL", "/dev/null").arg("-C").arg(dir).args(["fsck", "--full", "--no-dangling"]).output().unwrap();
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
}

pub fn at_once<T: Send>(f: Vec<Box<dyn FnOnce() -> T + Send + '_>>) -> Vec<T> {
    std::thread::scope(|s| {
        let all: Vec<_> = f.into_iter().map(|f| s.spawn(f)).collect();
        all.into_iter().map(|t| t.join().unwrap()).collect()
    })
}

pub const PUBLIC: &str = "Host: hr.restaurant.test\r\nX-Forwarded-Proto: https\r\n";

/// The whole sign-in of an app: it registers, somebody signed in on the page allows it, and it gets its token.
pub fn allow(srv: &Server, cookie: &str) -> String {
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{:02X}", b) }).collect::<String>();
    let (back, resource) = ("http://127.0.0.1:33418/callback", "https://hr.restaurant.test/mcp");
    let (st, body) = srv.raw("POST", "/oauth/register", "Content-Type: application/json\r\n", &json!({ "client_name": "Claude", "redirect_uris": [back], "token_endpoint_auth_method": "none" }).to_string());
    assert_eq!(st, 201, "{}", body);
    let client = serde_json::from_str::<Json>(body.split_once("\r\n\r\n").unwrap().1).unwrap()["client_id"].as_str().unwrap().to_string();
    let (_, page) = srv.raw("GET", &format!("/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256&state=s&scope={}&resource={}", client, enc(back), enc("lorefile:read lorefile:propose"), enc(resource)), "", "");
    let id = page.split("name=\"request\" value=\"").nth(1).unwrap_or_else(|| panic!("{}", page)).split('"').next().unwrap().to_string();
    let (st, sent) = srv.raw("POST", "/oauth/authorize", &format!("Content-Type: application/x-www-form-urlencoded\r\nOrigin: https://hr.restaurant.test\r\nCookie: {}\r\n", cookie), &format!("request={}&decision=allow&propose=on", id));
    assert_eq!(st, 302, "{}", sent);
    let code = sent.split("code=").nth(1).unwrap().split(['&', '\r']).next().unwrap().to_string();
    let (st, got) = srv.raw("POST", "/oauth/token", "Content-Type: application/x-www-form-urlencoded\r\n", &format!("grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier=dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk&resource={}", code, enc(back), client, enc(resource)));
    assert_eq!(st, 200, "{}", got);
    serde_json::from_str::<Json>(got.split_once("\r\n\r\n").unwrap().1).unwrap()["access_token"].as_str().unwrap().to_string()
}
