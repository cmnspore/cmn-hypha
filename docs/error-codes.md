# Error Codes

<!-- Generated from src/error.rs. Regenerate: HYPHA_WRITE_DOCS=1 cargo test error_reference -->

A failed command writes one `error` event and exits with a code other than 0.
`error.code` is one of the values below. `error.retryable` says whether the same
command can succeed later without a change, and `error.hint`, if present, what to
do. A rejected command line has the codes of the AFDATA command-line parser.

## Exit Codes

| Exit code | Meaning |
| :--- | :--- |
| `0` | Success |
| `1` | The command failed; see `error.code` |
| `2` | The command line was rejected |
| `4` | The output could not be written |
| `7` | `hatch bond sync --check` found differences |

## Hypha

| Code | Meaning |
| :--- | :--- |
| `argument_invalid` | An argument has a value the command cannot use. |
| `domain_required` | No domain was given and `defaults.domain` is not set. |
| `config_read_failed` | The configuration file cannot be read. |
| `config_invalid` | The configuration file is not valid. |
| `config_save_failed` | The configuration file cannot be written. |
| `config_key_unknown` | There is no configuration key with this name. |
| `config_value_invalid` | The value does not fit the configuration key. |
| `credential_unreadable` | A credential cannot be read from the variable or file that was named. |
| `credential_not_found` | No credential is stored for the domain. |
| `synapse_not_configured` | No Synapse was given and `defaults.synapse_domain` is not set. |
| `synapse_not_found` | No Synapse node with this domain is configured. |
| `state_damaged` | Remembered trust cannot be read. Hypha refuses to continue as if the domain were new. |
| `state_layout_unsupported` | The trust state was written by a different version of Hypha. |
| `identity_not_found` | The site has no signing key. |
| `identity_invalid` | The site's signing key cannot be used. |
| `identity_mismatch` | The site's signing key is not the key its `cmn.json` names. |
| `site_not_found` | The site does not exist, or has no signed `cmn.json`. |
| `site_ambiguous` | There are several sites and none was selected. |
| `site_invalid` | Published files of the site are missing or damaged. |
| `server_failed` | The local web server cannot start. |
| `draft_not_found` | The directory has no `spore.core.json`. |
| `draft_invalid` | `spore.core.json` is not valid. |
| `source_entry_unsupported` | The source contains a link or a special file. |
| `directory_exists` | The target directory exists and is not empty. |
| `path_component_rejected` | The content has a path component that local policy refuses to write. |
| `content_too_large` | The content exceeds a configured limit. |
| `delivery_unavailable` | The host offers the content in no way Hypha can use. |
| `not_tasted` | Content has no local verdict yet. `error.spores` lists what to review. |
| `toxic` | Content has the local verdict `toxic`. |
| `not_cached` | The spore is not in the cache. |
| `spore_not_found` | The site or domain lists no such spore. |
| `replication_forbidden` | The host does not permit others to replicate the spore. |
| `upstream_not_tracked` | The directory was not made by `hypha spawn`. |
| `local_modified` | Files differ from the tracked upstream. |
| `bond_spec_invalid` | The input of `hatch bond sync` is not valid. |
| `bond_conflict` | The URI already belongs to a bond with another relation. |
| `bond_unresolved` | No URI is known for the spore of a bond. |
| `bond_not_found` | `spore.core.json` has no such bond. |
| `bond_index_damaged` | `.cmn/bonds/bonds.json` cannot be read. |
| `git_failed` | A git command failed. |
| `internal` | Hypha itself failed. |

## Protocol and Transfer

These come from the shared CMN library. The message says which rule was broken.
`http_request_failed`, `http_rate_limited`, and `http_status` with a server error
are retryable. `error.http_status` holds the status if there was a response.

- `invalid_json`
- `duplicate_json_key`
- `integer_out_of_range`
- `schema_unknown`
- `schema_invalid`
- `invalid_hash`
- `invalid_key`
- `invalid_signature`
- `unsupported_algorithm`
- `compromised_algorithm`
- `algorithm_not_active`
- `invalid_scheme`
- `invalid_domain`
- `invalid_path`
- `missing_hash`
- `uri_kind_mismatch`
- `invalid_url`
- `insecure_url`
- `private_address`
- `signature_invalid`
- `signing_failed`
- `uri_mismatch`
- `uri_hash_mismatch`
- `domain_mismatch`
- `key_untrusted`
- `key_history_invalid`
- `duplicate_spore_hash`
- `timestamp_in_future`
- `domain_state_rollback`
- `domain_state_equivocation`
- `domain_state_jump`
- `domain_key_rotation_unproven`
- `endpoint_missing`
- `filename_invalid`
- `filename_unassigned`
- `filename_not_nfc`
- `filename_nfc_conflict`
- `filename_portable_conflict`
- `tree_listing_unsorted`
- `tree_hash_mismatch`
- `tree_entry_missing`
- `size_mismatch`
- `blob_hash_mismatch`
- `archive_invalid`
- `archive_entry_forbidden`
- `archive_limit_exceeded`
- `io_error`
- `http_network_unavailable`
- `http_request_failed`
- `http_not_found`
- `http_authentication_required`
- `http_payment_required`
- `http_forbidden`
- `http_rate_limited`
- `http_status`
- `response_too_large`
- `credential_invalid`
