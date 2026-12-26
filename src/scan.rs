//! Which files of a working directory belong to the published content.
//!
//! `.git` and `.cmn` never do, and neither does what the directory's own `.gitignore`
//! files exclude. This is a choice of the publisher's tool; the result is an exact list,
//! and receivers check exactly what is delivered.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use substrate::{Blob, FileMode, Tree, TreeBuilder};

use crate::error::{ErrorCode, HyphaError, Result};

/// Names that are never published, at any depth.
const NEVER_PUBLISHED: [&str; 2] = [".git", ".cmn"];

/// The content of a working directory.
pub struct Scan {
    pub tree: Tree,
    /// Where each file of the tree is, by its path in the tree.
    pub sources: BTreeMap<String, PathBuf>,
    /// The latest modification time of a file.
    pub modified_at_epoch_ms: u64,
}

/// Hash the publishable files below `root`.
pub fn scan(root: &Path, tree_algorithm: &str) -> Result<Scan> {
    let mut walk = Walk {
        root,
        ignores: Vec::new(),
        builder: TreeBuilder::new(tree_algorithm)?,
        sources: BTreeMap::new(),
        modified_at_epoch_ms: 0,
    };
    walk.directory(root)?;
    Ok(Scan {
        tree: walk.builder.finish()?,
        sources: walk.sources,
        modified_at_epoch_ms: walk.modified_at_epoch_ms,
    })
}

struct Walk<'a> {
    root: &'a Path,
    /// Matchers of the directories entered so far, outermost first.
    ignores: Vec<Gitignore>,
    builder: TreeBuilder,
    sources: BTreeMap<String, PathBuf>,
    modified_at_epoch_ms: u64,
}

impl Walk<'_> {
    fn directory(&mut self, dir: &Path) -> Result<()> {
        let entered = self.enter_gitignore(dir)?;
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .and_then(Iterator::collect::<std::io::Result<Vec<_>>>)
            .map_err(|e| HyphaError::io(dir, e))?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| HyphaError::io(&path, e))?;
            if NEVER_PUBLISHED
                .iter()
                .any(|name| entry.file_name() == *name)
                || self.is_ignored(&path, kind.is_dir())
            {
                continue;
            }
            if kind.is_dir() {
                self.directory(&path)?;
            } else if kind.is_file() {
                self.file(path)?;
            } else {
                let relative = path.strip_prefix(self.root).unwrap_or(&path);
                return Err(HyphaError::with_hint(
                    ErrorCode::SourceEntryUnsupported,
                    format!("{} is a link or a special file", relative.display()),
                    "replace it with a copy of the file, or exclude it in .gitignore",
                ));
            }
        }
        if entered {
            self.ignores.pop();
        }
        Ok(())
    }

    fn enter_gitignore(&mut self, dir: &Path) -> Result<bool> {
        let file = dir.join(".gitignore");
        if !file.is_file() {
            return Ok(false);
        }
        let mut builder = GitignoreBuilder::new(dir);
        // Publishing what a broken rule was meant to exclude could leak it.
        let failed = |e: ignore::Error| {
            HyphaError::new(ErrorCode::DraftInvalid, format!("{}: {e}", file.display()))
        };
        if let Some(error) = builder.add(&file) {
            return Err(failed(error));
        }
        self.ignores.push(builder.build().map_err(failed)?);
        Ok(true)
    }

    /// As in git, the last matching rule of the innermost file decides.
    fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        self.ignores
            .iter()
            .rev()
            .find_map(|rules| match rules.matched(path, is_dir) {
                Match::Ignore(_) => Some(true),
                Match::Whitelist(_) => Some(false),
                Match::None => None,
            })
            .unwrap_or(false)
    }

    fn file(&mut self, path: PathBuf) -> Result<()> {
        let relative = path.strip_prefix(self.root).unwrap_or(&path);
        let names: Option<Vec<&str>> = relative.iter().map(|name| name.to_str()).collect();
        let name = names
            .ok_or_else(|| {
                HyphaError::new(
                    ErrorCode::Protocol(substrate::ErrorCode::FilenameInvalid),
                    format!("{} is not UTF-8", relative.display()),
                )
            })?
            .join("/");
        let mut file = std::fs::File::open(&path).map_err(|e| HyphaError::io(&path, e))?;
        let metadata = file.metadata().map_err(|e| HyphaError::io(&path, e))?;
        let blob = Blob::read(&mut file).map_err(|e| e.context(path.display()))?;
        self.modified_at_epoch_ms = self.modified_at_epoch_ms.max(modified_ms(&metadata));
        self.builder.add_file(&name, mode_of(&metadata), blob)?;
        self.sources.insert(TreeBuilder::check_path(&name)?, path);
        Ok(())
    }
}

fn modified_ms(metadata: &std::fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

#[cfg(unix)]
pub(crate) fn mode_of(metadata: &std::fs::Metadata) -> FileMode {
    use std::os::unix::fs::PermissionsExt;
    FileMode::new(metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
pub(crate) fn mode_of(_metadata: &std::fs::Metadata) -> FileMode {
    FileMode::new(false)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use substrate::tree::TREE_BLAKE3_NFC;

    fn paths(root: &Path) -> Vec<String> {
        let scan = scan(root, TREE_BLAKE3_NFC).unwrap();
        scan.tree.files().iter().map(|f| f.path.clone()).collect()
    }

    fn write(root: &Path, path: &str, content: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn gitignore_applies_at_every_level() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(root, ".gitignore", "*.log\n/target/\n");
        write(root, "target/out", "x");
        write(root, "a.log", "x");
        write(root, "sub/.gitignore", "!keep.log\nlocal\n");
        write(root, "sub/keep.log", "x");
        write(root, "sub/drop.log", "x");
        write(root, "sub/local/file", "x");
        write(root, "sub/target/file", "x");
        write(root, ".git/config", "x");
        write(root, "sub/.cmn/state", "x");
        assert_eq!(
            paths(root),
            [
                ".gitignore",
                "sub/.gitignore",
                "sub/keep.log",
                "sub/target/file"
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_are_refused_unless_ignored() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(root, "file", "x");
        std::os::unix::fs::symlink("file", root.join("link")).unwrap();
        let error = scan(root, TREE_BLAKE3_NFC).err().unwrap();
        assert_eq!(error.code, ErrorCode::SourceEntryUnsupported);
        write(root, ".gitignore", "link\n");
        assert_eq!(paths(root), [".gitignore", "file"]);
    }
}
