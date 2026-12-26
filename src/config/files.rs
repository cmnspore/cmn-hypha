//! Reading and changing `config.toml` without disturbing the rest of the file.

use std::path::{Path, PathBuf};

use agent_first_data::document::{
    CreateOptions, Document, DocumentError, DocumentFile, Format, OpenOptions, Value,
};

use super::HyphaConfig;
use crate::error::{ErrorCode, HyphaError, Result};
#[cfg(unix)]
use crate::files::PRIVATE_FILE_MODE;

const CONFIG_MAX_BYTES: u64 = 1024 * 1024;

/// How the text of a value on the command line is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ValueKind {
    Text,
    Count,
    Flag,
    TextList,
}

/// Every key there is.
pub(super) const KEYS: &[(&str, ValueKind)] = &[
    ("defaults.domain", ValueKind::Text),
    ("defaults.synapse_domain", ValueKind::Text),
    ("defaults.taste.domain", ValueKind::Text),
    ("defaults.taste.synapse_domain", ValueKind::Text),
    ("cache.path", ValueKind::Text),
    ("cache.cmn_ttl_s", ValueKind::Count),
    ("cache.key_trust_ttl_s", ValueKind::Count),
    ("cache.key_trust_refresh_mode", ValueKind::Text),
    ("cache.key_trust_synapse_witness_mode", ValueKind::Text),
    ("cache.require_domain_first_key", ValueKind::Flag),
    ("cache.spore_max_content_bytes", ValueKind::Count),
    ("cache.spore_max_files", ValueKind::Count),
    ("cache.spore_reject_path_components", ValueKind::TextList),
    ("cache.clock_skew_tolerance_s", ValueKind::Count),
    ("network.proxy_url", ValueKind::Text),
    ("network.onion_proxy_url", ValueKind::Text),
    ("network.i2p_proxy_url", ValueKind::Text),
];

pub(super) fn kind_of(key: &str) -> Result<ValueKind> {
    KEYS.iter()
        .find(|(name, _)| *name == key)
        .map(|(_, kind)| *kind)
        .ok_or_else(|| {
            let known: Vec<&str> = KEYS.iter().map(|(name, _)| *name).collect();
            HyphaError::with_hint(
                ErrorCode::ConfigKeyUnknown,
                format!("unknown configuration key {key:?}"),
                format!("keys: {}", known.join(", ")),
            )
        })
}

impl HyphaConfig {
    pub fn load() -> Result<Self> {
        Self::load_with_unknown_keys().map(|(config, _)| config)
    }

    /// The configuration, and the keys in the file that mean nothing to this version.
    pub fn load_with_unknown_keys() -> Result<(Self, Vec<String>)> {
        let path = config_path();
        if !path.exists() {
            return Ok((Self::default(), Vec::new()));
        }
        let file = DocumentFile::open(&path, open_options()).map_err(|e| load_error(&path, &e))?;
        let value: serde_json::Value = agent_first_data::document::from_value(file.value(), "")
            .map_err(|e| load_error(&path, &e))?;
        let mut unknown = Vec::new();
        collect_unknown(&value, "", &mut unknown);
        unknown.sort();
        let config = serde_json::from_value(value).map_err(|e| {
            HyphaError::new(ErrorCode::ConfigInvalid, format!("{}: {e}", path.display()))
        })?;
        Ok((config, unknown))
    }

    /// Set (`Some`) or remove (`None`) keys, and return the resulting configuration.
    pub fn update(changes: &[(&str, Option<Value>)]) -> Result<Self> {
        let dir = hypha_dir();
        crate::files::with_dir_lock(&dir, || {
            let path = config_path();
            if !path.exists() {
                let empty = Document::parse("", Format::Toml)
                    .map_err(|e| save_error(&path, "prepare", &e))?;
                let options = CreateOptions::new();
                // Windows has no mode bits; the file takes the access list of its directory.
                #[cfg(unix)]
                let options = options.unix_mode(PRIVATE_FILE_MODE);
                DocumentFile::create_atomic(&path, empty, options)
                    .map_err(|e| save_error(&path, "create", &e))?;
            }
            let mut file =
                DocumentFile::open(&path, open_options()).map_err(|e| load_error(&path, &e))?;
            for (key, value) in changes {
                let pointer = pointer(key);
                match value {
                    Some(value) => file
                        .set(&pointer, value.clone())
                        .map(|_| ())
                        .map_err(|e| save_error(&path, "change", &e))?,
                    None => match file.value_at(&pointer) {
                        Ok(_) => file
                            .unset(&pointer)
                            .map(|_| ())
                            .map_err(|e| save_error(&path, "change", &e))?,
                        Err(e) if e.is_address_miss() => {}
                        Err(e) => return Err(save_error(&path, "change", &e)),
                    },
                }
            }
            let config = file
                .decode::<Self>()
                .map_err(|e| HyphaError::new(ErrorCode::ConfigValueInvalid, format!("{e}")))?;
            file.save().map_err(|e| save_error(&path, "write", &e))?;
            Ok(config)
        })
    }
}

fn collect_unknown(value: &serde_json::Value, prefix: &str, unknown: &mut Vec<String>) {
    let Some(members) = value.as_object() else {
        return;
    };
    for (name, member) in members {
        let key = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        if KEYS.iter().any(|(known, _)| *known == key) {
            continue;
        }
        let is_section = KEYS
            .iter()
            .any(|(known, _)| known.starts_with(&format!("{key}.")));
        if is_section {
            collect_unknown(member, &key, unknown);
        } else {
            unknown.push(key);
        }
    }
}

fn open_options() -> OpenOptions {
    OpenOptions::new()
        .format(Format::Toml)
        .max_bytes(CONFIG_MAX_BYTES)
}

/// The JSON Pointer of a dotted key.
pub(super) fn pointer(key: &str) -> String {
    format!("/{}", key.replace('.', "/"))
}

fn load_error(path: &Path, error: &DocumentError) -> HyphaError {
    let code = match error.code() {
        "document_parse_failed" | "document_type_mismatch" => ErrorCode::ConfigInvalid,
        _ => ErrorCode::ConfigReadFailed,
    };
    HyphaError::with_hint(
        code,
        format!("{}: {error}", path.display()),
        "correct the file or its permissions",
    )
}

fn save_error(path: &Path, action: &str, error: &DocumentError) -> HyphaError {
    HyphaError::with_hint(
        ErrorCode::ConfigSaveFailed,
        format!("cannot {action} {}: {error}", path.display()),
        "correct the file or its permissions",
    )
}

pub fn config_path() -> PathBuf {
    hypha_dir().join("config.toml")
}

/// `$CMN_HOME/hypha`
pub fn hypha_dir() -> PathBuf {
    crate::site::cmn_home().join("hypha")
}
