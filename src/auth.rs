//! The signing key of a site.

use ed25519_dalek::SigningKey as Ed25519SigningKey;
use ed25519_dalek::pkcs8::{
    DecodePrivateKey as _, EncodePrivateKey as _, EncodePublicKey as _, spki::der::pem::LineEnding,
};
use ml_dsa::{KeyInit as _, Keypair as _, MlDsa87, SigningKey as MlDsaSigningKey};
use rand::RngExt;
use substrate::{Ed25519Signer, Key, MlDsa87Signer, Signature, Signer};
use zeroize::Zeroizing;

use crate::error::{ErrorCode, HyphaError, Result};
use crate::files::{PRIVATE_FILE_MODE, PUBLIC_FILE_MODE};
use crate::site::SiteDir;

/// A site signer: ML-DSA-87 for new keys, Ed25519 for existing sites not yet rotated.
pub enum SiteSigner {
    MlDsa87(MlDsa87Signer),
    Ed25519(Ed25519Signer),
}

impl Signer for SiteSigner {
    fn key(&self) -> &Key {
        match self {
            Self::MlDsa87(signer) => signer.key(),
            Self::Ed25519(signer) => signer.key(),
        }
    }

    fn sign(&self, message: &[u8]) -> substrate::Result<Signature> {
        match self {
            Self::MlDsa87(signer) => signer.sign(message),
            Self::Ed25519(signer) => signer.sign(message),
        }
    }
}

enum LoadedSecret {
    MlDsa87(MlDsaSigningKey<MlDsa87>),
    Ed25519(Ed25519SigningKey),
}

impl LoadedSecret {
    fn public_key_pem(&self) -> Result<String> {
        match self {
            Self::MlDsa87(secret) => secret
                .verifying_key()
                .to_public_key_pem(LineEnding::LF)
                .map_err(|e| invalid(format!("cannot encode the public key: {e}"))),
            Self::Ed25519(secret) => secret
                .verifying_key()
                .to_public_key_pem(LineEnding::LF)
                .map_err(|e| invalid(format!("cannot encode the public key: {e}"))),
        }
    }

    fn into_signer(self) -> Result<SiteSigner> {
        match self {
            Self::MlDsa87(secret) => Ok(SiteSigner::MlDsa87(MlDsa87Signer::new(secret)?)),
            Self::Ed25519(secret) => Ok(SiteSigner::Ed25519(Ed25519Signer::new(secret)?)),
        }
    }
}

/// The key pair a site signs with.
pub struct Identity {
    pub signer: SiteSigner,
    /// Whether the key pair was made just now.
    pub newly_created: bool,
}

impl Identity {
    pub fn key(&self) -> &Key {
        self.signer.key()
    }

    /// Load the site's key, or make a new ML-DSA-87 key if it has none.
    pub fn init(dir: &SiteDir) -> Result<Self> {
        crate::files::create_private_dir(&dir.keys)?;
        crate::files::with_dir_lock(&dir.keys, || {
            let newly_created = !dir.private_key_path().exists();
            let secret = if newly_created {
                let mut seed = Zeroizing::new([0u8; 32]);
                rand::rng().fill(&mut seed[..]);
                let secret = MlDsaSigningKey::<MlDsa87>::new(&(*seed).into());
                let pem = secret
                    .to_pkcs8_pem(LineEnding::LF)
                    .map_err(|e| invalid(format!("cannot encode the private key: {e}")))?;
                crate::files::write_file(
                    &dir.private_key_path(),
                    pem.as_bytes(),
                    PRIVATE_FILE_MODE,
                )?;
                LoadedSecret::MlDsa87(secret)
            } else {
                read_secret(dir)?
            };
            let pem = secret.public_key_pem()?;
            crate::files::write_file(&dir.public_key_path(), pem.as_bytes(), PUBLIC_FILE_MODE)?;
            Ok(Self {
                signer: secret.into_signer()?,
                newly_created,
            })
        })
    }

    pub fn load(dir: &SiteDir) -> Result<Self> {
        Ok(Self {
            signer: read_secret(dir)?.into_signer()?,
            newly_created: false,
        })
    }

    /// Generate a fresh ML-DSA-87 key pair in memory, ready to be written on rotation.
    pub fn generate_mldsa87() -> Result<(Self, Zeroizing<String>, String)> {
        let mut seed = Zeroizing::new([0u8; 32]);
        rand::rng().fill(&mut seed[..]);
        let secret = MlDsaSigningKey::<MlDsa87>::new(&(*seed).into());
        let private_pem = secret
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(|e| invalid(format!("cannot encode the private key: {e}")))?;
        let public_pem = secret
            .verifying_key()
            .to_public_key_pem(LineEnding::LF)
            .map_err(|e| invalid(format!("cannot encode the public key: {e}")))?;
        let identity = Self {
            signer: SiteSigner::MlDsa87(MlDsa87Signer::new(secret)?),
            newly_created: true,
        };
        Ok((identity, private_pem, public_pem))
    }

    /// Persist generated key PEMs to the site's keys directory. The caller holds the lock.
    pub fn write_keys(dir: &SiteDir, private_pem: &str, public_pem: &str) -> Result<()> {
        crate::files::create_private_dir(&dir.keys)?;
        crate::files::write_file(
            &dir.private_key_path(),
            private_pem.as_bytes(),
            PRIVATE_FILE_MODE,
        )?;
        crate::files::write_file(
            &dir.public_key_path(),
            public_pem.as_bytes(),
            PUBLIC_FILE_MODE,
        )
    }
}

fn invalid(message: String) -> HyphaError {
    HyphaError::new(ErrorCode::IdentityInvalid, message)
}

fn read_secret(dir: &SiteDir) -> Result<LoadedSecret> {
    let path = dir.private_key_path();
    let Some(pem) = crate::files::read_optional(&path)?.map(Zeroizing::new) else {
        return Err(HyphaError::with_hint(
            ErrorCode::IdentityNotFound,
            format!("no private key at {}", path.display()),
            "run: hypha mycelium root DOMAIN",
        ));
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path)
            .map_err(|e| HyphaError::io(&path, e))?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(HyphaError::with_hint(
                ErrorCode::IdentityInvalid,
                format!(
                    "{} can be read by others (mode {:04o})",
                    path.display(),
                    mode & 0o777
                ),
                format!("run: chmod 600 {}", path.display()),
            ));
        }
    }
    let text = std::str::from_utf8(&pem).map_err(|_| {
        invalid(format!(
            "{} is not an ML-DSA-87 or Ed25519 private key",
            path.display()
        ))
    })?;
    if let Ok(secret) = MlDsaSigningKey::<MlDsa87>::from_pkcs8_pem(text) {
        return Ok(LoadedSecret::MlDsa87(secret));
    }
    if let Ok(secret) = Ed25519SigningKey::from_pkcs8_pem(text) {
        return Ok(LoadedSecret::Ed25519(secret));
    }
    Err(invalid(format!(
        "{} is not an ML-DSA-87 or Ed25519 private key",
        path.display()
    )))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_init_makes_one_key() {
        let root = tempfile::tempdir().unwrap();
        let dir = SiteDir::new(root.path().join("site"));
        let identities: Vec<Identity> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| Identity::init(&dir).unwrap()))
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(identities.iter().filter(|i| i.newly_created).count(), 1);
        assert_eq!(identities[0].key().algorithm(), "mldsa87");
        assert!(identities.iter().all(|i| i.key() == identities[0].key()));
        assert_eq!(Identity::load(&dir).unwrap().key(), identities[0].key());
    }

    #[test]
    fn legacy_ed25519_key_still_loads() {
        let root = tempfile::tempdir().unwrap();
        let dir = SiteDir::new(root.path().join("legacy"));
        crate::files::create_private_dir(&dir.keys).unwrap();
        let secret = Ed25519SigningKey::from_bytes(&[7u8; 32]);
        let pem = secret.to_pkcs8_pem(LineEnding::LF).unwrap();
        crate::files::write_file(&dir.private_key_path(), pem.as_bytes(), PRIVATE_FILE_MODE)
            .unwrap();
        let loaded = Identity::load(&dir).unwrap();
        assert_eq!(loaded.key().algorithm(), "ed25519");
    }

    #[cfg(unix)]
    #[test]
    fn readable_private_key_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = SiteDir::new(root.path().join("site"));
        Identity::init(&dir).unwrap();
        std::fs::set_permissions(
            dir.private_key_path(),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let error = Identity::load(&dir).err().unwrap();
        assert_eq!(error.code, ErrorCode::IdentityInvalid);
    }
}
