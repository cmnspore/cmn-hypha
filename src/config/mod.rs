//! Configuration, and the nodes and credentials stored beside it.

mod commands;
mod credentials;
mod files;
mod synapse_nodes;
mod types;

pub use commands::{list, set, unset};
pub use credentials::{credential_domains, load_credential, remove_credential, save_credential};
pub use files::{config_path, hypha_dir};
pub(crate) use synapse_nodes::require_synapse_node;
pub use synapse_nodes::{
    ResolvedSynapse, SynapseNode, list_synapse_domains, load_synapse_node, remove_synapse_node,
    resolve_synapse, save_synapse_node, synapse_domain_of,
};
pub use types::{CacheConfig, Defaults, HyphaConfig, NetworkConfig, TasteDefaults};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{ErrorCode, HyphaError, Result};

/// Read a small private TOML file, or `None` if there is none.
fn read_private<T: DeserializeOwned>(path: &std::path::Path) -> Result<Option<T>> {
    let Some(bytes) = crate::files::read_optional(path)? else {
        return Ok(None);
    };
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(|text| toml::from_str(text).ok())
        .map(Some)
        // Say nothing of the content: it may hold a secret.
        .ok_or_else(|| {
            HyphaError::new(
                ErrorCode::ConfigInvalid,
                format!("{} is not valid", path.display()),
            )
        })
}

/// Write a small TOML file that only its owner can read.
fn write_private<T: Serialize>(path: &std::path::Path, value: &T) -> Result<()> {
    let text = toml::to_string_pretty(value)
        .map_err(|e| HyphaError::new(ErrorCode::ConfigSaveFailed, e.to_string()))?;
    if let Some(parent) = path.parent() {
        crate::files::create_private_dir(parent)?;
    }
    crate::files::write_file(path, text.as_bytes(), crate::files::PRIVATE_FILE_MODE)
}

#[cfg(test)]
mod tests;
