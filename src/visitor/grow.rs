use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use substrate::{CmnUri, CmnUriKind, SporeCore, Tree};

use super::{bond, require_verdicts};
use crate::content::Selection;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::session::Session;
use crate::workdir::{Staging, Upstream, differences, notes_dir};

/// Switch an unmodified working copy to another spore, usually a newer release.
///
/// The target is the caller's choice. No index and no order of versions decides it.
pub async fn grow(session: &Session<'_>, dir: &Path, uri: &str, with_bonds: bool) -> Result<Value> {
    let target = CmnUri::parse(uri)?;
    target.require(CmnUriKind::Spore)?;
    let upstream = Upstream::require(dir)?;
    let previous = upstream.spore.uri().clone();
    if previous.same_object(&target) {
        return Ok(json!({ "status": "unchanged", "cmn_url": target, "path": dir }));
    }

    let modified = differences(dir, &upstream.tree)?;
    if !modified.is_empty() {
        return Err(HyphaError::with_hint(
            ErrorCode::LocalModified,
            format!("{} files differ from {previous}", modified.len()),
            format!("merge the changes instead: hypha absorb {target}"),
        )
        .field("paths", modified));
    }

    require_verdicts(session, std::slice::from_ref(&target))?;
    let spore = session.capsule::<SporeCore>(&target).await?;
    let tree = session
        .content(spore.document(), &Selection::default())
        .await?;
    let changed = switch(session, dir, &upstream.tree, &tree)?;
    Upstream::save(dir, spore.document(), &tree)?;

    let bonded = if with_bonds {
        Some(bond(session, dir).await?)
    } else {
        None
    };
    Ok(json!({
        "status": "updated",
        "cmn_url": target,
        "previous_cmn_url": previous,
        "path": dir,
        "changed_paths": changed,
        "trust": spore.trust(),
        "bonds": bonded.map(|result| result["bonded"].clone()),
    }))
}

/// Replace the files of `old` with those of `new`. If anything fails, everything goes back.
fn switch(session: &Session<'_>, dir: &Path, old: &Tree, new: &Tree) -> Result<Vec<String>> {
    let removed = old
        .files()
        .iter()
        .filter(|file| new.file(&file.path) != Some(file));
    let written: Vec<_> = new
        .files()
        .iter()
        .filter(|file| old.file(&file.path) != Some(file))
        .collect();

    // A new file may meet a local one that .gitignore kept out of the comparison.
    let conflicts: Vec<String> = written
        .iter()
        .filter(|file| old.file(&file.path).is_none() && dir.join(&file.path).exists())
        .map(|file| file.path.clone())
        .collect();
    if !conflicts.is_empty() {
        return Err(HyphaError::with_hint(
            ErrorCode::LocalModified,
            "new files would replace local files that .gitignore excludes",
            "move them away and run the command again",
        )
        .field("paths", conflicts));
    }

    let staging = Staging::new(&notes_dir(dir)?)?;
    session
        .cache
        .materialize(written.iter().copied(), &staging.path())?;
    let backup = Staging::new(&notes_dir(dir)?)?;

    let mut moves = Moves::default();
    let mut paths = Vec::new();
    let outcome: Result<()> = (|| {
        for file in removed {
            moves.rename(dir.join(&file.path), backup.path().join(&file.path))?;
            paths.push(file.path.clone());
        }
        for file in &written {
            // A directory of the old tree may be a file in the new one.
            remove_empty_dirs(dir, &file.path);
            moves.rename(staging.path().join(&file.path), dir.join(&file.path))?;
            paths.push(file.path.clone());
        }
        Ok(())
    })();
    if let Err(error) = outcome {
        moves.undo();
        return Err(error);
    }
    for file in old.files() {
        if let Some(parent) = Path::new(&file.path).parent() {
            prune_upwards(dir, parent);
        }
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}

/// Renames that can be taken back.
#[derive(Default)]
struct Moves(Vec<(PathBuf, PathBuf)>);

impl Moves {
    fn rename(&mut self, from: PathBuf, to: PathBuf) -> Result<()> {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| HyphaError::io(parent, e))?;
        }
        std::fs::rename(&from, &to).map_err(|e| HyphaError::io(&to, e))?;
        self.0.push((from, to));
        Ok(())
    }

    fn undo(self) {
        for (from, to) in self.0.into_iter().rev() {
            if let Some(parent) = from.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::rename(to, from);
        }
    }
}

/// Remove `dir/path` if it is a directory without files.
fn remove_empty_dirs(dir: &Path, path: &str) {
    fn remove(path: &Path) {
        for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                remove(&entry.path());
            }
        }
        // Fails, as it should, if anything is left.
        let _ = std::fs::remove_dir(path);
    }
    let target = dir.join(path);
    if target.is_dir() {
        remove(&target);
    }
}

/// Remove directories that became empty, from `relative` up to but not including `root`.
fn prune_upwards(root: &Path, relative: &Path) {
    let mut current = relative;
    while !current.as_os_str().is_empty() {
        if std::fs::remove_dir(root.join(current)).is_err() {
            break;
        }
        match current.parent() {
            Some(parent) => current = parent,
            None => break,
        }
    }
}
