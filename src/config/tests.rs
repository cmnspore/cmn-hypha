#![allow(clippy::unwrap_used)]

use agent_first_data::secret::SecretString;
use substrate::Domain;

use super::*;

fn home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    crate::env::set_var("CMN_HOME", home.path());
    crate::env::remove_var("SYNAPSE_TOKEN_SECRET");
    home
}

#[test]
fn every_key_can_be_set_and_unset() {
    let _home = home();
    for (key, kind) in files::KEYS {
        let value = match (*key, kind) {
            ("cache.key_trust_refresh_mode", _) => "always",
            ("cache.key_trust_synapse_witness_mode", _) => "require_domain",
            (_, files::ValueKind::Text) => "http://127.0.0.1:9",
            (_, files::ValueKind::Count) => "17",
            (_, files::ValueKind::Flag) => "false",
            (_, files::ValueKind::TextList) => "[\".hg\"]",
        };
        let before = list().unwrap()["config"].clone();
        set(key, value).unwrap();
        assert_ne!(list().unwrap()["config"], before, "{key}");
        unset(key).unwrap();
        assert_eq!(list().unwrap()["config"], before, "{key}");
        unset(key).unwrap();
    }
}

#[test]
fn unknown_keys_are_reported_and_kept() {
    let _home = home();
    set("cache.cmn_ttl_s", "5").unwrap();
    let mut text = std::fs::read_to_string(config_path()).unwrap();
    text = format!("future = 1\n{text}later = true # note\n");
    std::fs::write(config_path(), text).unwrap();
    assert_eq!(
        list().unwrap()["unknown_keys"],
        serde_json::json!(["cache.later", "future"])
    );
    set("cache.cmn_ttl_s", "6").unwrap();
    let text = std::fs::read_to_string(config_path()).unwrap();
    assert!(text.contains("later = true # note"), "{text}");
    assert_eq!(
        set("cache.later", "1").unwrap_err().code,
        ErrorCode::ConfigKeyUnknown
    );
    assert_eq!(
        set("cache.cmn_ttl_s", "soon").unwrap_err().code,
        ErrorCode::ConfigValueInvalid
    );
}

#[test]
fn stored_tokens_go_only_to_the_address_they_were_stored_for() {
    let _home = home();
    let domain = Domain::parse("synapse.example").unwrap();
    save_synapse_node(
        &domain,
        &SynapseNode {
            synapse_url: "https://synapse.example".to_owned(),
            token_secret: Some(SecretString::new("stored")),
        },
    )
    .unwrap();
    let config = HyphaConfig::default();
    let token = |selector: &str, given: Option<&str>| {
        resolve_synapse(&config, Some(selector), given.map(SecretString::new))
            .unwrap()
            .token_secret
            .map(|token| token.expose_secret().to_owned())
    };
    assert_eq!(token("synapse.example", None).as_deref(), Some("stored"));
    assert_eq!(token("https://synapse.example:8443", None), None);
    assert_eq!(
        token("synapse.example", Some("given")).as_deref(),
        Some("given")
    );
    crate::env::set_var("SYNAPSE_TOKEN_SECRET", "environment");
    assert_eq!(
        token("synapse.example", None).as_deref(),
        Some("environment")
    );
    assert!(resolve_synapse(&config, Some("http://synapse.example"), None).is_err());
}

#[test]
fn a_domain_on_the_command_line_need_not_be_configured() {
    let _home = home();
    let mut config = HyphaConfig::default();
    let url = |config: &HyphaConfig, selector| {
        resolve_synapse(config, selector, None).map(|node| node.synapse_url)
    };
    assert_eq!(
        url(&config, Some("new.example")).unwrap(),
        "https://new.example"
    );
    assert_eq!(url(&config, Some("new.onion")).unwrap(), "http://new.onion");
    // A default that is gone is a mistake in the configuration.
    config.defaults.synapse_domain = Some("new.example".to_owned());
    let error = url(&config, None).unwrap_err();
    assert_eq!(error.code, ErrorCode::SynapseNotFound);
}

#[cfg(unix)]
#[test]
fn credentials_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let home = home();
    let domain = Domain::parse("shop.example").unwrap();
    save_credential(&domain, SecretString::new("token")).unwrap();
    let path = home.path().join("hypha/credential/shop.example.toml");
    let mode = std::fs::metadata(path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(credential_domains(), ["shop.example"]);
    assert!(load_credential(&domain).unwrap().is_some());
    assert!(remove_credential(&domain).unwrap());
    assert!(load_credential(&domain).unwrap().is_none());
}
