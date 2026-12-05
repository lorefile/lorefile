//! One agent talking to `lorefile mcp` over stdio, shared by the 0.3.6 tests (summary_task,
//! website_source, learn_run). Each test file includes it with `#[path]`.
#![allow(dead_code)]

use serde_json::{json, Value as Json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// One agent talking to `lorefile mcp` over stdio, a request at a time.
pub struct Agent {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    id: u64,
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Agent {
    pub fn start(dir: &Path) -> Agent {
        Agent::start_with(dir, &[])
    }

    /// `extra` before `--dir`: `--allow-edit`, say.
    pub fn start_with(dir: &Path, extra: &[&str]) -> Agent {
        let mut args: Vec<String> = vec!["--no-examples".into()];
        args.extend(extra.iter().map(|a| a.to_string()));
        args.push("--dir".into());
        args.push(dir.display().to_string());
        Agent::start_args(&args)
    }

    /// `lorefile mcp` with exactly these arguments (the shipped examples included unless they say otherwise).
    pub fn start_args(args: &[String]) -> Agent {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lorefile"))
            .arg("mcp")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("binary starts");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Agent { child, stdin, stdout, id: 0 }
    }

    pub fn rpc(&mut self, method: &str, params: Json) -> Json {
        self.id += 1;
        writeln!(self.stdin, "{}", json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params })).unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, line))
    }

    /// A tool's text, and whether it was an error.
    pub fn call(&mut self, name: &str, args: Json) -> (String, bool) {
        let r = self.rpc("tools/call", json!({ "name": name, "arguments": args }));
        let text = r["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("no text: {}", r)).to_string();
        (text, r["result"]["isError"].as_bool().unwrap_or(false))
    }

    /// Every `content` item's text of a tool's answer, in order (the answer first), and whether it
    /// was an error.
    pub fn contents(&mut self, name: &str, args: Json) -> (Vec<String>, bool) {
        let r = self.rpc("tools/call", json!({ "name": name, "arguments": args }));
        let items = r["result"]["content"].as_array().unwrap_or_else(|| panic!("no content: {}", r));
        let texts = items.iter().map(|c| c["text"].as_str().unwrap_or_else(|| panic!("no text: {}", r)).to_string()).collect();
        (texts, r["result"]["isError"].as_bool().unwrap_or(false))
    }

    /// A tool's text, failing the test when it is an error.
    pub fn tool(&mut self, name: &str, args: Json) -> String {
        let (text, error) = self.call(name, args.clone());
        assert!(!error, "{}({}) failed: {}", name, args, text);
        text
    }

    pub fn summary(&mut self, args: Json) -> String {
        self.tool("summary", args)
    }
}

