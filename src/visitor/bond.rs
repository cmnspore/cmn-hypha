//! `.cmn/bonds/`: the content of the spores that `spore.core.json` declares bonds to.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use substrate::{
    Bond, BondRelation, CmnUri, CmnUriKind, Hash, Signed, Spore, SporeCore, TreeFile,
    local_name::is_safe_local_path_segment, local_name::local_dir_name, pretty_json,
};

use super::require_verdicts;
use crate::content::Selection;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::files::{PUBLIC_FILE_MODE, read_optional, remove_dir, write_file};
use crate::session::Session;
use crate::workdir::{Staging, load_draft, notes_dir};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BondedSpore {
    cmn_url: CmnUri,
    hash: Hash,
    dir: String,
    relation: BondRelation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    name: String,
}

#[derive(Default, Serialize, Deserialize)]
struct BondIndex {
    bonds: Vec<BondedSpore>,
}

/// Bonds whose content is worth fetching: spores, except where this one came from.
fn wanted(bonds: &[Bond]) -> Vec<&Bond> {
    bonds
        .iter()
        .filter(|bond| !bond.relation.is_historical() && bond.uri.kind() == CmnUriKind::Spore)
        .collect()
}

fn bonds_dir(dir: &Path) -> PathBuf {
    dir.join(".cmn").join("bonds")
}

fn load_index(dir: &Path) -> Result<BondIndex> {
    let path = bonds_dir(dir).join("bonds.json");
    let damaged = |reason: String| {
        HyphaError::with_hint(
            ErrorCode::BondIndexDamaged,
            format!("{}: {reason}", path.display()),
            "remove the .cmn/bonds directory and run: hypha bond",
        )
    };
    let Some(bytes) = read_optional(&path).map_err(|e| damaged(e.message))? else {
        return Ok(BondIndex::default());
    };
    let index: BondIndex = serde_json::from_slice(&bytes).map_err(|e| damaged(e.to_string()))?;
    for bonded in &index.bonds {
        if !is_safe_local_path_segment(&bonded.dir) {
            return Err(damaged(format!("{:?} is not a directory name", bonded.dir)));
        }
    }
    Ok(index)
}

fn save_index(dir: &Path, index: &BondIndex) -> Result<()> {
    write_file(
        &bonds_dir(dir).join("bonds.json"),
        &serde_json::to_vec_pretty(index)?,
        PUBLIC_FILE_MODE,
    )
}

/// Fetch every bonded spore that is not there yet.
pub async fn bond(session: &Session<'_>, dir: &Path) -> Result<Value> {
    let draft = load_draft(dir)?;
    let bonds = wanted(&draft.bonds);
    let uris: Vec<CmnUri> = bonds.iter().map(|bond| bond.uri.clone()).collect();
    require_verdicts(session, &uris)?;

    let present = load_index(dir)?;
    let root = notes_dir(dir)?.join("bonds");
    let mut index = BondIndex::default();
    let mut used = BTreeSet::from(["bonds.json".to_owned()]);
    let mut results = Vec::new();
    for bond in bonds {
        let hash = bond.uri.require(CmnUriKind::Spore)?;
        let known = present
            .bonds
            .iter()
            .find(|known| known.hash == *hash && root.join(&known.dir).is_dir());
        if let Some(known) = known.filter(|known| used.insert(known.dir.clone())) {
            index.bonds.push(BondedSpore {
                cmn_url: bond.uri.clone(),
                relation: bond.relation.clone(),
                id: bond.id.clone(),
                ..known.clone()
            });
            results.push(json!({
                "cmn_url": bond.uri, "relation": bond.relation, "status": "present",
                "path": root.join(&known.dir),
            }));
            continue;
        }
        let spore = session.capsule::<SporeCore>(&bond.uri).await?;
        let core = spore.document().core();
        let tree = session
            .content(spore.document(), &Selection::default())
            .await?;
        let mut name = local_dir_name(
            bond.id.as_deref().or(core.id.as_deref()),
            Some(&core.name),
            hash,
        );
        if !used.insert(name.clone()) {
            name = hash.to_string();
            used.insert(name.clone());
        }
        let staging = Staging::new(&root)?;
        lay_out(session, &staging.path(), spore.document(), tree.files())?;
        staging.replace(&root.join(&name))?;
        results.push(json!({
            "cmn_url": bond.uri, "relation": bond.relation, "status": "fetched",
            "path": root.join(&name),
        }));
        index.bonds.push(BondedSpore {
            cmn_url: bond.uri.clone(),
            hash: hash.clone(),
            dir: name,
            relation: bond.relation.clone(),
            id: bond.id.clone(),
            name: core.name.clone(),
        });
    }
    // Directories of bonds that are gone stay until `bond --clean`, and so do their entries.
    index.bonds.extend(
        present
            .bonds
            .into_iter()
            .filter(|known| !used.contains(&known.dir)),
    );
    save_index(dir, &index)?;
    Ok(json!({ "path": root, "bonded": results }))
}

/// `spore.json` and `content/`, as used for bonds, absorbed spores, and reviews.
pub(super) fn lay_out<'a>(
    session: &Session<'_>,
    target: &Path,
    spore: &Signed<Spore>,
    files: impl IntoIterator<Item = &'a TreeFile>,
) -> Result<()> {
    write_file(
        &target.join("spore.json"),
        pretty_json(spore.raw()).as_bytes(),
        PUBLIC_FILE_MODE,
    )?;
    let content = target.join("content");
    std::fs::create_dir_all(&content).map_err(|e| HyphaError::io(&content, e))?;
    session.cache.materialize(files.into_iter(), &content)
}

/// Which declared bonds are fetched.
pub fn bond_status(dir: &Path) -> Result<Value> {
    let draft = load_draft(dir)?;
    let index = load_index(dir)?;
    let root = bonds_dir(dir);
    let bonds: Vec<Value> = draft
        .bonds
        .iter()
        .map(|bond| {
            let known = index.bonds.iter().find(|known| {
                Some(&known.hash) == bond.uri.hash() && root.join(&known.dir).is_dir()
            });
            let status = if wanted(std::slice::from_ref(bond)).is_empty() {
                "not_fetched_by_design"
            } else if known.is_some() {
                "present"
            } else {
                "missing"
            };
            json!({
                "cmn_url": bond.uri,
                "relation": bond.relation,
                "id": bond.id,
                "status": status,
                "path": known.map(|known| root.join(&known.dir)),
            })
        })
        .collect();
    Ok(json!({ "bonds": bonds }))
}

/// Remove fetched spores that are no longer declared.
pub fn bond_clean(dir: &Path) -> Result<Value> {
    let draft = load_draft(dir)?;
    let declared: BTreeSet<&str> = wanted(&draft.bonds)
        .iter()
        .filter_map(|bond| bond.uri.hash().map(Hash::as_str))
        .collect();
    let mut index = load_index(dir)?;
    let root = bonds_dir(dir);
    index
        .bonds
        .retain(|known| declared.contains(known.hash.as_str()) && root.join(&known.dir).is_dir());
    let keep: BTreeSet<&str> = index.bonds.iter().map(|known| known.dir.as_str()).collect();
    let mut removed = Vec::new();
    for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir && !keep.contains(name.as_str()) {
            remove_dir(&entry.path())?;
            removed.push(name);
        }
    }
    if root.is_dir() {
        save_index(dir, &index)?;
    }
    removed.sort();
    Ok(json!({ "removed": removed }))
}
