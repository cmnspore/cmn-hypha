use serde_json::{Value, json};
use substrate::{Hash, Signed, Spore};

use super::published;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::site::Site;
use crate::spore::{listing, purge};

/// How a command names a spore of a site.
#[derive(Debug, Clone, Copy)]
pub enum Which<'a> {
    /// The site's own spore with this id.
    Id(&'a str),
    /// Any spore. Replicates and spores without id need this.
    Hash(&'a str),
}

/// `hypha mycelium status`: all sites, one site, or one spore of a site.
pub fn status(site: Option<&Site>, id: Option<&str>) -> Result<Value> {
    let Some(site) = site else {
        let sites: Vec<Value> = crate::site::list_domains()
            .into_iter()
            .map(|domain| {
                let site = Site::new(domain, None);
                match site.require_entry() {
                    Ok(entry) => json!({
                        "domain": site.domain,
                        "site_path": site.dir.root,
                        "serial": entry.serial(),
                        "key": entry.key(),
                    }),
                    Err(error) => json!({
                        "domain": site.domain,
                        "site_path": site.dir.root,
                        "error": { "code": error.code.as_str(), "message": error.message },
                    }),
                }
            })
            .collect();
        return Ok(json!({ "sites": sites }));
    };
    let entry = site.require_entry()?;
    let mycelium = site.mycelium(&entry)?;
    if let Some(id) = id {
        let spore = match &mycelium {
            Some(mycelium) => site.listed_spore(mycelium, id)?,
            None => None,
        };
        let spore = spore.ok_or_else(|| not_listed(site, id))?;
        return Ok(json!({
            "domain": site.domain,
            "cmn_url": spore.uri(),
            "id": id,
            "spore": spore.raw(),
        }));
    }
    Ok(json!({
        "domain": site.domain,
        "site_path": site.dir.root,
        "serial": entry.serial(),
        "key": entry.key(),
        "cmn": entry.entry().raw(),
        "mycelium": mycelium.as_ref().map(|mycelium| mycelium.raw()),
    }))
}

fn not_listed(site: &Site, name: &str) -> HyphaError {
    HyphaError::with_hint(
        ErrorCode::SporeNotFound,
        format!("{} does not have the spore {name:?}", site.domain),
        format!("run: hypha mycelium status {}", site.domain),
    )
}

/// Take a spore off the list. Its files stay, so that references to it keep working,
/// unless `purge_files` is set.
pub fn yank(site: &Site, which: Which<'_>, purge_files: bool) -> Result<Value> {
    let identity = site.identity()?;
    site.locked(|| {
        let mycelium = site.mycelium(&site.require_entry()?)?;
        let hash = match (which, &mycelium) {
            (Which::Hash(hash), _) => Hash::parse(hash)?,
            (Which::Id(id), Some(mycelium)) => site
                .listed_spore(mycelium, id)?
                .and_then(|spore| spore.uri().hash().cloned())
                .ok_or_else(|| not_listed(site, id))?,
            (Which::Id(id), None) => return Err(not_listed(site, id)),
        };
        let listed = mycelium
            .as_ref()
            .is_some_and(|m| m.core().spores.iter().any(|entry| entry.hash == hash));
        // An earlier yank may have left the files, which can still be purged.
        if !listed && !(purge_files && site.dir.spore_path(&hash).exists()) {
            return Err(not_listed(site, &hash));
        }
        let publication = site.publish(&identity, crate::time::now_epoch_ms(), |core, _| {
            core.spores.retain(|entry| entry.hash != hash);
            Ok(())
        })?;
        let purged = if purge_files {
            purge(&site.dir, &hash)?
        } else {
            Vec::new()
        };
        let mut result = published(site, &publication);
        result["hash"] = json!(hash);
        result["purged_paths"] = json!(purged);
        Ok(result)
    })
}

/// Put a spore whose files are still there back on the list.
pub fn unyank(site: &Site, which: Which<'_>) -> Result<Value> {
    let identity = site.identity()?;
    site.locked(|| {
        let spore = match which {
            Which::Hash(hash) => site.spore(&Hash::parse(hash)?)?,
            Which::Id(id) => newest_published(site, id)?,
        };
        let name = match which {
            Which::Hash(name) | Which::Id(name) => name,
        };
        let spore = spore.ok_or_else(|| not_listed(site, name))?;
        let hash = spore.uri().require(substrate::CmnUriKind::Spore)?;
        let publication = site.publish(&identity, crate::time::now_epoch_ms(), |core, _| {
            core.list_spore(listing(spore.core(), hash));
            Ok(())
        })?;
        let mut result = published(site, &publication);
        result["cmn_url"] = json!(spore.uri());
        Ok(result)
    })
}

/// The site's own newest spore with an id among all files it has.
fn newest_published(site: &Site, id: &str) -> Result<Option<Signed<Spore>>> {
    let dir = site.dir.public.join("cmn").join("spore");
    let mut newest: Option<Signed<Spore>> = None;
    for entry in std::fs::read_dir(dir).into_iter().flatten() {
        let name = entry?.file_name();
        let Some(hash) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .and_then(|name| Hash::parse(name).ok())
        else {
            continue;
        };
        if let Some(spore) = site.spore(&hash)?
            && spore.core().domain == site.domain
            && spore.core().id.as_deref() == Some(id)
            && newest
                .as_ref()
                .is_none_or(|n| n.core().updated_at_epoch_ms < spore.core().updated_at_epoch_ms)
        {
            newest = Some(spore);
        }
    }
    Ok(newest)
}
