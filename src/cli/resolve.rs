//! Resolve the closed registry into Hypha's typed command model.

use std::str::FromStr;

use agent_first_data::OutputFormat;
use agent_first_data::cli::{
    BuiltCliSpec, CliHandler, CliMain, CliStop, OutputTo, ResolvedInvocation,
    cli_invocation_invalid_event,
};

use serde_json::{Map, Value};
use substrate::{BondDirection, BondRelation, TasteVerdict};

use super::spec;
use super::types::*;

type Read<T> = Result<T, CliStop>;

fn text(invocation: &ResolvedInvocation, id: &str) -> Read<String> {
    Ok(invocation.text(id)?.to_owned())
}

/// An argument that may be missing, or that another legal argument set of the command has.
fn maybe(invocation: &ResolvedInvocation, id: &str) -> Read<Option<String>> {
    if !invocation.declares(id) {
        return Ok(None);
    }
    Ok(invocation.optional_text(id)?.map(str::to_owned))
}

fn texts(invocation: &ResolvedInvocation, id: &str) -> Read<Vec<String>> {
    if !invocation.declares(id) {
        return Ok(Vec::new());
    }
    Ok(invocation
        .texts(id)?
        .into_iter()
        .map(str::to_owned)
        .collect())
}

fn log_filters(invocation: &ResolvedInvocation) -> Read<Vec<String>> {
    Ok(invocation
        .texts("log")?
        .into_iter()
        .flat_map(|entry| entry.split(','))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect())
}

fn invalid(message: &str) -> CliStop {
    CliStop::invalid_argument(message, "run the command with --help")
}

fn relation(text: &str) -> BondRelation {
    BondRelation::from(text)
}

fn verdict(invocation: &ResolvedInvocation) -> Read<TasteVerdict> {
    TasteVerdict::from_str(invocation.text("verdict")?).map_err(|e| invalid(e.message()))
}

fn synapse(invocation: &ResolvedInvocation) -> Read<SynapseArgs> {
    Ok(SynapseArgs {
        selector: maybe(invocation, "synapse")?,
        token: invocation.optional_source("synapse_token_secret")?,
    })
}

fn site(invocation: &ResolvedInvocation) -> Read<SiteArgs> {
    Ok(SiteArgs {
        domain: maybe(invocation, "domain")?,
        site_path: maybe(invocation, "site_path")?,
    })
}

fn spore_ref(invocation: &ResolvedInvocation) -> Read<SporeRef> {
    Ok(match maybe(invocation, "id")? {
        Some(id) => SporeRef::Id(id),
        None => SporeRef::Hash(text(invocation, "hash")?),
    })
}

/// Pairs of a repeated key argument and the value argument after it.
fn pairs(invocation: &ResolvedInvocation, key: &str, value: &str) -> Read<Vec<(String, String)>> {
    let mut pairs = Vec::new();
    let mut open = None;
    for occurrence in invocation.occurrences(&[key, value])? {
        let text = occurrence.text.unwrap_or_default().to_owned();
        if occurrence.argument_id == key {
            open = Some(text);
        } else if let Some(name) = open.take() {
            pairs.push((name, text));
        }
    }
    Ok(pairs)
}

/// The parameters given as `--with KEY` and `--text` or `--json`.
fn with(invocation: &ResolvedInvocation) -> Read<Map<String, Value>> {
    let mut fields = Map::new();
    let mut open = None;
    for occurrence in invocation.occurrences(&["with", "text", "json"])? {
        let text = occurrence.text.unwrap_or_default();
        let value = match occurrence.argument_id {
            "with" => {
                open = Some(text.to_owned());
                continue;
            }
            "json" => serde_json::from_str(text).map_err(|e| invalid(&format!("--json: {e}")))?,
            _ => Value::from(text),
        };
        if let Some(name) = open.take()
            && fields.insert(name.clone(), value).is_some()
        {
            return Err(invalid(&format!("--with {name} is given more than once")));
        }
    }
    Ok(fields)
}

/// The registry every run of Hypha is resolved against, with one handler per action.
pub fn main_cli() -> CliMain<'static, Cli> {
    CliMain::new(spec::cli_spec(), action_handlers)
}

fn action_handlers(cli: &BuiltCliSpec) -> Vec<(String, CliHandler<Cli>)> {
    let mut actions: Vec<String> = cli
        .spec()
        .commands
        .iter()
        .flat_map(|command| command.combinations.iter())
        .map(|combination| combination.action_id.clone())
        .collect();
    actions.sort();
    actions.dedup();
    actions
        .into_iter()
        .map(|action| (action, build_cli as CliHandler<Cli>))
        .collect()
}

fn build_cli(invocation: &ResolvedInvocation) -> Read<Cli> {
    let i = invocation;
    let command = match i.action_id() {
        "sense" => Command::Sense {
            cmn_url: text(i, "uri")?,
            id: maybe(i, "id")?,
        },
        "taste_review" => Command::TasteReview {
            cmn_url: text(i, "uri")?,
            paths: texts(i, "path")?,
            max_file_size_bytes: i.optional_integer("max_file_size_bytes")?,
            synapse: synapse(i)?,
        },
        "taste_record" => Command::TasteRecord {
            cmn_url: text(i, "uri")?,
            verdict: verdict(i)?,
            notes: texts(i, "notes")?,
            domain: maybe(i, "domain")?,
            synapse: synapse(i)?,
        },
        "spawn" => Command::Spawn {
            cmn_url: text(i, "uri")?,
            directory: maybe(i, "directory")?,
            git: i.flag("git")?,
            bond: i.flag("bond")?,
        },
        "grow" => Command::Grow {
            cmn_url: text(i, "uri")?,
            bond: i.flag("bond")?,
        },
        "absorb" => Command::Absorb {
            cmn_urls: texts(i, "uris")?,
        },
        "absorb_discover" => Command::AbsorbDiscover {
            max_depth: i.integer("max_depth")?,
            synapse: synapse(i)?,
        },
        "absorb_clean" => Command::AbsorbClean,
        "bond" => Command::Bond,
        "bond_status" => Command::BondStatus,
        "bond_clean" => Command::BondClean,
        "lineage" => Command::Lineage {
            cmn_url: text(i, "uri")?,
            direction: match i.text("direction")? {
                "out" => BondDirection::Outbound,
                _ => BondDirection::Inbound,
            },
            relations: i.texts("relation")?.into_iter().map(relation).collect(),
            max_depth: i.integer("max_depth")?,
            synapse: synapse(i)?,
        },
        "search" => Command::Search {
            query: text(i, "query")?,
            domain: maybe(i, "domain")?,
            license: maybe(i, "license")?,
            bonds: pairs(i, "bond_relation", "bond_uri")?
                .into_iter()
                .map(|(name, uri)| (relation(&name), uri))
                .collect(),
            limit: i.integer("limit")?,
            synapse: synapse(i)?,
        },
        "hatch" => Command::Hatch {
            id: maybe(i, "id")?,
            name: maybe(i, "name")?,
            version: maybe(i, "version")?,
            domain: maybe(i, "domain")?,
            synopsis: maybe(i, "synopsis")?,
            intent: texts(i, "intent")?,
            mutations: texts(i, "mutations")?,
            license: maybe(i, "license")?,
            entry: maybe(i, "entry")?,
            media_type: maybe(i, "media_type")?,
        },
        "hatch_bond_set" => Command::HatchBondSet {
            cmn_url: text(i, "uri")?,
            relation: maybe(i, "relation")?.as_deref().map(relation),
            id: maybe(i, "id")?,
            reason: maybe(i, "reason")?,
            with: with(i)?,
        },
        "hatch_bond_remove" | "hatch_bond_remove_relation" => Command::HatchBondRemove {
            cmn_url: maybe(i, "uri")?,
            relation: maybe(i, "relation")?.as_deref().map(relation),
        },
        "hatch_bond_clear" => Command::HatchBondClear,
        "hatch_bond_sync" => Command::HatchBondSync {
            relation: relation(i.text("relation")?),
            spec: text(i, "spec")?,
            domain: maybe(i, "domain")?,
            sites: pairs(i, "site", "path")?,
            check: i.flag("check")?,
        },
        "release" | "release_git" => Command::Release {
            site: site(i)?,
            source: maybe(i, "source")?,
            parent_cmn_url: maybe(i, "parent")?,
            restricted: i
                .optional_text("access")?
                .map(|access| access == "restricted"),
            replicable: i.optional_text("replicable")?.map(|answer| answer == "yes"),
            dist: texts(i, "dist")?,
            git_url: maybe(i, "git_url")?,
            git_ref: maybe(i, "git_ref")?,
            expanded: i.flag("expanded")?,
            dry_run: i.flag("dry_run")?,
        },
        "replicate" | "replicate_refs" => Command::Replicate {
            site: site(i)?,
            cmn_urls: texts(i, "uris")?,
        },
        "mycelium_root" => Command::MyceliumRoot {
            domain: text(i, "domain")?,
            site_path: maybe(i, "site_path")?,
            name: maybe(i, "name")?,
            synopsis: maybe(i, "synopsis")?,
            bio: maybe(i, "bio")?,
            endpoints_base_url: maybe(i, "endpoints_base_url")?,
        },
        "mycelium_root_hub" => Command::MyceliumRootHub {
            hub_domain: text(i, "hub")?,
            site_path: maybe(i, "site_path")?,
        },
        "mycelium_rotate" => Command::MyceliumRotate { site: site(i)? },
        "mycelium_status" => Command::MyceliumStatus {
            site: site(i)?,
            id: maybe(i, "id")?,
        },
        "mycelium_serve" => Command::MyceliumServe {
            site: site(i)?,
            port: i.integer("port")?,
        },
        "mycelium_pulse" => Command::MyceliumPulse {
            file: text(i, "file")?,
            synapse: synapse(i)?,
        },
        "mycelium_nutrient_add" => Command::MyceliumNutrientAdd {
            site: site(i)?,
            r#type: text(i, "type")?,
            with: with(i)?,
        },
        "mycelium_nutrient_remove" => Command::MyceliumNutrientRemove {
            site: site(i)?,
            r#type: text(i, "type")?,
        },
        "mycelium_nutrient_clear" => Command::MyceliumNutrientClear { site: site(i)? },
        "mycelium_spore_yank" | "mycelium_spore_yank_hash" => Command::MyceliumSporeYank {
            site: site(i)?,
            spore: spore_ref(i)?,
            purge: i.flag("purge")?,
        },
        "mycelium_spore_unyank" | "mycelium_spore_unyank_hash" => Command::MyceliumSporeUnyank {
            site: site(i)?,
            spore: spore_ref(i)?,
        },
        "synapse_discover" => Command::SynapseDiscover {
            strain_cmn_url: maybe(i, "strain")?,
            synapse: synapse(i)?,
        },
        "synapse_list" => Command::SynapseList,
        "synapse_health" => Command::SynapseHealth {
            synapse: synapse(i)?,
        },
        "synapse_add" => Command::SynapseAdd {
            synapse_url: text(i, "url")?,
        },
        "synapse_remove" => Command::SynapseRemove {
            domain: text(i, "domain")?,
        },
        "synapse_use" => Command::SynapseUse {
            domain: text(i, "domain")?,
        },
        "synapse_config" => Command::SynapseConfig {
            domain: text(i, "domain")?,
            token: Some(i.source("token_secret")?),
        },
        "synapse_config_clear" => Command::SynapseConfig {
            domain: text(i, "domain")?,
            token: None,
        },
        "credential_list" => Command::CredentialList,
        "credential_set" => Command::CredentialSet {
            domain: text(i, "domain")?,
            token: i.source("token_secret")?,
        },
        "credential_remove" => Command::CredentialRemove {
            domain: text(i, "domain")?,
        },
        "trust_list" => Command::TrustList,
        "trust_forget" => Command::TrustForget {
            domain: text(i, "domain")?,
        },
        "cache_list" => Command::CacheList,
        "cache_clean" => Command::CacheClean {
            older_than_days: None,
        },
        "cache_clean_old" => Command::CacheClean {
            older_than_days: Some(i.integer("older_than_days")?),
        },
        "cache_path" => Command::CachePath {
            cmn_url: text(i, "uri")?,
        },
        "config_list" => Command::ConfigList,
        "config_set" => Command::ConfigSet {
            key: text(i, "key")?,
            value: text(i, "value")?,
        },
        "config_unset" => Command::ConfigUnset {
            key: text(i, "key")?,
        },
        "skill_status" | "skill_install" | "skill_uninstall" => {
            let request = agent_first_data::skill::SkillCliRequest::from_invocation(i)?;
            Command::Skill {
                action: request.action(),
                options: request.options().clone(),
                request,
            }
        }
        action => {
            return Err(CliStop::new(
                cli_invocation_invalid_event(&format!(
                    "registry action `{action}` has no typed command builder"
                )),
                1,
            ));
        }
    };

    let plan = i.output_plan();
    Ok(Cli {
        output: plan.output_format().unwrap_or(OutputFormat::Json),
        output_to: plan.output_to().unwrap_or(OutputTo::Split),
        log: log_filters(i)?,
        command,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use agent_first_data::cli::{CLI_HELP_SCHEMA, CliOutcome, render_cli_reference};

    #[test]
    fn every_registered_shape_resolves_and_builds_a_typed_command() {
        let cli = spec::cli_spec().unwrap();
        let app = cli.bind_actions(action_handlers(&cli)).unwrap();
        // Panics naming any combination whose handler reads an id it does not
        // declare; the returned results carry the other half, that every
        // combination `build_cli` accepted actually built.
        for (combination, built) in app.call_every_combination() {
            if let Err(error) = built {
                panic!("{combination} did not build: {:?}", error.event());
            }
        }
    }

    #[test]
    fn unregistered_mixtures_are_refused() {
        let cli = spec::cli_spec().unwrap();
        for line in [
            "absorb",
            "absorb cmn://example.com --discover",
            "bond --clean --status",
            "cache clean",
            "taste cmn://example.com --verdict safe --path src",
            "release --git-ref v1",
            "mycelium spore yank",
            "mycelium root example.com --hub hub.example",
            "credential set example.com",
        ] {
            let argv = std::iter::once("hypha").chain(line.split(' '));
            assert!(cli.resolve_from(argv).is_err(), "{line}");
        }
    }

    fn command(line: &str) -> Command {
        let cli = spec::cli_spec().unwrap();
        let argv = std::iter::once("hypha").chain(line.split(' '));
        let CliOutcome::Run(invocation) = cli.resolve_from(argv).unwrap() else {
            panic!("expected a command");
        };
        build_cli(&invocation).ok().unwrap().command
    }

    #[test]
    fn keyed_values_keep_their_pairs() {
        let Command::HatchBondSet { with, .. } =
            command("hatch bond set --uri cmn://example.com --with a --text 1 --with b --json 1")
        else {
            panic!("wrong command");
        };
        assert_eq!(Value::Object(with), serde_json::json!({"a": "1", "b": 1}));

        let Command::HatchBondSync { sites, .. } = command(
            "hatch bond sync --relation follows --spec - --site a.example --path x=y --site b.example --path z",
        ) else {
            panic!("wrong command");
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(sites, [pair("a.example", "x=y"), pair("b.example", "z")]);
    }

    #[test]
    fn secrets_are_never_values_on_the_command_line() {
        let cli = spec::cli_spec().unwrap();
        for command in &cli.spec().commands {
            for argument in &command.arguments {
                assert!(
                    !argument.argument_id.ends_with("_secret"),
                    "{}",
                    argument.argument_id
                );
            }
        }
    }

    #[test]
    fn help_and_docs_are_generated_from_the_same_registry() {
        let cli = spec::cli_spec().unwrap();
        let CliOutcome::Help(help) = cli.resolve_from(["hypha", "release", "--help"]).unwrap()
        else {
            panic!("expected help");
        };
        assert_eq!(help.model().schema, CLI_HELP_SCHEMA);
        assert_eq!(help.model().shapes.len(), 2);
        let docs = render_cli_reference(&cli);
        assert!(docs.contains("closed `cli-spec-v3` registry"));
        assert!(docs.contains("hypha mycelium serve"));
    }
}
