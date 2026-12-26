//! From a new site to a working copy, and on to the next release.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::*;
use serde_json::json;

const AUTHOR: &str = "author.onion";

#[test]
fn release_review_spawn_grow() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let source = author.source(
        "tool",
        &[
            ("src/main.sh", "echo 1"),
            ("notes.log", "private"),
            (".gitignore", "*.log\n"),
        ],
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(source.join("src/main.sh"), mode).unwrap();
    }
    let first = author.release(&source, &[]);
    // Releasing writes nothing into the source.
    assert_eq!(
        files(&source),
        [
            ".cmn/.gitignore",
            ".gitignore",
            "notes.log",
            "spore.core.json",
            "src/main.sh"
        ]
    );

    let visitor = network.user("visitor");
    let sensed = visitor.ok(&["sense", &first]);
    assert_eq!(sensed["trust"], "first_class");
    assert_eq!(sensed["author_domain"], AUTHOR);
    assert_eq!(sensed["data"]["spore"]["capsule"]["core"]["name"], "tool");
    let listed = visitor.ok(&["sense", &format!("cmn://{AUTHOR}"), "--id", "tool"]);
    assert_eq!(listed["cmn_url"], first.as_str());

    let error = visitor.fails(&["spawn", &first], "not_tasted");
    assert_eq!(
        error["spores"],
        json!([{ "cmn_url": first, "verdict": null }])
    );
    visitor.fails(&["taste", &first, "--verdict", "safe"], "not_cached");
    let review = visitor.ok(&["taste", &first]);
    assert_eq!(review["complete"], true);
    assert_eq!(review["taste"], json!(null));
    visitor.ok(&["taste", &first, "--verdict", "safe", "--notes", "read it"]);

    visitor.ok(&["spawn", &first, "--git"]);
    let copy = visitor.root.join("tool");
    assert_eq!(
        std::fs::read_to_string(copy.join("src/main.sh")).unwrap(),
        "echo 1"
    );
    assert!(!copy.join("notes.log").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &str| {
            std::fs::metadata(copy.join(path))
                .unwrap()
                .permissions()
                .mode()
        };
        assert_eq!(mode("src/main.sh") & 0o111, 0o111);
        assert_eq!(mode(".gitignore") & 0o111, 0);
    }
    visitor.fails(&["spawn", &first], "directory_exists");

    // A second release names the first as its origin.
    write(&source, "src/main.sh", "echo 2");
    write(&source, "docs/new.md", "new");
    let second = author.release(&source, &[]);
    assert_ne!(first, second);
    let core = author.ok(&["mycelium", "status", AUTHOR, "--id", "tool"]);
    assert_eq!(
        core["spore"]["capsule"]["core"]["bonds"],
        json!([{ "relation": "spawned_from", "uri": first }])
    );

    visitor.fails_in(&copy, &["grow", &second], "not_tasted");
    visitor.ok(&["taste", &second]);
    visitor.ok(&["taste", &second, "--verdict", "fresh"]);
    write(&copy, "src/main.sh", "echo mine");
    write(&copy, "mine.txt", "mine");
    let error = visitor.fails_in(&copy, &["grow", &second], "local_modified");
    assert_eq!(error["paths"], json!(["mine.txt", "src/main.sh"]));
    assert!(error["hint"].as_str().unwrap().contains("hypha absorb"));

    write(&copy, "src/main.sh", "echo 1");
    std::fs::remove_file(copy.join("mine.txt")).unwrap();
    // The executable bit is part of the content; writing kept it.
    let grown = visitor.ok_in(&copy, &["grow", &second]);
    assert_eq!(grown["previous_cmn_url"], first.as_str());
    assert_eq!(
        grown["changed_paths"],
        json!(["docs/new.md", "src/main.sh"])
    );
    assert_eq!(
        std::fs::read_to_string(copy.join("src/main.sh")).unwrap(),
        "echo 2"
    );
    assert_eq!(
        visitor.ok_in(&copy, &["grow", &second])["status"],
        "unchanged"
    );
}

#[test]
fn releasing_the_same_content_again_changes_nothing() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let source = author.source("tool", &[("a", "1")]);
    let planned = author.ok_in(&source, &["release", "--dry-run"]);
    assert!(
        files(&author.public(AUTHOR))
            .iter()
            .all(|f| !f.contains("spore/"))
    );
    let first = author.ok_in(&source, &["release"]);
    assert_eq!(planned["cmn_url"], first["cmn_url"]);
    let site = files(&author.public(AUTHOR));
    let cmn = read_json(&author.public(AUTHOR).join(".well-known/cmn.json"));

    // A new modification time alone is not a change either.
    write(&source, "a", "1");
    let again = author.ok_in(&source, &["release"]);
    assert_eq!(again["status"], "unchanged");
    assert_eq!(again["cmn_url"], first["cmn_url"]);
    assert_eq!(files(&author.public(AUTHOR)), site);
    assert_eq!(
        read_json(&author.public(AUTHOR).join(".well-known/cmn.json")),
        cmn
    );

    // Other hosting is a new capsule around the same object.
    let restricted = author.ok_in(&source, &["release", "--access", "restricted"]);
    assert_eq!(restricted["status"], "updated");
    assert_eq!(restricted["cmn_url"], first["cmn_url"]);
    // It stays that way for the next release.
    let git = [
        "release",
        "--git-url",
        "https://git.example/tool",
        "--git-ref",
        "v1",
    ];
    author.ok_in(&source, &git);
    assert_eq!(author.ok_in(&source, &["release"])["status"], "unchanged");
    write(&source, "a", "2");
    author.release(&source, &[]);
    let spore = author.ok(&["mycelium", "status", AUTHOR, "--id", "tool"]);
    // But the tag of the previous release does not have the new content.
    assert_eq!(
        spore["spore"]["capsule"]["dist"],
        json!([{ "type": "archive" }, { "type": "git", "url": "https://git.example/tool" }])
    );
    assert_eq!(spore["spore"]["capsule"]["access"], "restricted");
    // Only the newest is listed.
    let site = author.ok(&["mycelium", "status", AUTHOR]);
    let listed = &site["mycelium"]["capsule"]["core"]["spores"];
    assert_eq!(listed.as_array().unwrap().len(), 1);
}

#[test]
fn spore_without_id_and_chosen_parent() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let parent = author.release(&author.source("parent", &[("a", "1")]), &[]);
    let dir = author.root.join("nameless");
    std::fs::create_dir(&dir).unwrap();
    author.ok_in(&dir, &["hatch", "--name", "Nameless", "--synopsis", "x"]);
    let uri = author.release(&dir, &["--parent", &parent]);
    assert_eq!(author.release(&dir, &["--parent", &parent]), uri);
    let site = author.ok(&["mycelium", "status", AUTHOR]);
    let listed = &site["mycelium"]["capsule"]["core"]["spores"][1];
    assert_eq!(listed["hash"], hash(&uri));
    assert!(listed.get("id").is_none());
}

#[test]
fn published_files_can_be_served() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let source = author.source("tool", &[("a", "1"), ("b", "1"), ("c", "2")]);
    let uri = author.release(
        &source,
        &["--dist", "tree", "--dist", "archive", "--expanded"],
    );
    let public = author.public(AUTHOR);
    #[cfg(unix)]
    for file in files(&public) {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(public.join(&file))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o644, "{file}");
    }
    let expanded = public.join("cmn/tree").join(hash(&uri));
    assert_eq!(std::fs::read_to_string(expanded.join("c")).unwrap(), "2");
    let cmn = read_json(&public.join(".well-known/cmn.json"));
    assert!(cmn.to_string().contains("/cmn/tree/{hash}/{path}"));
    // Equal files are stored once: a and b, c, and spore.core.json.
    assert_eq!(files(&public.join("cmn/blob")).len(), 3);
}

#[test]
fn draft_of_another_domain_is_not_published() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let source = author.source("tool", &[]);
    author.ok_in(&source, &["hatch", "--domain", "other.onion"]);
    author.fails_in(&source, &["release"], "domain_mismatch");
    std::fs::remove_file(source.join("spore.core.json")).unwrap();
    author.fails_in(&source, &["release"], "draft_not_found");
}
