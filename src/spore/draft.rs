use std::path::Path;

use serde_json::{Map, Value};
use substrate::{Bond, BondRelation, CmnUri, Domain, SporeDraft};

use crate::error::{ErrorCode, HyphaError, Result};
use crate::workdir::{load_draft, save_draft, try_load_draft};

/// Members of `spore.core.json` to set. What is `None` or empty stays as it is.
#[derive(Default)]
pub struct Hatch {
    pub id: Option<String>,
    pub name: Option<String>,
    pub version: Option<String>,
    pub domain: Option<String>,
    pub synopsis: Option<String>,
    pub intent: Vec<String>,
    pub mutations: Vec<String>,
    pub license: Option<String>,
    pub entry: Option<String>,
    pub media_type: Option<String>,
}

/// Create or change `spore.core.json`. `default_domain` is for a new one.
pub fn hatch(dir: &Path, change: Hatch, default_domain: Option<&str>) -> Result<SporeDraft> {
    let mut draft = match try_load_draft(dir)? {
        Some(draft) => draft,
        None => {
            let (Some(name), Some(synopsis)) = (&change.name, &change.synopsis) else {
                return Err(HyphaError::new(
                    ErrorCode::ArgumentInvalid,
                    "a new spore needs --name and --synopsis",
                ));
            };
            let mut draft = SporeDraft::new(name, synopsis);
            draft.domain = default_domain.map(Domain::parse).transpose()?;
            draft
        }
    };
    if let Some(name) = change.name {
        draft.name = name;
    }
    if let Some(synopsis) = change.synopsis {
        draft.synopsis = synopsis;
    }
    if let Some(domain) = change.domain {
        draft.domain = Some(Domain::parse(&domain)?);
        // A key written here belonged to the previous domain; `release` fills it in.
        draft.key = None;
    }
    if change.id.is_some() {
        draft.id = change.id;
    }
    if change.version.is_some() {
        draft.version = change.version;
    }
    if change.license.is_some() {
        draft.license = change.license;
    }
    if !change.intent.is_empty() {
        draft.intent = change.intent;
    }
    if !change.mutations.is_empty() {
        draft.mutations = change.mutations;
    }
    if change.entry.is_some() || change.media_type.is_some() {
        let tree = draft.tree.get_or_insert_default();
        if change.entry.is_some() {
            tree.entry = change.entry;
        }
        if change.media_type.is_some() {
            tree.media_type = change.media_type;
        }
    }
    save_draft(dir, &draft)?;
    Ok(draft)
}

pub struct BondChange {
    pub uri: String,
    pub relation: Option<BondRelation>,
    pub id: Option<String>,
    pub reason: Option<String>,
    /// Replaces the parameters if not empty.
    pub with: Map<String, Value>,
}

/// Add a bond, or change the one with the same URI, or with the same relation and id.
pub fn bond_set(dir: &Path, change: BondChange) -> Result<SporeDraft> {
    let mut draft = load_draft(dir)?;
    let uri = CmnUri::parse(&change.uri)?;
    let by_uri = draft.bonds.iter().position(|bond| bond.uri == uri);
    let by_id = || {
        let (relation, id) = (change.relation.as_ref()?, change.id.as_ref()?);
        draft
            .bonds
            .iter()
            .position(|bond| bond.relation == *relation && bond.id.as_ref() == Some(id))
    };
    let index = match (by_uri.or_else(by_id), &change.relation) {
        (Some(index), _) => index,
        (None, Some(relation)) => {
            draft.bonds.push(Bond::new(relation.clone(), uri.clone()));
            draft.bonds.len() - 1
        }
        (None, None) => {
            return Err(HyphaError::new(
                ErrorCode::ArgumentInvalid,
                format!("there is no bond to {uri} yet; a new one needs --relation"),
            ));
        }
    };
    let bond = &mut draft.bonds[index];
    bond.uri = uri;
    if let Some(relation) = change.relation {
        bond.relation = relation;
    }
    if change.id.is_some() {
        bond.id = change.id;
    }
    if change.reason.is_some() {
        bond.reason = change.reason;
    }
    if !change.with.is_empty() {
        bond.with = Some(Value::Object(change.with));
    }
    save_draft(dir, &draft)?;
    Ok(draft)
}

/// Remove the bonds that match everything given.
pub fn bond_remove(
    dir: &Path,
    uri: Option<&str>,
    relation: Option<&BondRelation>,
) -> Result<SporeDraft> {
    let mut draft = load_draft(dir)?;
    let uri = uri.map(CmnUri::parse).transpose()?;
    let before = draft.bonds.len();
    draft.bonds.retain(|bond| {
        uri.as_ref().is_some_and(|uri| bond.uri != *uri)
            || relation.is_some_and(|relation| bond.relation != *relation)
    });
    if draft.bonds.len() == before {
        return Err(HyphaError::new(
            ErrorCode::BondNotFound,
            "spore.core.json has no such bond",
        ));
    }
    save_draft(dir, &draft)?;
    Ok(draft)
}

pub fn bond_clear(dir: &Path) -> Result<SporeDraft> {
    let mut draft = load_draft(dir)?;
    draft.bonds.clear();
    save_draft(dir, &draft)?;
    Ok(draft)
}
