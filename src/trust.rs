//! Commands for remembered trust and for stored credentials.

use agent_first_data::secret::SecretString;
use serde_json::{Value, json};
use substrate::Domain;

use crate::config::{credential_domains, remove_credential, save_credential};
use crate::error::{ErrorCode, HyphaError, Result};
use crate::state::TrustState;

/// `hypha trust list`
pub fn list() -> Result<Value> {
    let domains: Vec<Value> = TrustState::open()?
        .domains()?
        .into_iter()
        .map(|(domain, memory)| {
            let keys: Vec<Value> = memory
                .keys
                .iter()
                .map(|(key, known)| {
                    json!({
                        "key": key,
                        "confirmed_at_epoch_ms": known.confirmed_at_epoch_ms,
                        "retired_at_epoch_ms": known.retired_at_epoch_ms,
                    })
                })
                .collect();
            json!({ "domain": domain, "serial": memory.pin.serial, "keys": keys })
        })
        .collect();
    Ok(json!({ "domains": domains }))
}

/// `hypha trust forget`: the way out when a domain lost its key for real. The next state
/// it serves is trusted like that of a new domain, so ask its owner first.
pub fn forget(domain: &str) -> Result<Value> {
    let domain = Domain::parse(domain)?;
    let forgotten = TrustState::open()?.forget_domain(&domain)?;
    Ok(json!({ "domain": domain, "forgotten": forgotten }))
}

pub fn credential_list() -> Value {
    json!({ "domains": credential_domains() })
}

/// Store the bearer token for a domain's restricted content.
pub fn credential_set(domain: &str, token_secret: SecretString) -> Result<Value> {
    let domain = Domain::parse(domain)?;
    if token_secret.is_empty() {
        return Err(HyphaError::new(
            ErrorCode::CredentialUnreadable,
            "the token is empty",
        ));
    }
    substrate::client::Credential::bearer(token_secret.expose_secret())?;
    save_credential(&domain, token_secret)?;
    Ok(json!({ "domain": domain, "stored": true }))
}

pub fn credential_remove(domain: &str) -> Result<Value> {
    let domain = Domain::parse(domain)?;
    if !remove_credential(&domain)? {
        return Err(HyphaError::new(
            ErrorCode::CredentialNotFound,
            format!("no credential is stored for {domain}"),
        ));
    }
    Ok(json!({ "domain": domain, "removed": true }))
}
