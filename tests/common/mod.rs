//! A small network for tests: `.onion` domains whose site directories are served through
//! a local HTTP proxy, and users with their own `CMN_HOME` who run the real binary.

#![allow(dead_code, clippy::unwrap_used, clippy::panic)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tiny_http::{Header, Response, Server};

/// A request the proxy saw.
#[derive(Debug, Clone)]
pub struct Seen {
    pub host: String,
    pub path: String,
    pub authorization: Option<String>,
}

#[derive(Default)]
struct Hosts {
    public: HashMap<String, PathBuf>,
    down: HashSet<String>,
    /// Token that a host asks for, except for `cmn.json` and documents.
    guarded: HashMap<String, String>,
    /// Fixed answers by path prefix, for a host that is a Synapse.
    answers: Vec<(String, u16, Value)>,
    seen: Vec<Seen>,
}

pub struct Network {
    hosts: Arc<Mutex<Hosts>>,
    port: u16,
    root: tempfile::TempDir,
}

impl Network {
    pub fn new() -> Self {
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let hosts = Arc::new(Mutex::new(Hosts::default()));
        let shared = Arc::clone(&hosts);
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let (status, body) = answer(&shared, &request);
                let json = Header::from_bytes("Content-Type", "application/json").unwrap();
                let _ = request.respond(
                    Response::from_data(body)
                        .with_status_code(status)
                        .with_header(json),
                );
            }
        });
        Self {
            hosts,
            port,
            root: tempfile::tempdir().unwrap(),
        }
    }

    /// A new person with a home directory that uses this network.
    pub fn user(&self, name: &str) -> User {
        let user = User {
            root: self.root.path().join(name),
        };
        std::fs::create_dir_all(&user.root).unwrap();
        let proxy = format!("http://127.0.0.1:{}", self.port);
        user.ok(&["config", "set", "network.onion_proxy_url", &proxy]);
        user
    }

    /// A user who has a site, served as `domain`.
    pub fn author(&self, domain: &str) -> User {
        let user = self.user(domain);
        user.ok(&["mycelium", "root", domain, "--name", domain]);
        user.ok(&["config", "set", "defaults.domain", domain]);
        self.serve(domain, &user.public(domain));
        user
    }

    pub fn serve(&self, domain: &str, public: &Path) {
        let mut hosts = self.hosts.lock().unwrap();
        hosts.public.insert(domain.to_owned(), public.to_owned());
    }

    pub fn set_down(&self, domain: &str, down: bool) {
        let mut hosts = self.hosts.lock().unwrap();
        if down {
            hosts.down.insert(domain.to_owned());
        } else {
            hosts.down.remove(domain);
        }
    }

    pub fn guard(&self, domain: &str, token: &str) {
        let mut hosts = self.hosts.lock().unwrap();
        hosts.guarded.insert(domain.to_owned(), token.to_owned());
    }

    /// URL of a Synapse that gives fixed answers, see [`Self::answer`].
    pub fn synapse_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Answer Synapse requests whose path starts with `prefix`.
    pub fn answer(&self, prefix: &str, status: u16, body: Value) {
        let mut hosts = self.hosts.lock().unwrap();
        hosts.answers.insert(0, (prefix.to_owned(), status, body));
    }

    /// The requests since the last call.
    pub fn seen(&self) -> Vec<Seen> {
        std::mem::take(&mut self.hosts.lock().unwrap().seen)
    }
}

fn answer(hosts: &Mutex<Hosts>, request: &tiny_http::Request) -> (u16, Vec<u8>) {
    let mut hosts = hosts.lock().unwrap();
    let (host, path) = match request.url().strip_prefix("http://") {
        Some(rest) => {
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            (host.to_owned(), format!("/{path}"))
        }
        None => ("synapse".to_owned(), request.url().to_owned()),
    };
    let authorization = request
        .headers()
        .iter()
        .find(|header| header.field.equiv("Authorization"))
        .map(|header| header.value.to_string());
    hosts.seen.push(Seen {
        host: host.clone(),
        path: path.clone(),
        authorization: authorization.clone(),
    });
    if host == "synapse" {
        let found = hosts.answers.iter().find(|(p, _, _)| path.starts_with(p));
        return match found {
            Some((_, status, body)) => (*status, serde_json::to_vec(body).unwrap()),
            None => (404, b"{}".to_vec()),
        };
    }
    if hosts.down.contains(&host) {
        return (503, Vec::new());
    }
    if let Some(token) = hosts.guarded.get(&host)
        && ["archive", "tree", "blob"]
            .iter()
            .any(|kind| path.starts_with(&format!("/cmn/{kind}/")))
        && authorization != Some(format!("Bearer {token}"))
    {
        return (401, Vec::new());
    }
    match hosts.public.get(&host) {
        Some(public) => match std::fs::read(public.join(&path[1..])) {
            Ok(body) => (200, body),
            Err(_) => (404, Vec::new()),
        },
        None => (502, Vec::new()),
    }
}

pub struct User {
    pub root: PathBuf,
}

pub struct Outcome {
    pub exit_code: i32,
    /// All events of the command, in order.
    pub events: Vec<Value>,
}

impl Outcome {
    pub fn last(&self, kind: &str) -> &Value {
        let event = self.events.last().unwrap();
        assert_eq!(event["kind"], kind, "{:#?}", self.events);
        &event[kind]
    }

    pub fn text(&self) -> String {
        serde_json::to_string(&self.events).unwrap()
    }
}

impl User {
    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    pub fn site(&self, domain: &str) -> PathBuf {
        self.home().join("mycelium").join(domain)
    }

    pub fn public(&self, domain: &str) -> PathBuf {
        self.site(domain).join("public")
    }

    pub fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hypha"));
        command
            .args(args)
            .args(["--output", "json", "--output-to", "stdout"])
            .current_dir(dir)
            .env("CMN_HOME", self.home())
            .env_remove("SYNAPSE_TOKEN_SECRET")
            .env_remove("CMN_SANDBOX");
        command
    }

    pub fn run_in(&self, dir: &Path, args: &[&str]) -> Outcome {
        outcome(self.command(dir, args))
    }

    /// Run a command that has to succeed, and return its result.
    pub fn ok_in(&self, dir: &Path, args: &[&str]) -> Value {
        let outcome = self.run_in(dir, args);
        let result = outcome.last("result").clone();
        assert_eq!(outcome.exit_code, 0);
        result
    }

    pub fn ok(&self, args: &[&str]) -> Value {
        self.ok_in(&self.root, args)
    }

    /// Run a command that has to fail with `code`, and return the error.
    pub fn fails_in(&self, dir: &Path, args: &[&str], code: &str) -> Value {
        let outcome = self.run_in(dir, args);
        let error = outcome.last("error").clone();
        assert_eq!(error["code"], code, "{error:#}");
        assert_eq!(outcome.exit_code, 1);
        assert!(error["retryable"].is_boolean(), "{error:#}");
        error
    }

    pub fn fails(&self, args: &[&str], code: &str) -> Value {
        self.fails_in(&self.root, args, code)
    }

    /// Make a source directory with a described spore and some files.
    pub fn source(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = self.root.join("src").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        self.ok_in(
            &dir,
            &["hatch", "--id", name, "--name", name, "--synopsis", "test"],
        );
        for (path, content) in files {
            write(&dir, path, content);
        }
        dir
    }

    pub fn release(&self, source: &Path, args: &[&str]) -> String {
        let result = self.ok_in(source, &[&["release"], args].concat());
        result["cmn_url"].as_str().unwrap().to_owned()
    }

    /// Review a spore and approve it.
    pub fn approve(&self, uri: &str) {
        self.ok(&["taste", uri]);
        self.ok(&["taste", uri, "--verdict", "safe"]);
    }
}

pub fn outcome(mut command: Command) -> Outcome {
    let output = command.output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Outcome {
        exit_code: output.status.code().unwrap(),
        events: stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
    }
}

pub fn write(dir: &Path, path: &str, content: &str) {
    let path = dir.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

pub fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

pub fn hash(uri: &str) -> &str {
    uri.rsplit('/').next().unwrap()
}

/// All files below a directory, by relative path.
pub fn files(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, found);
            } else {
                found.push(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned(),
                );
            }
        }
    }
    let mut found = Vec::new();
    walk(root, root, &mut found);
    found.sort();
    found
}

/// A successful Synapse answer.
pub fn synapse_result(result: Value) -> Value {
    json!({ "kind": "result", "result": result, "trace": {} })
}
