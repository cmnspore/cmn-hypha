//! The closed set of error codes, and the error type every operation returns.

/// Declare Hypha's own codes once: the enum, the wire names, whether a retry can help,
/// and the text of `docs/error-codes.md`.
macro_rules! codes {
    ($($variant:ident $code:literal $retryable:literal $meaning:literal,)*) => {
        /// Why an operation failed.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ErrorCode {
            $(#[doc = $meaning] $variant,)*
            /// A protocol rule was broken, or a transfer failed. The codes are those of
            /// the substrate library.
            Protocol(substrate::ErrorCode),
        }

        impl ErrorCode {
            /// Hypha's own codes, in the order of the documentation.
            pub const OWN: &'static [Self] = &[$(Self::$variant,)*];

            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $code,)*
                    Self::Protocol(code) => code.as_str(),
                }
            }

            /// Whether the same command can succeed later without a change.
            fn retryable(self) -> bool {
                match self {
                    $(Self::$variant => $retryable,)*
                    Self::Protocol(_) => false,
                }
            }

            #[cfg(test)]
            fn meaning(self) -> &'static str {
                match self {
                    $(Self::$variant => $meaning,)*
                    Self::Protocol(_) => "",
                }
            }
        }
    };
}

codes! {
    ArgumentInvalid "argument_invalid" false "An argument has a value the command cannot use.",
    DomainRequired "domain_required" false "No domain was given and `defaults.domain` is not set.",
    ConfigReadFailed "config_read_failed" false "The configuration file cannot be read.",
    ConfigInvalid "config_invalid" false "The configuration file is not valid.",
    ConfigSaveFailed "config_save_failed" false "The configuration file cannot be written.",
    ConfigKeyUnknown "config_key_unknown" false "There is no configuration key with this name.",
    ConfigValueInvalid "config_value_invalid" false "The value does not fit the configuration key.",
    CredentialUnreadable "credential_unreadable" false "A credential cannot be read from the variable or file that was named.",
    CredentialNotFound "credential_not_found" false "No credential is stored for the domain.",
    SynapseNotConfigured "synapse_not_configured" false "No Synapse was given and `defaults.synapse_domain` is not set.",
    SynapseNotFound "synapse_not_found" false "No Synapse node with this domain is configured.",
    StateDamaged "state_damaged" false "Remembered trust cannot be read. Hypha refuses to continue as if the domain were new.",
    StateLayoutUnsupported "state_layout_unsupported" false "The trust state was written by a different version of Hypha.",
    IdentityNotFound "identity_not_found" false "The site has no signing key.",
    IdentityInvalid "identity_invalid" false "The site's signing key cannot be used.",
    IdentityMismatch "identity_mismatch" false "The site's signing key is not the key its `cmn.json` names.",
    SiteNotFound "site_not_found" false "The site does not exist, or has no signed `cmn.json`.",
    SiteAmbiguous "site_ambiguous" false "There are several sites and none was selected.",
    SiteInvalid "site_invalid" false "Published files of the site are missing or damaged.",
    ServerFailed "server_failed" false "The local web server cannot start.",
    DraftNotFound "draft_not_found" false "The directory has no `spore.core.json`.",
    DraftInvalid "draft_invalid" false "`spore.core.json` is not valid.",
    SourceEntryUnsupported "source_entry_unsupported" false "The source contains a link or a special file.",
    DirectoryExists "directory_exists" false "The target directory exists and is not empty.",
    PathComponentRejected "path_component_rejected" false "The content has a path component that local policy refuses to write.",
    ContentTooLarge "content_too_large" false "The content exceeds a configured limit.",
    DeliveryUnavailable "delivery_unavailable" false "The host offers the content in no way Hypha can use.",
    NotTasted "not_tasted" false "Content has no local verdict yet. `error.spores` lists what to review.",
    Toxic "toxic" false "Content has the local verdict `toxic`.",
    NotCached "not_cached" false "The spore is not in the cache.",
    SporeNotFound "spore_not_found" false "The site or domain lists no such spore.",
    ReplicationForbidden "replication_forbidden" false "The host does not permit others to replicate the spore.",
    UpstreamNotTracked "upstream_not_tracked" false "The directory was not made by `hypha spawn`.",
    LocalModified "local_modified" false "Files differ from the tracked upstream.",
    BondSpecInvalid "bond_spec_invalid" false "The input of `hatch bond sync` is not valid.",
    BondConflict "bond_conflict" false "The URI already belongs to a bond with another relation.",
    BondUnresolved "bond_unresolved" false "No URI is known for the spore of a bond.",
    BondNotFound "bond_not_found" false "`spore.core.json` has no such bond.",
    BondIndexDamaged "bond_index_damaged" false "`.cmn/bonds/bonds.json` cannot be read.",
    GitFailed "git_failed" false "A git command failed.",
    Internal "internal" false "Hypha itself failed.",
}

/// A failed operation: a code for programs, a message for people, and what to do.
#[derive(Debug, Clone)]
pub struct HyphaError {
    pub code: ErrorCode,
    pub message: String,
    pub hint: Option<String>,
    pub retryable: bool,
    /// Further members of the error, for programs.
    pub fields: Box<serde_json::Map<String, serde_json::Value>>,
}

pub type Result<T, E = HyphaError> = std::result::Result<T, E>;

impl HyphaError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
            retryable: code.retryable(),
            fields: Box::default(),
        }
    }

    pub fn with_hint(code: ErrorCode, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self::new(code, message).hint(hint)
    }

    #[must_use]
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    #[must_use]
    pub fn field(mut self, name: &str, value: impl Into<serde_json::Value>) -> Self {
        self.fields.insert(name.to_owned(), value.into());
        self
    }

    /// Say what was being done when the error happened.
    #[must_use]
    pub fn context(mut self, context: impl std::fmt::Display) -> Self {
        self.message = format!("{context}: {}", self.message);
        self
    }

    /// Whether this is the given protocol error.
    pub fn is_protocol(&self, code: substrate::ErrorCode) -> bool {
        self.code == ErrorCode::Protocol(code)
    }

    /// An I/O error, with the path that caused it.
    pub fn io(path: &std::path::Path, error: std::io::Error) -> Self {
        Self::from(error).context(path.display())
    }
}

impl std::fmt::Display for HyphaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for HyphaError {}

impl From<substrate::Error> for HyphaError {
    fn from(error: substrate::Error) -> Self {
        let mut converted = Self::new(ErrorCode::Protocol(error.code()), error.message());
        converted.retryable = error.is_retryable();
        converted.hint = protocol_hint(error.code()).map(str::to_owned);
        if let Some(status) = error.http_status() {
            converted = converted.field("http_status", status);
        }
        converted
    }
}

impl From<std::io::Error> for HyphaError {
    fn from(error: std::io::Error) -> Self {
        substrate::Error::from(error).into()
    }
}

impl From<serde_json::Error> for HyphaError {
    fn from(error: serde_json::Error) -> Self {
        Self::new(ErrorCode::Internal, format!("cannot write JSON: {error}"))
    }
}

/// What a person can do about a protocol error, where that is not obvious.
fn protocol_hint(code: substrate::ErrorCode) -> Option<&'static str> {
    use substrate::ErrorCode as Code;
    Some(match code {
        Code::InvalidScheme | Code::InvalidPath | Code::MissingHash => {
            "use cmn://DOMAIN, cmn://DOMAIN/HASH, cmn://DOMAIN/mycelium/HASH, or cmn://DOMAIN/taste/HASH"
        }
        Code::UriKindMismatch => "pass the URI of the kind of object this command works on",
        Code::HttpAuthenticationRequired | Code::HttpPaymentRequired | Code::HttpForbidden => {
            "if you have access, store it with: hypha credential set DOMAIN --token-secret-file PATH"
        }
        Code::DomainStateRollback
        | Code::DomainStateEquivocation
        | Code::DomainStateJump
        | Code::DomainKeyRotationUnproven => {
            "the domain shows a state that contradicts what was seen before; ask its owner through another channel, and only then run: hypha trust forget DOMAIN"
        }
        Code::KeyUntrusted => "the domain does not confirm the key that signed this",
        Code::HttpNetworkUnavailable => {
            "set network.onion_proxy_url or network.i2p_proxy_url to reach a hidden service"
        }
        _ => return None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::fmt::Write;

    fn reference() -> String {
        let mut text = String::from(
            "# Error Codes\n\n\
             <!-- Generated from src/error.rs. Regenerate: HYPHA_WRITE_DOCS=1 cargo test error_reference -->\n\n\
             A failed command writes one `error` event and exits with a code other than 0.\n\
             `error.code` is one of the values below. `error.retryable` says whether the same\n\
             command can succeed later without a change, and `error.hint`, if present, what to\n\
             do. A rejected command line has the codes of the AFDATA command-line parser.\n\n\
             ## Exit Codes\n\n\
             | Exit code | Meaning |\n| :--- | :--- |\n\
             | `0` | Success |\n\
             | `1` | The command failed; see `error.code` |\n\
             | `2` | The command line was rejected |\n\
             | `4` | The output could not be written |\n\
             | `7` | `hatch bond sync --check` found differences |\n\n\
             ## Hypha\n\n| Code | Meaning |\n| :--- | :--- |\n",
        );
        for code in ErrorCode::OWN {
            writeln!(text, "| `{}` | {} |", code.as_str(), code.meaning()).unwrap();
        }
        text.push_str(
            "\n## Protocol and Transfer\n\n\
             These come from the shared CMN library. The message says which rule was broken.\n\
             `http_request_failed`, `http_rate_limited`, and `http_status` with a server error\n\
             are retryable. `error.http_status` holds the status if there was a response.\n\n",
        );
        for code in substrate::ErrorCode::ALL {
            writeln!(text, "- `{}`", code.as_str()).unwrap();
        }
        text
    }

    #[test]
    fn error_reference_is_current() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/error-codes.md");
        if std::env::var_os("HYPHA_WRITE_DOCS").is_some() {
            std::fs::write(path, reference()).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            reference(),
            "run: HYPHA_WRITE_DOCS=1 cargo test error_reference"
        );
    }

    #[test]
    fn codes_are_lowercase_and_unique() {
        let mut seen = std::collections::HashSet::new();
        let own = ErrorCode::OWN.iter().map(|code| code.as_str());
        for code in own.chain(substrate::ErrorCode::ALL.iter().map(|code| code.as_str())) {
            assert!(
                code.bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit()),
                "{code}"
            );
            assert!(seen.insert(code), "{code} is used twice");
        }
    }
}
