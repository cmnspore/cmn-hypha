use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use substrate::{CmnUri, SporeCore, local_name::local_dir_name};

use super::{bond, require_verdicts};
use crate::content::Selection;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::session::Session;
use crate::workdir::{Staging, Upstream};

pub struct Spawn<'a> {
    pub uri: &'a str,
    pub directory: Option<&'a str>,
    /// Start a git repository.
    pub git: bool,
    /// Fetch the spore's bonds too.
    pub bond: bool,
}

/// Make a working copy of a spore.
pub async fn spawn(session: &Session<'_>, request: Spawn<'_>) -> Result<Value> {
    let uri = CmnUri::parse(request.uri)?;
    let hash = uri.require(substrate::CmnUriKind::Spore)?.clone();
    require_verdicts(session, std::slice::from_ref(&uri))?;

    let spore = session.capsule::<SporeCore>(&uri).await?;
    let core = spore.document().core();
    let target = match request.directory {
        Some(directory) => PathBuf::from(directory),
        None => crate::workdir::current_dir()?.join(local_dir_name(
            core.id.as_deref(),
            Some(&core.name),
            &hash,
        )),
    };
    check_free(&target)?;

    let tree = session
        .content(spore.document(), &Selection::default())
        .await?;
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let staging = Staging::new(parent)?;
    session
        .cache
        .materialize(tree.files().iter(), &staging.path())?;
    Upstream::save(&staging.path(), spore.document(), &tree)?;
    if request.git {
        crate::git::init_with_commit(&staging.path(), &format!("Spawn {uri}"))?;
    }
    check_free(&target)?;
    staging.replace(&target)?;

    let bonded = if request.bond {
        Some(bond(session, &target).await.map_err(|error| {
            let message = format!("{} is ready, but its bonds are not", target.display());
            error.context(message)
        })?)
    } else {
        None
    };
    Ok(json!({
        "cmn_url": uri,
        "name": core.name,
        "path": target,
        "trust": spore.trust(),
        "vcs": request.git.then_some("git"),
        "bonds": bonded.map(|result| result["bonded"].clone()),
    }))
}

fn check_free(target: &Path) -> Result<()> {
    let free = match std::fs::read_dir(target) {
        Ok(mut entries) => entries.next().is_none(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if free {
        return Ok(());
    }
    Err(HyphaError::with_hint(
        ErrorCode::DirectoryExists,
        format!("{} already exists", target.display()),
        "pass another DIRECTORY",
    ))
}
