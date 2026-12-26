use std::path::Path;

use serde_json::{Value, json};
use substrate::{CmnUri, CmnUriKind, SporeCore, SporeHosting, pretty_json};

use super::payload::write_payloads;
use super::release::{is_served, listing};
use crate::content::Selection;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::files::{PUBLIC_FILE_MODE, write_file};
use crate::session::Session;
use crate::site::Site;
use crate::workdir::load_draft;

/// Spores of other domains that `spore.core.json` bonds to.
pub fn declared_bonds(dir: &Path, site: &Site) -> Result<Vec<String>> {
    Ok(load_draft(dir)?
        .bonds
        .iter()
        .filter(|bond| bond.uri.kind() == CmnUriKind::Spore && *bond.uri.domain() != site.domain)
        .map(|bond| bond.uri.to_string())
        .collect())
}

/// Host spores of other domains, unchanged and under the same hash.
///
/// No taste is asked for: nothing runs here, and visitors decide for themselves.
pub async fn replicate(session: &Session<'_>, site: &Site, uris: &[String]) -> Result<Value> {
    let identity = site.identity()?;
    let mut results = Vec::new();
    for uri in uris {
        let uri = CmnUri::parse(uri)?;
        let hash = uri.require(CmnUriKind::Spore)?.clone();
        if *uri.domain() == site.domain {
            return Err(HyphaError::new(
                ErrorCode::ArgumentInvalid,
                format!("{uri} is already on {}", site.domain),
            ));
        }
        let spore = session.capsule::<SporeCore>(&uri).await?;
        let source = spore.document().hosting();
        if !source.replicable {
            return Err(HyphaError::new(
                ErrorCode::ReplicationForbidden,
                format!("{} does not permit replicas of {uri}", uri.domain()),
            ));
        }
        if !source.dist.iter().any(is_served) {
            return Err(HyphaError::new(
                ErrorCode::DeliveryUnavailable,
                format!("{uri} is offered neither as archive nor as tree"),
            ));
        }
        let tree = session
            .content(spore.document(), &Selection::default())
            .await?;
        let replica = spore.document().rehost(
            site.domain.clone(),
            &SporeHosting {
                access: source.access,
                replicable: true,
                dist: source.dist.clone(),
            },
            &identity.signer,
        )?;
        let publication = site.locked(|| {
            write_payloads(&site.dir, &hash, &tree, &source.dist, &|file| {
                session.cache.blob_path(&file.hash)
            })?;
            write_file(
                &site.dir.spore_path(&hash),
                pretty_json(replica.raw()).as_bytes(),
                PUBLIC_FILE_MODE,
            )?;
            site.publish(&identity, crate::time::now_epoch_ms(), |mycelium, _| {
                // Listed by hash: the site's own spore with the same id stays.
                mycelium.list_spore(listing(spore.document().core(), &hash));
                Ok(())
            })
        })?;
        results.push(json!({
            "cmn_url": replica.uri(),
            "source_cmn_url": uri,
            "author_domain": spore.document().core().domain,
            "status": if publication.changed { "replicated" } else { "present" },
            "mycelium_cmn_url": publication.mycelium_uri,
            "serial": publication.serial,
        }));
    }
    Ok(json!({ "domain": site.domain, "replicated": results }))
}
