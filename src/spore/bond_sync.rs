//! Make the bonds of one relation equal to a list.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use substrate::{Bond, BondRelation, CmnUri, Domain, local_name::is_safe_local_path_segment};

use crate::error::{ErrorCode, HyphaError, Result};
use crate::site::Site;
use crate::workdir::{load_draft, save_draft};

pub struct BondSync {
    pub relation: BondRelation,
    /// A JSON array of the bonds to have, in this order.
    pub spec: String,
    /// Domain of entries that name none.
    pub domain: Option<Domain>,
    /// Sites that are not in their usual place.
    pub sites: Vec<(Domain, String)>,
    /// Only compare.
    pub check: bool,
}

pub struct BondSyncOutcome {
    pub result: Value,
    /// Whether `spore.core.json` differs from the list. Only checking leaves it so.
    pub drift: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    #[serde(default)]
    uri: Option<CmnUri>,
    /// Domain that publishes the spore, to look up the URI.
    #[serde(default)]
    domain: Option<Domain>,
    /// Source directory of a spore that is not released yet. By default the directory
    /// next to this one that is named like the id.
    #[serde(default)]
    source: Option<PathBuf>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    with: Option<Value>,
}

pub fn bond_sync(dir: &Path, request: BondSync) -> Result<BondSyncOutcome> {
    let entries: Vec<Entry> = serde_json::from_str(&request.spec).map_err(|e| {
        HyphaError::with_hint(
            ErrorCode::BondSpecInvalid,
            e.to_string(),
            "the input is a JSON array of {id, uri?, domain?, source?, reason?, with?}",
        )
    })?;
    let mut desired = Vec::with_capacity(entries.len());
    for entry in entries {
        if entry.id.trim().is_empty() {
            return Err(HyphaError::new(
                ErrorCode::BondSpecInvalid,
                "an entry has an empty id",
            ));
        }
        let uri = match &entry.uri {
            Some(uri) => uri.clone(),
            None => resolve(dir, &entry, &request)?,
        };
        let mut bond = Bond::new(request.relation.clone(), uri);
        bond.id = Some(entry.id);
        bond.reason = entry.reason;
        bond.with = entry.with;
        desired.push(bond);
    }

    let mut draft = load_draft(dir)?;
    let change = reconcile(&draft.bonds, &request.relation, &desired)?;
    let drift = change.bonds != draft.bonds;
    let result = json!({
        "relation": request.relation,
        "drift": drift,
        "written": drift && !request.check,
        "reordered": drift && change.added.is_empty() && change.updated.is_empty()
            && change.removed.is_empty(),
        "added": change.added,
        "updated": change.updated,
        "removed": change.removed,
        "unchanged": change.unchanged,
    });
    if drift && !request.check {
        draft.bonds = change.bonds;
        save_draft(dir, &draft)?;
    }
    Ok(BondSyncOutcome {
        result,
        drift: drift && request.check,
    })
}

/// Find the URI of an entry: what its site lists now, else what its source would become.
///
/// Both read the present state, so release all spores first and sync afterwards.
fn resolve(dir: &Path, entry: &Entry, request: &BondSync) -> Result<CmnUri> {
    let id = &entry.id;
    let domain = entry
        .domain
        .as_ref()
        .or(request.domain.as_ref())
        .ok_or_else(|| {
            HyphaError::with_hint(
                ErrorCode::DomainRequired,
                format!("the entry {id:?} has neither uri nor domain"),
                "pass --domain, or give the entry a domain or uri",
            )
        })?;
    let path = request
        .sites
        .iter()
        .find(|(named, _)| named == domain)
        .map(|(_, path)| path.as_str());
    let site = Site::new(domain.clone(), path);
    if let Some(mycelium) = site.mycelium(&site.require_entry()?)?
        && let Some(spore) = site.listed_spore(&mycelium, id)?
    {
        return Ok(spore.uri().clone());
    }

    let source = match &entry.source {
        Some(source) => Some(dir.join(source)),
        // An id is free text; only a plain name can be a directory next to this one.
        None if is_safe_local_path_segment(id) => std::path::absolute(dir)?
            .parent()
            .map(|parent| parent.join(id)),
        None => None,
    };
    let source = source
        .filter(|source| crate::workdir::draft_path(source).is_file())
        .ok_or_else(|| {
            HyphaError::with_hint(
                ErrorCode::BondUnresolved,
                format!("{domain} lists no spore {id:?}, and its source was not found"),
                "release it first, or give the entry a uri or source",
            )
        })?;
    super::release::future_uri(&site, &source).map_err(|e| e.context(source.display()))
}

struct Change<'a> {
    bonds: Vec<Bond>,
    added: Vec<&'a Bond>,
    updated: Vec<&'a Bond>,
    unchanged: Vec<&'a Bond>,
    removed: Vec<&'a Bond>,
}

/// Replace the bonds of one relation by `desired`, in one group where the first of them
/// was, or at the end. Bonds of other relations keep their order.
fn reconcile<'a>(
    existing: &'a [Bond],
    relation: &BondRelation,
    desired: &'a [Bond],
) -> Result<Change<'a>> {
    for (index, bond) in desired.iter().enumerate() {
        if let Some(other) = existing
            .iter()
            .find(|other| other.relation != *relation && other.uri == bond.uri)
        {
            return Err(HyphaError::with_hint(
                ErrorCode::BondConflict,
                format!(
                    "{} already belongs to a bond with the relation {}",
                    bond.uri,
                    other.relation.as_str()
                ),
                "remove that bond first, or use another URI",
            ));
        }
        if desired[..index].iter().any(|other| other.uri == bond.uri) {
            return Err(HyphaError::new(
                ErrorCode::BondSpecInvalid,
                format!("{} is listed more than once", bond.uri),
            ));
        }
    }

    let mut own: Vec<&Bond> = existing
        .iter()
        .filter(|bond| bond.relation == *relation)
        .collect();
    let (mut added, mut updated, mut unchanged) = (Vec::new(), Vec::new(), Vec::new());
    for bond in desired {
        let found = own
            .iter()
            .position(|other| other.uri == bond.uri)
            .or_else(|| own.iter().position(|other| other.id == bond.id));
        match found.map(|index| own.remove(index)) {
            None => added.push(bond),
            Some(other) if other == bond => unchanged.push(bond),
            Some(_) => updated.push(bond),
        }
    }

    let first = existing
        .iter()
        .position(|bond| bond.relation == *relation)
        .unwrap_or(existing.len());
    let others = |bonds: &'a [Bond]| {
        bonds
            .iter()
            .filter(|bond| bond.relation != *relation)
            .cloned()
    };
    let bonds = others(&existing[..first])
        .chain(desired.iter().cloned())
        .chain(others(&existing[first..]))
        .collect();
    Ok(Change {
        bonds,
        added,
        updated,
        unchanged,
        removed: own,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use substrate::Hash;

    fn bond(relation: BondRelation, name: &str) -> Bond {
        let domain = Domain::parse("example.com").unwrap();
        let mut bond = Bond::new(relation, CmnUri::spore(domain, Hash::of(name.as_bytes())));
        bond.id = Some(name.trim_end_matches(char::is_numeric).to_owned());
        bond
    }

    #[test]
    fn group_stays_in_place_and_others_are_untouched() {
        let existing = [
            bond(BondRelation::DependsOn, "x"),
            bond(BondRelation::Follows, "a1"),
            bond(BondRelation::DependsOn, "y"),
            bond(BondRelation::Follows, "gone"),
        ];
        let desired = [
            bond(BondRelation::Follows, "new"),
            bond(BondRelation::Follows, "a2"),
        ];
        let change = reconcile(&existing, &BondRelation::Follows, &desired).unwrap();
        assert_eq!(
            change.bonds,
            [
                existing[0].clone(),
                desired[0].clone(),
                desired[1].clone(),
                existing[2].clone()
            ]
        );
        assert_eq!(change.added, [&desired[0]]);
        assert_eq!(change.updated, [&desired[1]]);
        assert_eq!(change.removed, [&existing[3]]);

        let again = reconcile(&change.bonds, &BondRelation::Follows, &desired).unwrap();
        assert_eq!(again.bonds, change.bonds);
        assert_eq!(again.unchanged.len(), 2);
    }

    #[test]
    fn uri_of_another_relation_is_a_conflict() {
        let existing = [bond(BondRelation::DependsOn, "x")];
        let desired = [bond(BondRelation::Follows, "x")];
        let error = reconcile(&existing, &BondRelation::Follows, &desired)
            .err()
            .unwrap();
        assert_eq!(error.code, ErrorCode::BondConflict);
    }
}
