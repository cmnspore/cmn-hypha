use serde::{Deserialize, Serialize};
use substrate::{KeyTrustRefreshPolicy, KeyTrustWitnessPolicy};

/// `$CMN_HOME/hypha/config.toml`. Unknown keys are reported and otherwise ignored.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct HyphaConfig {
    pub defaults: Defaults,
    pub cache: CacheConfig,
    pub network: NetworkConfig,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Defaults {
    /// Synapse for queries.
    pub synapse_domain: Option<String>,
    /// Domain that commands publish as if they are not told otherwise.
    pub domain: Option<String>,
    pub taste: TasteDefaults,
}

/// Where taste reports go. A hosted taste identity differs from the publishing domain.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct TasteDefaults {
    pub synapse_domain: Option<String>,
    pub domain: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct NetworkConfig {
    /// Proxy for hosts on the public internet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_url: Option<String>,
    /// Proxy for `.onion` hosts, which are never resolved without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub onion_proxy_url: Option<String>,
    /// Proxy for `.i2p` hosts, which are never resolved without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub i2p_proxy_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct CacheConfig {
    /// Cache directory instead of `$CMN_HOME/hypha/cache`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// How long a fetched `cmn.json` is used.
    pub cmn_ttl_s: u64,
    /// How long the confirmation of a key is remembered.
    pub key_trust_ttl_s: u64,
    pub key_trust_refresh_mode: KeyTrustRefreshPolicy,
    /// Whether a Synapse may vouch for a key while its domain is unreachable.
    pub key_trust_synapse_witness_mode: KeyTrustWitnessPolicy,
    /// Whether a Synapse may never be the first source for a domain's key.
    pub require_domain_first_key: bool,
    /// Largest content of one spore.
    pub spore_max_content_bytes: u64,
    /// Most files in one spore.
    pub spore_max_files: u64,
    /// Path components that received content may not have.
    pub spore_reject_path_components: Vec<String>,
    /// Tolerated difference between clocks.
    pub clock_skew_tolerance_s: u64,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            path: None,
            cmn_ttl_s: 300,
            key_trust_ttl_s: 7 * 24 * 60 * 60,
            key_trust_refresh_mode: KeyTrustRefreshPolicy::Expired,
            key_trust_synapse_witness_mode: KeyTrustWitnessPolicy::Allow,
            require_domain_first_key: true,
            spore_max_content_bytes: 4 * 1024 * 1024 * 1024,
            spore_max_files: 100_000,
            spore_reject_path_components: vec![".git".to_owned(), ".cmn".to_owned()],
            clock_skew_tolerance_s: 300,
        }
    }
}
