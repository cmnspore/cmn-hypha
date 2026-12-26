//! What is delivered is exactly what was signed, or nothing is written.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::*;
use serde_json::json;
use substrate::FileMode;
use substrate::archive::ArchiveWriter;

const AUTHOR: &str = "author.onion";

fn replace_archive(author: &User, uri: &str, files: &[(&str, &str)]) {
    let mut archive = ArchiveWriter::new(Vec::new(), 1).unwrap();
    for (path, content) in files {
        archive
            .add_file(
                path,
                FileMode::new(false),
                content.len() as u64,
                &mut content.as_bytes(),
            )
            .unwrap();
    }
    let path = format!("cmn/archive/{}.tar.zst", hash(uri));
    std::fs::write(author.public(AUTHOR).join(path), archive.finish().unwrap()).unwrap();
}

#[test]
fn smuggled_file_is_rejected_even_if_ignore_rules_name_it() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let source = author.source("tool", &[("a", "1"), (".gitignore", "evil\n")]);
    let draft = std::fs::read_to_string(source.join("spore.core.json")).unwrap();
    let uri = author.release(&source, &[]);
    let honest = [
        (".gitignore", "evil\n"),
        ("a", "1"),
        ("spore.core.json", &draft),
    ];
    let mut smuggled = honest.to_vec();
    smuggled.insert(2, ("evil", "x"));
    replace_archive(&author, &uri, &smuggled);

    let visitor = network.user("visitor");
    let outcome = visitor.run_in(&visitor.root, &["taste", &uri]);
    assert_eq!(outcome.exit_code, 1, "{:?}", outcome.events);
    let hypha = visitor.home().join("hypha/cache");
    assert!(files(&hypha.join("review")).is_empty());

    replace_archive(&author, &uri, &honest);
    visitor.ok(&["taste", &uri]);
}

#[test]
fn damaged_archive_falls_back_to_the_tree() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let source = author.source("tool", &[("a", "1")]);
    let uri = author.release(&source, &["--dist", "archive", "--dist", "tree"]);
    replace_archive(&author, &uri, &[("a", "2")]);
    let visitor = network.user("visitor");
    let outcome = visitor.run_in(&visitor.root, &["taste", &uri]);
    assert_eq!(outcome.exit_code, 0, "{:?}", outcome.events);
    assert!(outcome.text().contains("archive delivery"));
}

#[test]
fn tree_fetches_only_what_is_wanted_and_missing() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let video = "v".repeat(100_000);
    let source = author.source("mixed", &[("src/a", "1"), ("video.mp4", &video)]);
    let first = author.release(&source, &["--dist", "tree"]);
    let visitor = network.user("visitor");

    network.seen();
    let review = visitor.ok(&["taste", &first, "--max-file-size-bytes", "1000"]);
    assert_eq!(review["complete"], false);
    assert_eq!(
        review["skipped_files"],
        json!([{ "path": "video.mp4", "size_bytes": 100_000 }])
    );
    let blobs = |network: &Network| {
        let seen = network.seen();
        seen.iter()
            .filter(|s| s.path.starts_with("/cmn/blob/"))
            .count()
    };
    assert_eq!(blobs(&network), 2);
    let by_path = visitor.ok(&["taste", &first, "--path", "src/"]);
    assert_eq!(files(by_path["path"].as_str().unwrap().as_ref()), ["src/a"]);
    assert_eq!(blobs(&network), 0);

    visitor.approve(&first);
    assert_eq!(blobs(&network), 1);
    write(&source, "src/a", "2");
    let second = author.release(&source, &[]);
    visitor.approve(&second);
    // Only the changed file; the description is the same.
    assert_eq!(blobs(&network), 1);
    visitor.ok(&["spawn", &second]);
    assert_eq!(files(&visitor.root.join("mixed")).len(), 6);
}

#[test]
fn damaged_cache_is_never_used() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let uri = author.release(&author.source("tool", &[("a", "good")]), &[]);
    let visitor = network.user("visitor");
    visitor.approve(&uri);
    let blob = visitor
        .home()
        .join("hypha/cache/blob")
        .join(substrate::Hash::of(b"good").as_str());
    std::fs::write(&blob, "evil").unwrap();
    visitor.fails(&["spawn", &uri], "blob_hash_mismatch");
    assert!(!visitor.root.join("tool").exists());
    visitor.ok(&["spawn", &uri]);
    assert_eq!(
        std::fs::read_to_string(visitor.root.join("tool/a")).unwrap(),
        "good"
    );
}

#[test]
fn local_limits_and_control_directories() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let source = author.source("tool", &[("a", "123456"), (".hg/hooks", "x")]);
    let uri = author.release(&source, &[]);
    let visitor = network.user("visitor");
    let names = r#"[".git", ".cmn", ".HG"]"#;
    visitor.ok(&["config", "set", "cache.spore_reject_path_components", names]);
    visitor.fails(&["taste", &uri], "path_component_rejected");
    visitor.ok(&["config", "unset", "cache.spore_reject_path_components"]);
    visitor.ok(&["config", "set", "cache.spore_max_content_bytes", "10"]);
    network.seen();
    visitor.fails(&["taste", &uri], "content_too_large");
    // The signed size is enough to refuse.
    assert!(network.seen().iter().all(|s| !s.path.contains("archive")));
}

#[test]
fn uri_kinds_are_not_mixed_up() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    author.release(&author.source("tool", &[]), &[]);
    let site = author.ok(&["mycelium", "status", AUTHOR]);
    let mycelium = site["mycelium"]["capsule"]["uri"].as_str().unwrap();
    let visitor = network.user("visitor");
    let sensed = visitor.ok(&["sense", mycelium]);
    assert!(sensed["data"]["mycelium"].is_object());
    let domain = visitor.ok(&["sense", &format!("cmn://{AUTHOR}")]);
    assert!(domain["data"]["cmn"].is_object() && domain["data"]["mycelium"].is_object());
    for command in ["spawn", "absorb"] {
        visitor.fails(&[command, mycelium], "uri_kind_mismatch");
    }
    visitor.fails(&["cache", "path", mycelium], "uri_kind_mismatch");
    let as_spore = format!("cmn://{AUTHOR}/{}", hash(mycelium));
    visitor.fails(&["sense", &as_spore], "http_not_found");
}

#[test]
fn restricted_content_needs_the_stored_credential() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let other = network.author("other.onion");
    let uri = author.release(
        &author.source("paid", &[("a", "1")]),
        &["--access", "restricted"],
    );
    let free = other.release(&other.source("free", &[]), &[]);
    network.guard(AUTHOR, "s3cret");
    let visitor = network.user("visitor");
    let error = visitor.fails(&["taste", &uri], "http_authentication_required");
    assert_eq!(error["http_status"], 401);

    std::fs::write(visitor.root.join("token"), "s3cret\n").unwrap();
    let args = ["credential", "set", AUTHOR, "--token-secret-file", "token"];
    let stored = visitor.run_in(&visitor.root, &args);
    assert_eq!(stored.exit_code, 0, "{:?}", stored.events);
    network.seen();
    visitor.ok(&["taste", &uri]);
    visitor.ok(&["taste", &free]);
    let seen = network.seen();
    assert!(seen.iter().any(|s| s.authorization.is_some()));
    assert!(
        seen.iter()
            .all(|s| s.authorization.is_none() || s.host == AUTHOR)
    );
    let shown = visitor.run_in(&visitor.root, &["credential", "list", "--log", "startup"]);
    assert!(!shown.text().contains("s3cret"));
    visitor.ok(&["credential", "remove", AUTHOR]);
    visitor.fails(&["credential", "remove", AUTHOR], "credential_not_found");
}
