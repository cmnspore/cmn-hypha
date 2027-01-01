//! Sites: description, lists, and serving.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::io::{BufRead, BufReader, Read, Write};

use common::*;
use serde_json::{Value, json};

const AUTHOR: &str = "author.onion";

#[test]
fn root_signs_complete_endpoints_and_keeps_them() {
    let network = Network::new();
    let user = network.user("user");
    let made = user.ok(&["mycelium", "root", "example.com"]);
    assert_eq!(made["serial"], 1);
    assert!(made["warning"].as_str().unwrap().contains("private.pem"));
    let cmn = || read_json(&user.public("example.com").join(".well-known/cmn.json"));
    let kinds: Vec<Value> = cmn()["core"]["endpoints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|endpoint| endpoint["type"].clone())
        .collect();
    assert_eq!(kinds, ["mycelium", "spore", "archive", "tree", "taste"]);
    assert!(cmn().to_string().contains("https://example.com/cmn/"));

    let args = ["mycelium", "root", "example.com"];
    let base = ["--endpoints-base-url", "https://cdn.example"];
    user.ok(&[&args[..], &base].concat());
    let renamed = user.ok(&[&args[..], &["--name", "New"]].concat());
    assert_eq!(renamed["serial"], 3);
    assert!(cmn().to_string().contains("https://cdn.example/cmn/"));
    let same = user.ok(&[&args[..], &["--name", "New"]].concat());
    assert_eq!(same["changed"], false);
    assert_eq!(same["serial"], 3);
    // The present mycelium and the one before it.
    let mycelia = files(&user.public("example.com").join("cmn/mycelium"));
    assert_eq!(mycelia.len(), 2);

    let insecure = ["--endpoints-base-url", "http://example.com"];
    user.fails(&[&args[..], &insecure].concat(), "insecure_url");
}

#[test]
fn lost_or_foreign_key_is_reported() {
    let network = Network::new();
    let user = network.user("user");
    user.ok(&["mycelium", "root", "a.example"]);
    user.ok(&["mycelium", "root", "b.example"]);
    let key = |domain: &str| user.site(domain).join("keys/private.pem");
    std::fs::copy(key("b.example"), key("a.example")).unwrap();
    user.fails(&["mycelium", "root", "a.example"], "identity_mismatch");
    std::fs::remove_file(key("a.example")).unwrap();
    user.fails(&["mycelium", "root", "a.example"], "identity_not_found");
    assert!(!key("a.example").exists());
    user.ok(&["mycelium", "root", "c.example"]);
    user.fails(&["mycelium", "nutrient", "clear"], "site_ambiguous");
}

#[test]
fn nutrients_keep_their_types() {
    let network = Network::new();
    let user = network.author(AUTHOR);
    let add = ["mycelium", "nutrient", "add", "--type", "evm"];
    let fields = [
        "--with",
        "chain_id",
        "--json",
        "8453",
        "--with",
        "recipient",
        "--text",
        "0x=1",
    ];
    let result = user.ok(&[&add[..], &fields].concat());
    assert_eq!(
        result["nutrients"],
        json!([{ "type": "evm", "chain_id": 8453, "recipient": "0x=1" }])
    );
    let removed = user.ok(&["mycelium", "nutrient", "remove", "--type", "evm"]);
    assert_eq!(removed["nutrients"], json!([]));
}

#[test]
fn yank_unyank_purge() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let shared = author.release(
        &author.source("kept", &[("a", "same")]),
        &["--dist", "tree"],
    );
    let uri = author.release(
        &author.source("tool", &[("a", "same"), ("b", "only here")]),
        &["--dist", "tree", "--dist", "archive"],
    );
    let yank = ["mycelium", "spore", "yank"];
    author.ok(&[&yank[..], &["--id", "tool"]].concat());
    author.fails(&[&yank[..], &["--id", "tool"]].concat(), "spore_not_found");
    let visitor = network.user("visitor");
    visitor.ok(&["sense", &uri]);
    visitor.fails(
        &["sense", &format!("cmn://{AUTHOR}"), "--id", "tool"],
        "spore_not_found",
    );
    author.ok(&["mycelium", "spore", "unyank", "--id", "tool"]);
    author.ok(&["mycelium", "status", AUTHOR, "--id", "tool"]);

    author.ok(&[&yank[..], &["--hash", hash(&uri), "--purge"]].concat());
    let left = files(&author.public(AUTHOR));
    assert!(left.iter().all(|file| !file.contains(hash(&uri))));
    assert_eq!(
        left.iter().filter(|f| f.starts_with("cmn/blob/")).count(),
        2
    );
    visitor.ok(&["taste", &shared]);
}

#[test]
fn hub_identity_hosts_only_tastes() {
    let network = Network::new();
    let user = network.user("user");
    let made = user.ok(&["mycelium", "root", "--hub", "hub.example"]);
    let domain = made["domain"].as_str().unwrap();
    assert!(domain.starts_with("k-") && domain.ends_with(".hub.example"));
    let cmn = read_json(&user.public(domain).join(".well-known/cmn.json"));
    let endpoints = cmn["core"]["endpoints"].as_array().unwrap();
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0]["type"], "taste");
    let config = user.ok(&["config", "list"]);
    assert_eq!(config["config"]["defaults"]["taste"]["domain"], domain);
    let sites = user.ok(&["mycelium", "status"]);
    assert_eq!(sites["sites"].as_array().unwrap().len(), 1);
}

#[test]
fn rotate_upgrades_ed25519_site_to_mldsa87() {
    use ed25519_dalek::SigningKey;
    use ed25519_dalek::pkcs8::{EncodePrivateKey, spki::der::pem::LineEnding};
    use substrate::{DEFAULT_MAX_SERIAL_JUMP, Domain, DomainStatePin, VerifiedDomain};

    let network = Network::new();
    let author = network.user("legacy");
    let site_root = author.site(AUTHOR);
    let keys_dir = site_root.join("keys");
    std::fs::create_dir_all(&keys_dir).unwrap();
    let secret = SigningKey::from_bytes(&[9u8; 32]);
    let pem = secret.to_pkcs8_pem(LineEnding::LF).unwrap();
    let key_path = keys_dir.join("private.pem");
    std::fs::write(&key_path, pem.as_bytes()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let created = author.ok(&["mycelium", "root", AUTHOR]);
    assert!(created["key"].as_str().unwrap().starts_with("ed25519."));
    let domain = Domain::parse(AUTHOR).unwrap();
    let before_raw = read_json(&author.public(AUTHOR).join(".well-known/cmn.json"));
    let before = VerifiedDomain::verify(before_raw, &domain).unwrap();
    let pin = DomainStatePin::of(&before).unwrap();

    let rotated = author.ok(&["mycelium", "rotate", AUTHOR]);
    assert!(
        rotated["previous_key"]
            .as_str()
            .unwrap()
            .starts_with("ed25519.")
    );
    assert!(rotated["key"].as_str().unwrap().starts_with("mldsa87."));
    assert_eq!(rotated["serial"], 2);

    let after_raw = read_json(&author.public(AUTHOR).join(".well-known/cmn.json"));
    let after = VerifiedDomain::verify(after_raw, &domain).unwrap();
    DomainStatePin::advance(Some(&pin), &after, DEFAULT_MAX_SERIAL_JUMP).unwrap();
    assert!(after.key().as_str().starts_with("mldsa87."));
    assert_eq!(after.core().history.len(), 1);
}

#[test]
fn serve_answers_with_the_public_files() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let mut server = author
        .command(&author.root, &["mycelium", "serve", "--port", "0"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let event: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(event["kind"], "data");
    let address = event["data"]["base_url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap();
    let get = |path: &str| {
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        write!(stream, "GET {path} HTTP/1.0\r\n\r\n").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    };
    assert!(get("/.well-known/cmn.json").contains("core_signature"));
    assert!(get("/../keys/private.pem").contains(" 404 "));
    server.kill().unwrap();
    server.wait().unwrap();
}
