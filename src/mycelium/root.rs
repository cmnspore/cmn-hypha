use serde_json::{Value, json};
use substrate::crypto::hub::compute_hub_subdomain;
use substrate::{Domain, DomainCore, Endpoint, MyceliumCore};

use super::published;
use crate::auth::Identity;
use crate::config::{HyphaConfig, SynapseNode, save_synapse_node};
use crate::error::{ErrorCode, HyphaError, Result};
use crate::site::{Site, SiteDir};

/// What a site says about itself. What is `None` stays as it is.
#[derive(Default)]
pub struct Description {
    pub name: Option<String>,
    pub synopsis: Option<String>,
    pub bio: Option<String>,
}

impl Description {
    fn apply(self, core: &mut MyceliumCore) {
        if let Some(name) = self.name {
            core.name = name;
        }
        if let Some(synopsis) = self.synopsis {
            core.synopsis = synopsis;
        }
        if self.bio.is_some() {
            core.bio = self.bio;
        }
    }
}

/// Establish the site of a domain, or change its description. Its `cmn.json` is signed and
/// complete afterwards, ready to upload.
pub fn root(site: &Site, description: Description, endpoints_base: Option<&str>) -> Result<Value> {
    let is_new = !site.dir.private_key_path().exists();
    if is_new && let Some(entry) = site.entry()? {
        return Err(HyphaError::with_hint(
            ErrorCode::IdentityNotFound,
            format!("{} is signed, but its private key is missing", site.domain),
            format!(
                "restore the key of {} to {}",
                entry.key(),
                site.dir.private_key_path().display()
            ),
        ));
    }
    let made = Identity::init(&site.dir)?;
    let identity = site.identity()?;
    let publication = site.locked(|| {
        site.establish(
            &identity,
            crate::time::now_epoch_ms(),
            endpoints_base,
            |core| {
                description.apply(core);
            },
        )
    })?;
    let mut result = published(site, &publication);
    result["key"] = json!(identity.key());
    result["site_path"] = json!(site.dir.root);
    result["public_path"] = json!(site.dir.public);
    if made.newly_created {
        result["warning"] = backup_warning(&site.dir).into();
    }
    Ok(result)
}

/// Rotate the signing key of a site to a new ML-DSA-87 key, keeping a signed
/// rotation proof from the retiring key in `cmn.json`.
pub fn rotate(site: &Site) -> Result<Value> {
    let identity = site.identity()?;
    let rotation = site.locked(|| site.rotate(&identity, crate::time::now_epoch_ms()))?;
    let mut result = json!({
        "domain": site.domain,
        "previous_key": rotation.previous_key,
        "key": rotation.key,
        "serial": rotation.serial,
        "retired_at_epoch_ms": rotation.retired_at_epoch_ms,
        "site_path": site.dir.root,
        "warning": backup_warning(&site.dir),
    });
    if let Some(uri) = rotation.mycelium_uri {
        result["mycelium_cmn_url"] = json!(uri);
    }
    Ok(result)
}

fn backup_warning(dir: &SiteDir) -> String {
    format!(
        "A new key pair was made. Back up {}: without it, nobody can publish for this domain.",
        dir.private_key_path().display()
    )
}

/// Make an identity below a hub, whose name follows from its key. It hosts taste reports
/// and nothing else.
pub fn hub_root(hub: &str, site_path: Option<&str>) -> Result<Value> {
    let hub = Domain::parse(hub)?;
    // The domain is known only after the key exists, so the site gets its place later.
    let parent = match site_path.map(std::path::Path::new) {
        Some(path) => std::path::absolute(path)?
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default(),
        None => crate::site::cmn_home().join("mycelium"),
    };
    let staging = crate::workdir::Staging::new(&parent)?;
    let identity = Identity::init(&SiteDir::new(staging.path()))?;
    let subdomain = compute_hub_subdomain(identity.key())?;
    let domain = Domain::parse(&format!("{subdomain}.{hub}"))?;
    let site = Site::new(domain.clone(), site_path);
    if site.dir.root.exists() {
        return Err(HyphaError::new(
            ErrorCode::DirectoryExists,
            format!("{} already exists", site.dir.root.display()),
        ));
    }
    let mut core = DomainCore::new(domain.clone(), identity.key().clone());
    core.endpoints = vec![Endpoint::Taste {
        url: format!("https://{domain}/cmn/taste/{{hash}}.json"),
    }];
    let staged = Site {
        domain: domain.clone(),
        dir: SiteDir::new(staging.path()),
    };
    staged.write_entry(&identity, &core)?;
    staging.replace(&site.dir.root)?;

    save_synapse_node(
        &hub,
        &SynapseNode {
            synapse_url: format!("https://{hub}"),
            token_secret: None,
        },
    )?;
    HyphaConfig::update(&[
        ("defaults.taste.domain", Some(json!(domain).into())),
        ("defaults.taste.synapse_domain", Some(json!(hub).into())),
    ])?;
    Ok(json!({
        "domain": domain,
        "hub_domain": hub,
        "key": identity.key(),
        "serial": core.serial,
        "site_path": site.dir.root,
        "cmn_json_path": site.dir.cmn_json_path(),
        "warning": backup_warning(&site.dir),
    }))
}
