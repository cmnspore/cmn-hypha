//! What a user learned stays learned.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::*;
use serde_json::json;

const AUTHOR: &str = "author.onion";
const MIRROR: &str = "mirror.onion";

#[test]
fn older_state_is_refused_also_after_the_cache_is_gone() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let cmn = author.public(AUTHOR).join(".well-known/cmn.json");
    let old = std::fs::read(&cmn).unwrap();
    let uri = author.release(&author.source("tool", &[("a", "1")]), &[]);
    let visitor = network.user("visitor");
    visitor.approve(&uri);

    std::fs::write(&cmn, old).unwrap();
    visitor.ok(&["cache", "clean", "--all"]);
    visitor.fails(
        &["sense", &format!("cmn://{AUTHOR}")],
        "domain_state_rollback",
    );

    // The verdict stayed as well.
    let state = visitor.home().join("hypha/state");
    assert_eq!(files(&state.join("verdict")).len(), 1);

    // Damage is no way around the pin.
    let pin = state.join("domain").join(format!("{AUTHOR}.json"));
    std::fs::write(&pin, "").unwrap();
    visitor.fails(&["sense", &format!("cmn://{AUTHOR}")], "state_damaged");
}

#[test]
fn new_key_needs_the_users_word() {
    let network = Network::new();
    let first = network.author(AUTHOR);
    let visitor = network.user("visitor");
    visitor.ok(&["sense", &format!("cmn://{AUTHOR}")]);
    visitor.ok(&["cache", "clean", "--all"]);

    let thief = network.user("thief");
    thief.ok(&["mycelium", "root", AUTHOR]);
    thief.ok(&["mycelium", "root", AUTHOR, "--name", "raises the serial"]);
    network.serve(AUTHOR, &thief.public(AUTHOR));
    visitor.fails(
        &["sense", &format!("cmn://{AUTHOR}")],
        "domain_key_rotation_unproven",
    );
    let known = visitor.ok(&["trust", "list"]);
    assert_eq!(known["domains"][0]["domain"], AUTHOR);
    assert_eq!(visitor.ok(&["trust", "forget", AUTHOR])["forgotten"], true);
    visitor.ok(&["sense", &format!("cmn://{AUTHOR}")]);
    drop(first);
}

#[test]
fn replica_keeps_hash_verdict_and_the_hosts_own_spores() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let mirror = network.author(MIRROR);
    let own = mirror.release(&mirror.source("tool", &[("own", "1")]), &[]);
    let source = author.source("tool", &[("a", "1")]);
    let uri = author.release(&source, &["--dist", "tree", "--dist", "archive"]);

    let visitor = network.user("visitor");
    visitor.approve(&uri);

    let result = mirror.ok(&["replicate", &uri]);
    let replica = result["replicated"][0]["cmn_url"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(hash(&replica), hash(&uri));
    let again = mirror.ok(&["replicate", &uri]);
    assert_eq!(again["replicated"][0]["status"], "present");
    let status = mirror.ok(&["mycelium", "status", MIRROR, "--id", "tool"]);
    assert_eq!(status["cmn_url"], own.as_str());
    let site = mirror.ok(&["mycelium", "status", MIRROR]);
    let listed = site["mycelium"]["capsule"]["core"]["spores"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(listed, 2);
    let from_mirror = visitor.ok(&["sense", &format!("cmn://{MIRROR}"), "--id", "tool"]);
    assert_eq!(from_mirror["cmn_url"], own.as_str());

    // Same content, so no second review; and the author's site is not needed for files.
    network.set_down(AUTHOR, true);
    visitor.ok(&["cache", "clean", "--all"]);
    visitor.ok(&["spawn", &replica, "copy"]);
    let sensed = visitor.ok(&["sense", &replica]);
    assert_eq!(sensed["author_domain"], AUTHOR);

    network.set_down(AUTHOR, false);
    // The host's word counts as it is now, not as it was when the spore was cached.
    author.ok_in(&source, &["release", "--replicable", "no"]);
    mirror.ok(&["config", "set", "cache.cmn_ttl_s", "0"]);
    mirror.fails(&["replicate", &uri], "replication_forbidden");
    let other = network.author("third.onion");
    other.fails(&["replicate", &uri], "replication_forbidden");
}

#[test]
fn unreachable_domain_needs_a_witness_and_a_first_contact() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let mirror = network.author(MIRROR);
    let uri = author.release(&author.source("tool", &[("a", "1")]), &[]);
    mirror.ok(&["replicate", &uri]);
    let replica = format!("cmn://{MIRROR}/{}", hash(&uri));
    let cmn = read_json(&author.public(AUTHOR).join(".well-known/cmn.json"));
    let stored = json!({ "document": cmn, "hosts": [] });
    network.answer("/synapse/cmn/", 200, synapse_result(stored));

    let visitor = network.user("visitor");
    let configure = |mode: &str| {
        let key = "cache.key_trust_synapse_witness_mode";
        visitor.ok(&["config", "set", key, mode]);
    };
    visitor.ok(&[
        "config",
        "set",
        "defaults.synapse_domain",
        &network.synapse_url(),
    ]);
    network.set_down(AUTHOR, true);
    // A stranger's key is not taken from a witness.
    visitor.fails(&["sense", &replica], "http_status");
    visitor.ok(&["config", "set", "cache.require_domain_first_key", "false"]);
    configure("require_domain");
    visitor.fails(&["sense", &replica], "http_status");
    configure("allow");
    let sensed = visitor.ok(&["sense", &replica]);
    assert_eq!(sensed["trust"], "second_class");
    // Nothing of it is remembered.
    let known = visitor.ok(&["trust", "list"]);
    assert_eq!(known["domains"].as_array().unwrap().len(), 1);

    network.set_down(AUTHOR, false);
    assert_eq!(visitor.ok(&["sense", &replica])["trust"], "first_class");
}

#[test]
fn bond_reports_everything_that_needs_a_review() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let a = author.release(&author.source("a", &[("a", "1")]), &[]);
    let b = author.release(&author.source("b", &[("b", "1")]), &[]);
    let visitor = network.user("visitor");
    let project = visitor.source("project", &[]);
    for uri in [&a, &b] {
        let args = [
            "hatch",
            "bond",
            "set",
            "--uri",
            uri,
            "--relation",
            "depends_on",
        ];
        visitor.ok_in(&project, &args);
    }
    let error = visitor.fails_in(&project, &["bond"], "not_tasted");
    assert_eq!(error["spores"].as_array().unwrap().len(), 2);
    visitor.approve(&a);
    visitor.ok(&["taste", &b, "--verdict", "toxic", "--notes", "steals"]);
    let error = visitor.fails_in(&project, &["bond"], "toxic");
    assert_eq!(error["spores"][0]["notes"], json!(["steals"]));
    assert!(!project.join(".cmn/bonds").exists());

    let sandboxed = |dir| {
        let mut command = visitor.command(dir, &["bond"]);
        command.env("CMN_SANDBOX", "1");
        outcome(command)
    };
    assert_eq!(sandboxed(&project).last("error")["code"], "toxic");

    visitor.approve(&b);
    visitor.ok_in(&project, &["bond"]);
    assert!(project.join(".cmn/bonds/a/content/a").is_file());
    let status = visitor.ok_in(&project, &["bond", "--status"]);
    assert_eq!(status["bonds"][1]["status"], "present");
    network.set_down(AUTHOR, true);
    visitor.ok_in(&project, &["bond"]);

    visitor.ok_in(&project, &["hatch", "bond", "remove", "--uri", &b]);
    let cleaned = visitor.ok_in(&project, &["bond", "--clean"]);
    assert_eq!(cleaned["removed"], json!(["b"]));
    assert!(!project.join(".cmn/bonds/b").exists());

    let stranger = network.user("stranger");
    let mut spawn = stranger.command(&stranger.root, &["spawn", &a]);
    spawn.env("CMN_SANDBOX", "1");
    network.set_down(AUTHOR, false);
    let spawned = outcome(spawn);
    assert_eq!(spawned.exit_code, 0);
    assert!(spawned.text().contains("CMN_SANDBOX"));
}

#[test]
fn unknown_configuration_keys_only_warn() {
    let network = Network::new();
    network.author(AUTHOR);
    let visitor = network.user("visitor");
    let path = visitor.home().join("hypha/config.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("future = 1\n{text}")).unwrap();
    let sense = visitor.run_in(&visitor.root, &["sense", &format!("cmn://{AUTHOR}")]);
    assert_eq!(sense.exit_code, 0);
    assert!(sense.text().contains("unknown keys: future"));
}
