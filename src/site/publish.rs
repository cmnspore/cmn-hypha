//! Changing what a site publishes: a new mycelium, then a `cmn.json` that names it.

use substrate::{
    CmnEntry, CmnUri, DEFAULT_MAX_SERIAL_JUMP, DomainCore, DomainStatePin, Endpoint, Hash, Key,
    KeyHistoryEntry, Mycelium, MyceliumCore, Signed, VerifiedDomain, pretty_json,
};

use super::Site;
use crate::auth::Identity;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::files::{PUBLIC_FILE_MODE, remove_file, with_dir_lock, write_file};

/// What the site publishes after a change.
#[derive(Debug, Clone)]
pub struct Publication {
    pub mycelium_uri: CmnUri,
    pub serial: u64,
    /// False if the change left everything as it was.
    pub changed: bool,
}

/// Result of rotating a site's signing key.
#[derive(Debug, Clone)]
pub struct Rotation {
    pub previous_key: Key,
    pub key: Key,
    pub serial: u64,
    pub retired_at_epoch_ms: u64,
    pub mycelium_uri: Option<CmnUri>,
}

impl Site {
    /// Load the site's key and check that it is the one `cmn.json` names.
    pub fn identity(&self) -> Result<Identity> {
        let identity = Identity::load(&self.dir)?;
        if let Some(entry) = self.entry()?
            && entry.key() != identity.key()
        {
            return Err(HyphaError::with_hint(
                ErrorCode::IdentityMismatch,
                format!(
                    "the private key is for {}, but cmn.json names {}",
                    identity.key(),
                    entry.key()
                ),
                format!(
                    "restore the matching {}",
                    self.dir.private_key_path().display()
                ),
            ));
        }
        Ok(identity)
    }

    /// Run a series of changes to the site without interference.
    pub fn locked<T>(&self, change: impl FnOnce() -> Result<T>) -> Result<T> {
        with_dir_lock(&self.dir.keys, change)
    }

    /// Establish the site, or change its description. With `endpoints_base` the standard
    /// endpoints below that URL replace the present ones.
    ///
    /// The caller holds the lock.
    pub fn establish(
        &self,
        identity: &Identity,
        now_epoch_ms: u64,
        endpoints_base: Option<&str>,
        describe: impl FnOnce(&mut MyceliumCore),
    ) -> Result<Publication> {
        let base = match endpoints_base {
            Some(base) => {
                substrate::check_transport_url(base)?;
                Some(base.to_owned())
            }
            None => None,
        };
        let entry = self.entry()?;
        let mycelium = entry
            .as_ref()
            .map(|e| self.mycelium(e))
            .transpose()?
            .flatten();
        let mut core = match &mycelium {
            Some(mycelium) => mycelium.core().clone(),
            None => MyceliumCore::new(
                self.domain.clone(),
                identity.key().clone(),
                self.domain.as_str(),
                "",
            ),
        };
        describe(&mut core);
        let mut next = match &entry {
            Some(entry) => entry.core().clone(),
            None => DomainCore::new(self.domain.clone(), identity.key().clone()),
        };
        // Hidden services have no HTTPS; their standard address is plain HTTP.
        let scheme = if self.domain.hidden_network().is_some() {
            "http"
        } else {
            "https"
        };
        let standard = match (base, next.mycelium_hash()) {
            (Some(base), _) => Some(base),
            (None, None) => Some(format!("{scheme}://{}", self.domain)),
            (None, Some(_)) => None,
        };
        if let Some(base) = standard {
            // The hash is a placeholder until the mycelium is sealed below.
            let endpoints = DomainCore::standard_endpoints(&base, Hash::of(b""));
            let own = |endpoint: &Endpoint| !matches!(endpoint, Endpoint::Other(_));
            next.endpoints.retain(|endpoint| !own(endpoint));
            next.endpoints.splice(0..0, endpoints);
        }
        self.commit(
            identity,
            now_epoch_ms,
            entry.as_ref().map(|e| e.core()),
            next,
            mycelium,
            core,
        )
    }

    /// Change the mycelium, or the endpoints, and publish the result. The caller holds the
    /// lock.
    pub fn publish(
        &self,
        identity: &Identity,
        now_epoch_ms: u64,
        change: impl FnOnce(&mut MyceliumCore, &mut Vec<Endpoint>) -> Result<()>,
    ) -> Result<Publication> {
        let entry = self.require_entry()?;
        let mycelium = self.mycelium(&entry)?.ok_or_else(|| {
            HyphaError::with_hint(
                ErrorCode::SiteInvalid,
                format!("{} publishes no mycelium", self.domain),
                "this site only hosts taste reports",
            )
        })?;
        let mut core = mycelium.core().clone();
        let mut next = entry.core().clone();
        change(&mut core, &mut next.endpoints)?;
        self.commit(
            identity,
            now_epoch_ms,
            Some(entry.core()),
            next,
            Some(mycelium),
            core,
        )
    }

    fn commit(
        &self,
        identity: &Identity,
        now_epoch_ms: u64,
        published: Option<&DomainCore>,
        mut next: DomainCore,
        previous: Option<Signed<Mycelium>>,
        mut core: MyceliumCore,
    ) -> Result<Publication> {
        let previous_hash = previous
            .as_ref()
            .and_then(|mycelium| mycelium.uri().hash().cloned());
        let unchanged = previous
            .as_ref()
            .is_some_and(|mycelium| *mycelium.core() == core);
        let (uri, hash) = match (&previous, &previous_hash, unchanged) {
            (Some(previous), Some(hash), true) => (previous.uri().clone(), hash.clone()),
            _ => {
                core.touch(now_epoch_ms);
                let sealed =
                    Signed::<Mycelium>::seal(&core, &Default::default(), &identity.signer)?;
                let hash = sealed.computed_hash()?;
                write_file(
                    &self.dir.mycelium_path(&hash),
                    pretty_json(sealed.raw()).as_bytes(),
                    PUBLIC_FILE_MODE,
                )?;
                (sealed.uri().clone(), hash)
            }
        };
        for endpoint in &mut next.endpoints {
            if let Endpoint::Mycelium { hash: named, .. } = endpoint {
                *named = hash.clone();
            }
        }
        if published == Some(&next) {
            return Ok(Publication {
                mycelium_uri: uri,
                serial: next.serial,
                changed: false,
            });
        }
        if let Some(published) = published {
            next.serial = published.serial + 1;
        }
        self.write_entry(identity, &next)?;
        // Clients that read the previous cmn.json just now still need its mycelium.
        self.prune_mycelia(&[Some(&hash), previous_hash.as_ref()])?;
        Ok(Publication {
            mycelium_uri: uri,
            serial: next.serial,
            changed: true,
        })
    }

    /// Rotate the site's signing key to a fresh ML-DSA-87 key, authorizing it with the
    /// retiring key in `cmn.json`'s `history`. The caller holds the lock.
    pub fn rotate(&self, old_identity: &Identity, now_epoch_ms: u64) -> Result<Rotation> {
        let entry = self.require_entry()?;
        let old_pin = DomainStatePin::of(&entry)?;
        let previous = self.mycelium(&entry)?;
        let (new_identity, private_pem, public_pem) = Identity::generate_mldsa87()?;
        let effective_serial = entry.serial() + 1;
        let retired = KeyHistoryEntry::retire(
            &self.domain,
            &old_identity.signer,
            new_identity.key(),
            effective_serial,
            now_epoch_ms,
        )?;

        let mut next = entry.core().clone();
        next.serial = effective_serial;
        next.key = new_identity.key().clone();
        next.history.push(retired);

        let mut mycelium_uri = None;
        let mut keep_hashes: Vec<Option<Hash>> = Vec::new();
        if let Some(previous) = previous {
            let previous_hash = previous.uri().hash().cloned();
            let mut core = previous.core().clone();
            core.key = new_identity.key().clone();
            core.touch(now_epoch_ms);
            let sealed =
                Signed::<Mycelium>::seal(&core, &Default::default(), &new_identity.signer)?;
            let hash = sealed.computed_hash()?;
            write_file(
                &self.dir.mycelium_path(&hash),
                pretty_json(sealed.raw()).as_bytes(),
                PUBLIC_FILE_MODE,
            )?;
            for endpoint in &mut next.endpoints {
                if let Endpoint::Mycelium { hash: named, .. } = endpoint {
                    *named = hash.clone();
                }
            }
            mycelium_uri = Some(sealed.uri().clone());
            keep_hashes.push(Some(hash));
            keep_hashes.push(previous_hash);
        }

        let sealed_entry = Signed::<CmnEntry>::seal(&next, &new_identity.signer)?;
        let verified = VerifiedDomain::verify(sealed_entry.raw().clone(), &self.domain)?;
        DomainStatePin::advance(Some(&old_pin), &verified, DEFAULT_MAX_SERIAL_JUMP)?;

        write_file(
            &self.dir.cmn_json_path(),
            pretty_json(sealed_entry.raw()).as_bytes(),
            PUBLIC_FILE_MODE,
        )?;
        Identity::write_keys(&self.dir, &private_pem, &public_pem)?;
        if !keep_hashes.is_empty() {
            let refs: Vec<Option<&Hash>> = keep_hashes.iter().map(|h| h.as_ref()).collect();
            self.prune_mycelia(&refs)?;
        }
        Ok(Rotation {
            previous_key: old_identity.key().clone(),
            key: new_identity.key().clone(),
            serial: effective_serial,
            retired_at_epoch_ms: now_epoch_ms,
            mycelium_uri,
        })
    }

    /// Sign and write `cmn.json`.
    pub fn write_entry(&self, identity: &Identity, core: &DomainCore) -> Result<()> {
        let sealed = Signed::<CmnEntry>::seal(core, &identity.signer)?;
        write_file(
            &self.dir.cmn_json_path(),
            pretty_json(sealed.raw()).as_bytes(),
            PUBLIC_FILE_MODE,
        )
    }

    fn prune_mycelia(&self, keep: &[Option<&Hash>]) -> Result<()> {
        let dir = self.dir.public.join("cmn").join("mycelium");
        for entry in std::fs::read_dir(&dir).map_err(|e| HyphaError::io(&dir, e))? {
            let path = entry.map_err(|e| HyphaError::io(&dir, e))?.path();
            let hash = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|name| Hash::parse(name).ok());
            if let Some(hash) = hash
                && !keep.contains(&Some(&hash))
            {
                remove_file(&path)?;
            }
        }
        Ok(())
    }
}
