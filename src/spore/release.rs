use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use substrate::{
    Access, BondRelation, CmnUri, CmnUriKind, Endpoint, Hash, Key, Signed, Spore, SporeCore,
    SporeDist, SporeDraft, SporeHosting, Tree, TreeFile, pretty_json,
};

use super::payload::{write_expanded, write_payloads};
use crate::error::Result;
use crate::files::{PUBLIC_FILE_MODE, write_file};
use crate::scan::Scan;
use crate::site::Site;
use crate::workdir::{Upstream, load_draft};

pub struct Release<'a> {
    pub site: &'a Site,
    pub source: PathBuf,
    /// The spore this one continues, instead of the site's own previous release.
    pub parent: Option<CmnUri>,
    pub delivery: Delivery,
    /// Also publish the files under their own names.
    pub expanded: bool,
    pub dry_run: bool,
}

/// How a spore is offered. What is left out stays as in the previous release.
#[derive(Default)]
pub struct Delivery {
    pub access: Option<Access>,
    pub replicable: Option<bool>,
    /// `archive` and `tree`, in the order of preference.
    pub dist: Vec<SporeDist>,
    /// Where the source repository is, for people.
    pub git: Option<SporeDist>,
}

impl Delivery {
    fn over(self, core: &SporeCore, previous: Option<&Signed<Spore>>) -> SporeHosting {
        let same_spore = previous.is_some_and(|previous| previous.core() == core);
        let previous = previous.map(|previous| previous.hosting());
        let access = self
            .access
            .or(previous.map(|p| p.access))
            .unwrap_or(Access::Public);
        let (served, elsewhere): (Vec<_>, Vec<_>) = previous
            .into_iter()
            .flat_map(|p| p.dist.iter().cloned())
            .partition(is_served);
        // A place that names particular content does not have the new content.
        let elsewhere = elsewhere.into_iter().filter_map(|dist| match dist {
            dist if same_spore => Some(dist),
            SporeDist::Git { url, .. } => Some(SporeDist::Git { url, git_ref: None }),
            _ => None,
        });
        let mut dist = if self.dist.is_empty() {
            served
        } else {
            self.dist
        };
        if dist.is_empty() {
            dist.push(SporeDist::Archive {});
        }
        match self.git {
            Some(git) => {
                dist.push(git);
                dist.extend(elsewhere.filter(|dist| dist.kind() != "git"));
            }
            None => dist.extend(elsewhere),
        }
        SporeHosting {
            access,
            replicable: self
                .replicable
                .or(previous.map(|p| p.replicable))
                .unwrap_or(access == Access::Public),
            dist,
        }
    }
}

pub(super) fn is_served(dist: &SporeDist) -> bool {
    matches!(dist, SporeDist::Archive {} | SporeDist::Tree {})
}

/// What a release will be, before anything is signed.
struct Plan {
    core: SporeCore,
    scan: Scan,
    /// The site's present release in the same place.
    previous: Option<Signed<Spore>>,
}

/// Prepare a release. Doing this twice for the same source gives the same description, so
/// repeating a release does not make a new spore.
fn plan(site: &Site, source: &Path, key: &Key, parent: Option<CmnUri>) -> Result<Plan> {
    let draft = load_draft(source)?;
    let scan = crate::scan::scan(source, draft.tree_algorithm())?;
    let entry = site.require_entry()?;
    let previous = match (&draft.id, site.mycelium(&entry)?) {
        (Some(id), Some(mycelium)) => site.listed_spore(&mycelium, id)?,
        _ => None,
    };

    if let Some(published) = &previous {
        let origin = published
            .core()
            .bonds_of(&BondRelation::SpawnedFrom)
            .next()
            .map(|bond| bond.uri.clone());
        if parent.is_none() || parent == origin {
            let same = describe(
                draft.clone(),
                site,
                key,
                &scan.tree,
                published.core().updated_at_epoch_ms,
                origin,
            )?;
            if same == *published.core() {
                return Ok(Plan {
                    core: same,
                    scan,
                    previous,
                });
            }
        }
    }

    let origin = match (parent, &previous) {
        (Some(parent), _) => {
            parent.require(CmnUriKind::Spore)?;
            Some(parent)
        }
        (None, Some(previous)) => Some(previous.uri().clone()),
        (None, None) => Upstream::load(source)?.map(|upstream| upstream.spore.uri().clone()),
    };
    let updated_at = crate::git::last_commit_epoch_ms(source)
        .unwrap_or(scan.modified_at_epoch_ms)
        .min(crate::time::now_epoch_ms());
    let after_previous = previous
        .as_ref()
        .map_or(0, |previous| previous.core().updated_at_epoch_ms + 1);
    let core = describe(
        draft,
        site,
        key,
        &scan.tree,
        updated_at.max(after_previous),
        origin,
    )?;
    Ok(Plan {
        core,
        scan,
        previous,
    })
}

fn describe(
    draft: SporeDraft,
    site: &Site,
    key: &Key,
    tree: &Tree,
    updated_at_epoch_ms: u64,
    origin: Option<CmnUri>,
) -> Result<SporeCore> {
    Ok(draft.into_core(&site.domain, key, tree, updated_at_epoch_ms, origin)?)
}

/// The URI that the source of a spore would get if it were released now.
pub(super) fn future_uri(site: &Site, source: &Path) -> Result<CmnUri> {
    let identity = site.identity()?;
    let plan = plan(site, source, identity.key(), None)?;
    let hosting = Delivery::default().over(&plan.core, plan.previous.as_ref());
    let sealed = Signed::<Spore>::seal(&plan.core, &hosting, &identity.signer)?;
    Ok(sealed.uri().clone())
}

/// Sign the spore in a source directory and publish it on a site.
pub fn release(request: Release<'_>) -> Result<Value> {
    let site = request.site;
    let identity = site.identity()?;
    site.locked(|| {
        let plan = plan(site, &request.source, identity.key(), request.parent)?;
        let previous = plan.previous.as_ref();
        let hosting = request.delivery.over(&plan.core, previous);
        let sealed = Signed::<Spore>::seal(&plan.core, &hosting, &identity.signer)?;
        let hash = sealed.uri().require(CmnUriKind::Spore)?.clone();
        let published = site.spore(&hash)?;
        let status = match &published {
            Some(published) if published.raw() == sealed.raw() => "unchanged",
            Some(_) => "updated",
            None => "released",
        };
        let mut result = json!({
            "status": status,
            "cmn_url": sealed.uri(),
            "name": plan.core.name,
            "id": plan.core.id,
            "version": plan.core.version,
            "size_bytes": plan.core.size_bytes,
            "previous_cmn_url": previous.map(|p| p.uri()).filter(|uri| *uri != sealed.uri()),
            "dry_run": request.dry_run,
        });
        if request.dry_run {
            return Ok(result);
        }

        let source = |file: &TreeFile| plan.scan.sources[&file.path].clone();
        write_payloads(&site.dir, &hash, &plan.scan.tree, &hosting.dist, &source)?;
        if request.expanded {
            write_expanded(&site.dir, &hash, &plan.scan.tree, &source)?;
        }
        write_file(
            &site.dir.spore_path(&hash),
            pretty_json(sealed.raw()).as_bytes(),
            PUBLIC_FILE_MODE,
        )?;
        let replaced = previous.and_then(|p| p.uri().hash());
        let now = crate::time::now_epoch_ms();
        let publication = site.publish(&identity, now, |mycelium, endpoints| {
            let listing = listing(&plan.core, &hash);
            // The new release takes the place of the one it replaces.
            match mycelium
                .spores
                .iter_mut()
                .find(|entry| Some(&entry.hash) == replaced)
            {
                Some(entry) => *entry = listing,
                None => mycelium.list_spore(listing),
            }
            if request.expanded {
                offer_paths(endpoints);
            }
            Ok(())
        })?;
        result["spore_path"] = json!(site.dir.spore_path(&hash));
        result["mycelium_cmn_url"] = json!(publication.mycelium_uri);
        result["serial"] = publication.serial.into();
        Ok(result)
    })
}

/// The entry of a spore in a mycelium.
pub(crate) fn listing(core: &SporeCore, hash: &Hash) -> substrate::MyceliumSpore {
    substrate::MyceliumSpore {
        id: core.id.clone(),
        hash: hash.clone(),
        name: core.name.clone(),
        synopsis: Some(core.synopsis.clone()),
        extra: Default::default(),
    }
}

/// Announce that files are served under their own names too.
fn offer_paths(endpoints: &mut [Endpoint]) {
    for endpoint in endpoints {
        if let Endpoint::Tree { url, path_url, .. } = endpoint
            && path_url.is_none()
            && let Some(base) = url.strip_suffix("{hash}.json")
        {
            *path_url = Some(format!("{base}{{hash}}/{{path}}"));
        }
    }
}
