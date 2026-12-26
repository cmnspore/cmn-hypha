use agent_first_data::secret::SecretString;
use serde_json::{Value, json};
use substrate::{
    BondRelation, CmnUri, CmnUriKind, Domain, MyceliumCore, NoHosting, Signed, SporeCore, Taste,
    TasteCore, TasteVerdict, pretty_json,
};

use super::bond::lay_out;
use crate::content::Selection;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::files::{PUBLIC_FILE_MODE, write_file};
use crate::session::Session;
use crate::site::Site;
use crate::state::VerdictMemory;
use crate::workdir::Staging;

pub struct ReviewTaste<'a> {
    pub uri: &'a str,
    /// Which files to fetch.
    pub selection: Selection,
    /// Synapse to ask for the reports of others. None is asked by default.
    pub synapse: Option<&'a str>,
    pub synapse_token: Option<SecretString>,
}

pub struct RecordTaste<'a> {
    pub uri: &'a str,
    pub verdict: TasteVerdict,
    pub notes: Vec<String>,
    /// Domain to sign a public report as.
    pub domain: Option<&'a str>,
    /// Synapse to send the report to.
    pub synapse: Option<&'a str>,
    pub synapse_token: Option<SecretString>,
}

/// Bring a spore here for reading, outside of any working directory.
pub async fn review_taste(session: &Session<'_>, request: ReviewTaste<'_>) -> Result<Value> {
    let uri = CmnUri::parse(request.uri)?;
    let mut result = match uri.kind() {
        CmnUriKind::Spore => review_spore(session, &uri, &request.selection).await?,
        CmnUriKind::Domain => {
            session.domain(uri.domain()).await?;
            json!({ "cmn_url": uri })
        }
        CmnUriKind::Mycelium => {
            let mycelium = session.capsule::<MyceliumCore>(&uri).await?;
            json!({ "cmn_url": uri, "name": mycelium.document().core().name })
        }
        CmnUriKind::Taste => return Err(not_a_target(&uri)),
    };
    let own = session.state.verdict(&uri)?;
    result["taste"] = own.map_or(Value::Null, |own| {
        json!({
            "verdict": own.verdict,
            "notes": own.notes,
            "tasted_at_epoch_ms": own.tasted_at_epoch_ms,
        })
    });
    if request.synapse.is_some()
        && let CmnUriKind::Spore = uri.kind()
    {
        let (synapse, synapse_url) = session.synapse(request.synapse, request.synapse_token)?;
        let reports = synapse
            .spore_tastes(uri.require(CmnUriKind::Spore)?)
            .await?;
        // Claims of the index, as it sent them.
        result["remote_tastes"] = json!({
            "synapse_url": synapse_url,
            "counts": reports.counts,
            "tastes": reports.tastes,
        });
    }
    Ok(result)
}

async fn review_spore(session: &Session<'_>, uri: &CmnUri, selection: &Selection) -> Result<Value> {
    let spore = session.capsule::<SporeCore>(uri).await?;
    let core = spore.document().core();
    let tree = session.content(spore.document(), selection).await?;
    let review = session.cache.review_dir(uri.require(CmnUriKind::Spore)?);
    let staging = Staging::new(review.parent().unwrap_or(&review))?;
    let (chosen, skipped): (Vec<_>, Vec<_>) = tree
        .files()
        .iter()
        .partition(|file| selection.includes(file));
    lay_out(session, &staging.path(), spore.document(), chosen)?;
    staging.replace(&review)?;
    let parent = core.bonds_of(&BondRelation::SpawnedFrom).next();
    Ok(json!({
        "cmn_url": uri,
        "name": core.name,
        "synopsis": core.synopsis,
        "author_domain": core.domain,
        "trust": spore.trust(),
        "path": review.join("content"),
        "parent_cmn_url": parent.map(|bond| &bond.uri),
        "complete": skipped.is_empty(),
        "skipped_files": skipped.iter().map(|file| json!({
            "path": file.path,
            "size_bytes": file.size_bytes,
        })).collect::<Vec<_>>(),
    }))
}

/// Remember a verdict, and share it as a signed report if a domain and a Synapse are set.
///
/// The local verdict is what gates use. Failing to share it is reported, not an error.
pub async fn record_taste(session: &Session<'_>, request: RecordTaste<'_>) -> Result<Value> {
    let uri = CmnUri::parse(request.uri)?;
    let approves = matches!(
        request.verdict,
        TasteVerdict::Sweet | TasteVerdict::Fresh | TasteVerdict::Safe
    );
    match uri.kind() {
        CmnUriKind::Taste => return Err(not_a_target(&uri)),
        CmnUriKind::Spore if approves => {
            session.cache.path(&uri)?;
        }
        _ => {}
    }
    let verdict = VerdictMemory {
        cmn_url: uri.clone(),
        verdict: request.verdict,
        notes: request.notes,
        tasted_at_epoch_ms: crate::time::now_epoch_ms(),
    };
    session.state.record_verdict(&verdict)?;
    let mut result = json!({
        "cmn_url": uri,
        "verdict": verdict.verdict,
        "notes": verdict.notes,
        "tasted_at_epoch_ms": verdict.tasted_at_epoch_ms,
        "shared": false,
    });

    let defaults = &session.config.defaults;
    let domain = request
        .domain
        .or(defaults.taste.domain.as_deref())
        .or(defaults.domain.as_deref());
    let synapse = request
        .synapse
        .or(defaults.taste.synapse_domain.as_deref())
        .or(defaults.synapse_domain.as_deref());
    if let (Some(domain), Some(synapse)) = (domain, synapse) {
        match share(session, &verdict, domain, synapse, request.synapse_token).await {
            Ok((report, synapse_url)) => {
                result["shared"] = true.into();
                result["report_cmn_url"] = json!(report);
                result["synapse_url"] = synapse_url.into();
            }
            Err(error) => {
                session.warn(format!("the report was not shared: {error}"));
                result["share_error"] =
                    json!({ "code": error.code.as_str(), "message": error.message });
            }
        }
    }
    Ok(result)
}

async fn share(
    session: &Session<'_>,
    verdict: &VerdictMemory,
    domain: &str,
    synapse: &str,
    synapse_token: Option<SecretString>,
) -> Result<(CmnUri, String)> {
    let site = Site::new(Domain::parse(domain)?, None);
    let identity = site.identity()?;
    let core = TasteCore::new(
        site.domain.clone(),
        identity.key().clone(),
        verdict.cmn_url.clone(),
        verdict.verdict,
        verdict.notes.clone(),
        verdict.tasted_at_epoch_ms,
    );
    let report = Signed::<Taste>::seal(&core, &NoHosting::default(), &identity.signer)?;
    let hash = report.uri().require(CmnUriKind::Taste)?;
    write_file(
        &site.dir.taste_path(hash),
        pretty_json(report.raw()).as_bytes(),
        PUBLIC_FILE_MODE,
    )?;
    let (synapse, synapse_url) = session.synapse(Some(synapse), synapse_token)?;
    synapse.pulse(report.raw()).await?;
    Ok((report.uri().clone(), synapse_url))
}

fn not_a_target(uri: &CmnUri) -> HyphaError {
    HyphaError::new(
        ErrorCode::ArgumentInvalid,
        format!("{uri} is a taste report; taste a domain, spore, or mycelium"),
    )
}
