//! The native part of the Node package `lorefile` (#64): a thin adapter between Node and the
//! `lorefile` crate. Every answer is the Rust library's own (the same code `lorefile check`, MCP and
//! the page run); this file only carries values across. Nothing is worked out here.
//!
//! - Values in and answers out are JSON text: `npm/index.js` writes the inputs (refusing what JSON
//!   can't say, such as NaN) and reads each answer back, so `JSON.stringify(answer)` is the Rust
//!   answer's JSON.
//! - Waiting: every call that reads or writes a space runs on a thread of its own and answers through
//!   a Promise, so Node's one JavaScript thread never waits on Rust, and a guardrail's
//!   `app("…")` function, a JavaScript function, can run while its check waits for it.
//! - Errors: a `lorefile::Error` rejects with an Error carrying its case, code and diagnostics as
//!   JSON (`lorefile`), which `npm/index.js` turns into a `LorefileError`.
//! - The program: `cliMain(args)` runs `lorefile` in this process, for the `lorefile` command the
//!   package puts on the PATH (`npx lorefile …`).
//!
//! Every name here is internal: the package's API is `npm/index.js`'s, which holds the native
//! objects in private fields. The native exports themselves trust their caller, as any code in the
//! same process is trusted: napi-rs checks neither `this` nor a class argument's class, and `reply`
//! answers whichever call holds the ticket. Every function catches a panic (`catch_unwind`), which
//! becomes a JavaScript error instead of ending Node.

use napi::bindgen_prelude::*;
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi::JsValue;
use napi_derive::napi;
use serde_json::{Map, Value as Json};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// A thread's stack for one call: a request's, as `lorefile serve` gives each.
const STACK: usize = 16 * 1024 * 1024;

/// How long a call of an app's JavaScript function may take before its thread stops waiting. The
/// core gives up on it sooner (and the guardrail is unknown); this only ends the thread of a
/// function whose Promise never settles.
const APP_WAIT: Duration = Duration::from_secs(30);

/// What a call failed with, told to JavaScript on its own thread.
enum Fail {
    /// The library refused or could not: `LorefileError` in JavaScript.
    Lorefile(lorefile::Error),
    /// A value could not be read or written as JSON, or a panic: a plain Error.
    Other(String),
}

impl From<lorefile::Error> for Fail {
    fn from(e: lorefile::Error) -> Fail {
        Fail::Lorefile(e)
    }
}

/// The JavaScript error for a failed call. A `lorefile::Error` carries `lorefile`, its case, code,
/// diagnostics and folder as JSON, which `npm/index.js` reads.
fn js_error(env: &Env, fail: Fail) -> Error {
    let (message, info) = match fail {
        Fail::Other(message) => (message, None),
        Fail::Lorefile(e) => {
            let (kind, diagnostics, dir) = match &e {
                lorefile::Error::NotFound { dir } => ("not_found", Vec::new(), Some(dir.to_string_lossy().into_owned())),
                lorefile::Error::Io { .. } => ("io", Vec::new(), None),
                lorefile::Error::NewerFormat { .. } => ("newer_format", Vec::new(), None),
                lorefile::Error::Refused { .. } => ("refused", Vec::new(), None),
                lorefile::Error::Invalid { diagnostics } => ("invalid", diagnostics.clone(), None),
                lorefile::Error::Conflict { .. } => ("conflict", Vec::new(), None),
                // a case a later crate adds: still a LorefileError, with its sentence
                _ => ("other", Vec::new(), None),
            };
            let info = serde_json::json!({ "kind": kind, "code": e.code(), "diagnostics": diagnostics, "dir": dir });
            (e.to_string(), Some(info.to_string()))
        }
    };
    let made = || -> Result<Error> {
        let mut error = env.create_error(Error::new(Status::GenericFailure, message.clone()))?;
        if let Some(info) = &info {
            error.set_named_property("lorefile", info.as_str())?;
        }
        Ok(Error::from(error.to_unknown()))
    };
    made().unwrap_or_else(|e| e)
}

/// The answer of a call that ran: a value, or how it failed.
type Answer<T> = std::result::Result<T, Fail>;

/// Run `work` on a thread of its own and answer through a Promise: resolved with its value, or
/// rejected with its error. A panic rejects too (Rust's hook already told it on stderr), so the
/// Promise always settles and never keeps Node waiting.
fn promise<'env, T, F>(env: &'env Env, work: F) -> Result<Object<'env>>
where
    T: ToNapiValue + Send + 'static,
    F: FnOnce() -> Answer<T> + Send + 'static,
{
    type Settle<T> = Box<dyn FnOnce(Env) -> Result<T>>;
    let (deferred, promise) = env.create_deferred::<T, Settle<T>>()?;
    // the thread takes it; if no thread starts, it is still here to reject
    let slot = Arc::new(Mutex::new(Some(deferred)));
    let taken = slot.clone();
    let started = std::thread::Builder::new().name("lorefile".into()).stack_size(STACK).spawn(move || {
        let answer = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
            Ok(answer) => answer,
            Err(panic) => {
                let said = panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default();
                Err(Fail::Other(format!("Lorefile stopped on an internal error (a Rust panic): {}", said)))
            }
        };
        let Some(deferred) = taken.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        deferred.resolve(Box::new(move |env: Env| answer.map_err(|fail| js_error(&env, fail))));
    });
    if let Err(e) = started {
        if let Some(deferred) = slot.lock().unwrap_or_else(|e| e.into_inner()).take() {
            deferred.reject(Error::new(Status::GenericFailure, format!("Lorefile could not start a thread for this call: {}", e)));
        }
    }
    Ok(promise)
}

/// A Rust answer as JSON text, for `npm/index.js` to read.
fn json<T: serde::Serialize>(what: &str, value: &T) -> Answer<String> {
    serde_json::to_string(value).map_err(|e| Fail::Other(format!("Lorefile could not write its own {} answer: {}", what, e)))
}

/// JSON text from `npm/index.js`, read. It wrote it, so a failure here is a bug there.
fn read<T: serde::de::DeserializeOwned>(what: &str, text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| Error::new(Status::InvalidArg, format!("{} is not the JSON this package writes: {}", what, e)))
}

/// The ops of a change: a JSON array of op objects, as MCP `propose_patch` takes them.
fn ops_of(text: &str) -> Result<lorefile::Change> {
    let list: Vec<Json> = read("ops", text)?;
    Ok(lorefile::Change::ops(list))
}

/// `npm/index.js`'s function for a guardrail's `app("…")`, called with (ticket, arguments as JSON):
/// no error-first argument, and weak, so it never keeps Node running by itself.
type AppCall = ThreadsafeFunction<FnArgs<(u32, String)>, Unknown<'static>, FnArgs<(u32, String)>, Status, false, true>;

/// A space: one folder of YAML files (or files given in memory), read and compiled once. Wrapped by
/// `Space` in `npm/index.js`.
#[napi]
pub struct NativeSpace {
    inner: lorefile::Space,
}

#[napi]
impl NativeSpace {
    /// Read and compile the space in `dir`.
    #[napi(ts_return_type = "Promise<NativeSpace>", catch_unwind)]
    pub fn load<'env>(env: &'env Env, dir: String) -> Result<Object<'env>> {
        promise(env, move || Ok(NativeSpace { inner: lorefile::Space::load(PathBuf::from(dir))? }))
    }

    /// A space from files held in memory (`{"ontology.yaml": "…"}` as JSON), and a folder whose
    /// `data/` rows checks may read.
    #[napi(js_name = "fromFiles", ts_return_type = "Promise<NativeSpace>", catch_unwind)]
    pub fn from_files<'env>(env: &'env Env, files: String, rows: Option<String>) -> Result<Object<'env>> {
        let files: Map<String, Json> = read("files", &files)?;
        let mut texts = Vec::new();
        for (path, text) in files {
            match text {
                Json::String(text) => texts.push((path, text)),
                _ => return Err(Error::new(Status::InvalidArg, format!("files[{:?}] is not a string", path))),
            }
        }
        promise(env, move || {
            let mut store = lorefile::MemoryStore::new();
            for (path, text) in &texts {
                store = store.with_file(path, text);
            }
            if let Some(dir) = &rows {
                store = store.with_rows(dir);
            }
            Ok(NativeSpace { inner: lorefile::Space::open(Arc::new(store))? })
        })
    }

    /// May this action run with these inputs? `inputs`, `kinds` and `metrics` are JSON objects.
    #[napi(ts_return_type = "Promise<string>", catch_unwind)]
    pub fn check<'env>(&self, env: &'env Env, action: String, inputs: String, kinds: String, metrics: String, caller: Option<String>) -> Result<Object<'env>> {
        let mut ask = lorefile::Inputs::new();
        for (name, value) in read::<Map<String, Json>>("inputs", &inputs)? {
            ask = ask.set(&name, value);
        }
        for (input, entity) in read::<Map<String, Json>>("kinds", &kinds)? {
            match entity {
                Json::String(entity) => ask = ask.kind(&input, &entity),
                _ => return Err(Error::new(Status::InvalidArg, format!("kinds[{:?}] is not a string", input))),
            }
        }
        for (name, value) in read::<Map<String, Json>>("metrics", &metrics)? {
            ask = ask.metric(&name, value);
        }
        if let Some(c) = &caller {
            ask = ask.caller(c);
        }
        let space = self.inner.clone();
        promise(env, move || json("check", &space.check(&action, &ask)?))
    }

    /// The Markdown an agent loads into its context, as MCP `summary` answers.
    #[napi(ts_return_type = "Promise<string>", catch_unwind)]
    pub fn summary<'env>(&self, env: &'env Env, area: Option<String>, task: Option<String>, max_words: Option<u32>) -> Result<Object<'env>> {
        let mut ask = lorefile::SummaryAsk::new();
        if let Some(a) = &area {
            ask = ask.area(a);
        }
        if let Some(t) = &task {
            ask = ask.task(t);
        }
        if let Some(n) = max_words {
            ask = ask.max_words(n as usize);
        }
        let space = self.inner.clone();
        promise(env, move || Ok(space.summary(&ask)?))
    }

    /// Where an entity's rows live, as JSON.
    #[napi(js_name = "whereIs", ts_return_type = "Promise<string>", catch_unwind)]
    pub fn where_is<'env>(&self, env: &'env Env, entity: String) -> Result<Object<'env>> {
        let space = self.inner.clone();
        promise(env, move || json("where_is", &space.where_is(&entity)?))
    }

    /// Every E and W code, as JSON.
    #[napi(ts_return_type = "Promise<string>", catch_unwind)]
    pub fn validate<'env>(&self, env: &'env Env) -> Result<Object<'env>> {
        let space = self.inner.clone();
        promise(env, move || json("validate", &space.validate()))
    }

    /// What a change (a JSON array of ops) would write. Writes nothing.
    #[napi(ts_return_type = "Promise<string>", catch_unwind)]
    pub fn plan<'env>(&self, env: &'env Env, ops: String) -> Result<Object<'env>> {
        let change = ops_of(&ops)?;
        let space = self.inner.clone();
        promise(env, move || json("plan", &space.plan(&change)?))
    }

    /// Queue a change for a person to accept.
    #[napi(ts_return_type = "Promise<string>", catch_unwind)]
    pub fn propose<'env>(&self, env: &'env Env, ops: String, reason: String, agent: Option<String>) -> Result<Object<'env>> {
        let change = ops_of(&ops)?;
        let mut note = lorefile::Note::new(&reason);
        if let Some(a) = &agent {
            note = note.from_agent(a);
        }
        let space = self.inner.clone();
        promise(env, move || json("propose", &space.propose(&change, &note)?))
    }

    /// The proposals waiting for a person, each with what the person was shown.
    #[napi(ts_return_type = "Promise<NativeProposal[]>", catch_unwind)]
    pub fn proposals<'env>(&self, env: &'env Env) -> Result<Object<'env>> {
        let space = self.inner.clone();
        promise(env, move || {
            let mut out = Vec::new();
            for waiting in space.proposals()? {
                out.push(NativeProposal { json: json("proposals", &waiting)?, waiting });
            }
            Ok(out)
        })
    }

    /// Accept a proposal for a named person, through the page's save gate.
    #[napi(ts_return_type = "Promise<string>", catch_unwind)]
    pub fn accept<'env>(&self, env: &'env Env, proposal: &NativeProposal, person: String, app: Option<String>) -> Result<Object<'env>> {
        let waiting = proposal.waiting.clone();
        let mut decider = lorefile::Decider::person(&person);
        if let Some(a) = &app {
            decider = decider.app(a);
        }
        let space = self.inner.clone();
        promise(env, move || json("accept", &space.accept(&waiting, &decider)?))
    }

    /// The same space, with the JavaScript function behind `call` as the function a guardrail reads
    /// by `name`. `call(ticket, argsJson)` is `npm/index.js`'s: it runs the app's function and
    /// answers with `reply(ticket, …)`. Weak: it never keeps Node running by itself.
    #[napi(catch_unwind)]
    pub fn function(&self, name: String, call: AppCall) -> NativeSpace {
        let call = Arc::new(call);
        let label = name.clone();
        let inner = self.inner.function(&name, move |args: &[Json]| -> std::result::Result<Json, String> {
            let given = serde_json::to_string(args).map_err(|e| format!("the arguments of the app function {} could not be written as JSON: {}", label, e))?;
            let (tx, rx) = mpsc::channel();
            let ticket = waiting_for(tx);
            if call.call(FnArgs::from((ticket, given)), ThreadsafeFunctionCallMode::NonBlocking) != Status::Ok {
                answered(ticket);
                return Err(format!("the app function {} could not be called: Node is shutting down", label));
            }
            match rx.recv_timeout(APP_WAIT) {
                Ok(answer) => answer,
                Err(_) => {
                    answered(ticket);
                    Err(format!("the app function {} did not answer within {} seconds", label, APP_WAIT.as_secs()))
                }
            }
        });
        NativeSpace { inner }
    }

    /// The same space, answering with its private definitions shown and tagged.
    #[napi(js_name = "includePrivate", catch_unwind)]
    pub fn include_private(&self) -> NativeSpace {
        NativeSpace { inner: self.inner.include_private() }
    }

    /// Whether this space answers with private definitions shown.
    #[napi(getter, js_name = "includesPrivate", catch_unwind)]
    pub fn includes_private(&self) -> bool {
        self.inner.includes_private()
    }

    /// Whether a file this space was read from looks different on disk now.
    #[napi(js_name = "isStale", ts_return_type = "Promise<boolean>", catch_unwind)]
    pub fn is_stale<'env>(&self, env: &'env Env) -> Result<Object<'env>> {
        let space = self.inner.clone();
        promise(env, move || Ok(space.is_stale()))
    }

    /// This space as its files are now.
    #[napi(ts_return_type = "Promise<NativeSpace>", catch_unwind)]
    pub fn refresh<'env>(&self, env: &'env Env) -> Result<Object<'env>> {
        let space = self.inner.clone();
        promise(env, move || Ok(NativeSpace { inner: space.refresh()? }))
    }

    /// One of MCP's tools that only read, with its arguments as a JSON object; the answer as JSON.
    #[napi(ts_return_type = "Promise<string>", catch_unwind)]
    pub fn tool<'env>(&self, env: &'env Env, name: String, args: String) -> Result<Object<'env>> {
        let args: Map<String, Json> = read("args", &args)?;
        let space = self.inner.clone();
        promise(env, move || json("tool", &space.tool(&name, Json::Object(args))?))
    }

    /// The folder it was read from (for a space from files, a name Lorefile gives it).
    #[napi(getter, catch_unwind)]
    pub fn dir(&self) -> String {
        self.inner.dir().to_string_lossy().into_owned()
    }
}

/// A proposal waiting for a person: the Rust `Waiting`, which `accept` needs whole (it keeps what
/// the person was shown), and its JSON.
#[napi]
pub struct NativeProposal {
    waiting: lorefile::Waiting,
    json: String,
}

#[napi]
impl NativeProposal {
    /// The proposal's fields as JSON.
    #[napi(getter, catch_unwind)]
    pub fn json(&self) -> String {
        self.json.clone()
    }
}

/// The calls of app functions waiting for their JavaScript answer, by ticket.
type Waiter = mpsc::Sender<std::result::Result<Json, String>>;
static WAITING: Mutex<Option<HashMap<u32, Waiter>>> = Mutex::new(None);
static NEXT: AtomicU32 = AtomicU32::new(1);

fn waiting_for(tx: Waiter) -> u32 {
    let ticket = NEXT.fetch_add(1, Ordering::Relaxed);
    WAITING.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(ticket, tx);
    ticket
}

fn answered(ticket: u32) -> Option<Waiter> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|w| w.remove(&ticket))
}

/// The answer of an app's JavaScript function, from `npm/index.js`: `ok` with its value as JSON, or
/// not, with the sentence the guardrail's error says. An answer that came too late is dropped.
#[napi(catch_unwind)]
pub fn reply(ticket: u32, ok: bool, answer: String) {
    let Some(tx) = answered(ticket) else { return };
    let answer = if ok { serde_json::from_str::<Json>(&answer).map_err(|e| format!("the app function's answer is not JSON: {}", e)) } else { Err(answer) };
    let _ = tx.send(answer);
}

/// Run the `lorefile` program in this process with `args`, its name first (`["lorefile",
/// "serve"]`), and return its exit code. For the package's `lorefile` command.
#[napi(js_name = "cliMain", catch_unwind)]
pub fn cli_main(args: Vec<String>) -> i32 {
    let args: Vec<OsString> = args.into_iter().map(OsString::from).collect();
    // a panic was already told on stderr by Rust's hook: end as the binary does (101)
    let code = match std::panic::catch_unwind(|| lorefile::__cli_main_from(args)) {
        Ok(Ok(())) => 0,
        // as a Rust `main` returning an error says it
        Ok(Err(e)) => {
            eprintln!("Error: {:?}", e);
            1
        }
        Err(_) => 101,
    };
    // Node, not Rust, ends this process: what the program printed is written out now
    let _ = std::io::Write::flush(&mut std::io::stdout());
    code
}

/// This native file's version, file format and features, as JSON:
/// `{"version": "0.4.26", "format": 5, "features": ["cli", "duckdb", …]}`.
#[napi(catch_unwind)]
pub fn about() -> String {
    let mut features = vec!["cli"];
    for (name, yes) in [("duckdb", cfg!(feature = "duckdb")), ("rdf", cfg!(feature = "rdf")), ("xlsx", cfg!(feature = "xlsx")), ("git-builtin", cfg!(feature = "git-builtin")), ("bucket", cfg!(feature = "bucket"))] {
        if yes {
            features.push(name);
        }
    }
    serde_json::json!({ "version": lorefile::VERSION, "format": lorefile::FORMAT, "features": features }).to_string()
}
