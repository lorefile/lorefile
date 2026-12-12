//! How much one open space costs a process (#117): `Server` (a port, threads and connections of its own) and
//! `Host` (none of each space's own), for 1,000 spaces. It reports memory, threads and open files per space;
//! it is slow, so it runs only when asked:
//!
//! ```text
//! cargo test --release --test host_scale -- --ignored --nocapture
//! ```
//!
//! It measures this process with the system's own tools (`/proc` on Linux; `ps`, `/dev/fd` and `lsof` on
//! macOS). With the `bucket` feature it also opens 1,000 spaces kept in a bucket, the stand-in of
//! tests/support/bucket.rs, which runs in this process: its own sockets and threads are counted apart.
#![cfg(feature = "serve")]

use lorefile::{Ask, Host, ServeOptions, Server};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

const LOGIN: &str = "scale-test-login-token-0123456789abcdefghijklmn";
const AGENT: &str = "scale-test-agent-token-0123456789abcdefghijklmn";
const SPACES: usize = 1000;
const SERVERS: usize = 20;

#[derive(Debug, Clone, Copy)]
struct Usage {
    rss_kb: i64,
    threads: i64,
    files: i64,
}

fn usage() -> Usage {
    #[cfg(target_os = "linux")]
    {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let field = |name: &str| status.lines().find_map(|l| l.strip_prefix(name)).and_then(|v| v.split_whitespace().next()).and_then(|v| v.parse().ok()).unwrap_or(0);
        Usage { rss_kb: field("VmRSS:"), threads: field("Threads:"), files: fs::read_dir("/proc/self/fd").unwrap().count() as i64 - 1 }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let pid = std::process::id().to_string();
        let ps = |args: &[&str]| String::from_utf8_lossy(&std::process::Command::new("ps").args(args).output().unwrap().stdout).into_owned();
        let rss_kb = ps(&["-o", "rss=", "-p", &pid]).trim().parse().unwrap_or(0);
        let threads = ps(&["-M", "-p", &pid]).lines().count() as i64 - 1;
        Usage { rss_kb, threads, files: fs::read_dir("/dev/fd").unwrap().count() as i64 - 1 }
    }
}

/// This process's open files by kind, from `lsof` when there is one: bucket locks, and TCP connections to
/// `port` from this side.
fn files_by_kind(port: Option<u16>) -> Option<(usize, usize)> {
    let out = std::process::Command::new("lsof").args(["-n", "-P", "-p", &std::process::id().to_string(), "-F", "n"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let names: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix('n')).collect();
    let locks = names.iter().filter(|n| n.ends_with("/.lorefile/bucket/lock")).count();
    let to_bucket = port.map(|p| names.iter().filter(|n| n.ends_with(&format!("->127.0.0.1:{}", p))).count()).unwrap_or(0);
    Some((locks, to_bucket))
}

fn per_space(from: Usage, to: Usage, n: usize) -> String {
    let n = n as f64;
    format!("{:.2} MB, {:.2} threads, {:.2} open files each ({} spaces: +{} MB, +{} threads, +{} files)", (to.rss_kb - from.rss_kb) as f64 / 1024.0 / n, (to.threads - from.threads) as f64 / n, (to.files - from.files) as f64 / n, n, (to.rss_kb - from.rss_kb) / 1024, to.threads - from.threads, to.files - from.files)
}

fn small_space(at: &Path, i: usize) -> PathBuf {
    let d = at.join(format!("s{}", i)).join("hr");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("ontology.yaml"), format!("name: hr-{}\nformat: 5\n", i)).unwrap();
    fs::write(d.join("types.yaml"), "entities:\n  - entity: Shift\n    description: One person's hours on one day.\n    properties:\n      id: { type: string, key: true }\n      hours: { type: number }\n  - entity: Person\n    description: Somebody on the rota.\n    properties:\n      id: { type: string, key: true }\n").unwrap();
    d
}

const DESCRIBE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"describe","arguments":{"name":"Shift"}}}"#;

fn ask() -> Ask {
    Ask::new("POST", "/mcp").header("Authorization", &format!("Bearer {}", AGENT)).header("Content-Type", "application/json").body(Some(DESCRIBE.len() as u64), std::io::Cursor::new(DESCRIBE.as_bytes().to_vec()))
}

fn described(host: &Host, space: &str, dir: &Path, address: Option<&str>) {
    let reply = host.answer(space, dir, address, ask()).unwrap();
    assert_eq!(reply.status, 200);
    let mut text = String::new();
    reply.into_reader().read_to_string(&mut text).unwrap();
    assert!(text.contains("One person's hours"), "{}", text);
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if e.path().is_dir() { copy_dir(&e.path(), &dst.join(&name)); } else { fs::copy(e.path(), dst.join(&name)).unwrap(); }
    }
}

/// Another copy of a space with rows, so a second host opens its own.
fn rows_copy(at: &Path, from: &Path, i: usize) -> PathBuf {
    let d = at.join(format!("rows-again{}", i)).join("shop");
    copy_dir(from, &d);
    d
}

/// A query over the space's rows: its DuckDB opens.
fn described_rows(host: &Host, space: &str, dir: &Path) {
    let msg = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"query","arguments":{"sql":"select count(*) as n from Supplier"}}}"#;
    let ask = Ask::new("POST", "/mcp").header("Authorization", &format!("Bearer {}", AGENT)).header("Content-Type", "application/json").body(Some(msg.len() as u64), std::io::Cursor::new(msg.as_bytes().to_vec()));
    let reply = host.answer(space, dir, None, ask).unwrap();
    assert_eq!(reply.status, 200);
    let mut text = String::new();
    reply.into_reader().read_to_string(&mut text).unwrap();
    assert!(!text.contains("\"isError\":true"), "{}", text);
}

#[test]
#[ignore = "slow: opens 1,000 spaces and reports what each costs"]
fn what_an_open_space_costs() {
    let options = ServeOptions::new().login_token(LOGIN).agent_token(AGENT).allow_edit(true);
    let at = std::env::temp_dir().join(format!("lorefile-host-scale-{}", std::process::id()));
    let _ = fs::remove_dir_all(&at);
    let dirs: Vec<PathBuf> = (0..SPACES).map(|i| small_space(&at, i)).collect();
    // the first request in the process pays for what every later one shares
    let warm = Host::new(&options);
    described(&warm, "warm", &dirs[0], None);
    warm.close("warm").unwrap();
    drop(warm);

    // one host, 1,000 spaces in folders
    let before = usage();
    let host = Host::new(&options).most_open(SPACES);
    let began = Instant::now();
    for (i, d) in dirs.iter().enumerate() {
        described(&host, &format!("space-{}", i), d, None);
    }
    let opened_in = began.elapsed();
    let with_host = usage();
    assert_eq!(host.open_spaces(), SPACES);
    println!("Host, folders: {} — opened and answered in {:.1}s", per_space(before, with_host, SPACES), opened_in.as_secs_f64());
    // each again, now open
    let began = Instant::now();
    for (i, d) in dirs.iter().enumerate() {
        described(&host, &format!("space-{}", i), d, None);
    }
    println!("Host, folders: a request to an open space: {:.2} ms", began.elapsed().as_secs_f64() * 1000.0 / SPACES as f64);
    assert!(with_host.threads < before.threads + 50, "threads: {:?} -> {:?}", before, with_host);
    assert!(with_host.files < before.files + 100, "open files: {:?} -> {:?}", before, with_host);
    let close_all = |host: &Host| {
        for i in 0..SPACES {
            host.close(&format!("space-{}", i)).unwrap();
        }
    };
    close_all(&host);
    let closed = usage();
    println!("Host, folders, all closed: {:+} MB, {:+} threads, {:+} files against before the host (memory let go of stays with the allocator)", (closed.rss_kb - before.rss_kb) / 1024, closed.threads - before.threads, closed.files - before.files);
    // open and close them all again: what closing let go of is used again, so memory doesn't grow
    for (i, d) in dirs.iter().enumerate() {
        described(&host, &format!("space-{}", i), d, None);
    }
    close_all(&host);
    let again = usage();
    println!("Host, folders, opened and closed a second time: {:+} MB against the first close", (again.rss_kb - closed.rss_kb) / 1024);
    drop(host);

    // DuckDB: a space whose rows a query reads opens its own DuckDB, which keeps threads of its own
    const WITH_ROWS: usize = 5;
    let rows: Vec<PathBuf> = (0..WITH_ROWS)
        .map(|i| {
            let d = at.join(format!("rows{}", i)).join("shop");
            copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/supply-chain-parquet"), &d);
            d
        })
        .collect();
    let host = Host::new(&options);
    for (i, d) in rows.iter().enumerate() {
        described_rows(&host, &format!("rows-{}", i), d);
    }
    // the first DuckDB in a process pays for what every later one shares
    let before_rows = usage();
    let host2 = Host::new(&options);
    for (i, d) in rows.iter().enumerate() {
        described_rows(&host2, &format!("rows-{}", i), &rows_copy(&at, d, i));
    }
    let with_rows = usage();
    println!("Host, DuckDB: {} (a space opens it at its first query and keeps it while it is open)", per_space(before_rows, with_rows, WITH_ROWS));
    for i in 0..WITH_ROWS {
        host2.close(&format!("rows-{}", i)).unwrap();
    }
    let rows_closed = usage();
    println!("Host, DuckDB, closed: {:+} threads against before", rows_closed.threads - before_rows.threads);
    drop((host, host2));

    // a server for each of 20 spaces, each answering one request
    let before = usage();
    let servers: Vec<Server> = dirs[..SERVERS].iter().map(|d| Server::start(d, &options).unwrap()).collect();
    for s in &servers {
        let mut c = std::net::TcpStream::connect(s.addr()).unwrap();
        write!(c, "POST /mcp HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", s.addr(), AGENT, DESCRIBE.len(), DESCRIBE).unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 200"), "{}", out);
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    let with_servers = usage();
    println!("Server: {}", per_space(before, with_servers, SERVERS));
    for s in servers {
        s.stop().unwrap();
    }
    std::thread::sleep(std::time::Duration::from_secs(1));

    bucket_spaces(&options, &at, &dirs);
    let _ = fs::remove_dir_all(&at);
}

#[cfg(feature = "bucket")]
#[path = "support/bucket.rs"]
mod stand_in;

/// The same 1,000 spaces kept in a bucket: one lock file each, and the bucket's connections.
#[cfg(feature = "bucket")]
fn bucket_spaces(options: &ServeOptions, at: &Path, dirs: &[PathBuf]) {
    let b = stand_in::StandIn::start();
    std::env::set_var("STORAGE_EMULATOR_HOST", &b.url);
    let port: u16 = b.url.rsplit(':').next().unwrap().parse().unwrap();
    // fresh folders: each fills its own bucket folder
    let dirs: Vec<PathBuf> = dirs.iter().enumerate().map(|(i, _)| small_space(&at.join("bucket"), i)).collect();
    let before = usage();
    let host = Host::new(options).most_open(SPACES);
    let began = Instant::now();
    for (i, d) in dirs.iter().enumerate() {
        described(&host, &format!("space-{}", i), d, Some(&format!("gs://restaurant/s{}", i)));
    }
    let opened_in = began.elapsed();
    let with_host = usage();
    let kinds = files_by_kind(Some(port));
    println!("Host, bucket: {} — opened and answered in {:.1}s", per_space(before, with_host, SPACES), opened_in.as_secs_f64());
    match kinds {
        Some((locks, to_bucket)) => println!("Host, bucket: {} bucket lock files, {} connections to the bucket kept open (the stand-in's other ends, and its thread for each, are in this process too)", locks, to_bucket),
        None => println!("Host, bucket: no lsof here to tell the open files apart"),
    }
    for i in 0..SPACES {
        host.close(&format!("space-{}", i)).unwrap();
    }
    let closed = usage();
    println!("Host, bucket, all closed: {:+} MB, {:+} threads, {:+} files against before the host; {:?} lock files and connections", (closed.rss_kb - before.rss_kb) / 1024, closed.threads - before.threads, closed.files - before.files, files_by_kind(Some(port)));
}

#[cfg(not(feature = "bucket"))]
fn bucket_spaces(_: &ServeOptions, _: &Path, _: &[PathBuf]) {
    println!("Host, bucket: not measured, this build has no `bucket` feature");
}
