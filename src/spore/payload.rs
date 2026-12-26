//! The files behind the `archive` and `tree` endpoints of a site.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::PathBuf;

use substrate::archive::ArchiveWriter;
use substrate::{BlobHasher, Hash, SporeDist, Tree, TreeFile, TreeListing, pretty_json};

use crate::error::{HyphaError, Result};
use crate::files::{PUBLIC_FILE_MODE, remove_dir, remove_file, write_file, write_stream};
use crate::site::{SiteDir, read_json};

const COMPRESSION_LEVEL: i32 = 19;

/// Where the bytes of a file are.
pub(super) type Source<'a> = &'a dyn Fn(&TreeFile) -> PathBuf;

/// Write what the hosting of a spore promises. Everything is hashed again on the way, so
/// that a file changed after the scan cannot be published under the old hash.
pub(super) fn write_payloads(
    site: &SiteDir,
    hash: &Hash,
    tree: &Tree,
    dist: &[SporeDist],
    source: Source<'_>,
) -> Result<()> {
    for way in dist {
        match way {
            SporeDist::Archive {} => write_archive(site, hash, tree, source)?,
            SporeDist::Tree {} => write_tree(site, hash, tree, source)?,
            _ => {}
        }
    }
    Ok(())
}

fn write_archive(site: &SiteDir, hash: &Hash, tree: &Tree, source: Source<'_>) -> Result<()> {
    let path = site.archive_path(hash);
    if path.is_file() {
        return Ok(());
    }
    write_stream(&path, PUBLIC_FILE_MODE, |out| {
        let mut archive = ArchiveWriter::new(std::io::BufWriter::new(out), COMPRESSION_LEVEL)?;
        for file in tree.files() {
            let mut input = Checked::open(file, source)?;
            archive.add_file(&file.path, file.mode, file.size_bytes, &mut input)?;
            input.finish()?;
        }
        archive.finish()?.flush()?;
        Ok(())
    })
}

/// Files that the site already has are not written again.
fn write_tree(site: &SiteDir, hash: &Hash, tree: &Tree, source: Source<'_>) -> Result<()> {
    for file in tree.files() {
        let path = site.blob_path(&file.hash);
        if std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() == file.size_bytes) {
            continue;
        }
        write_stream(&path, PUBLIC_FILE_MODE, |out| copy(file, source, out))?;
    }
    write_file(
        &site.tree_path(hash),
        pretty_json(&tree.listing()).as_bytes(),
        PUBLIC_FILE_MODE,
    )
}

/// Write the files under their own names, for people who browse and for web servers that
/// serve them directly.
pub(super) fn write_expanded(
    site: &SiteDir,
    hash: &Hash,
    tree: &Tree,
    source: Source<'_>,
) -> Result<()> {
    let root = site.tree_files_path(hash);
    for file in tree.files() {
        let path = root.join(&file.path);
        if std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() == file.size_bytes) {
            continue;
        }
        write_stream(&path, PUBLIC_FILE_MODE, |out| copy(file, source, out))?;
    }
    Ok(())
}

fn copy(file: &TreeFile, source: Source<'_>, out: &mut std::fs::File) -> Result<()> {
    let mut input = Checked::open(file, source)?;
    std::io::copy(&mut input, out)?;
    input.finish()
}

/// Hashes what is read and compares it with the tree at the end.
struct Checked<'a> {
    file: &'a TreeFile,
    input: std::fs::File,
    hasher: BlobHasher,
}

impl<'a> Checked<'a> {
    fn open(file: &'a TreeFile, source: Source<'_>) -> Result<Self> {
        let path = source(file);
        Ok(Self {
            file,
            input: std::fs::File::open(&path).map_err(|e| HyphaError::io(&path, e))?,
            hasher: BlobHasher::new(),
        })
    }

    fn finish(self) -> Result<()> {
        self.file.blob().expect(&self.hasher.finish()).map_err(|e| {
            HyphaError::from(e).context(format!("{} changed while it was read", self.file.path))
        })
    }
}

impl Read for Checked<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.input.read(buffer)?;
        self.hasher.update(&buffer[..count]);
        Ok(count)
    }
}

/// Remove the published files of a spore, and blobs that no other spore needs.
pub(crate) fn purge(site: &SiteDir, hash: &Hash) -> Result<Vec<PathBuf>> {
    let mut removed = Vec::new();
    for path in [
        site.spore_path(hash),
        site.archive_path(hash),
        site.tree_path(hash),
    ] {
        if remove_file(&path)? {
            removed.push(path);
        }
    }
    let expanded = site.tree_files_path(hash);
    if expanded.is_dir() {
        remove_dir(&expanded)?;
        removed.push(expanded);
    }
    removed.extend(prune_blobs(site)?);
    Ok(removed)
}

/// Remove blobs that no published tree lists.
pub fn prune_blobs(site: &SiteDir) -> Result<Vec<PathBuf>> {
    let Some(blobs) = site.blob_path(&Hash::of(b"")).parent().map(PathBuf::from) else {
        return Ok(Vec::new());
    };
    let trees = site.public.join("cmn").join("tree");
    let mut used = BTreeSet::new();
    for entry in std::fs::read_dir(trees).into_iter().flatten() {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
            && let Some(listing) = read_json(&path)?
        {
            // An unreadable list stops the cleanup: its files would seem unused.
            let tree = TreeListing::from_value(&listing)?.rebuild()?;
            used.extend(tree.files().iter().map(|file| file.hash.to_string()));
        }
    }
    let mut removed = Vec::new();
    for entry in std::fs::read_dir(blobs).into_iter().flatten() {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(name) = name.to_str()
            && Hash::parse(name).is_ok()
            && !used.contains(name)
        {
            remove_file(&entry.path())?;
            removed.push(entry.path());
        }
    }
    Ok(removed)
}
