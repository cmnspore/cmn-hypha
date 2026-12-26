//! Getting the files of a spore.
//!
//! Files enter the cache under the hash of their bytes, and a tree counts as present only
//! after it matched the signed hash and size. Nothing is written to a destination before.

use std::path::Path;

use futures_util::{StreamExt, TryStreamExt};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use substrate::archive::{ArchiveLimits, TAR_ZSTD, unpack};
use substrate::client::{self, Credential};
use substrate::{
    Blob, DomainCore, ErrorCode as Protocol, Hash, Signed, Spore, SporeDist, Tree, TreeFile,
};

use crate::cache::Cache;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::session::Session;
use crate::sink::HyphaEvent;

const PARALLEL_DOWNLOADS: usize = 8;
/// Above this size, a tree is fetched file by file if the host offers it, so that files
/// already in the cache are not transferred again.
const PREFER_TREE_ABOVE_BYTES: u64 = 16 * 1024 * 1024;

/// Which files of a spore to get. Everything by default.
#[derive(Debug, Default)]
pub struct Selection {
    /// A path is wanted if these rules match it.
    paths: Option<Gitignore>,
    max_file_size_bytes: Option<u64>,
}

impl Selection {
    /// `patterns` are written like lines of a `.gitignore`: `src/`, `*.rs`, `!vendor/`.
    pub fn new(patterns: &[String], max_file_size_bytes: Option<u64>) -> Result<Self> {
        let paths = if patterns.is_empty() {
            None
        } else {
            let invalid = |e: ignore::Error| {
                HyphaError::new(ErrorCode::ArgumentInvalid, format!("--path: {e}"))
            };
            let mut builder = GitignoreBuilder::new("");
            for pattern in patterns {
                builder.add_line(None, pattern).map_err(invalid)?;
            }
            Some(builder.build().map_err(invalid)?)
        };
        Ok(Self {
            paths,
            max_file_size_bytes,
        })
    }

    pub fn is_everything(&self) -> bool {
        self.paths.is_none() && self.max_file_size_bytes.is_none()
    }

    pub fn includes(&self, file: &TreeFile) -> bool {
        let path = Path::new(&file.path);
        self.max_file_size_bytes
            .is_none_or(|limit| file.size_bytes <= limit)
            && self
                .paths
                .as_ref()
                .is_none_or(|paths| paths.matched_path_or_any_parents(path, false).is_ignore())
    }
}

impl Session<'_> {
    /// Bring the selected files of a verified spore into the cache, and return its tree.
    pub async fn content(&self, spore: &Signed<Spore>, selection: &Selection) -> Result<Tree> {
        let core = spore.core();
        self.check_size(core.size_bytes)?;
        let present = |tree: &Tree| {
            tree.files()
                .iter()
                .filter(|file| selection.includes(file))
                .all(|file| self.cache.has_blob(&file.blob()))
        };
        if let Some(tree) = self.cache.tree(&core.tree.hash)
            && core.verify_content(&tree).is_ok()
        {
            self.check_paths(&tree)?;
            if present(&tree) {
                return Ok(tree);
            }
        }

        let offers = |kind: &str| spore.hosting().dist.iter().any(|dist| dist.kind() == kind);
        let tree_first = !selection.is_everything() || core.size_bytes > PREFER_TREE_ABOVE_BYTES;
        let mut ways: Vec<&str> = spore
            .hosting()
            .dist
            .iter()
            .filter(|dist| matches!(dist, SporeDist::Archive {} | SporeDist::Tree {}))
            .map(SporeDist::kind)
            .collect();
        if tree_first && offers("tree") {
            ways.sort_by_key(|kind| *kind != "tree");
        }
        ways.dedup();

        let host = self.domain(spore.uri().domain()).await?;
        let credential = self.credential(spore.uri().domain())?;
        let mut reported: Option<HyphaError> = None;
        for way in ways {
            let outcome = if way == "tree" {
                self.fetch_tree(spore, host.core(), credential.as_ref(), selection)
                    .await
            } else {
                self.fetch_archive(spore, host.core(), credential.as_ref())
                    .await
            };
            match outcome {
                Ok(tree) => return Ok(tree),
                Err(error) if is_policy(&error) => return Err(error),
                Err(error) => {
                    self.warn(format!("{way} delivery of {}: {error}", spore.uri()));
                    let asks_for_access = [
                        Protocol::HttpAuthenticationRequired,
                        Protocol::HttpPaymentRequired,
                        Protocol::HttpForbidden,
                    ]
                    .iter()
                    .any(|code| error.is_protocol(*code));
                    if reported.is_none() || asks_for_access {
                        reported = Some(error);
                    }
                }
            }
        }
        Err(reported.unwrap_or_else(|| {
            let kinds: Vec<&str> = spore.hosting().dist.iter().map(SporeDist::kind).collect();
            HyphaError::new(
                ErrorCode::DeliveryUnavailable,
                format!(
                    "{} is offered as {kinds:?}; hypha fetches archive and tree",
                    spore.uri()
                ),
            )
        }))
    }

    fn check_size(&self, size_bytes: u64) -> Result<()> {
        let limit = self.config.cache.spore_max_content_bytes;
        if size_bytes > limit {
            return Err(too_large(
                format!("the content has {size_bytes} bytes, the limit is {limit}"),
                "cache.spore_max_content_bytes",
            ));
        }
        Ok(())
    }

    /// Apply local policy to the paths of received content.
    fn check_paths(&self, tree: &Tree) -> Result<()> {
        let limit = self.config.cache.spore_max_files;
        if tree.files().len() as u64 > limit {
            return Err(too_large(
                format!(
                    "the content has {} files, the limit is {limit}",
                    tree.files().len()
                ),
                "cache.spore_max_files",
            ));
        }
        let rejected: Vec<String> = self
            .config
            .cache
            .spore_reject_path_components
            .iter()
            .map(|name| comparable(name))
            .collect();
        for file in tree.files() {
            if let Some(component) = file
                .path
                .split('/')
                .find(|component| rejected.contains(&comparable(component)))
            {
                return Err(HyphaError::with_hint(
                    ErrorCode::PathComponentRejected,
                    format!("{:?} contains {component:?}", file.path),
                    "tools act on such directories without being asked; do not use this spore unless you know why it has them",
                ));
            }
        }
        Ok(())
    }

    async fn fetch_tree(
        &self,
        spore: &Signed<Spore>,
        host: &DomainCore,
        credential: Option<&Credential>,
        selection: &Selection,
    ) -> Result<Tree> {
        let core = spore.core();
        let tree = match self.cache.tree(&core.tree.hash) {
            Some(tree) => tree,
            None => client::fetch_tree_listing(
                &self.http,
                host,
                spore.uri().require(substrate::CmnUriKind::Spore)?,
                credential,
            )
            .await?
            .rebuild()?,
        };
        core.verify_content(&tree)?;
        self.check_paths(&tree)?;
        self.cache.store_tree(&tree)?;

        let mut missing: Vec<Blob> = tree
            .files()
            .iter()
            .filter(|file| selection.includes(file))
            .map(TreeFile::blob)
            .filter(|blob| !self.cache.has_blob(blob))
            .collect();
        missing.sort_by(|a, b| a.hash.as_str().cmp(b.hash.as_str()));
        missing.dedup();
        let total_bytes: u64 = missing.iter().map(|blob| blob.size_bytes).sum();
        let progress = Progress::new(self, Some(total_bytes));
        futures_util::stream::iter(missing.iter())
            .map(|blob| self.fetch_blob(host, credential, blob, &progress))
            .buffer_unordered(PARALLEL_DOWNLOADS)
            .try_collect::<()>()
            .await?;
        Ok(tree)
    }

    async fn fetch_blob(
        &self,
        host: &DomainCore,
        credential: Option<&Credential>,
        blob: &Blob,
        progress: &Progress<'_>,
    ) -> Result<()> {
        use std::io::Write;
        let response = client::open_blob(&self.http, host, &blob.hash, credential).await?;
        let mut writer = self.cache.new_blob()?;
        response
            .read(blob.size_bytes, |chunk| {
                writer.write_all(chunk)?;
                progress.advance(chunk.len());
                Ok(())
            })
            .await?;
        writer.expect(blob)?;
        self.cache.store_blob(writer)?;
        Ok(())
    }

    async fn fetch_archive(
        &self,
        spore: &Signed<Spore>,
        host: &DomainCore,
        credential: Option<&Credential>,
    ) -> Result<Tree> {
        use std::io::{Seek, Write};
        let core = spore.core();
        let hash: &Hash = spore.uri().require(substrate::CmnUriKind::Spore)?;
        let limits = ArchiveLimits {
            max_content_bytes: core.size_bytes,
            max_entries: self.config.cache.spore_max_files,
        };
        let response = client::open_archive(&self.http, host, hash, credential).await?;
        let progress = Progress::new(self, response.content_length());
        let mut archive = self.cache.temporary_file()?;
        // Compression may add a little to content that does not compress.
        let max_bytes = core
            .size_bytes
            .saturating_add(core.size_bytes / 16)
            .saturating_add(64 * 1024 * 1024);
        response
            .read(max_bytes, |chunk| {
                archive.write_all(chunk)?;
                progress.advance(chunk.len());
                Ok(())
            })
            .await?;
        archive.rewind()?;
        let cache = &self.cache;
        let tree = tokio::task::block_in_place(|| {
            unpack(
                TAR_ZSTD,
                &core.tree.algorithm,
                std::io::BufReader::new(archive.as_file_mut()),
                limits,
                |file| store_file(cache, file),
            )
        })?;
        core.verify_content(&tree)?;
        self.check_paths(&tree)?;
        self.cache.store_tree(&tree)?;
        Ok(tree)
    }
}

fn store_file(cache: &Cache, file: &mut impl std::io::Read) -> substrate::Result<()> {
    let failed = |e: HyphaError| substrate::Error::new(Protocol::Io, e.message);
    let mut writer = cache.new_blob().map_err(failed)?;
    std::io::copy(file, &mut writer)?;
    cache.store_blob(writer).map_err(failed)?;
    Ok(())
}

fn too_large(message: String, key: &str) -> HyphaError {
    HyphaError::with_hint(
        ErrorCode::ContentTooLarge,
        message,
        format!("to allow it, run: hypha config set {key} NUMBER"),
    )
}

/// Refusals that another way of delivery would not change.
fn is_policy(error: &HyphaError) -> bool {
    matches!(
        error.code,
        ErrorCode::ContentTooLarge | ErrorCode::PathComponentRejected
    )
}

/// The form in which common filesystems and git compare a name: case does not count, and
/// neither do invisible characters or trailing dots and spaces. Windows also has a short
/// name for `.git`, and names of streams after a colon.
fn comparable(name: &str) -> String {
    let visible: String = name
        .chars()
        .filter(|c| {
            !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
        .collect();
    let name = visible.split(':').next().unwrap_or_default();
    match name.trim_end_matches(['.', ' ']).to_lowercase().as_str() {
        "git~1" => ".git".to_owned(),
        name => name.to_owned(),
    }
}

/// Reports downloaded bytes now and then.
struct Progress<'a> {
    session: &'a Session<'a>,
    total_bytes: Option<u64>,
    downloaded: std::sync::atomic::AtomicU64,
}

impl<'a> Progress<'a> {
    const STEP_BYTES: u64 = 4 * 1024 * 1024;

    fn new(session: &'a Session<'a>, total_bytes: Option<u64>) -> Self {
        Self {
            session,
            total_bytes,
            downloaded: std::sync::atomic::AtomicU64::new(0),
        }
    }

    fn advance(&self, count: usize) {
        let count = count as u64;
        let before = self
            .downloaded
            .fetch_add(count, std::sync::atomic::Ordering::Relaxed);
        let after = before + count;
        if before / Self::STEP_BYTES != after / Self::STEP_BYTES || Some(after) == self.total_bytes
        {
            self.session.sink.emit(HyphaEvent::DownloadProgress {
                downloaded_bytes: after,
                total_bytes: self.total_bytes,
            });
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use substrate::FileMode;

    fn file(path: &str, size_bytes: u64) -> TreeFile {
        TreeFile {
            path: path.to_owned(),
            mode: FileMode::new(false),
            size_bytes,
            hash: Hash::of(b"x"),
        }
    }

    #[test]
    fn selection_by_path_and_size() {
        let patterns =
            |list: &[&str]| -> Vec<String> { list.iter().map(|p| (*p).to_owned()).collect() };
        let all = Selection::default();
        assert!(all.includes(&file("video.mp4", 1 << 30)));

        let small = Selection::new(&[], Some(1000)).unwrap();
        assert!(small.includes(&file("src/main.rs", 1000)));
        assert!(!small.includes(&file("video.mp4", 1001)));

        let source = Selection::new(&patterns(&["src/", "*.md", "!src/vendor/"]), None).unwrap();
        assert!(source.includes(&file("src/deep/main.rs", 1)));
        assert!(source.includes(&file("docs/intro.md", 1)));
        assert!(!source.includes(&file("video.mp4", 1)));
        assert!(!source.includes(&file("src/vendor/lib.rs", 1)));
    }

    #[test]
    fn disguised_names_compare_equal() {
        for name in [
            ".git",
            ".GIT",
            ".g\u{200c}it",
            ".git.",
            ".git ",
            "GIT~1",
            ".git::$INDEX_ALLOCATION",
        ] {
            assert_eq!(comparable(name), ".git", "{name:?}");
        }
        assert_ne!(comparable(".gitignore"), ".git");
    }
}
