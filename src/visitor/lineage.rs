use agent_first_data::secret::SecretString;
use serde_json::{Value, json};
use substrate::{BondDirection, BondRelation, CmnUri, CmnUriKind};

use crate::error::Result;
use crate::session::Session;

pub struct Lineage<'a> {
    pub uri: &'a str,
    pub direction: BondDirection,
    /// Follow only these relations. Empty means where spores come from.
    pub relations: Vec<BondRelation>,
    pub max_depth: u32,
    pub synapse: Option<&'a str>,
    pub synapse_token: Option<SecretString>,
}

/// Relations that say where content comes from.
pub(super) fn origins() -> Vec<BondRelation> {
    vec![BondRelation::SpawnedFrom, BondRelation::AbsorbedFrom]
}

/// Ask a Synapse for the graph around a spore. The answer is a claim of the index; use
/// `sense` to verify a spore in it.
pub async fn lineage(session: &Session<'_>, request: Lineage<'_>) -> Result<Value> {
    let uri = CmnUri::parse(request.uri)?;
    let hash = uri.require(CmnUriKind::Spore)?;
    let relations = if request.relations.is_empty() {
        origins()
    } else {
        request.relations
    };
    let (synapse, synapse_url) = session.synapse(request.synapse, request.synapse_token)?;
    let found = synapse
        .bonds(hash, request.direction, &relations, request.max_depth)
        .await?;
    let edges: Vec<Value> = found
        .edges
        .iter()
        .map(|edge| {
            json!({
                "from": edge.from,
                "relation": edge.relation,
                "to": edge.to,
                "depth": edge.depth,
            })
        })
        .collect();
    Ok(json!({
        "cmn_url": uri,
        "synapse_url": synapse_url,
        "relations": relations,
        "max_depth": request.max_depth,
        "truncated": found.truncated,
        "edges": edges,
        "spores": super::search::described(&found.spores),
    }))
}
