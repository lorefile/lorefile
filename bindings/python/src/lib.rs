//! The native part of the Python package `lorefile` (#65): a thin adapter between Python and the
//! `lorefile` crate. Every answer is the Rust library's own (the same code `lorefile check`, MCP and
//! the page run); this file only turns Python values into the crate's inputs and the crate's answers
//! back into Python's. Nothing is worked out here.
//!
//! - Values in: a dict, a list, a str, a number, a bool or None becomes `serde_json::Value`
//!   (pythonize).
//! - Answers out: the crate's `Serialize` form, turned into the frozen dataclasses of
//!   `lorefile._answers` (generated from `stability/api.txt` by `scripts/gen-answers.py`), so
//!   `to_dict()` is exactly the Rust answer's JSON.
//! - Errors: `lorefile::Error`'s six cases become six exception classes under `LorefileError`.
//! - Waiting: every call lets go of Python's lock while Rust works (`py.detach`), so other Python
//!   threads run, and a guardrail's `app("…")` function, called by the core on a thread of its own,
//!   can take the lock to run the Python function it names.
//! - The program: `cli_main(args)` runs `lorefile` with the arguments Python was given, for the
//!   `lorefile` command the package puts on the PATH and `python -m lorefile`.

use pyo3::exceptions::{PyException, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyFloat, PyList, PyTuple};
use pythonize::{depythonize, pythonize};
use serde_json::{Map, Value as Json};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

pyo3::create_exception!(lorefile, LorefileError, PyException, "Something Lorefile refused or could not do. Its `message` is the sentence the command line and MCP say; `code` is `\"E019\"` for a newer format and the first error's code for an `InvalidError`, else None; `diagnostics` lists what an `InvalidError` found (empty otherwise).");
pyo3::create_exception!(lorefile, NotFoundError, LorefileError, "No space at this folder: it holds no ontology.yaml. `dir` is the folder asked for.");
pyo3::create_exception!(lorefile, IoError, LorefileError, "A file could not be read or written.");
pyo3::create_exception!(lorefile, NewerFormatError, LorefileError, "The space (or a base it uses) needs a newer Lorefile: E019. Upgrade the `lorefile` package.");
pyo3::create_exception!(lorefile, RefusedError, LorefileError, "The ask was wrong or not allowed: an unknown action, entity or area; an op that doesn't plan; a private name asked without include_private(); a change to a space in an older format (W157).");
pyo3::create_exception!(lorefile, InvalidError, LorefileError, "The change would leave the space with errors, so nothing was queued. `diagnostics` lists them.");
pyo3::create_exception!(lorefile, ConflictError, LorefileError, "[experimental] The space's store moved since the change was compiled on it, so nothing was written.");

/// The crate's error as the Python exception of its case, with `message`, `code`, `diagnostics`
/// and (for `NotFoundError`) `dir` set on it.
fn raise(py: Python<'_>, e: lorefile::Error) -> PyErr {
    let message = e.to_string();
    let code = e.code().map(str::to_string);
    let mut dir = None;
    let mut found = Vec::new();
    let err = match &e {
        lorefile::Error::NotFound { dir: d } => {
            dir = Some(d.clone());
            NotFoundError::new_err(message.clone())
        }
        lorefile::Error::Io { .. } => IoError::new_err(message.clone()),
        lorefile::Error::NewerFormat { .. } => NewerFormatError::new_err(message.clone()),
        lorefile::Error::Refused { .. } => RefusedError::new_err(message.clone()),
        lorefile::Error::Invalid { diagnostics } => {
            found = diagnostics.clone();
            InvalidError::new_err(message.clone())
        }
        lorefile::Error::Conflict { .. } => ConflictError::new_err(message.clone()),
        // a case a later crate adds: still a LorefileError, with its sentence
        _ => LorefileError::new_err(message.clone()),
    };
    let value = err.value(py);
    let diagnostics = found.iter().map(|d| answer(py, "Diagnostic", d)).collect::<PyResult<Vec<_>>>();
    let set = || -> PyResult<()> {
        value.setattr("message", &message)?;
        value.setattr("code", code)?;
        value.setattr("diagnostics", PyList::new(py, diagnostics?)?)?;
        value.setattr("dir", dir.map(|d| d.to_string_lossy().into_owned()))?;
        Ok(())
    };
    match set() {
        Ok(()) => err,
        Err(other) => other,
    }
}

/// A Rust answer as the dataclass `lorefile._answers.<name>` (its `from_dict` of the answer's JSON).
fn answer<T: serde::Serialize>(py: Python<'_>, name: &str, value: &T) -> PyResult<Py<PyAny>> {
    let json = serde_json::to_value(value).map_err(|e| PyException::new_err(format!("Lorefile could not read its own {} answer: {}", name, e)))?;
    dataclass(py, name, &json)
}

/// A JSON answer as the dataclass `lorefile._answers.<name>`.
fn dataclass(py: Python<'_>, name: &str, json: &Json) -> PyResult<Py<PyAny>> {
    let dict = pythonize(py, json)?;
    let class = py.import("lorefile._answers")?.getattr(name)?;
    Ok(class.call_method1("from_dict", (dict,))?.unbind())
}

/// A Python value as JSON: a dict, a list or tuple, a str, an int, a float, a bool or None. A NaN
/// or an infinity is refused: JSON has none, and read as null it would quietly change what a rule
/// reads.
fn json_of(what: &str, value: &Bound<'_, PyAny>) -> PyResult<Json> {
    finite(what, value)?;
    depythonize::<Json>(value).map_err(|e| PyTypeError::new_err(format!("{} must be JSON-like (a dict, list, str, number, bool or None): {}", what, e)))
}

/// Refuse a float that is NaN or infinite, anywhere inside a value.
fn finite(what: &str, value: &Bound<'_, PyAny>) -> PyResult<()> {
    if let Ok(f) = value.cast::<PyFloat>() {
        if !f.value().is_finite() {
            return Err(PyTypeError::new_err(format!("{} holds {}, which JSON can't say: give a number or None", what, f.value())));
        }
    } else if let Ok(d) = value.cast::<PyDict>() {
        for (_, v) in d.iter() {
            finite(what, &v)?;
        }
    } else if value.cast::<PyList>().is_ok() || value.cast::<PyTuple>().is_ok() {
        for v in value.try_iter()? {
            finite(what, &v?)?;
        }
    }
    Ok(())
}

/// A dict's entries as (name, JSON), in the dict's order.
fn entries(what: &str, dict: Option<&Bound<'_, PyDict>>) -> PyResult<Vec<(String, Json)>> {
    let mut out = Vec::new();
    for (k, v) in dict.into_iter().flat_map(|d| d.iter()) {
        let key: String = k.extract().map_err(|_| PyTypeError::new_err(format!("{}: a name must be a str, not {}", what, k.repr().map(|r| r.to_string()).unwrap_or_default())))?;
        let value = json_of(&format!("{} {:?}", what, key), &v)?;
        out.push((key, value));
    }
    Ok(out)
}

/// The ops of a change: a list (or tuple) of op dicts, as MCP `propose_patch` takes them; one dict
/// is one op.
fn ops_of(ops: &Bound<'_, PyAny>) -> PyResult<lorefile::Change> {
    let json = json_of("ops", ops)?;
    let list = match json {
        Json::Array(list) => list,
        Json::Object(op) => vec![Json::Object(op)],
        other => return Err(PyTypeError::new_err(format!("ops is a list of op dicts, such as [{{\"op\": \"add_term\", …}}], not {}", other))),
    };
    if let Some(bad) = list.iter().find(|op| !op.is_object()) {
        return Err(PyTypeError::new_err(format!("each op is a dict, such as {{\"op\": \"add_term\", …}}, not {}", bad)));
    }
    Ok(lorefile::Change::ops(list))
}

/// A space: one folder of YAML files (or files given in memory), read and compiled once. Every
/// method answers as the command line and MCP answer for the same space. A `Space` is never changed
/// by a call: `include_private()`, `function()` and `refresh()` return another one.
#[pyclass(module = "lorefile", name = "Space", frozen)]
struct Space {
    inner: lorefile::Space,
}

#[pymethods]
impl Space {
    /// Read and compile the space in `dir` (the folder holding ontology.yaml).
    #[staticmethod]
    fn load(py: Python<'_>, dir: PathBuf) -> PyResult<Space> {
        py.detach(|| lorefile::Space::load(&dir)).map(|inner| Space { inner }).map_err(|e| raise(py, e))
    }

    /// [experimental] A space from files held in memory, `{"ontology.yaml": "…", "types/order.yaml": "…"}`,
    /// nothing read from or written to a folder (tests, notebooks). `rows` names a folder whose
    /// `data/` rows checks may read.
    #[staticmethod]
    #[pyo3(signature = (files, *, rows=None))]
    fn from_files(py: Python<'_>, files: BTreeMap<String, String>, rows: Option<PathBuf>) -> PyResult<Space> {
        py.detach(|| {
            let mut store = lorefile::MemoryStore::new();
            for (path, text) in &files {
                store = store.with_file(path, text);
            }
            if let Some(dir) = &rows {
                store = store.with_rows(dir);
            }
            lorefile::Space::open(Arc::new(store))
        })
        .map(|inner| Space { inner })
        .map_err(|e| raise(py, e))
    }

    /// May this action run with these inputs? The verdict `lorefile check` gives. Inputs come as a
    /// dict, as keywords, or both: a row's key (`"ORD-1007"`), a value, or a whole row as a dict.
    /// `caller` is who asks (`may_be_called_by`); `kinds` says which entity an input is
    /// (`{"order": "WholesaleOrder"}`); `metrics` gives a metric's value a rule reads. An input
    /// named `caller`, `kinds` or `metrics` goes in the dict. `action` and the dict are given by
    /// position, so an input may have any name (`action=…` is an input called `action`).
    #[pyo3(signature = (action, inputs=None, /, *, caller=None, kinds=None, metrics=None, **more))]
    #[allow(clippy::too_many_arguments)]
    fn check(
        &self,
        py: Python<'_>,
        action: &str,
        inputs: Option<&Bound<'_, PyDict>>,
        caller: Option<String>,
        kinds: Option<BTreeMap<String, String>>,
        metrics: Option<&Bound<'_, PyDict>>,
        more: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        // `inputs` is given by position: `inputs={…}` would be one input called `inputs`, which a check
        // ignores when the action doesn't take it, so a check could pass on nothing it was meant to read
        if more.map(|m| m.get_item("inputs")).transpose()?.flatten().is_some_and(|v| v.cast::<PyDict>().is_ok() || v.is_instance_of::<pyo3::types::PyMapping>()) {
            return Err(PyTypeError::new_err("give the inputs dict by position: check(action, {\"order\": …}). `inputs={…}` reads as one input called `inputs`"));
        }
        let mut ask = lorefile::Inputs::new();
        let mut given = std::collections::BTreeSet::new();
        for (name, value) in entries("input", inputs)?.into_iter().chain(entries("input", more)?) {
            if !given.insert(name.clone()) {
                return Err(PyTypeError::new_err(format!("the input {:?} is given twice: in the dict and as a keyword", name)));
            }
            ask = ask.set(&name, value);
        }
        for (input, entity) in kinds.unwrap_or_default() {
            ask = ask.kind(&input, &entity);
        }
        for (name, value) in entries("metric", metrics)? {
            ask = ask.metric(&name, value);
        }
        if let Some(c) = &caller {
            ask = ask.caller(c);
        }
        let check = py.detach(|| self.inner.check(action, &ask)).map_err(|e| raise(py, e))?;
        answer(py, "Check", &check)
    }

    /// The Markdown an agent loads into its context, as MCP `summary` answers: for one `area`, cut
    /// to a `task`, at most about `max_words`.
    #[pyo3(signature = (*, area=None, task=None, max_words=None))]
    fn summary(&self, py: Python<'_>, area: Option<String>, task: Option<String>, max_words: Option<usize>) -> PyResult<String> {
        let mut ask = lorefile::SummaryAsk::new();
        if let Some(a) = &area {
            ask = ask.area(a);
        }
        if let Some(t) = &task {
            ask = ask.task(t);
        }
        if let Some(n) = max_words {
            ask = ask.max_words(n);
        }
        py.detach(|| self.inner.summary(&ask)).map_err(|e| raise(py, e))
    }

    /// Where an entity's rows live, as `lorefile where` and MCP `where_is` answer.
    fn where_is(&self, py: Python<'_>, entity: &str) -> PyResult<Py<PyAny>> {
        let found = py.detach(|| self.inner.where_is(entity)).map_err(|e| raise(py, e))?;
        answer(py, "WhereIs", &found)
    }

    /// Every E and W code, as `lorefile validate` gives them. `.ok` is True with no error.
    fn validate(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let report = py.detach(|| self.inner.validate());
        answer(py, "Report", &report)
    }

    /// What a change would write, compiled and checked with the space. Writes nothing. `ops` are the
    /// ops MCP `propose_patch` takes: `[{"op": "add_term", "term": …, "means": …}]`.
    fn plan(&self, py: Python<'_>, ops: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let change = ops_of(ops)?;
        let plan = py.detach(|| self.inner.plan(&change)).map_err(|e| raise(py, e))?;
        answer(py, "Plan", &plan)
    }

    /// Queue the change for a person to accept (on the page, or with `accept`): writes one proposal
    /// under `.lorefile/proposals/` and never the space's YAML files. `reason` is why, in the
    /// agent's words; `agent` names your agent in the record (`agent via library (support-agent)`).
    #[pyo3(signature = (ops, *, reason, agent=None))]
    fn propose(&self, py: Python<'_>, ops: &Bound<'_, PyAny>, reason: &str, agent: Option<String>) -> PyResult<Py<PyAny>> {
        let change = ops_of(ops)?;
        let mut note = lorefile::Note::new(reason);
        if let Some(a) = &agent {
            note = note.from_agent(a);
        }
        let queued = py.detach(|| self.inner.propose(&change, &note)).map_err(|e| raise(py, e))?;
        answer(py, "Queued", &queued)
    }

    /// [experimental] The proposals waiting for a person, oldest first, as the page shows them. Each
    /// is a `Proposal` that `accept` takes: it keeps what was shown, so an accept is refused when the
    /// space changed since.
    fn proposals(&self, py: Python<'_>) -> PyResult<Vec<Proposal>> {
        let list = py.detach(|| self.inner.proposals()).map_err(|e| raise(py, e))?;
        list.into_iter().map(|waiting| Ok(Proposal { answer: answer(py, "Waiting", &waiting)?, waiting })).collect()
    }

    /// [experimental] Accept a proposal for a named person, through the page's save gate: compiled
    /// again on today's files, refused if the space would have an error or if the files it writes
    /// changed since it was listed, written, committed when the space has its own history, recorded
    /// with who accepted. This space keeps answering from the files it read: `refresh()` after.
    fn accept(&self, py: Python<'_>, proposal: &Bound<'_, PyAny>, decider: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let proposal = proposal.cast::<Proposal>().map_err(|_| PyTypeError::new_err("accept takes a Proposal from space.proposals(), which keeps what the person was shown"))?.get();
        let decider = decider.cast::<Decider>().map_err(|_| PyTypeError::new_err("accept takes a Decider: Decider.person(\"Sam\")"))?.get();
        let accepted = py.detach(|| self.inner.accept(&proposal.waiting, &decider.inner)).map_err(|e| raise(py, e))?;
        answer(py, "Accepted", &accepted)
    }

    /// The same space, with `f` as the function a guardrail reads by `name`: a rule calls it as
    /// `app("fraud_score", order.order_id)` and `f` gets the values after the name. It returns a
    /// JSON-like value and only works one out: rules decide when it runs and with what, so it must
    /// not act. One that raises, or takes longer than the core allows, makes that guardrail unknown,
    /// never a pass; the rule's error names the exception's class only. The space you call this on
    /// is not changed: use the one it returns.
    fn function(&self, py: Python<'_>, name: &str, f: Py<PyAny>) -> PyResult<Space> {
        if !f.bind(py).is_callable() {
            return Err(PyTypeError::new_err(format!("function({:?}, …) takes a callable, such as a def or a lambda", name)));
        }
        let label = name.to_string();
        let inner = self.inner.function(name, move |args: &[Json]| -> Result<Json, String> {
            Python::attach(|py| {
                let args = args.iter().map(|a| pythonize(py, a)).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
                let args = PyTuple::new(py, args).map_err(|e| e.to_string())?;
                // only the exception's class: its words may carry what it was reading (an address with a
                // key in it), and a rule's error reaches answers and agents
                let out = f.bind(py).call1(args).map_err(|e| format!("the app function {} raised {}", label, e.get_type(py).name().map(|n| n.to_string()).unwrap_or_else(|_| "an exception".into())))?;
                // only the class of what went wrong: reading the value (a Mapping's own `__getitem__`) may
                // have raised an exception whose words carry what it was reading
                depythonize::<Json>(&out).map_err(|e| {
                    let raised = PyErr::from(e).get_type(py).name().map(|n| n.to_string()).unwrap_or_else(|_| "an exception".into());
                    let kind = out.get_type().name().map(|n| n.to_string()).unwrap_or_else(|_| "value".into());
                    format!("the app function {} returned a value that is not JSON-like (a {} at the top; JSON takes dicts with str keys, lists, str, int, float, bool and None): reading it raised {}", label, kind, raised)
                })
            })
        });
        Ok(Space { inner })
    }

    /// The same space, answering with its private definitions shown and tagged, as MCP answers a
    /// caller who asks with `include_private: true`. Nothing is read again.
    fn include_private(&self) -> Space {
        Space { inner: self.inner.include_private() }
    }

    /// Whether this space answers with private definitions shown (`include_private()`).
    #[getter]
    fn includes_private(&self) -> bool {
        self.inner.includes_private()
    }

    /// Whether a file this space was read from looks different on disk now.
    fn is_stale(&self) -> bool {
        self.inner.is_stale()
    }

    /// This space as its files are now: itself when nothing changed, else read again.
    fn refresh(&self, py: Python<'_>) -> PyResult<Space> {
        py.detach(|| self.inner.refresh()).map(|inner| Space { inner }).map_err(|e| raise(py, e))
    }

    /// [experimental] Ask one of MCP's tools that only read (`search`, `list`, `describe`,
    /// `neighbors`, `instances`, …) with the arguments MCP takes, as a dict, keywords or both: the
    /// answer an agent gets, as a dict (or a str for an answer in words). A tool that writes is
    /// refused: use `propose`. `name` and the dict are given by position, so an argument may be
    /// called `name` (`describe`'s is: `space.tool("describe", name="Order")`).
    #[pyo3(signature = (name, args=None, /, **more))]
    fn tool(&self, py: Python<'_>, name: &str, args: Option<&Bound<'_, PyDict>>, more: Option<&Bound<'_, PyDict>>) -> PyResult<Py<PyAny>> {
        let mut map = Map::new();
        for (k, v) in entries("argument", args)?.into_iter().chain(entries("argument", more)?) {
            if map.insert(k.clone(), v).is_some() {
                return Err(PyTypeError::new_err(format!("the argument {:?} is given twice: in the dict and as a keyword", k)));
            }
        }
        let out = py.detach(|| self.inner.tool(name, Json::Object(map))).map_err(|e| raise(py, e))?;
        Ok(pythonize(py, &out)?.unbind())
    }

    /// The folder it was read from (for a space from files, a name Lorefile gives it).
    #[getter]
    fn dir(&self) -> PathBuf {
        self.inner.dir().to_path_buf()
    }

    fn __repr__(&self) -> String {
        format!("Space.load({:?}){}", self.inner.dir().display().to_string(), if self.inner.includes_private() { ".include_private()" } else { "" })
    }
}

/// [experimental] A proposal waiting for a person, as `space.proposals()` lists it: the fields of
/// `lorefile.Waiting` (`id`, `summary`, `reason`, `via`, `files`, `acceptable`, `blocked`, …), and
/// what the person was shown, which `space.accept` checks.
#[pyclass(module = "lorefile", name = "Proposal", frozen)]
struct Proposal {
    waiting: lorefile::Waiting,
    /// The `lorefile.Waiting` dataclass of the same answer, whose fields this proposal shows.
    answer: Py<PyAny>,
}

#[pymethods]
impl Proposal {
    fn __getattr__(&self, py: Python<'_>, name: &str) -> PyResult<Py<PyAny>> {
        Ok(self.answer.bind(py).getattr(name)?.unbind())
    }

    fn __dir__(&self, py: Python<'_>) -> PyResult<Vec<String>> {
        let mut names: Vec<String> = py.import("dataclasses")?.call_method1("fields", (self.answer.bind(py),))?.try_iter()?.map(|f| f?.getattr("name")?.extract()).collect::<PyResult<_>>()?;
        names.push("to_dict".into());
        names.sort();
        Ok(names)
    }

    /// The proposal's JSON, as `lorefile.Waiting.to_dict()` gives it.
    fn to_dict(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(self.answer.bind(py).call_method0("to_dict")?.unbind())
    }

    fn __repr__(&self) -> String {
        format!("Proposal(id={:?}, summary={:?}, acceptable={})", self.waiting.id, self.waiting.summary, if self.waiting.acceptable { "True" } else { "False" })
    }
}

/// [experimental] Who decides on a proposal: a person or a team, by name, never an agent.
/// `Decider.person("Sam")`, optionally `.app("assistant")` (your app's name in the record).
#[pyclass(module = "lorefile", name = "Decider", frozen)]
struct Decider {
    inner: lorefile::Decider,
    said: String,
}

#[pymethods]
impl Decider {
    /// The person (or team) who decides: `"Sam"`. A name that reads as an agent's (`"Claude"`) or
    /// a stand-in (`"admin"`, `"the user"`) is refused when it is used.
    #[staticmethod]
    fn person(name: &str) -> Decider {
        Decider { inner: lorefile::Decider::person(name), said: format!("Decider.person({:?})", name) }
    }

    /// Your app's name, shown in the record: `Sam via library (assistant)`.
    fn app(&self, name: &str) -> Decider {
        Decider { inner: self.inner.clone().app(name), said: format!("{}.app({:?})", self.said, name) }
    }

    fn __repr__(&self) -> String {
        self.said.clone()
    }
}

/// Run the `lorefile` program with `args`, its name first (`["lorefile", "serve"]`), and return its
/// exit code. For `lorefile._cli.main`: the `lorefile` command and `python -m lorefile`.
#[pyfunction]
fn cli_main(py: Python<'_>, args: Vec<OsString>) -> i32 {
    // a panic was already told on stderr by Rust's hook: end as the binary does (101), not with a
    // Python traceback
    let result = py.detach(|| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lorefile::__cli_main_from(args))));
    let code = match result {
        Ok(Ok(())) => 0,
        // as a Rust `main` returning an error says it
        Ok(Err(e)) => {
            eprintln!("Error: {:?}", e);
            1
        }
        Err(_) => 101,
    };
    // Python, not Rust, ends this process: what the program printed is written out now
    let _ = std::io::Write::flush(&mut std::io::stdout());
    code
}

/// The features this native file was built with, as the crate's feature names.
fn features() -> Vec<&'static str> {
    let mut on = vec!["cli"];
    for (name, yes) in [("duckdb", cfg!(feature = "duckdb")), ("rdf", cfg!(feature = "rdf")), ("xlsx", cfg!(feature = "xlsx")), ("git-builtin", cfg!(feature = "git-builtin")), ("bucket", cfg!(feature = "bucket")), ("team-tools", cfg!(feature = "team-tools"))] {
        if yes {
            on.push(name);
        }
    }
    on
}

#[pymodule]
#[pyo3(name = "_lorefile")]
fn lorefile_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add_class::<Space>()?;
    m.add_class::<Proposal>()?;
    m.add_class::<Decider>()?;
    m.add("LorefileError", py.get_type::<LorefileError>())?;
    m.add("NotFoundError", py.get_type::<NotFoundError>())?;
    m.add("IoError", py.get_type::<IoError>())?;
    m.add("NewerFormatError", py.get_type::<NewerFormatError>())?;
    m.add("RefusedError", py.get_type::<RefusedError>())?;
    m.add("InvalidError", py.get_type::<InvalidError>())?;
    m.add("ConflictError", py.get_type::<ConflictError>())?;
    m.add_function(wrap_pyfunction!(cli_main, m)?)?;
    m.add("VERSION", lorefile::VERSION)?;
    m.add("FORMAT", lorefile::FORMAT)?;
    m.add("FEATURES", features())?;
    Ok(())
}
