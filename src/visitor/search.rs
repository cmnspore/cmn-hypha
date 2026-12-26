use agent_first_data::secret::SecretString;
use serde_json::{Value, json};
use substrate::client::synapse::{SearchQuery, SporeSummary};
use substrate::{BondRelation, CmnUri, Domain};

use crate::error::Result;
use crate::session::Session;

pub struct Search<'a> {
    pub text: &'a str,
    pub domain: Option<&'a str>,
    pub license: Option<&'a str>,
    pub bonds: Vec<(BondRelation, CmnUri)>,
    pub limit: u32,
    pub synapse: Option<&'a str>,
    pub synapse_token: Option<SecretString>,
}

/// Search the index of a Synapse. Results are claims of the index.
pub async fn search(session: &Session<'_>, request: Search<'_>) -> Result<Value> {
    let domain = request.domain.map(Domain::parse).transpose()?;
    let (synapse, synapse_url) = session.synapse(request.synapse, request.synapse_token)?;
    let results = synapse
        .search(&SearchQuery {
            text: request.text,
            domain: domain.as_ref(),
            license: request.license,
            bonds: &request.bonds,
            limit: Some(request.limit),
        })
        .await?;
    Ok(json!({
        "query": request.text,
        "synapse_url": synapse_url,
        "results": described(&results),
    }))
}

/// Summaries as Hypha prints them: a CMN URI is a `cmn_url`.
pub(crate) fn described(spores: &[SporeSummary]) -> Vec<Value> {
    spores
        .iter()
        .map(|spore| {
            json!({
                "cmn_url": spore.uri,
                "domain": spore.domain,
                "id": spore.id,
                "name": spore.name,
                "synopsis": spore.synopsis,
                "license": spore.license,
                "intent": spore.intent,
                "relevance": spore.relevance,
            })
        })
        .collect()
}
