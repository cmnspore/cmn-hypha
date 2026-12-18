//! Resolve the closed registry into Hypha's typed command model.

use std::str::FromStr;

use agent_first_data::{
    BuiltCliSpec, CliHandler, CliMain, CliStop, OutputFormat, OutputTo, ResolvedInvocation,
    cli_invocation_invalid_event,
};

use super::spec;
use super::types::*;

fn required_string(invocation: &ResolvedInvocation, id: &str) -> Result<String, CliStop> {
    Ok(invocation.text(id)?.to_string())
}

fn optional_string(invocation: &ResolvedInvocation, id: &str) -> Result<Option<String>, CliStop> {
    Ok(invocation.optional_text(id)?.map(str::to_string))
}

fn repeated_strings(invocation: &ResolvedInvocation, id: &str) -> Result<Vec<String>, CliStop> {
    Ok(invocation
        .texts(id)?
        .into_iter()
        .map(str::to_string)
        .collect())
}

fn optional_strings(
    invocation: &ResolvedInvocation,
    id: &str,
) -> Result<Option<Vec<String>>, CliStop> {
    let values = repeated_strings(invocation, id)?;
    Ok((!values.is_empty()).then_some(values))
}

fn log_filters(invocation: &ResolvedInvocation) -> Result<Vec<String>, CliStop> {
    Ok(invocation
        .texts("log")?
        .into_iter()
        .flat_map(|entry| {
            entry
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
        })
        .map(str::to_string)
        .collect())
}

/// Read `id` where the matched combination declares it, and take the type's
/// empty value where it does not: for the arguments an action's combinations
/// split between them, such as `uris` and `discover`.
fn declared<T: Default>(
    invocation: &ResolvedInvocation,
    id: &str,
    read: fn(&ResolvedInvocation, &str) -> Result<T, CliStop>,
) -> Result<T, CliStop> {
    if invocation.declares(id) {
        read(invocation, id)
    } else {
        Ok(T::default())
    }
}

fn flag(invocation: &ResolvedInvocation, id: &str) -> Result<bool, CliStop> {
    Ok(invocation.flag(id)?)
}

fn parsed<T, E: std::fmt::Display>(value: Result<T, E>) -> Result<T, CliStop> {
    value.map_err(|error| {
        CliStop::invalid_argument(
            &error.to_string(),
            "run `hypha --help` and choose one registered combination",
        )
    })
}

fn optional_verdict(
    invocation: &ResolvedInvocation,
) -> Result<Option<substrate::TasteVerdict>, CliStop> {
    optional_string(invocation, "verdict")?
        .map(|value| parsed(substrate::TasteVerdict::from_str(&value)))
        .transpose()
}

fn optional_relation(
    invocation: &ResolvedInvocation,
) -> Result<Option<substrate::BondRelation>, CliStop> {
    declared(invocation, "relation", optional_string)?
        .map(|value| parsed(substrate::BondRelation::from_str(&value)))
        .transpose()
}

fn required_relation(
    invocation: &ResolvedInvocation,
    id: &str,
) -> Result<substrate::BondRelation, CliStop> {
    parsed(substrate::BondRelation::from_str(invocation.text(id)?))
}

fn unsupported(flag: &str) -> CliStop {
    CliStop::invalid_argument(
        &format!("unsupported --{flag} value"),
        "run `hypha --help` and choose one registered combination",
    )
}

fn optional_dist(invocation: &ResolvedInvocation) -> Result<Option<DistArg>, CliStop> {
    match invocation.optional_text("dist")? {
        None => Ok(None),
        Some("archive") => Ok(Some(DistArg::Archive)),
        Some("git") => Ok(Some(DistArg::Git)),
        Some(_) => Err(unsupported("dist")),
    }
}

fn optional_vcs(invocation: &ResolvedInvocation) -> Result<Option<VcsArg>, CliStop> {
    match invocation.optional_text("vcs")? {
        None => Ok(None),
        Some("git") => Ok(Some(VcsArg::Git)),
        Some("none") => Ok(Some(VcsArg::None)),
        Some(_) => Err(unsupported("vcs")),
    }
}

fn optional_direction(invocation: &ResolvedInvocation) -> Result<Option<DirectionArg>, CliStop> {
    match invocation.optional_text("direction")? {
        None => Ok(None),
        Some("in") => Ok(Some(DirectionArg::In)),
        Some("out") => Ok(Some(DirectionArg::Out)),
        Some(_) => Err(unsupported("direction")),
    }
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

fn build_cli(invocation: &ResolvedInvocation) -> Result<Cli, CliStop> {
    let command = match invocation.action_id() {
        "sense" => Commands::Sense {
            uri: required_string(invocation, "uri")?,
            id: optional_string(invocation, "id")?,
        },
        "taste" => Commands::Taste {
            uri: required_string(invocation, "uri")?,
            verdict: optional_verdict(invocation)?,
            notes: optional_string(invocation, "notes")?,
            synapse: optional_string(invocation, "synapse")?,
            synapse_token_secret: optional_string(invocation, "synapse_token_secret")?,
            domain: optional_string(invocation, "domain")?,
        },
        "spawn" => Commands::Spawn {
            uri: required_string(invocation, "uri")?,
            directory: optional_string(invocation, "directory")?,
            vcs: optional_vcs(invocation)?,
            dist: optional_dist(invocation)?,
            bond: flag(invocation, "bond")?,
        },
        "grow" => Commands::Grow {
            dist: optional_dist(invocation)?,
            synapse: optional_string(invocation, "synapse")?,
            synapse_token_secret: optional_string(invocation, "synapse_token_secret")?,
            bond: flag(invocation, "bond")?,
        },
        "absorb" => Commands::Absorb {
            uris: declared(invocation, "uris", repeated_strings)?,
            discover: declared(invocation, "discover", flag)?,
            synapse: optional_string(invocation, "synapse")?,
            synapse_token_secret: optional_string(invocation, "synapse_token_secret")?,
            max_depth: invocation.integer::<u32>("max_depth")?,
        },
        "bond" => Commands::Bond {
            clean: flag(invocation, "clean")?,
            status: flag(invocation, "status")?,
        },
        "replicate" => Commands::Replicate {
            uris: declared(invocation, "uris", repeated_strings)?,
            refs: declared(invocation, "refs", flag)?,
            domain: required_string(invocation, "domain")?,
            site_path: optional_string(invocation, "site_path")?,
        },
        "hatch" => Commands::Hatch {
            id: optional_string(invocation, "id")?,
            version: optional_string(invocation, "version")?,
            name: optional_string(invocation, "name")?,
            domain: optional_string(invocation, "domain")?,
            synopsis: optional_string(invocation, "synopsis")?,
            intent: repeated_strings(invocation, "intent")?,
            mutations: repeated_strings(invocation, "mutations")?,
            license: optional_string(invocation, "license")?,
            command: None,
        },
        "hatch_bond_set" => hatch_subcommand(HatchCommands::Bond {
            command: HatchBondCommands::Set {
                uri: required_string(invocation, "uri")?,
                relation: optional_relation(invocation)?,
                id: optional_string(invocation, "id")?,
                reason: optional_string(invocation, "reason")?,
                with_entries: repeated_strings(invocation, "with")?,
            },
        }),
        "hatch_bond_remove" => hatch_subcommand(HatchCommands::Bond {
            command: HatchBondCommands::Remove {
                uri: declared(invocation, "uri", optional_string)?,
                relation: optional_relation(invocation)?,
            },
        }),
        "hatch_bond_clear" => hatch_subcommand(HatchCommands::Bond {
            command: HatchBondCommands::Clear,
        }),
        "hatch_bond_sync" => hatch_subcommand(HatchCommands::Bond {
            command: HatchBondCommands::Sync {
                relation: required_relation(invocation, "relation")?,
                spec: required_string(invocation, "spec")?,
                domain: optional_string(invocation, "domain")?,
                site_path: optional_string(invocation, "site_path")?,
                sites: repeated_strings(invocation, "site")?,
                check: flag(invocation, "check")?,
            },
        }),
        "hatch_tree_set" => hatch_subcommand(HatchCommands::Tree {
            command: HatchTreeCommands::Set {
                algorithm: optional_string(invocation, "algorithm")?,
                exclude_names: optional_strings(invocation, "exclude_names")?,
                follow_rules: optional_strings(invocation, "follow_rules")?,
            },
        }),
        "hatch_tree_show" => hatch_subcommand(HatchCommands::Tree {
            command: HatchTreeCommands::Show,
        }),
        "release" => Commands::Release {
            domain: required_string(invocation, "domain")?,
            source: optional_string(invocation, "source")?,
            site_path: optional_string(invocation, "site_path")?,
            dist_git: declared(invocation, "dist_git", optional_string)?,
            dist_ref: declared(invocation, "dist_ref", optional_string)?,
            archive: optional_string(invocation, "archive")?.unwrap_or_else(|| "zstd".to_string()),
            dry_run: flag(invocation, "dry_run")?,
        },
        "lineage" => Commands::Lineage {
            uri: required_string(invocation, "uri")?,
            direction: optional_direction(invocation)?,
            synapse: optional_string(invocation, "synapse")?,
            synapse_token_secret: optional_string(invocation, "synapse_token_secret")?,
            max_depth: invocation.integer::<u32>("max_depth")?,
        },
        "search" => Commands::Search {
            query: required_string(invocation, "query")?,
            synapse: optional_string(invocation, "synapse")?,
            synapse_token_secret: optional_string(invocation, "synapse_token_secret")?,
            domain: optional_string(invocation, "domain")?,
            license: optional_string(invocation, "license")?,
            bonds: optional_string(invocation, "bonds")?,
            limit: invocation.integer::<u32>("limit")?,
        },
        "mycelium_root" => Commands::Mycelium {
            action: MyceliumAction::Root {
                domain: declared(invocation, "domain", optional_string)?,
                hub: declared(invocation, "hub", optional_string)?,
                site_path: optional_string(invocation, "site_path")?,
                name: optional_string(invocation, "name")?,
                synopsis: optional_string(invocation, "synopsis")?,
                bio: optional_string(invocation, "bio")?,
                endpoints_base: declared(invocation, "endpoints_base", optional_string)?,
            },
        },
        "mycelium_status" => Commands::Mycelium {
            action: MyceliumAction::Status {
                domain: declared(invocation, "domain", optional_string)?,
                site_path: optional_string(invocation, "site_path")?,
                id: declared(invocation, "id", optional_string)?,
            },
        },
        "mycelium_serve" => Commands::Mycelium {
            action: MyceliumAction::Serve {
                domain: optional_string(invocation, "domain")?,
                site_path: optional_string(invocation, "site_path")?,
                port: invocation.integer::<u16>("port")?,
            },
        },
        "mycelium_nutrient_add" => Commands::Mycelium {
            action: MyceliumAction::Nutrient {
                command: NutrientCommands::Add {
                    domain: required_string(invocation, "domain")?,
                    method_type: required_string(invocation, "type")?,
                    with_entries: repeated_strings(invocation, "with")?,
                    site_path: optional_string(invocation, "site_path")?,
                },
            },
        },
        "mycelium_nutrient_remove" => Commands::Mycelium {
            action: MyceliumAction::Nutrient {
                command: NutrientCommands::Remove {
                    domain: required_string(invocation, "domain")?,
                    method_type: required_string(invocation, "type")?,
                    site_path: optional_string(invocation, "site_path")?,
                },
            },
        },
        "mycelium_nutrient_clear" => Commands::Mycelium {
            action: MyceliumAction::Nutrient {
                command: NutrientCommands::Clear {
                    domain: required_string(invocation, "domain")?,
                    site_path: optional_string(invocation, "site_path")?,
                },
            },
        },
        "mycelium_spore_yank" => Commands::Mycelium {
            action: MyceliumAction::Spore {
                command: SporeCommands::Yank {
                    id: required_string(invocation, "id")?,
                    domain: optional_string(invocation, "domain")?,
                    site_path: optional_string(invocation, "site_path")?,
                    purge: flag(invocation, "purge")?,
                },
            },
        },
        "mycelium_spore_unyank" => Commands::Mycelium {
            action: MyceliumAction::Spore {
                command: SporeCommands::Unyank {
                    id: required_string(invocation, "id")?,
                    domain: optional_string(invocation, "domain")?,
                    site_path: optional_string(invocation, "site_path")?,
                },
            },
        },
        "mycelium_pulse" => Commands::Mycelium {
            action: MyceliumAction::Pulse {
                synapse: optional_string(invocation, "synapse")?,
                synapse_token_secret: optional_string(invocation, "synapse_token_secret")?,
                file: required_string(invocation, "file")?,
            },
        },
        "synapse_discover" => Commands::Synapse {
            action: SynapseAction::Discover {
                synapse: optional_string(invocation, "synapse")?,
                synapse_token_secret: optional_string(invocation, "synapse_token_secret")?,
            },
        },
        "synapse_list" => Commands::Synapse {
            action: SynapseAction::List,
        },
        "synapse_health" => Commands::Synapse {
            action: SynapseAction::Health {
                synapse: optional_string(invocation, "synapse")?,
                synapse_token_secret: optional_string(invocation, "synapse_token_secret")?,
            },
        },
        "synapse_add" => Commands::Synapse {
            action: SynapseAction::Add {
                url: required_string(invocation, "url")?,
            },
        },
        "synapse_remove" => Commands::Synapse {
            action: SynapseAction::Remove {
                domain: required_string(invocation, "domain")?,
            },
        },
        "synapse_use" => Commands::Synapse {
            action: SynapseAction::Use {
                domain: required_string(invocation, "domain")?,
            },
        },
        "synapse_config" => Commands::Synapse {
            action: SynapseAction::Config {
                domain: required_string(invocation, "domain")?,
                token_secret: optional_string(invocation, "token_secret")?,
            },
        },
        "cache_list" => Commands::Cache {
            action: CacheAction::List,
        },
        "cache_clean" => Commands::Cache {
            action: CacheAction::Clean {
                all: flag(invocation, "all")?,
            },
        },
        "cache_path" => Commands::Cache {
            action: CacheAction::Path {
                uri: required_string(invocation, "uri")?,
            },
        },
        "config_list" => Commands::Config {
            action: ConfigAction::List,
        },
        "config_set" => Commands::Config {
            action: ConfigAction::Set {
                key: required_string(invocation, "key")?,
                value: required_string(invocation, "value")?,
            },
        },
        "skill_status" | "skill_install" | "skill_uninstall" => {
            let request = agent_first_data::skill::SkillCliRequest::from_invocation(invocation)?;
            Commands::Skill {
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

    Ok(Cli {
        output: invocation
            .output_plan()
            .output_format()
            .unwrap_or(OutputFormat::Json),
        output_to: invocation
            .output_plan()
            .output_to()
            .unwrap_or(OutputTo::Split),
        log: log_filters(invocation)?,
        command,
    })
}

fn hatch_subcommand(command: HatchCommands) -> Commands {
    Commands::Hatch {
        id: None,
        version: None,
        name: None,
        domain: None,
        synopsis: None,
        intent: Vec::new(),
        mutations: Vec::new(),
        license: None,
        command: Some(command),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use agent_first_data::{CliOutcome, render_cli_reference};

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
    fn parser_known_relationships_are_closed_combinations() {
        let cli = spec::cli_spec().unwrap();
        for argv in [
            vec!["hypha", "absorb"],
            vec!["hypha", "replicate", "--domain", "example.com"],
            vec![
                "hypha",
                "release",
                "--domain",
                "example.com",
                "--dist-git",
                "https://example.com/repo",
            ],
            vec!["hypha", "mycelium", "status", "--id", "tool"],
            vec![
                "hypha",
                "mycelium",
                "root",
                "example.com",
                "--hub",
                "hub.example",
            ],
        ] {
            let error = cli.resolve_from(argv).unwrap_err();
            assert_eq!(
                error.rule,
                agent_first_data::CliErrorRule::UnregisteredCombination
            );
        }
    }

    #[test]
    fn secret_arguments_are_derived_from_their_names() {
        let cli = spec::cli_spec().unwrap();
        let secrets: Vec<&agent_first_data::ArgSpec> = cli
            .spec()
            .commands
            .iter()
            .flat_map(|command| command.arguments.iter())
            .filter(|argument| argument.argument_id.ends_with("_secret"))
            .collect();
        assert!(!secrets.is_empty());
        assert!(secrets.iter().all(|argument| argument.sensitive));
    }

    #[test]
    fn help_and_docs_are_generated_from_the_same_registry() {
        let cli = spec::cli_spec().unwrap();
        let CliOutcome::Help(help) = cli.resolve_from(["hypha", "release", "--help"]).unwrap()
        else {
            panic!("expected help");
        };
        assert_eq!(help.model().schema, "cli-help-v2");
        assert_eq!(help.model().shapes.len(), 2);
        assert!(
            help.model()
                .shapes
                .iter()
                .any(|shape| shape.usage.contains("--dist-git"))
        );
        let docs = render_cli_reference(&cli);
        assert!(docs.contains("closed `cli-spec-v1` registry"));
        assert!(docs.contains("hypha mycelium serve"));
    }
}
