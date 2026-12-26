//! A working directory: its `spore.core.json`, and Hypha's notes in `.cmn`.
//!
//! `.cmn/upstream/` holds the signed spore the directory was made from. It is written by
//! `spawn` and `grow` only; publishing never touches it.

use std::path::{Path, PathBuf};

use serde_json::Value;
use substrate::{
    CheckedCapsule, Signed, Spore, SporeCore, SporeDraft, Tree, TreeListing, pretty_json,
};

use crate::error::{ErrorCode, HyphaError, Result};
use crate::files::{PUBLIC_FILE_MODE, atomic_write_file, write_file};
use crate::site::read_json;

pub const DRAFT_FILE: &str = "spore.core.json";

pub fn current_dir() -> Result<PathBuf> {
    Ok(std::env::current_dir()?)
}

pub fn draft_path(dir: &Path) -> PathBuf {
    dir.join(DRAFT_FILE)
}

/// Read and validate `spore.core.json`.
pub fn load_draft(dir: &Path) -> Result<SporeDraft> {
    try_load_draft(dir)?.ok_or_else(|| {
        HyphaError::with_hint(
            ErrorCode::DraftNotFound,
            format!("{} does not exist", draft_path(dir).display()),
            "go to the spore's directory, or run: hypha hatch --name NAME --synopsis TEXT",
        )
    })
}

pub fn try_load_draft(dir: &Path) -> Result<Option<SporeDraft>> {
    let path = draft_path(dir);
    let invalid = |message: String| {
        HyphaError::new(
            ErrorCode::DraftInvalid,
            format!("{}: {message}", path.display()),
        )
    };
    let Some(document) = read_json(&path).map_err(|e| invalid(e.message))? else {
        return Ok(None);
    };
    SporeDraft::from_value(&document)
        .map(Some)
        .map_err(|e| invalid(e.message().to_owned()))
}

/// Write `spore.core.json` if it is valid.
pub fn save_draft(dir: &Path, draft: &SporeDraft) -> Result<()> {
    let document = serde_json::to_value(draft)?;
    SporeDraft::from_value(&document)
        .map_err(|e| HyphaError::new(ErrorCode::DraftInvalid, e.message()))?;
    let path = draft_path(dir);
    // The temporary file must not become part of the content if the write is interrupted.
    atomic_write_file(
        &path,
        pretty_json(&document).as_bytes(),
        &notes_dir(dir)?,
        Some(PUBLIC_FILE_MODE),
    )
    .map_err(|e| HyphaError::io(&path, e))
}

/// `.cmn`, created on first use. What can be fetched again stays out of version control.
pub fn notes_dir(dir: &Path) -> Result<PathBuf> {
    let notes = dir.join(".cmn");
    let ignore = notes.join(".gitignore");
    if !ignore.exists() {
        write_file(
            &ignore,
            b"*\n!.gitignore\n!/upstream/\n!/upstream/*\n",
            PUBLIC_FILE_MODE,
        )?;
    }
    Ok(notes)
}

/// The spore a working directory was made from.
pub struct Upstream {
    pub spore: Signed<Spore>,
    pub tree: Tree,
}

impl Upstream {
    fn dir(root: &Path) -> PathBuf {
        root.join(".cmn").join("upstream")
    }

    pub fn load(root: &Path) -> Result<Option<Self>> {
        let dir = Self::dir(root);
        let Some(raw) = read_json(&dir.join("spore.json"))? else {
            return Ok(None);
        };
        let checked = CheckedCapsule::<SporeCore>::check(raw, None)
            .map_err(|e| HyphaError::from(e).context(".cmn/upstream/spore.json"))?;
        let spore = checked.document().clone();
        let listing: Value = read_json(&dir.join("tree.json"))?.unwrap_or(Value::Null);
        let tree = TreeListing::from_value(&listing)
            .and_then(|listing| listing.rebuild())
            .and_then(|tree| spore.core().verify_content(&tree).map(|()| tree))
            .map_err(|e| HyphaError::from(e).context(".cmn/upstream/tree.json"))?;
        Ok(Some(Self { spore, tree }))
    }

    pub fn require(root: &Path) -> Result<Self> {
        Self::load(root)?.ok_or_else(|| {
            HyphaError::with_hint(
                ErrorCode::UpstreamNotTracked,
                format!("{} tracks no upstream spore", root.display()),
                "run this in a directory made by: hypha spawn CMN_URL",
            )
        })
    }

    pub fn save(root: &Path, spore: &Signed<Spore>, tree: &Tree) -> Result<()> {
        notes_dir(root)?;
        let dir = Self::dir(root);
        write_file(
            &dir.join("tree.json"),
            pretty_json(&tree.listing()).as_bytes(),
            PUBLIC_FILE_MODE,
        )?;
        write_file(
            &dir.join("spore.json"),
            pretty_json(spore.raw()).as_bytes(),
            PUBLIC_FILE_MODE,
        )
    }
}

/// Files of `root` that differ from a tree: changed, missing, or added.
pub fn differences(root: &Path, tree: &Tree) -> Result<Vec<String>> {
    let scan = crate::scan::scan(root, tree.algorithm())?;
    let mut paths: Vec<String> = tree
        .files()
        .iter()
        .filter(|file| match scan.tree.file(&file.path) {
            Some(present) => present != *file,
            // The content may include files that its own .gitignore names.
            None => !matches_on_disk(root, file),
        })
        .map(|file| file.path.clone())
        .collect();
    paths.extend(
        scan.tree
            .files()
            .iter()
            .filter(|file| tree.file(&file.path).is_none())
            .map(|file| file.path.clone()),
    );
    paths.sort();
    Ok(paths)
}

fn matches_on_disk(root: &Path, file: &substrate::TreeFile) -> bool {
    std::fs::File::open(root.join(&file.path)).is_ok_and(|mut source| {
        let same_mode = source
            .metadata()
            .is_ok_and(|metadata| crate::scan::mode_of(&metadata) == file.mode);
        same_mode && substrate::Blob::read(&mut source).is_ok_and(|blob| blob == file.blob())
    })
}

/// A directory below `parent` in which something is prepared before it is moved into place.
/// It is removed when this is dropped.
pub struct Staging {
    holder: tempfile::TempDir,
}

impl Staging {
    pub fn new(parent: &Path) -> Result<Self> {
        std::fs::create_dir_all(parent).map_err(|e| HyphaError::io(parent, e))?;
        let holder = tempfile::Builder::new()
            .prefix(".hypha-")
            .tempdir_in(parent)
            .map_err(|e| HyphaError::io(parent, e))?;
        // The holder is private to this process; what is moved out has ordinary permissions.
        let staging = Self { holder };
        std::fs::create_dir(staging.path()).map_err(|e| HyphaError::io(&staging.path(), e))?;
        Ok(staging)
    }

    pub fn path(&self) -> PathBuf {
        self.holder.path().join("content")
    }

    /// Move the prepared directory to `target`, replacing what is there.
    pub fn replace(self, target: &Path) -> Result<()> {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| HyphaError::io(parent, e))?;
        }
        if target.exists() {
            let old = self.holder.path().join("replaced");
            std::fs::rename(target, &old).map_err(|e| HyphaError::io(target, e))?;
            return std::fs::rename(self.path(), target).map_err(|e| {
                let _ = std::fs::rename(&old, target);
                HyphaError::io(target, e)
            });
        }
        std::fs::rename(self.path(), target).map_err(|e| HyphaError::io(target, e))
    }
}
