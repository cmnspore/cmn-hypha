//! Fetched documents and files. Everything here can be fetched again, and everything read
//! from here is checked again.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use substrate::{Blob, BlobHasher, CmnUri, Domain, Hash, Tree, TreeFile, TreeListing};

use crate::config::HyphaConfig;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::files::{PUBLIC_FILE_MODE, dir_size, remove_dir, remove_file, write_file};
use crate::site::read_json;

/// The parts of the cache. A configured cache path may hold other things, which are
/// never touched.
const PARTS: [&str; 6] = ["domain", "object", "tree", "blob", "review", "tmp"];

pub struct Cache {
    root: PathBuf,
}

impl Cache {
    pub fn open(config: &HyphaConfig) -> Self {
        Self {
            root: match &config.cache.path {
                Some(path) => PathBuf::from(path),
                None => crate::config::hypha_dir().join("cache"),
            },
        }
    }

    // ── Documents ──────────────────────────────────────────────────────────

    fn domain_path(&self, domain: &Domain) -> PathBuf {
        self.root.join("domain").join(format!("{domain}.json"))
    }

    /// A stored `cmn.json` and when it was fetched. Anything unreadable is absent.
    pub fn domain_entry(&self, domain: &Domain) -> Option<(Value, u64)> {
        let stored = read_json(&self.domain_path(domain)).ok()??;
        let fetched_at = stored.get("fetched_at_epoch_ms")?.as_u64()?;
        Some((stored.get("document")?.clone(), fetched_at))
    }

    pub fn store_domain_entry(
        &self,
        domain: &Domain,
        document: &Value,
        now_epoch_ms: u64,
    ) -> Result<()> {
        let stored = json!({ "fetched_at_epoch_ms": now_epoch_ms, "document": document });
        write_file(
            &self.domain_path(domain),
            &serde_json::to_vec(&stored)?,
            PUBLIC_FILE_MODE,
        )
    }

    /// Hosts sign their own capsule around the same object, so the host is part of the path.
    fn object_path(&self, uri: &CmnUri) -> Option<PathBuf> {
        Some(
            self.root
                .join("object")
                .join(uri.domain().as_str())
                .join(format!("{}.json", uri.hash()?)),
        )
    }

    /// A stored document and how long ago it was fetched.
    pub fn object(&self, uri: &CmnUri) -> Option<(Value, Duration)> {
        let path = self.object_path(uri)?;
        let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
        let age = SystemTime::now().duration_since(modified).ok()?;
        Some((read_json(&path).ok()??, age))
    }

    pub fn store_object(&self, uri: &CmnUri, document: &Value) -> Result<()> {
        match self.object_path(uri) {
            Some(path) => write_file(&path, &serde_json::to_vec(document)?, PUBLIC_FILE_MODE),
            None => Ok(()),
        }
    }

    // ── Content ────────────────────────────────────────────────────────────

    fn tree_path(&self, hash: &Hash) -> PathBuf {
        self.root.join("tree").join(format!("{hash}.json"))
    }

    /// The file list of a tree, rebuilt from its listing.
    pub fn tree(&self, hash: &Hash) -> Option<Tree> {
        let listing = TreeListing::from_value(&read_json(&self.tree_path(hash)).ok()??).ok()?;
        listing.rebuild().ok().filter(|tree| tree.hash() == hash)
    }

    pub fn store_tree(&self, tree: &Tree) -> Result<()> {
        write_file(
            &self.tree_path(tree.hash()),
            &serde_json::to_vec(&tree.listing())?,
            PUBLIC_FILE_MODE,
        )
    }

    /// Where a stored file is. Check its hash when reading it.
    pub fn blob_path(&self, hash: &Hash) -> PathBuf {
        self.root.join("blob").join(hash.as_str())
    }

    /// Whether a file is stored. Its bytes are checked when they are copied out.
    pub fn has_blob(&self, blob: &Blob) -> bool {
        std::fs::metadata(self.blob_path(&blob.hash))
            .is_ok_and(|metadata| metadata.len() == blob.size_bytes)
    }

    pub fn new_blob(&self) -> Result<BlobWriter> {
        let dir = self.root.join("tmp");
        std::fs::create_dir_all(&dir).map_err(|e| HyphaError::io(&dir, e))?;
        Ok(BlobWriter {
            file: tempfile::NamedTempFile::new_in(&dir).map_err(|e| HyphaError::io(&dir, e))?,
            hasher: BlobHasher::new(),
        })
    }

    pub fn temporary_file(&self) -> Result<tempfile::NamedTempFile> {
        Ok(self.new_blob()?.file)
    }

    /// Store a file under the hash of its bytes.
    pub fn store_blob(&self, writer: BlobWriter) -> Result<Blob> {
        let blob = writer.hasher.finish();
        let path = self.blob_path(&blob.hash);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| HyphaError::io(dir, e))?;
        }
        writer
            .file
            .persist(&path)
            .map_err(|e| HyphaError::io(&path, e.error))?;
        Ok(blob)
    }

    /// Copy a file of a tree out of the cache, checking its bytes. A damaged file is
    /// removed, so that the next attempt fetches it again.
    pub fn copy_blob(&self, file: &TreeFile, mut output: impl Write) -> Result<()> {
        let path = self.blob_path(&file.hash);
        let mut source = std::fs::File::open(&path).map_err(|e| HyphaError::io(&path, e))?;
        // Cleaning by age looks at the modification time.
        let _ = source.set_modified(SystemTime::now());
        let mut hasher = BlobHasher::new();
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            let count = source
                .read(&mut buffer)
                .map_err(|e| HyphaError::io(&path, e))?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
            output.write_all(&buffer[..count])?;
        }
        file.blob().expect(&hasher.finish()).map_err(|error| {
            let _ = remove_file(&path);
            HyphaError::from(error).context(format!("cached copy of {}", file.path))
        })
    }

    /// Write files of a tree below `target`, which the caller made for this.
    pub fn materialize<'a>(
        &self,
        files: impl Iterator<Item = &'a TreeFile>,
        target: &Path,
    ) -> Result<()> {
        for file in files {
            let path = target.join(&file.path);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| HyphaError::io(dir, e))?;
            }
            let mut output = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|e| HyphaError::io(&path, e))?;
            self.copy_blob(file, &mut output)?;
            set_mode(&output, file).map_err(|e| HyphaError::io(&path, e))?;
        }
        Ok(())
    }

    /// Where the content of a spore is laid out for reading.
    pub fn review_dir(&self, spore: &Hash) -> PathBuf {
        self.root.join("review").join(spore.as_str())
    }

    // ── Commands ───────────────────────────────────────────────────────────

    /// `hypha cache list`
    pub fn list(&self) -> Result<Value> {
        let mut spores = Vec::new();
        for host in read_dir(&self.root.join("object"))? {
            for path in read_dir(&host)? {
                let Some(document) = read_json(&path).ok().flatten() else {
                    continue;
                };
                let text = |pointer: &str| document.pointer(pointer).and_then(Value::as_str);
                let Some(uri) = text("/capsule/uri").and_then(|uri| CmnUri::parse(uri).ok()) else {
                    continue;
                };
                if uri.kind() != substrate::CmnUriKind::Spore {
                    continue;
                }
                let tree = text("/capsule/core/tree/hash").and_then(|hash| Hash::parse(hash).ok());
                let complete = tree.and_then(|hash| self.tree(&hash)).is_some_and(|tree| {
                    tree.files().iter().all(|file| self.has_blob(&file.blob()))
                });
                spores.push(json!({
                    "cmn_url": uri,
                    "name": text("/capsule/core/name"),
                    "synopsis": text("/capsule/core/synopsis"),
                    "size_bytes": document.pointer("/capsule/core/size_bytes"),
                    "content_cached": complete,
                }));
            }
        }
        spores.sort_by_key(|spore| spore["cmn_url"].to_string());
        Ok(json!({
            "path": self.root,
            "cache_size_bytes": PARTS.iter().map(|part| dir_size(&self.root.join(part))).sum::<u64>(),
            "spores": spores,
        }))
    }

    /// `hypha cache clean`: remove everything, or what was not used for some time.
    /// Trust state and verdicts live elsewhere and stay.
    pub fn clean(&self, unused_for: Option<Duration>) -> Result<Value> {
        let before: u64 = PARTS
            .iter()
            .map(|part| dir_size(&self.root.join(part)))
            .sum();
        match unused_for {
            None => {
                for part in PARTS {
                    remove_dir(&self.root.join(part))?;
                }
            }
            Some(age) => {
                let limit = SystemTime::now()
                    .checked_sub(age)
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                let is_old = |path: &Path| {
                    std::fs::metadata(path)
                        .and_then(|metadata| metadata.modified())
                        .is_ok_and(|time| time < limit)
                };
                for part in ["domain", "tree", "blob", "tmp"] {
                    for path in read_dir(&self.root.join(part))? {
                        if is_old(&path) {
                            remove_file(&path)?;
                        }
                    }
                }
                for host in read_dir(&self.root.join("object"))? {
                    for path in read_dir(&host)? {
                        if is_old(&path) {
                            remove_file(&path)?;
                        }
                    }
                }
                for path in read_dir(&self.root.join("review"))? {
                    if is_old(&path) {
                        remove_dir(&path)?;
                    }
                }
            }
        }
        let after: u64 = PARTS
            .iter()
            .map(|part| dir_size(&self.root.join(part)))
            .sum();
        Ok(json!({
            "path": self.root,
            "removed_bytes": before.saturating_sub(after),
            "cache_size_bytes": after,
        }))
    }

    /// `hypha cache path`: where `hypha taste` laid out a spore.
    pub fn path(&self, uri: &CmnUri) -> Result<Value> {
        let hash = uri.require(substrate::CmnUriKind::Spore)?;
        let path = self.review_dir(hash);
        if !path.is_dir() {
            return Err(HyphaError::with_hint(
                ErrorCode::NotCached,
                format!("{uri} is not in the cache"),
                format!("run: hypha taste {uri}"),
            ));
        }
        Ok(json!({ "cmn_url": uri, "path": path }))
    }
}

/// A file on its way into the cache.
pub struct BlobWriter {
    file: tempfile::NamedTempFile,
    hasher: BlobHasher,
}

impl Write for BlobWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let count = self.file.write(bytes)?;
        self.hasher.update(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl BlobWriter {
    /// Check the bytes written so far against what was announced.
    pub fn expect(&self, expected: &Blob) -> Result<()> {
        Ok(expected.expect(&self.hasher.finish())?)
    }
}

/// Entries of a directory that may be absent.
fn read_dir(path: &Path) -> Result<Vec<PathBuf>> {
    match std::fs::read_dir(path) {
        Ok(entries) => entries
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<_>>()
            .map_err(|e| HyphaError::io(path, e)),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(Vec::new())
        }
        Err(e) => Err(HyphaError::io(path, e)),
    }
}

#[cfg(unix)]
fn set_mode(output: &std::fs::File, file: &TreeFile) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if file.mode.is_executable() {
        // Extend the mode the process's umask allowed for a new file.
        let mode = output.metadata()?.permissions().mode();
        output.set_permissions(std::fs::Permissions::from_mode(
            mode | ((mode & 0o444) >> 2),
        ))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_mode(_output: &std::fs::File, _file: &TreeFile) -> std::io::Result<()> {
    Ok(())
}
