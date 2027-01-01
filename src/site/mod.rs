//! A site: a domain's signing key and the public files its web server serves.

mod publish;

use std::path::{Path, PathBuf};

use substrate::{
    CheckedCapsule, CmnUri, Core, Document, Domain, Hash, Mycelium, Signed, Spore, VerifiedDomain,
    parse_json,
};

pub use publish::{Publication, Rotation};

use crate::config::HyphaConfig;
use crate::error::{ErrorCode, HyphaError, Result};

/// The CMN base directory: `CMN_HOME`, else `~/.cmn`.
pub fn cmn_home() -> PathBuf {
    match crate::env::var("CMN_HOME") {
        Ok(home) if !home.is_empty() => PathBuf::from(home),
        _ => dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".cmn"),
    }
}

fn sites_dir() -> PathBuf {
    cmn_home().join("mycelium")
}

/// Where the files of a site are.
#[derive(Debug, Clone)]
pub struct SiteDir {
    pub root: PathBuf,
    /// Never served.
    pub keys: PathBuf,
    /// The root of the web server.
    pub public: PathBuf,
}

impl SiteDir {
    pub fn new(root: PathBuf) -> Self {
        Self {
            keys: root.join("keys"),
            public: root.join("public"),
            root,
        }
    }

    pub fn private_key_path(&self) -> PathBuf {
        self.keys.join("private.pem")
    }

    pub fn public_key_path(&self) -> PathBuf {
        self.keys.join("public.pem")
    }

    pub fn cmn_json_path(&self) -> PathBuf {
        self.public.join(".well-known").join("cmn.json")
    }

    fn object_path(&self, kind: &str, name: &str) -> PathBuf {
        self.public.join("cmn").join(kind).join(name)
    }

    pub fn mycelium_path(&self, hash: &Hash) -> PathBuf {
        self.object_path("mycelium", &format!("{hash}.json"))
    }

    pub fn spore_path(&self, hash: &Hash) -> PathBuf {
        self.object_path("spore", &format!("{hash}.json"))
    }

    pub fn archive_path(&self, hash: &Hash) -> PathBuf {
        self.object_path("archive", &format!("{hash}.tar.zst"))
    }

    pub fn tree_path(&self, hash: &Hash) -> PathBuf {
        self.object_path("tree", &format!("{hash}.json"))
    }

    /// The expanded files of a spore, for web servers without a blob mapping.
    pub fn tree_files_path(&self, hash: &Hash) -> PathBuf {
        self.object_path("tree", hash)
    }

    pub fn blob_path(&self, hash: &Hash) -> PathBuf {
        self.object_path("blob", hash)
    }

    pub fn taste_path(&self, hash: &Hash) -> PathBuf {
        self.object_path("taste", &format!("{hash}.json"))
    }
}

/// A site and the domain it publishes for.
#[derive(Debug, Clone)]
pub struct Site {
    pub domain: Domain,
    pub dir: SiteDir,
}

impl Site {
    pub fn new(domain: Domain, site_path: Option<&str>) -> Self {
        let root = match site_path {
            Some(path) => PathBuf::from(path),
            None => sites_dir().join(domain.as_str()),
        };
        Self {
            domain,
            dir: SiteDir::new(root),
        }
    }

    /// Find the site a command means: the domain given, else `defaults.domain`, else the
    /// domain of the site at `site_path`, else the only site there is.
    pub fn select(
        config: &HyphaConfig,
        domain: Option<&str>,
        site_path: Option<&str>,
    ) -> Result<Self> {
        if let Some(domain) = domain {
            return Ok(Self::new(Domain::parse(domain)?, site_path));
        }
        if let Some(path) = site_path {
            let dir = SiteDir::new(PathBuf::from(path));
            let raw = read_json(&dir.cmn_json_path())?.ok_or_else(|| no_site(&dir))?;
            let named = raw
                .pointer("/core/domain")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            return Ok(Self {
                domain: Domain::parse(named)?,
                dir,
            });
        }
        if let Some(domain) = &config.defaults.domain {
            return Ok(Self::new(Domain::parse(domain)?, None));
        }
        let mut domains = list_domains();
        match (domains.pop(), domains.is_empty()) {
            (Some(domain), true) => Ok(Self::new(domain, None)),
            (Some(_), false) => Err(HyphaError::with_hint(
                ErrorCode::SiteAmbiguous,
                "there are several sites",
                "pass a domain, or run: hypha config set defaults.domain DOMAIN",
            )),
            (None, _) => Err(HyphaError::with_hint(
                ErrorCode::DomainRequired,
                "there is no site",
                "run: hypha mycelium root DOMAIN",
            )),
        }
    }

    /// The signed `cmn.json` of the site, if it has one.
    pub fn entry(&self) -> Result<Option<VerifiedDomain>> {
        let path = self.dir.cmn_json_path();
        read_json(&path)?
            .map(|raw| {
                VerifiedDomain::verify(raw, &self.domain)
                    .map_err(|e| HyphaError::from(e).context(path.display()))
            })
            .transpose()
    }

    /// The signed `cmn.json`. A site without one cannot publish yet.
    pub fn require_entry(&self) -> Result<VerifiedDomain> {
        self.entry()?.ok_or_else(|| no_site(&self.dir))
    }

    /// The mycelium that `cmn.json` names.
    pub fn mycelium(&self, entry: &VerifiedDomain) -> Result<Option<Signed<Mycelium>>> {
        let Some(hash) = entry.core().mycelium_hash() else {
            return Ok(None);
        };
        let uri = CmnUri::mycelium(self.domain.clone(), hash.clone());
        self.document(&self.dir.mycelium_path(hash), &uri)?
            .map(Some)
            .ok_or_else(|| {
                HyphaError::new(
                    ErrorCode::SiteInvalid,
                    format!(
                        "cmn.json names mycelium {hash}, which is not at {}",
                        self.dir.mycelium_path(hash).display()
                    ),
                )
            })
    }

    /// A spore this site hosts, listed or not.
    pub fn spore(&self, hash: &Hash) -> Result<Option<Signed<Spore>>> {
        let uri = CmnUri::spore(self.domain.clone(), hash.clone());
        self.document(&self.dir.spore_path(hash), &uri)
    }

    /// The site's newest listed spore with this id that its own domain authored.
    /// Replicates of others may carry the same id.
    pub fn listed_spore(&self, mycelium: &Mycelium, id: &str) -> Result<Option<Signed<Spore>>> {
        let mut found: Option<Signed<Spore>> = None;
        for entry in &mycelium.core().spores {
            if entry.id.as_deref() != Some(id) {
                continue;
            }
            let Some(spore) = self.spore(&entry.hash)? else {
                continue;
            };
            let newer = found.as_ref().is_none_or(|other| {
                spore.core().updated_at_epoch_ms > other.core().updated_at_epoch_ms
            });
            if spore.core().domain == self.domain && newer {
                found = Some(spore);
            }
        }
        Ok(found)
    }

    /// Read a document the site published. Its hash and author signature are checked.
    fn document<C: Core>(&self, path: &Path, uri: &CmnUri) -> Result<Option<Signed<Document<C>>>> {
        read_json(path)?
            .map(|raw| {
                CheckedCapsule::check(raw, Some(uri))
                    .map(|checked| checked.document().clone())
                    .map_err(|e| {
                        HyphaError::new(ErrorCode::SiteInvalid, e.to_string())
                            .context(path.display())
                    })
            })
            .transpose()
    }
}

fn no_site(dir: &SiteDir) -> HyphaError {
    HyphaError::with_hint(
        ErrorCode::SiteNotFound,
        format!("no signed cmn.json at {}", dir.cmn_json_path().display()),
        "run: hypha mycelium root DOMAIN",
    )
}

/// Read a JSON file that may be absent.
pub(crate) fn read_json(path: &Path) -> Result<Option<serde_json::Value>> {
    crate::files::read_optional(path)?
        .map(|bytes| parse_json(&bytes).map_err(|e| HyphaError::from(e).context(path.display())))
        .transpose()
}

/// Domains with a signing key below `$CMN_HOME/mycelium`.
pub fn list_domains() -> Vec<Domain> {
    let mut domains: Vec<Domain> = std::fs::read_dir(sites_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| SiteDir::new(entry.path()).private_key_path().is_file())
        .filter_map(|entry| Domain::parse(entry.file_name().to_str()?).ok())
        .collect();
    domains.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    domains
}
