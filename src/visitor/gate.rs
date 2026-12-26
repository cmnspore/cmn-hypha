//! The local policy for foreign code: review it before it enters a working directory.

use serde_json::json;
use substrate::{CmnUri, TasteVerdict};

use crate::error::{ErrorCode, HyphaError, Result};
use crate::session::Session;

/// Refuse content that has no verdict of this user, or a toxic one.
///
/// All spores are looked at first, so that the error lists everything there is to do.
/// The verdict belongs to the content hash: a mirror needs no second review. With
/// `CMN_SANDBOX=1` the user says that the environment is isolated and thrown away; then
/// only toxic content is refused.
pub fn require_verdicts(session: &Session<'_>, uris: &[CmnUri]) -> Result<()> {
    let mut blocked = Vec::new();
    let mut any_toxic = false;
    let sandbox = crate::env::var("CMN_SANDBOX").is_ok_and(|value| value == "1");
    for uri in uris {
        match session.state.verdict(uri)? {
            None if sandbox => session.warn(format!(
                "{uri} was not reviewed; allowed because CMN_SANDBOX=1"
            )),
            None => blocked.push(json!({ "cmn_url": uri, "verdict": null })),
            Some(memory) if memory.verdict == TasteVerdict::Toxic => {
                any_toxic = true;
                blocked.push(json!({
                    "cmn_url": uri,
                    "verdict": memory.verdict,
                    "notes": memory.notes,
                }));
            }
            Some(memory) if memory.verdict == TasteVerdict::Rotten => session.warn(format!(
                "{uri} has the verdict rotten{}",
                if memory.notes.is_empty() {
                    String::new()
                } else {
                    format!(": {}", memory.notes.join("; "))
                }
            )),
            Some(_) => {}
        }
    }
    if blocked.is_empty() {
        return Ok(());
    }
    let first = blocked[0]["cmn_url"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let error = if any_toxic {
        HyphaError::with_hint(
            ErrorCode::Toxic,
            "content was marked toxic",
            "do not use it; if the verdict was a mistake, record another one with: hypha taste CMN_URL --verdict VERDICT",
        )
    } else {
        HyphaError::with_hint(
            ErrorCode::NotTasted,
            "content was not reviewed yet",
            format!(
                "run: hypha taste {first}, read the files, then: hypha taste {first} --verdict VERDICT"
            ),
        )
    };
    Err(error.field("spores", blocked))
}
