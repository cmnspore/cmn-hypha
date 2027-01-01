//! Declared bonds, merging, and queries to a Synapse.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::*;
use serde_json::{Value, json};

const AUTHOR: &str = "author.onion";

fn sync(user: &User, dir: &std::path::Path, spec: &Value, args: &[&str]) -> Outcome {
    write(&user.root, "spec.json", &spec.to_string());
    let spec = user.root.join("spec.json");
    let base = ["hatch", "bond", "sync", "--relation", "follows", "--spec"];
    user.run_in(dir, &[&base[..], &[spec.to_str().unwrap()], args].concat())
}

#[test]
fn sync_finds_released_and_unreleased_neighbours() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let project = author.source("project", &[]);
    let released = author.release(&author.source("released", &[]), &[]);
    let unreleased = author.source("unreleased", &[("a", "1")]);
    let spec = json!([
        { "id": "released", "reason": "base" },
        { "id": "unreleased", "with": { "level": 2 } },
    ]);
    let checked = sync(&author, &project, &spec, &["--check"]);
    assert_eq!(checked.exit_code, 1);
    assert_eq!(checked.last("result")["drift"], true);
    assert_eq!(checked.last("result")["written"], false);
    let synced = sync(&author, &project, &spec, &[]);
    assert_eq!(synced.exit_code, 0);
    let added = &synced.last("result")["added"];
    assert_eq!(added[0]["uri"], released.as_str());
    assert_eq!(added[1]["with"]["level"], 2);
    // The URI is the one the release then gets.
    assert_eq!(added[1]["uri"], author.release(&unreleased, &[]).as_str());
    assert_eq!(sync(&author, &project, &spec, &["--check"]).exit_code, 0);

    // An id is not a path.
    let outside = json!([{ "id": "../src/unreleased" }]);
    let refused = sync(&author, &project, &outside, &[]);
    assert_eq!(refused.last("error")["code"], "bond_unresolved");
    let named = json!([{ "id": "../src/unreleased", "source": "../unreleased" }]);
    assert_eq!(sync(&author, &project, &named, &[]).exit_code, 0);

    // The site can be elsewhere.
    let site = author.site(AUTHOR);
    let args = ["--site", AUTHOR, "--path", site.to_str().unwrap()];
    assert_eq!(sync(&author, &project, &spec, &args).exit_code, 0);
}

#[test]
fn absorb_descendants_and_clean_up() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let source = author.source("tool", &[("a", "1")]);
    let first = author.release(&source, &[]);
    write(&source, "a", "2");
    let second = author.release(&source, &[]);
    let visitor = network.user("visitor");
    visitor.approve(&first);
    visitor.approve(&second);
    visitor.ok(&["spawn", &first]);
    let copy = visitor.root.join("tool");

    let summary = json!({ "uri": second, "domain": AUTHOR, "name": "tool", "synopsis": "" });
    let edge = json!({
        "from": hash(&second), "relation": "spawned_from", "to": hash(&first), "depth": 1,
    });
    let found = json!({ "edges": [edge], "truncated": false, "spores": [summary] });
    let prefix = format!("/synapse/spore/{}/bonds", hash(&first));
    network.answer(&prefix, 200, synapse_result(found));

    let synapse = network.synapse_url();
    let args = ["absorb", "--discover", "--synapse", &synapse];
    let absorbed = visitor.ok_in(&copy, &args);
    assert_eq!(absorbed["sources"][0]["cmn_url"], second.as_str());
    let content = copy
        .join(".cmn/absorb")
        .join(hash(&second))
        .join("content/a");
    assert_eq!(std::fs::read_to_string(content).unwrap(), "2");
    let request = network.seen().pop().unwrap();
    assert!(request.path.contains("direction=inbound"), "{request:?}");
    assert!(!request.path.contains("depends_on"));

    visitor.ok_in(&copy, &["absorb", "--clean"]);
    assert!(!copy.join(".cmn/absorb").exists());
    let project = visitor.source("fresh", &[]);
    visitor.fails_in(&project, &args, "upstream_not_tracked");
}

#[test]
fn synapse_queries_and_tokens() {
    let network = Network::new();
    let user = network.user("user");
    let synapse = network.synapse_url();
    user.fails(&["search", "x"], "synapse_not_configured");
    let uri = format!("cmn://{AUTHOR}/{}", substrate::Hash::of(b"x"));
    let spores =
        json!({ "spores": [{ "uri": uri, "domain": AUTHOR, "name": "x", "synopsis": "" }] });
    network.answer("/synapse/search", 200, synapse_result(spores));
    network.answer(
        "/health",
        200,
        synapse_result(json!({ "capabilities": {} })),
    );

    std::fs::write(user.root.join("token"), "t0ken").unwrap();
    let search = [
        "search",
        "x",
        "--synapse",
        &synapse,
        "--bond-relation",
        "follows",
        "--bond-uri",
        &uri,
        "--synapse-token-secret-file",
        "token",
    ];
    let found = user.ok(&search);
    assert_eq!(found["results"][0]["cmn_url"], uri.as_str());
    let request = network.seen().pop().unwrap();
    assert_eq!(request.authorization.as_deref(), Some("Bearer t0ken"));
    assert!(request.path.contains("follows"));

    let health = user.ok(&["synapse", "health", "--synapse", &synapse]);
    assert!(health["health"]["capabilities"].is_object());
    assert_eq!(network.seen().pop().unwrap().authorization, None);

    let discover = [
        "synapse",
        "discover",
        "--strain",
        &uri,
        "--synapse",
        &synapse,
    ];
    assert_eq!(user.ok(&discover)["strain_cmn_url"], uri.as_str());

    let failure = json!({ "kind": "error", "error": {
        "code": "rate_limited", "message": "later", "retryable": true } });
    network.answer("/synapse/search", 429, failure);
    let error = user.fails(&["search", "x", "--synapse", &synapse], "http_rate_limited");
    assert_eq!(error["retryable"], true);
}

#[test]
fn nodes_are_configured_by_domain() {
    let network = Network::new();
    let user = network.user("user");
    user.fails(
        &["synapse", "add", "http://synapse.example"],
        "insecure_url",
    );
    let added = user.ok(&["synapse", "add", "https://synapse.example"]);
    assert_eq!(added["is_default"], true);
    let mut config = user.command(
        &user.root,
        &[
            "synapse",
            "config",
            "synapse.example",
            "--token-secret-env",
            "NODE_TOKEN",
        ],
    );
    config.env("NODE_TOKEN", "t0ken");
    let outcome = outcome(config);
    assert_eq!(outcome.last("result")["has_token"], true);
    let listed = user.run_in(&user.root, &["synapse", "list", "--log", "startup"]);
    assert!(!listed.text().contains("t0ken"));
    let removed = user.ok(&["synapse", "remove", "synapse.example"]);
    assert_eq!(removed["unset_keys"], json!(["defaults.synapse_domain"]));
    user.fails(&["synapse", "use", "synapse.example"], "synapse_not_found");
}

#[test]
fn verdict_is_shared_as_a_signed_report() {
    let network = Network::new();
    let author = network.author(AUTHOR);
    let taster = network.author("taster.onion");
    let uri = author.release(&author.source("tool", &[]), &[]);
    taster.ok(&["taste", &uri]);
    let synapse = network.synapse_url();
    let args = ["taste", &uri, "--verdict", "safe", "--synapse", &synapse];
    // The node is down: the verdict counts, and the failure is told.
    let result = taster.ok(&args);
    assert_eq!(result["shared"], false);
    assert!(result["share_error"]["code"].is_string());
    taster.ok(&["spawn", &uri, "copy"]);

    let accepted = json!({ "status": "accepted", "uri": uri });
    network.answer("/synapse/pulse", 200, synapse_result(accepted));
    let result = taster.ok(&args);
    assert_eq!(result["shared"], true);
    let report = result["report_cmn_url"].as_str().unwrap();
    let visitor = network.user("visitor");
    let sensed = visitor.ok(&["sense", report]);
    assert_eq!(
        sensed["data"]["taste"]["capsule"]["core"]["verdict"],
        "safe"
    );
}
