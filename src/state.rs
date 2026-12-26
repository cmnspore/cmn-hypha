//! What this user has learned to trust: domain states, keys, and verdicts.
//!
//! This is security state, not cache: nothing rebuilds it, clearing the cache leaves it
//! alone, and a file that cannot be read is an error, never "unknown".

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use substrate::{
    CmnUri, Domain, DomainStatePin, Key, KeyEvidence, PinTransition, TasteVerdict, VerifiedDomain,
    taste_target,
};

use crate::error::{ErrorCode, HyphaError, Result};
use crate::files::{
    PRIVATE_FILE_MODE, create_private_dir, read_optional, with_dir_lock, write_file,
};

/// Version of the directory layout and of the files in it.
const LAYOUT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Layout {
    layout_version: u32,
}

/// What is remembered about a domain.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DomainMemory {
    pub pin: DomainStatePin,
    /// Keys the domain confirmed, by their text.
    pub keys: BTreeMap<String, KeyMemory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyMemory {
    pub confirmed_at_epoch_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_at_epoch_ms: Option<u64>,
}

/// A verdict of this user. It applies to the content wherever it is hosted.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerdictMemory {
    pub cmn_url: CmnUri,
    pub verdict: TasteVerdict,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    pub tasted_at_epoch_ms: u64,
}

pub struct TrustState {
    root: PathBuf,
}

impl TrustState {
    /// Open `$CMN_HOME/hypha/state`, creating it on first use.
    pub fn open() -> Result<Self> {
        Self::open_at(crate::config::hypha_dir().join("state"))
    }

    pub fn open_at(root: PathBuf) -> Result<Self> {
        let marker = root.join("layout.json");
        create_private_dir(&root)?;
        let layout: Layout = with_dir_lock(&root, || {
            if let Some(layout) = read_state(&marker)? {
                return Ok(layout);
            }
            for name in ["domain", "verdict"] {
                if root.join(name).exists() {
                    return Err(damaged(&marker, "it is missing"));
                }
            }
            let layout = Layout {
                layout_version: LAYOUT_VERSION,
            };
            write_state(&marker, &layout)?;
            Ok(layout)
        })?;
        if layout.layout_version != LAYOUT_VERSION {
            return Err(HyphaError::with_hint(
                ErrorCode::StateLayoutUnsupported,
                format!(
                    "{} has layout {}, this version uses {LAYOUT_VERSION}",
                    root.display(),
                    layout.layout_version
                ),
                "use the version of hypha that wrote it",
            ));
        }
        Ok(Self { root })
    }

    fn domain_path(&self, domain: &Domain) -> PathBuf {
        self.root.join("domain").join(format!("{domain}.json"))
    }

    pub fn domain(&self, domain: &Domain) -> Result<Option<DomainMemory>> {
        read_state(&self.domain_path(domain))
    }

    pub fn domains(&self) -> Result<Vec<(Domain, DomainMemory)>> {
        let dir = self.root.join("domain");
        let mut domains = Vec::new();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(domain) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|name| Domain::parse(name).ok())
            else {
                continue;
            };
            if let Some(memory) = self.domain(&domain)? {
                domains.push((domain, memory));
            }
        }
        domains.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        Ok(domains)
    }

    /// Take in a domain state that was fetched from the domain itself.
    ///
    /// The pin advances or the state is refused. Remembered keys are confirmed again, and
    /// those the domain no longer accepts are forgotten.
    pub fn accept(
        &self,
        offered: &VerifiedDomain,
        max_serial_jump: u64,
        now_epoch_ms: u64,
    ) -> Result<PinTransition> {
        let path = self.domain_path(offered.domain());
        with_dir_lock(&self.root, || {
            let known: Option<DomainMemory> = read_state(&path)?;
            let (pin, transition) = DomainStatePin::advance(
                known.as_ref().map(|memory| &memory.pin),
                offered,
                max_serial_jump,
            )?;
            let mut keys = BTreeMap::new();
            let remembered = known.iter().flat_map(|memory| memory.keys.keys());
            for text in remembered.chain(std::iter::once(&offered.key().to_string())) {
                let Ok(key) = Key::parse(text) else {
                    return Err(damaged(&path, "it holds an invalid key"));
                };
                if let Ok(evidence) = offered.key_evidence(&key) {
                    keys.insert(
                        text.clone(),
                        KeyMemory {
                            confirmed_at_epoch_ms: now_epoch_ms,
                            retired_at_epoch_ms: evidence.retired_at_epoch_ms(),
                        },
                    );
                }
            }
            write_state(&path, &DomainMemory { pin, keys })?;
            Ok(transition)
        })
    }

    /// Remember a retired key that a domain confirmed when content signed with it was seen.
    pub fn remember_key(&self, evidence: &KeyEvidence, now_epoch_ms: u64) -> Result<()> {
        let path = self.domain_path(evidence.domain());
        with_dir_lock(&self.root, || {
            let Some(mut memory) = read_state::<DomainMemory>(&path)? else {
                return Ok(());
            };
            memory.keys.insert(
                evidence.key().to_string(),
                KeyMemory {
                    confirmed_at_epoch_ms: now_epoch_ms,
                    retired_at_epoch_ms: evidence.retired_at_epoch_ms(),
                },
            );
            write_state(&path, &memory)
        })
    }

    /// Forget a domain, so that its next state is accepted like a first contact.
    pub fn forget_domain(&self, domain: &Domain) -> Result<bool> {
        with_dir_lock(&self.root, || {
            crate::files::remove_file(&self.domain_path(domain))
        })
    }

    /// Verdicts are about content, so the host does not matter; a domain is its own target.
    fn verdict_path(&self, target: &CmnUri) -> PathBuf {
        let name = match target.hash() {
            Some(hash) => hash.to_string(),
            None => format!("domain.{}", target.domain()),
        };
        self.root.join("verdict").join(format!("{name}.json"))
    }

    pub fn verdict(&self, target: &CmnUri) -> Result<Option<VerdictMemory>> {
        let found: Option<VerdictMemory> = read_state(&self.verdict_path(target))?;
        match found {
            Some(memory) if taste_target(&memory.cmn_url) != taste_target(target) => Err(damaged(
                &self.verdict_path(target),
                "it is about another object",
            )),
            found => Ok(found),
        }
    }

    pub fn record_verdict(&self, verdict: &VerdictMemory) -> Result<()> {
        let path = self.verdict_path(&verdict.cmn_url);
        with_dir_lock(&self.root, || write_state(&path, verdict))
    }
}

fn damaged(path: &Path, reason: &str) -> HyphaError {
    HyphaError::with_hint(
        ErrorCode::StateDamaged,
        format!("{}: {reason}", path.display()),
        "restore the file from a backup; if you remove it, hypha will trust the next state it sees like a first contact",
    )
}

fn read_state<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let bytes = read_optional(path).map_err(|e| damaged(path, &e.message))?;
    bytes
        .map(|bytes| serde_json::from_slice(&bytes).map_err(|e| damaged(path, &e.to_string())))
        .transpose()
}

fn write_state<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_file(path, &serde_json::to_vec_pretty(value)?, PRIVATE_FILE_MODE)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use substrate::{CmnEntry, DomainCore, Ed25519Signer, Hash, Signed, Signer};

    fn domain_state(serial: u64, seed: u8) -> VerifiedDomain {
        let signer = Ed25519Signer::from_seed(&[seed; 32]).unwrap();
        let domain = Domain::parse("example.com").unwrap();
        let mut core = DomainCore::new(domain.clone(), signer.key().clone());
        core.serial = serial;
        let entry = Signed::<CmnEntry>::seal(&core, &signer).unwrap();
        VerifiedDomain::verify(entry.into_raw(), &domain).unwrap()
    }

    #[test]
    fn rollback_and_new_key_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let state = TrustState::open_at(root.path().join("state")).unwrap();
        state.accept(&domain_state(5, 1), 1000, 10).unwrap();
        let error = state.accept(&domain_state(4, 1), 1000, 11).unwrap_err();
        assert!(error.is_protocol(substrate::ErrorCode::DomainStateRollback));
        let error = state.accept(&domain_state(6, 2), 1000, 12).unwrap_err();
        assert!(error.is_protocol(substrate::ErrorCode::DomainKeyRotationUnproven));

        let domain = Domain::parse("example.com").unwrap();
        assert!(state.forget_domain(&domain).unwrap());
        state.accept(&domain_state(6, 2), 1000, 13).unwrap();
    }

    #[test]
    fn damage_is_never_a_first_contact() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("state");
        let state = TrustState::open_at(path.clone()).unwrap();
        state.accept(&domain_state(5, 1), 1000, 10).unwrap();
        std::fs::write(path.join("domain/example.com.json"), "{").unwrap();
        let error = state.accept(&domain_state(6, 1), 1000, 11).unwrap_err();
        assert_eq!(error.code, ErrorCode::StateDamaged);

        std::fs::remove_file(path.join("layout.json")).unwrap();
        let error = TrustState::open_at(path.clone()).err().unwrap();
        assert_eq!(error.code, ErrorCode::StateDamaged);
        std::fs::write(path.join("layout.json"), r#"{"layout_version": 2}"#).unwrap();
        let error = TrustState::open_at(path).err().unwrap();
        assert_eq!(error.code, ErrorCode::StateLayoutUnsupported);
    }

    #[test]
    fn verdict_follows_the_content_to_other_hosts() {
        let root = tempfile::tempdir().unwrap();
        let state = TrustState::open_at(root.path().join("state")).unwrap();
        let hash = Hash::of(b"content");
        let at = |host: &str| CmnUri::spore(Domain::parse(host).unwrap(), hash.clone());
        state
            .record_verdict(&VerdictMemory {
                cmn_url: at("author.example"),
                verdict: TasteVerdict::Safe,
                notes: vec![],
                tasted_at_epoch_ms: 1,
            })
            .unwrap();
        let found = state.verdict(&at("mirror.example")).unwrap().unwrap();
        assert_eq!(found.verdict, TasteVerdict::Safe);
    }
}
