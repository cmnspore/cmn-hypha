//! The signing key of a site.

use ed25519_dalek::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey};
use ed25519_dalek::{SigningKey, pkcs8::spki::der::pem::LineEnding};
use rand::RngExt;
use substrate::{Ed25519Signer, Key, Signer};
use zeroize::Zeroizing;

use crate::error::{ErrorCode, HyphaError, Result};
use crate::files::{PRIVATE_FILE_MODE, PUBLIC_FILE_MODE};
use crate::site::SiteDir;

/// The key pair a site signs with.
pub struct Identity {
    pub signer: Ed25519Signer,
    /// Whether the key pair was made just now.
    pub newly_created: bool,
}

impl Identity {
    pub fn key(&self) -> &Key {
        self.signer.key()
    }

    /// Load the site's key, or make one if it has none.
    pub fn init(dir: &SiteDir) -> Result<Self> {
        crate::files::create_private_dir(&dir.keys)?;
        crate::files::with_dir_lock(&dir.keys, || {
            let newly_created = !dir.private_key_path().exists();
            let secret = if newly_created {
                let mut seed = Zeroizing::new([0u8; 32]);
                rand::rng().fill(&mut seed[..]);
                let secret = SigningKey::from_bytes(&seed);
                let pem = secret
                    .to_pkcs8_pem(LineEnding::LF)
                    .map_err(|e| invalid(format!("cannot encode the private key: {e}")))?;
                crate::files::write_file(
                    &dir.private_key_path(),
                    pem.as_bytes(),
                    PRIVATE_FILE_MODE,
                )?;
                secret
            } else {
                read_secret(dir)?
            };
            let pem = secret
                .verifying_key()
                .to_public_key_pem(LineEnding::LF)
                .map_err(|e| invalid(format!("cannot encode the public key: {e}")))?;
            crate::files::write_file(&dir.public_key_path(), pem.as_bytes(), PUBLIC_FILE_MODE)?;
            Ok(Self {
                signer: Ed25519Signer::new(secret)?,
                newly_created,
            })
        })
    }

    pub fn load(dir: &SiteDir) -> Result<Self> {
        Ok(Self {
            signer: Ed25519Signer::new(read_secret(dir)?)?,
            newly_created: false,
        })
    }
}

fn invalid(message: String) -> HyphaError {
    HyphaError::new(ErrorCode::IdentityInvalid, message)
}

fn read_secret(dir: &SiteDir) -> Result<SigningKey> {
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
    std::str::from_utf8(&pem)
        .ok()
        .and_then(|pem| SigningKey::from_pkcs8_pem(pem).ok())
        .ok_or_else(|| invalid(format!("{} is not an Ed25519 private key", path.display())))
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
        assert!(identities.iter().all(|i| i.key() == identities[0].key()));
        assert_eq!(Identity::load(&dir).unwrap().key(), identities[0].key());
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
