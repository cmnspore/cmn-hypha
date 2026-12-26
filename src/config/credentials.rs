//! Bearer tokens for domains that serve restricted content.
//!
//! One file for each domain, readable by its owner only.

use std::path::PathBuf;

use agent_first_data::secret::{SecretString, serialize_exposed};
use serde::{Deserialize, Serialize};
use substrate::Domain;

use super::{hypha_dir, read_private, write_private};
use crate::error::Result;

#[derive(Deserialize, Serialize)]
struct Stored {
    #[serde(serialize_with = "serialize_exposed")]
    token_secret: SecretString,
}

fn credential_dir() -> PathBuf {
    hypha_dir().join("credential")
}

fn credential_path(domain: &Domain) -> PathBuf {
    credential_dir().join(format!("{domain}.toml"))
}

pub fn load_credential(domain: &Domain) -> Result<Option<SecretString>> {
    Ok(read_private::<Stored>(&credential_path(domain))?.map(|stored| stored.token_secret))
}

pub fn save_credential(domain: &Domain, token_secret: SecretString) -> Result<()> {
    write_private(&credential_path(domain), &Stored { token_secret })
}

/// Returns whether there was one.
pub fn remove_credential(domain: &Domain) -> Result<bool> {
    crate::files::remove_file(&credential_path(domain))
}

pub fn credential_domains() -> Vec<String> {
    let mut domains: Vec<String> = std::fs::read_dir(credential_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            name.strip_suffix(".toml").map(str::to_owned)
        })
        .collect();
    domains.sort();
    domains
}
