use serde_json::{Value, json};
use substrate::{CmnUri, CmnUriKind, Core, MyceliumCore, SporeCore, TasteCore, VerifiedCapsule};

use crate::error::{ErrorCode, HyphaError, Result};
use crate::session::Session;

/// Resolve a CMN URI and return the signed documents, all verified.
///
/// With `id`, the URI names a domain and the result is the spore it lists under that id.
pub async fn sense(session: &Session<'_>, uri: &str, id: Option<&str>) -> Result<Value> {
    let uri = CmnUri::parse(uri)?;
    if let Some(id) = id {
        if uri.kind() != CmnUriKind::Domain {
            return Err(HyphaError::new(
                ErrorCode::ArgumentInvalid,
                "--id needs the URI of a domain, such as cmn://example.com",
            ));
        }
        return verified("spore", &listed_spore(session, &uri, id).await?);
    }
    match uri.kind() {
        CmnUriKind::Domain => {
            let entry = session.domain(uri.domain()).await?;
            let mycelium = match entry.core().mycelium_hash() {
                Some(hash) => {
                    let uri = CmnUri::mycelium(uri.domain().clone(), hash.clone());
                    Some(session.capsule::<MyceliumCore>(&uri).await?)
                }
                None => None,
            };
            Ok(json!({
                "cmn_url": uri,
                "data": {
                    "cmn": entry.entry().raw(),
                    "mycelium": mycelium.as_ref().map(|m| m.document().raw()),
                },
                "trust": "first_class",
            }))
        }
        CmnUriKind::Mycelium => verified("mycelium", &session.capsule::<MyceliumCore>(&uri).await?),
        CmnUriKind::Spore => verified("spore", &session.capsule::<SporeCore>(&uri).await?),
        CmnUriKind::Taste => verified("taste", &session.capsule::<TasteCore>(&uri).await?),
    }
}

/// `trust` says how the keys of author and host were confirmed: `first_class` by their
/// domains, `second_class` by a Synapse.
fn verified<C: Core>(kind: &str, capsule: &VerifiedCapsule<C>) -> Result<Value> {
    let document = capsule.document();
    let mut data = serde_json::Map::new();
    data.insert(kind.to_owned(), document.raw().clone());
    Ok(json!({
        "cmn_url": document.uri(),
        "data": data,
        "author_domain": document.core().domain(),
        "trust": capsule.trust(),
    }))
}

/// The newest spore of the domain's own with an id. The domain may also list replicates
/// that carry the same id.
pub(crate) async fn listed_spore(
    session: &Session<'_>,
    domain: &CmnUri,
    id: &str,
) -> Result<VerifiedCapsule<SporeCore>> {
    let domain = domain.domain();
    let entry = session.domain(domain).await?;
    let mut found: Option<VerifiedCapsule<SporeCore>> = None;
    if let Some(hash) = entry.core().mycelium_hash() {
        let uri = CmnUri::mycelium(domain.clone(), hash.clone());
        let mycelium = session.capsule::<MyceliumCore>(&uri).await?;
        for listed in &mycelium.document().core().spores {
            if listed.id.as_deref() != Some(id) {
                continue;
            }
            let uri = CmnUri::spore(domain.clone(), listed.hash.clone());
            let spore = session.capsule::<SporeCore>(&uri).await?;
            let core = spore.document().core();
            let newer = found.as_ref().is_none_or(|other| {
                core.updated_at_epoch_ms > other.document().core().updated_at_epoch_ms
            });
            if core.domain == *domain && core.id.as_deref() == Some(id) && newer {
                found = Some(spore);
            }
        }
    }
    found.ok_or_else(|| {
        HyphaError::with_hint(
            ErrorCode::SporeNotFound,
            format!("{domain} lists no spore with the id {id:?}"),
            format!("to see what it lists, run: hypha sense cmn://{domain}"),
        )
    })
}
