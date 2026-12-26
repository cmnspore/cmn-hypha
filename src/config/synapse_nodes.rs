//! Synapse nodes: `$CMN_HOME/hypha/synapse/<domain>/config.toml`.

use std::path::PathBuf;

use agent_first_data::secret::{SecretString, serialize_exposed};
use serde::{Deserialize, Serialize};
use substrate::Domain;

use super::{HyphaConfig, hypha_dir, read_private, write_private};
use crate::error::{ErrorCode, HyphaError, Result};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SynapseNode {
    pub synapse_url: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_exposed"
    )]
    pub token_secret: Option<SecretString>,
}

/// The node to talk to for one command.
#[derive(Debug, Clone)]
pub struct ResolvedSynapse {
    pub synapse_url: String,
    pub token_secret: Option<SecretString>,
}

/// Directory of a node.
pub fn synapse_node_dir(domain: &Domain) -> PathBuf {
    hypha_dir().join("synapse").join(domain.as_str())
}

pub fn load_synapse_node(domain: &Domain) -> Result<Option<SynapseNode>> {
    read_private(&synapse_node_dir(domain).join("config.toml"))
}

/// A configured node. Having none is an error.
pub(crate) fn require_synapse_node(domain: &Domain) -> Result<SynapseNode> {
    load_synapse_node(domain)?.ok_or_else(|| {
        HyphaError::with_hint(
            ErrorCode::SynapseNotFound,
            format!("no Synapse {domain} is configured"),
            "run: hypha synapse add URL",
        )
    })
}

pub fn save_synapse_node(domain: &Domain, node: &SynapseNode) -> Result<()> {
    write_private(&synapse_node_dir(domain).join("config.toml"), node)
}

pub fn remove_synapse_node(domain: &Domain) -> Result<()> {
    crate::files::remove_dir(&synapse_node_dir(domain))
}

pub fn list_synapse_domains() -> Vec<Domain> {
    let mut domains: Vec<Domain> = std::fs::read_dir(hypha_dir().join("synapse"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().join("config.toml").is_file())
        .filter_map(|entry| Domain::parse(entry.file_name().to_str()?).ok())
        .collect();
    domains.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    domains
}

/// Check the URL of a Synapse, and return the domain that names it.
///
/// The transport policy decides which URLs are safe. A loopback address, for a node
/// on this machine, is accepted on the command line but has no domain.
pub fn synapse_domain_of(url: &str) -> Result<Domain> {
    let parsed = substrate::check_transport_url(url)?;
    Ok(Domain::parse(parsed.host_str().unwrap_or_default())?)
}

/// Find the node for a command: a domain or URL from the command line, or the default.
/// A domain on the command line need not be configured; the node is then at its root.
///
/// The token comes from the command line, else `SYNAPSE_TOKEN_SECRET`, else the node's
/// configuration.
pub fn resolve_synapse(
    config: &HyphaConfig,
    selector: Option<&str>,
    token: Option<SecretString>,
) -> Result<ResolvedSynapse> {
    let named = selector.is_some();
    let selector = selector
        .or(config.defaults.synapse_domain.as_deref())
        .ok_or_else(|| {
            HyphaError::with_hint(
                ErrorCode::SynapseNotConfigured,
                "no Synapse was given and there is no default",
                "pass --synapse DOMAIN_OR_URL, or run: hypha synapse add URL",
            )
        })?;
    let node = if selector.contains("://") {
        let configured = match synapse_domain_of(selector) {
            Ok(domain) => load_synapse_node(&domain)?,
            Err(_) if is_loopback(selector) => None,
            Err(error) => return Err(error),
        };
        // A token belongs to the address it was configured for.
        let token_secret = configured
            .filter(|node| same_origin(&node.synapse_url, selector))
            .and_then(|node| node.token_secret);
        SynapseNode {
            synapse_url: selector.to_owned(),
            token_secret,
        }
    } else {
        let domain = Domain::parse(selector)?;
        match load_synapse_node(&domain)? {
            None if named => {
                let scheme = match domain.hidden_network() {
                    Some(_) => "http",
                    None => "https",
                };
                SynapseNode {
                    synapse_url: format!("{scheme}://{domain}"),
                    token_secret: None,
                }
            }
            None => require_synapse_node(&domain)?,
            Some(node) => node,
        }
    };
    let from_environment = crate::env::var("SYNAPSE_TOKEN_SECRET")
        .ok()
        .filter(|token| !token.is_empty())
        .map(SecretString::new);
    Ok(ResolvedSynapse {
        synapse_url: node.synapse_url,
        token_secret: token.or(from_environment).or(node.token_secret),
    })
}

/// A node on this machine, named by address.
fn is_loopback(text: &str) -> bool {
    url::Url::parse(text).is_ok_and(|url| match url.host() {
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        _ => false,
    })
}

fn same_origin(a: &str, b: &str) -> bool {
    match (url::Url::parse(a), url::Url::parse(b)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    }
}
