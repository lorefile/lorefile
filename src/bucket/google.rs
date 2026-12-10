//! Google's part (#110): Cloud Storage's JSON API, and signing in to it.
//!
//! The key is the server's, never the space's. It is read where Google's own tools look: the file
//! `GOOGLE_APPLICATION_CREDENTIALS` names, or, with none, the account a Google Cloud server has of its
//! own. The file is read each time a new hour's pass is asked for and kept nowhere, and neither it nor
//! the pass is in any file, line, page or answer of Lorefile's. Both go to Google's own addresses, fixed
//! here: an address in the key file is not looked at. `STORAGE_EMULATOR_HOST` points at a stand-in for
//! Cloud Storage (a test's); then no key is read and none is sent.

use super::{Bucket, Fail, Got};
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const STORAGE: &str = "https://storage.googleapis.com";
const SIGN_IN: &str = "https://oauth2.googleapis.com/token";
/// Answered only on Google's own servers, from the server itself.
const OWN_ACCOUNT: &str = "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token";
const SCOPE: &str = "https://www.googleapis.com/auth/devstorage.read_write";
const KEY_FILE: &str = "GOOGLE_APPLICATION_CREDENTIALS";
const STAND_IN: &str = "STORAGE_EMULATOR_HOST";

/// The most one file of the bucket may be. A whole history of text is far smaller.
const MOST: u64 = 512 * 1024 * 1024;

/// Where the server's key is. Never the key itself.
enum Key {
    File(PathBuf),
    OwnAccount,
    /// A stand-in takes no key.
    None,
}

pub(super) struct Google {
    agent: ureq::Agent,
    storage: String,
    /// `SIGN_IN`, or a test's.
    sign_in: String,
    bucket: String,
    /// `hr/`, or empty for the bucket's top.
    folder: String,
    key: Key,
    /// The hour's pass, and when to ask for the next.
    pass: Mutex<Option<(String, Instant)>>,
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

impl Google {
    pub(super) fn open(bucket: &str, folder: &str) -> Google {
        let set = |name: &str| std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let (storage, key) = match (set(STAND_IN), set(KEY_FILE)) {
            (Some(host), _) => (if host.contains("://") { host } else { format!("http://{}", host) }.trim_end_matches('/').to_string(), Key::None),
            (None, Some(file)) => (STORAGE.to_string(), Key::File(file.into())),
            (None, None) => (STORAGE.to_string(), Key::OwnAccount),
        };
        let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).proxy(None).user_agent(format!("lorefile/{}", env!("CARGO_PKG_VERSION"))).tls_config(tls).build().into();
        Google { agent, storage, sign_in: SIGN_IN.into(), bucket: bucket.to_string(), folder: folder.to_string(), key, pass: Mutex::new(None) }
    }

    /// A stand-in's, in tests: no key, and nothing read from the environment.
    #[cfg(test)]
    pub(super) fn at(storage: &str, folder: &str) -> Google {
        Google { storage: storage.into(), key: Key::None, ..Google::open("restaurant", folder) }
    }

    /// The pass for the next hour or what is left of this one; `None` for a stand-in.
    fn pass(&self, limit: Duration) -> Result<Option<String>, Fail> {
        let mut kept = self.pass.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((pass, _)) = kept.as_ref().filter(|(_, until)| Instant::now() < *until) {
            return Ok(Some(pass.clone()));
        }
        let answer = match &self.key {
            Key::None => return Ok(None),
            Key::OwnAccount => {
                // two seconds are plenty on a Google server, and anywhere else nobody answers
                let asked = self.agent.get(OWN_ACCOUNT).header("Metadata-Flavor", "Google").config().timeout_global(Some(limit.min(Duration::from_secs(2)))).build().call();
                asked.ok().filter(|a| a.headers().get("metadata-flavor").is_some_and(|v| v == "Google")).ok_or_else(|| Fail::Refused(format!("no key to sign in to Google Cloud Storage with: {} names no key file, and this is no Google Cloud server with an account of its own", KEY_FILE)))?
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
            (_, 500..) => Err(Fail::Unreachable(format!("Google's sign-in has a problem (HTTP {})", code))),
            // Google's own code for it (`invalid_grant`), and nothing else it said
            _ => Err(Fail::Refused(format!("Google refused this server's key ({})", said["error"].as_str().filter(|e| e.len() < 60 && e.chars().all(|c| c.is_ascii_lowercase() || c == '_')).unwrap_or("no reason given")))),
        }
    }

    fn ask(&self, url: &str, body: Option<(&[u8], &str)>, limit: Duration) -> Result<(u16, Option<u64>, Vec<u8>), Fail> {
        for again in [false, true] {
            let pass = self.pass(limit)?;
            let signed = pass.map(|p| format!("Bearer {}", p));
            let sent = match body {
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
                continue;
            }
            let generation = answer.headers().get("x-goog-generation").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
            return Ok((code, generation, read(answer).map_err(Fail::Unreachable)?));
        }
        unreachable!("the second answer is always taken")
    }

    fn name(&self, name: &str) -> String {
        encode(&format!("{}{}", self.folder, name))
    }

    /// What an answer that is no success means.
    fn failed(&self, code: u16, said: &[u8]) -> Fail {
        match code {
            409 | 429 => Fail::Busy(format!("the bucket is busy (HTTP {})", code)),
            401 | 403 => Fail::Refused(format!("Google doesn't let this server's key use the bucket {}: give its account the role Storage Object User there", self.bucket)),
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

    fn signed_in(&self) -> &'static str {
        match self.key {
            Key::File(_) => "with the key file on this server",
            Key::OwnAccount => "with this Google Cloud server's own account",
            Key::None => "with no key: STORAGE_EMULATOR_HOST points at a stand-in",
        }
    }
}

fn read(answer: ureq::http::Response<ureq::Body>) -> Result<Vec<u8>, String> {
    answer.into_body().into_with_config().limit(MOST).read_to_vec().map_err(|e| e.to_string())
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

    /// The key signs in, at Google's address and nowhere the file says, and is in no file, no answer, no
    /// line and no request but that one.
    #[test]
    fn the_key_signs_in_and_is_nowhere_else() {
        let made = std::process::Command::new("openssl").args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"]).output();
        let Some(pem) = made.ok().and_then(|o| String::from_utf8(o.stdout).ok()).filter(|p| p.contains("BEGIN PRIVATE KEY")) else {
            return; // no openssl program to make a key with
        };
        let at = std::env::temp_dir().join(format!("lorefile-bucket-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(at.join("hr")).unwrap();
        let key = at.join("key.json");
        std::fs::write(&key, json!({ "type": "service_account", "client_email": "hr@restaurant.test", "private_key_id": "k1", "private_key": pem, "token_uri": "http://127.0.0.1:1/elsewhere" }).to_string()).unwrap();
        let b = StandIn::start();
        let google = || Google { storage: b.url.clone(), sign_in: format!("{}/token", b.url), key: Key::File(key.clone()), ..Google::open("restaurant", "hr/") };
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
