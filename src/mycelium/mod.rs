//! Commands for a site: establish it, look at it, change what it lists, and serve it.

mod inventory;
mod root;
mod serve;

use agent_first_data::secret::SecretString;
use serde_json::{Map, Value, json};
use substrate::{Nutrient, parse_json};

pub use inventory::{Which, status, unyank, yank};
pub use root::{Description, hub_root, root, rotate};
pub use serve::serve;

use crate::error::{HyphaError, Result};
use crate::session::Session;
use crate::site::{Publication, Site};

/// Add a way to support the site, or replace the one of the same type.
pub fn nutrient_add(site: &Site, kind: &str, fields: Map<String, Value>) -> Result<Value> {
    let nutrient = Nutrient {
        kind: kind.to_owned(),
        fields,
    };
    change_nutrients(site, |nutrients| {
        match nutrients.iter_mut().find(|n| n.kind == nutrient.kind) {
            Some(existing) => *existing = nutrient,
            None => nutrients.push(nutrient),
        }
    })
}

pub fn nutrient_remove(site: &Site, kind: &str) -> Result<Value> {
    change_nutrients(site, |nutrients| nutrients.retain(|n| n.kind != kind))
}

pub fn nutrient_clear(site: &Site) -> Result<Value> {
    change_nutrients(site, Vec::clear)
}

fn change_nutrients(site: &Site, change: impl FnOnce(&mut Vec<Nutrient>)) -> Result<Value> {
    let identity = site.identity()?;
    let mut nutrients = Vec::new();
    let publication = site.locked(|| {
        site.publish(&identity, crate::time::now_epoch_ms(), |mycelium, _| {
            change(&mut mycelium.nutrients);
            nutrients.clone_from(&mycelium.nutrients);
            Ok(())
        })
    })?;
    let mut result = published(site, &publication);
    result["nutrients"] = json!(nutrients);
    Ok(result)
}

/// What every command that changes a site reports.
fn published(site: &Site, publication: &Publication) -> Value {
    json!({
        "domain": site.domain,
        "changed": publication.changed,
        "mycelium_cmn_url": publication.mycelium_uri,
        "serial": publication.serial,
    })
}

/// Send a signed document to a Synapse, which verifies it itself.
pub async fn pulse(
    session: &Session<'_>,
    file: &str,
    synapse: Option<&str>,
    synapse_token: Option<SecretString>,
) -> Result<Value> {
    let path = std::path::Path::new(file);
    let bytes = std::fs::read(path).map_err(|e| HyphaError::io(path, e))?;
    let document = parse_json(&bytes)?;
    substrate::schemas::validate(&document)?;
    let (client, synapse_url) = session.synapse(synapse, synapse_token)?;
    let receipt = client.pulse(&document).await?;
    Ok(json!({
        "cmn_url": receipt.uri,
        "synapse_url": synapse_url,
        "status": receipt.status,
    }))
}
