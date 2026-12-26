//! Commands for Synapse nodes.

use agent_first_data::secret::SecretString;
use serde_json::{Value, json};
use substrate::client::synapse::SearchQuery;
use substrate::{BondRelation, CmnUri, CmnUriKind, Domain};

use crate::config::{
    HyphaConfig, SynapseNode, list_synapse_domains, load_synapse_node, remove_synapse_node,
    require_synapse_node, save_synapse_node, synapse_domain_of,
};
use crate::error::Result;
use crate::session::Session;
use crate::visitor::{described, listed_spore};

/// Domain and id of the strain that Synapse nodes follow.
const STRAIN_DOMAIN: &str = "cmn://cmn.dev";
const STRAIN_ID: &str = "strain-synapse";
const MOST_RESULTS: u32 = 100;

pub fn list() -> Result<Value> {
    let config = HyphaConfig::load()?;
    let default = config.defaults.synapse_domain.as_deref();
    let mut nodes = Vec::new();
    for domain in list_synapse_domains() {
        if let Some(node) = load_synapse_node(&domain)? {
            nodes.push(json!({
                "domain": domain,
                "synapse_url": node.synapse_url,
                "has_token": node.token_secret.is_some(),
                "is_default": Some(domain.as_str()) == default,
            }));
        }
    }
    Ok(json!({ "nodes": nodes, "default_domain": default }))
}

/// Add a node, or change the URL of one. The first node becomes the default.
pub fn add(url: &str) -> Result<Value> {
    let domain = synapse_domain_of(url)?;
    let url = url.trim_end_matches('/');
    // A token was given for the old URL; it goes nowhere else.
    let token_secret = load_synapse_node(&domain)?
        .filter(|node| node.synapse_url == url)
        .and_then(|node| node.token_secret);
    save_synapse_node(
        &domain,
        &SynapseNode {
            synapse_url: url.to_owned(),
            token_secret,
        },
    )?;
    let mut config = HyphaConfig::load()?;
    if config.defaults.synapse_domain.is_none() && list_synapse_domains().len() == 1 {
        config = HyphaConfig::update(&[("defaults.synapse_domain", Some(json!(domain).into()))])?;
    }
    Ok(json!({
        "domain": domain,
        "synapse_url": url,
        "is_default": config.defaults.synapse_domain.as_deref() == Some(domain.as_str()),
    }))
}

/// Remove a node. If it was a default, there is none afterwards.
pub fn remove(domain: &str) -> Result<Value> {
    let domain = Domain::parse(domain)?;
    require_synapse_node(&domain)?;
    let defaults = HyphaConfig::load()?.defaults;
    let mut cleared = Vec::new();
    if defaults.synapse_domain.as_deref() == Some(domain.as_str()) {
        cleared.push(("defaults.synapse_domain", None));
    }
    if defaults.taste.synapse_domain.as_deref() == Some(domain.as_str()) {
        cleared.push(("defaults.taste.synapse_domain", None));
    }
    if !cleared.is_empty() {
        HyphaConfig::update(&cleared)?;
    }
    remove_synapse_node(&domain)?;
    Ok(json!({
        "removed_domain": domain,
        "unset_keys": cleared.iter().map(|(key, _)| key).collect::<Vec<_>>(),
    }))
}

pub fn use_default(domain: &str) -> Result<Value> {
    let domain = Domain::parse(domain)?;
    let node = require_synapse_node(&domain)?;
    HyphaConfig::update(&[("defaults.synapse_domain", Some(json!(domain).into()))])?;
    Ok(json!({ "default_domain": domain, "synapse_url": node.synapse_url }))
}

/// Store the token of a node, or remove it with `None`.
pub fn set_token(domain: &str, token_secret: Option<SecretString>) -> Result<Value> {
    let domain = Domain::parse(domain)?;
    let mut node = require_synapse_node(&domain)?;
    node.token_secret = token_secret;
    save_synapse_node(&domain, &node)?;
    Ok(json!({ "domain": domain, "has_token": node.token_secret.is_some() }))
}

pub async fn health(
    session: &Session<'_>,
    synapse: Option<&str>,
    token: Option<SecretString>,
) -> Result<Value> {
    let (client, synapse_url) = session.synapse(synapse, token)?;
    Ok(json!({ "synapse_url": synapse_url, "health": client.health().await? }))
}

/// Find other Synapse nodes: spores that follow the `strain-synapse` strain.
pub async fn discover(
    session: &Session<'_>,
    strain: Option<&str>,
    synapse: Option<&str>,
    token: Option<SecretString>,
) -> Result<Value> {
    let strain = match strain {
        Some(uri) => {
            let uri = CmnUri::parse(uri)?;
            uri.require(CmnUriKind::Spore)?;
            uri
        }
        // The hash changes with every release of the strain, so its domain is asked.
        None => listed_spore(session, &CmnUri::parse(STRAIN_DOMAIN)?, STRAIN_ID)
            .await?
            .document()
            .uri()
            .clone(),
    };
    let (client, synapse_url) = session.synapse(synapse, token)?;
    let found = client
        .search(&SearchQuery {
            text: "",
            domain: None,
            license: None,
            bonds: &[(BondRelation::Follows, strain.clone())],
            limit: Some(MOST_RESULTS),
        })
        .await?;
    Ok(json!({
        "strain_cmn_url": strain,
        "synapse_url": synapse_url,
        "results": described(&found),
    }))
}
