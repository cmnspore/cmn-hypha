use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use agent_first_data::cli::ValueSource;
use agent_first_data::secret::SecretString;
use serde::Serialize;
use serde_json::Value;
use substrate::{Access, CmnUri, Domain, SporeDist};

use super::*;
use crate::api::{OutSink, Output};
use crate::content::Selection;
use crate::error::{ErrorCode, HyphaError, Result};
use crate::session::Session;
use crate::site::Site;
use crate::workdir::current_dir;
use crate::{config, mycelium, skill_admin, spore, synapse, trust, visitor};

/// `hatch bond sync --check` found a difference. Neither success nor a failure to check.
const DRIFT_EXIT_CODE: u8 = 1;

fn emit_startup(out: &Output, cli: &Cli, log: &agent_first_data::cli::LogFilters) {
    if log.enabled("startup") {
        let mut args = match serde_json::to_value(&cli.command) {
            Ok(args) => args,
            Err(err) => {
                out.warn(
                    "startup_args_serialize_error",
                    &format!("Failed to serialize parsed CLI arguments: {err}"),
                );
                serde_json::json!({
                    "serialization_error": err.to_string(),
                })
            }
        };
        if let Some(obj) = args.as_object_mut() {
            obj.insert(
                "output".to_string(),
                serde_json::Value::String(cli.output.as_str().to_string()),
            );
            obj.insert(
                "output_to".to_string(),
                serde_json::Value::String(cli.output_to.as_str().to_string()),
            );
            match serde_json::to_value(log.as_slice()) {
                Ok(log_value) => {
                    obj.insert("log".to_string(), log_value);
                }
                Err(err) => {
                    out.warn(
                        "startup_log_filter_serialize_error",
                        &format!("Failed to serialize CLI log filters: {err}"),
                    );
                }
            }
        }
        out.startup(args);
    }
}

fn secret(source: Option<ValueSource>) -> Result<Option<SecretString>> {
    source.as_ref().map(read_secret).transpose()
}

/// Read a token. Editors and `echo` end a file with a line break that is not part of it.
fn read_secret(source: &ValueSource) -> Result<SecretString> {
    let secret = source
        .read_secret()
        .map_err(|e| HyphaError::new(ErrorCode::CredentialUnreadable, e.to_string()))?;
    let text = secret.expose_secret();
    let token = text.strip_suffix('\n').unwrap_or(text);
    Ok(SecretString::new(token.strip_suffix('\r').unwrap_or(token)))
}

fn select(site: &SiteArgs) -> Result<Site> {
    let config = config::HyphaConfig::load()?;
    Site::select(&config, site.domain.as_deref(), site.site_path.as_deref())
}

/// The text of a file, or of standard input for `-`.
fn read_input(path: &str) -> Result<String> {
    if path == "-" {
        return Ok(std::io::read_to_string(std::io::stdin())?);
    }
    let path = PathBuf::from(path);
    std::fs::read_to_string(&path).map_err(|e| HyphaError::io(&path, e))
}

fn value(result: impl Serialize) -> Result<Value> {
    Ok(serde_json::to_value(result)?)
}

/// Run a resolved command. `emitter` is the one the CLI lifecycle built for
/// the plan, used by verbs that write through it; the rest write through an
/// [`Output`] on the same plan.
pub fn execute(cli: Cli, emitter: &mut agent_first_data::cli::ProcessEmitter) -> ExitCode {
    let log = agent_first_data::cli::LogFilters::new(&cli.log);
    let out = Output::with_output_to(cli.output, cli.output_to);
    emit_startup(&out, &cli, &log);

    match cli.command {
        Command::Skill { request, .. } => skill_admin::handle_skill(&request, emitter),
        Command::HatchBondSync {
            relation,
            spec,
            domain,
            sites,
            check,
        } => match bond_sync(relation, &spec, domain, sites, check) {
            Ok(outcome) if outcome.drift => out.ok_with_code(outcome.result, DRIFT_EXIT_CODE),
            outcome => out.finish_with(outcome.map(|outcome| outcome.result)),
        },
        command => {
            let outcome = tokio::runtime::Runtime::new()
                .map_err(|e| HyphaError::new(ErrorCode::Internal, format!("async runtime: {e}")))
                .and_then(|runtime| runtime.block_on(run(&out, command)));
            out.finish_with(outcome)
        }
    }
}

fn bond_sync(
    relation: substrate::BondRelation,
    spec: &str,
    domain: Option<String>,
    sites: Vec<(String, String)>,
    check: bool,
) -> Result<spore::BondSyncOutcome> {
    let default = config::HyphaConfig::load()?.defaults.domain;
    let request = spore::BondSync {
        relation,
        spec: read_input(spec)?,
        domain: domain
            .or(default)
            .as_deref()
            .map(Domain::parse)
            .transpose()?,
        sites: sites
            .into_iter()
            .map(|(domain, path)| Ok((Domain::parse(&domain)?, path)))
            .collect::<Result<_>>()?,
        check,
    };
    spore::bond_sync(&current_dir()?, request)
}

async fn run(out: &Output, command: Command) -> Result<Value> {
    let sink = OutSink(out);
    let session = || Session::open(&sink);
    match command {
        Command::Sense { cmn_url, id } => {
            visitor::sense(&session()?, &cmn_url, id.as_deref()).await
        }
        Command::TasteReview {
            cmn_url,
            paths,
            max_file_size_bytes,
            synapse,
        } => {
            let request = visitor::ReviewTaste {
                uri: &cmn_url,
                selection: Selection::new(&paths, max_file_size_bytes)?,
                synapse: synapse.selector.as_deref(),
                synapse_token: secret(synapse.token)?,
            };
            visitor::review_taste(&session()?, request).await
        }
        Command::TasteRecord {
            cmn_url,
            verdict,
            notes,
            domain,
            synapse,
        } => {
            let request = visitor::RecordTaste {
                uri: &cmn_url,
                verdict,
                notes,
                domain: domain.as_deref(),
                synapse: synapse.selector.as_deref(),
                synapse_token: secret(synapse.token)?,
            };
            visitor::record_taste(&session()?, request).await
        }
        Command::Spawn {
            cmn_url,
            directory,
            git,
            bond,
        } => {
            let request = visitor::Spawn {
                uri: &cmn_url,
                directory: directory.as_deref(),
                git,
                bond,
            };
            visitor::spawn(&session()?, request).await
        }
        Command::Grow { cmn_url, bond } => {
            visitor::grow(&session()?, &current_dir()?, &cmn_url, bond).await
        }
        Command::Absorb { cmn_urls } => {
            visitor::absorb(&session()?, &current_dir()?, &cmn_urls).await
        }
        Command::AbsorbDiscover { max_depth, synapse } => {
            let (session, dir) = (session()?, current_dir()?);
            let found = visitor::discover_descendants(
                &session,
                &dir,
                synapse.selector.as_deref(),
                secret(synapse.token)?,
                max_depth,
            )
            .await?;
            visitor::absorb(&session, &dir, &found).await
        }
        Command::AbsorbClean => visitor::clean_absorbed(&current_dir()?),
        Command::Bond => visitor::bond(&session()?, &current_dir()?).await,
        Command::BondStatus => visitor::bond_status(&current_dir()?),
        Command::BondClean => visitor::bond_clean(&current_dir()?),
        Command::Lineage {
            cmn_url,
            direction,
            relations,
            max_depth,
            synapse,
        } => {
            let request = visitor::Lineage {
                uri: &cmn_url,
                direction,
                relations,
                max_depth,
                synapse: synapse.selector.as_deref(),
                synapse_token: secret(synapse.token)?,
            };
            visitor::lineage(&session()?, request).await
        }
        Command::Search {
            query,
            domain,
            license,
            bonds,
            limit,
            synapse,
        } => {
            let request = visitor::Search {
                text: &query,
                domain: domain.as_deref(),
                license: license.as_deref(),
                bonds: bonds
                    .into_iter()
                    .map(|(relation, uri)| Ok((relation, CmnUri::parse(&uri)?)))
                    .collect::<Result<_>>()?,
                limit,
                synapse: synapse.selector.as_deref(),
                synapse_token: secret(synapse.token)?,
            };
            visitor::search(&session()?, request).await
        }
        Command::Hatch {
            id,
            name,
            version,
            domain,
            synopsis,
            intent,
            mutations,
            license,
            entry,
            media_type,
        } => {
            let change = spore::Hatch {
                id,
                name,
                version,
                domain,
                synopsis,
                intent,
                mutations,
                license,
                entry,
                media_type,
            };
            let default = config::HyphaConfig::load()?.defaults.domain;
            value(spore::hatch(&current_dir()?, change, default.as_deref())?)
        }
        Command::HatchBondSet {
            cmn_url,
            relation,
            id,
            reason,
            with,
        } => {
            let change = spore::BondChange {
                uri: cmn_url,
                relation,
                id,
                reason,
                with,
            };
            value(spore::bond_set(&current_dir()?, change)?)
        }
        Command::HatchBondRemove { cmn_url, relation } => value(spore::bond_remove(
            &current_dir()?,
            cmn_url.as_deref(),
            relation.as_ref(),
        )?),
        Command::HatchBondClear => value(spore::bond_clear(&current_dir()?)?),
        Command::Release {
            site,
            source,
            parent_cmn_url,
            restricted,
            replicable,
            dist,
            git_url,
            git_ref,
            expanded,
            dry_run,
        } => {
            let delivery = spore::Delivery {
                access: restricted.map(|restricted| match restricted {
                    true => Access::Restricted,
                    false => Access::Public,
                }),
                replicable,
                dist: dist
                    .iter()
                    .map(|way| match way.as_str() {
                        "tree" => SporeDist::Tree {},
                        _ => SporeDist::Archive {},
                    })
                    .collect(),
                git: git_url.map(|url| SporeDist::Git { url, git_ref }),
            };
            spore::release(spore::Release {
                site: &select(&site)?,
                source: match source {
                    Some(source) => PathBuf::from(source),
                    None => current_dir()?,
                },
                parent: parent_cmn_url.as_deref().map(CmnUri::parse).transpose()?,
                delivery,
                expanded,
                dry_run,
            })
        }
        Command::Replicate { site, cmn_urls } => {
            let site = select(&site)?;
            let uris = if cmn_urls.is_empty() {
                spore::declared_bonds(&current_dir()?, &site)?
            } else {
                cmn_urls
            };
            spore::replicate(&session()?, &site, &uris).await
        }
        Command::MyceliumRoot {
            domain,
            site_path,
            name,
            synopsis,
            bio,
            endpoints_base_url,
        } => mycelium::root(
            &Site::new(Domain::parse(&domain)?, site_path.as_deref()),
            mycelium::Description {
                name,
                synopsis,
                bio,
            },
            endpoints_base_url.as_deref(),
        ),
        Command::MyceliumRootHub {
            hub_domain,
            site_path,
        } => mycelium::hub_root(&hub_domain, site_path.as_deref()),
        Command::MyceliumRotate { site } => mycelium::rotate(&select(&site)?),
        Command::MyceliumStatus { site, id } => {
            let all = site.domain.is_none() && site.site_path.is_none() && id.is_none();
            let site = if all { None } else { Some(select(&site)?) };
            mycelium::status(site.as_ref(), id.as_deref())
        }
        Command::MyceliumServe { site, port } => mycelium::serve(out, &select(&site)?, port),
        Command::MyceliumPulse { file, synapse } => {
            mycelium::pulse(
                &session()?,
                &file,
                synapse.selector.as_deref(),
                secret(synapse.token)?,
            )
            .await
        }
        Command::MyceliumNutrientAdd { site, r#type, with } => {
            mycelium::nutrient_add(&select(&site)?, &r#type, with)
        }
        Command::MyceliumNutrientRemove { site, r#type } => {
            mycelium::nutrient_remove(&select(&site)?, &r#type)
        }
        Command::MyceliumNutrientClear { site } => mycelium::nutrient_clear(&select(&site)?),
        Command::MyceliumSporeYank { site, spore, purge } => {
            mycelium::yank(&select(&site)?, which(&spore), purge)
        }
        Command::MyceliumSporeUnyank { site, spore } => {
            mycelium::unyank(&select(&site)?, which(&spore))
        }
        Command::SynapseDiscover {
            strain_cmn_url,
            synapse,
        } => {
            synapse::discover(
                &session()?,
                strain_cmn_url.as_deref(),
                synapse.selector.as_deref(),
                secret(synapse.token)?,
            )
            .await
        }
        Command::SynapseList => synapse::list(),
        Command::SynapseHealth { synapse } => {
            let token = secret(synapse.token)?;
            synapse::health(&session()?, synapse.selector.as_deref(), token).await
        }
        Command::SynapseAdd { synapse_url } => synapse::add(&synapse_url),
        Command::SynapseRemove { domain } => synapse::remove(&domain),
        Command::SynapseUse { domain } => synapse::use_default(&domain),
        Command::SynapseConfig { domain, token } => synapse::set_token(&domain, secret(token)?),
        Command::CredentialList => Ok(trust::credential_list()),
        Command::CredentialSet { domain, token } => {
            trust::credential_set(&domain, read_secret(&token)?)
        }
        Command::CredentialRemove { domain } => trust::credential_remove(&domain),
        Command::TrustList => trust::list(),
        Command::TrustForget { domain } => trust::forget(&domain),
        Command::CacheList => session()?.cache.list(),
        Command::CacheClean { older_than_days } => {
            let age = older_than_days.map(|days| Duration::from_secs(u64::from(days) * 86_400));
            // Damaged trust state must not keep anyone from freeing space.
            crate::cache::Cache::open(&config::HyphaConfig::load()?).clean(age)
        }
        Command::CachePath { cmn_url } => session()?.cache.path(&CmnUri::parse(&cmn_url)?),
        Command::ConfigList => config::list(),
        Command::ConfigSet { key, value } => config::set(&key, &value),
        Command::ConfigUnset { key } => config::unset(&key),
        Command::HatchBondSync { .. } | Command::Skill { .. } => Err(HyphaError::new(
            ErrorCode::Internal,
            "this command is handled elsewhere",
        )),
    }
}

fn which(spore: &SporeRef) -> mycelium::Which<'_> {
    match spore {
        SporeRef::Id(id) => mycelium::Which::Id(id),
        SporeRef::Hash(hash) => mycelium::Which::Hash(hash),
    }
}
