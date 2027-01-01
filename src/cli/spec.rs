//! Hypha's closed `cli-spec-v3` registry.
//!
//! This is the single source for argv parsing, typed values, legal argument
//! combinations, output contracts, help-v4, and the generated CLI reference.

use agent_first_data::cli::{
    ArgGroup, ArgSpec, BuiltCliSpec, CliSpec, CliSpecError, Combination, CommandSpec, OutputSpec,
    SourceChannel, SourcedArg, build_afdata_cli,
};

const VERDICTS: [&str; 5] = ["sweet", "fresh", "safe", "rotten", "toxic"];

fn protocol_output() -> OutputSpec {
    OutputSpec::protocol(
        ["json", "yaml", "plain"],
        ["split", "stdout", "stderr"],
        "json",
        "split",
    )
    .file_sinks(["stdout", "stderr"])
}

/// One command, or one of its legal argument sets.
struct Leaf {
    command: CommandSpec,
    combination: Combination,
    optional: Vec<String>,
    required: Vec<String>,
}

impl Leaf {
    /// `action` is both the action and the name of the argument set.
    fn new<const N: usize>(path: [&str; N], action: &str, about: &str) -> Self {
        Self {
            command: CommandSpec::new(path).about(about).arg(log_arg()),
            combination: Combination::new(action).action(action),
            optional: vec!["log".to_owned()],
            required: Vec::new(),
        }
    }

    fn req(mut self, argument: ArgSpec) -> Self {
        self.required.push(argument.argument_id.clone());
        self.command = self.command.arg(argument);
        self
    }

    fn opt(mut self, argument: ArgSpec) -> Self {
        self.optional.push(argument.argument_id.clone());
        self.command = self.command.arg(argument);
        self
    }

    /// Arguments that depend on each other.
    fn group<const N: usize>(mut self, arguments: [ArgSpec; N], group: ArgGroup) -> Self {
        for argument in arguments {
            self.command = self.command.arg(argument);
        }
        self.combination = self.combination.group(group);
        self
    }

    /// A secret, given by naming where it is.
    fn secret(mut self, secret: &SourcedArg, required: bool) -> Self {
        self.command = self.command.sourced(secret);
        let group = secret.group();
        let group = if required { group.required() } else { group };
        self.combination = self.combination.group(group);
        self
    }

    /// Say how this argument set differs from the others of its command.
    fn case(mut self, about: &str) -> Self {
        self.combination = self.combination.about(about);
        self
    }

    fn synapse(self) -> Self {
        self.opt(ArgSpec::option("--synapse", "DOMAIN_OR_URL").about("Synapse node to use"))
            .secret(&synapse_token(), false)
    }

    /// The site a command changes. `defaults.domain` stands in for a missing domain.
    fn site(self) -> Self {
        self.opt(ArgSpec::positional("domain", 0, "DOMAIN").about("Domain of the site"))
            .opt(site_path())
    }

    fn done(self) -> CommandSpec {
        self.command.combination(
            self.combination
                .required(self.required)
                .optional(self.optional)
                .output(protocol_output()),
        )
    }

    /// Finish with another legal argument set for the same command. Both share the
    /// optional arguments given so far; `about` says what this one is for.
    fn or(self, other: Alternative) -> CommandSpec {
        self.or_each([other])
    }

    fn or_each<const N: usize>(mut self, others: [Alternative; N]) -> CommandSpec {
        let mut combinations = Vec::new();
        for other in others {
            let mut combination = Combination::new(other.action)
                .action(other.action)
                .about(other.about)
                .output(protocol_output());
            let mut required = Vec::new();
            let mut optional = vec!["log".to_owned()];
            for (argument, is_required) in other.arguments {
                let id = argument.argument_id.clone();
                if is_required {
                    required.push(id.clone());
                } else {
                    optional.push(id.clone());
                }
                if !self.command.arguments.iter().any(|a| a.argument_id == id) {
                    self.command = self.command.arg(argument);
                }
            }
            for secret in other.secrets {
                let new = secret.args().into_iter().any(|argument| {
                    let id = argument.argument_id;
                    !self.command.arguments.iter().any(|a| a.argument_id == id)
                });
                if new {
                    self.command = self.command.sourced(&secret);
                }
                combination = combination.group(secret.group());
            }
            combinations.push(combination.required(required).optional(optional));
        }
        let mut command = self.done();
        for combination in combinations {
            command = command.combination(combination);
        }
        command
    }
}

struct Alternative {
    action: &'static str,
    about: &'static str,
    arguments: Vec<(ArgSpec, bool)>,
    secrets: Vec<SourcedArg>,
}

impl Alternative {
    fn new(action: &'static str, about: &'static str) -> Self {
        Self {
            action,
            about,
            arguments: Vec::new(),
            secrets: Vec::new(),
        }
    }

    fn req(mut self, argument: ArgSpec) -> Self {
        self.arguments.push((argument, true));
        self
    }

    fn opt(mut self, argument: ArgSpec) -> Self {
        self.arguments.push((argument, false));
        self
    }
}

/// The first positional argument: what the command is about.
fn uri(about: &str) -> ArgSpec {
    ArgSpec::positional("uri", 0, "CMN_URL").about(about)
}

fn uris(about: &str) -> ArgSpec {
    ArgSpec::positional("uris", 0, "CMN_URL")
        .repeatable()
        .about(about)
}

fn domain_option(about: &str) -> ArgSpec {
    ArgSpec::option("--domain", "DOMAIN").about(about)
}

fn site_path() -> ArgSpec {
    ArgSpec::option("--site-path", "PATH")
        .nonempty()
        .about("Site directory instead of the one below CMN_HOME")
}

fn synapse_token() -> SourcedArg {
    // Never on the command line itself, where other processes can read it.
    SourcedArg::new(
        "--synapse-token-secret",
        [SourceChannel::Env, SourceChannel::File],
    )
    .about("Token for the Synapse, instead of SYNAPSE_TOKEN_SECRET or the stored one")
}

fn token() -> SourcedArg {
    SourcedArg::new(
        "--token-secret",
        [
            SourceChannel::Env,
            SourceChannel::File,
            SourceChannel::Prompt,
        ],
    )
    .about("Bearer token")
}

fn max_depth() -> ArgSpec {
    ArgSpec::option("--max-depth", "COUNT")
        .integer_in(1..=100)
        .default_integer(10)
        .about("Steps to follow from the spore")
}

fn relation(about: &str) -> ArgSpec {
    ArgSpec::option("--relation", "RELATION").about(about)
}

/// `--with KEY` followed by `--text TEXT` or `--json JSON`, any number of times.
fn with_group() -> ([ArgSpec; 3], ArgGroup) {
    (
        [
            ArgSpec::option("--with", "KEY")
                .repeatable()
                .nonempty()
                .about("Name of a parameter; its value follows as --text or --json"),
            ArgSpec::option("--text", "TEXT")
                .repeatable()
                .about("Text value of the parameter before it"),
            ArgSpec::option("--json", "JSON")
                .json()
                .repeatable()
                .about("JSON value of the parameter before it"),
        ],
        ArgGroup::new(["text", "json"])
            .repeatable()
            .keyed_by("with"),
    )
}

pub fn cli_spec() -> Result<BuiltCliSpec, CliSpecError> {
    let mut spec = CliSpec::new("hypha", env!("CARGO_PKG_VERSION"))
        .display_name(env!("DISPLAY_NAME"))
        .about(env!("CARGO_PKG_DESCRIPTION"))
        .lifecycle_output(protocol_output())
        .command(CommandSpec::root());
    for command in visitor_commands()
        .into_iter()
        .chain(author_commands())
        .chain(site_commands())
        .chain(local_commands())
        .chain(skill_commands())
    {
        spec = spec.command(command);
    }
    if let Some(build) = Some(env!("GIT_SHA")).filter(|sha| *sha != "unknown") {
        spec = spec.build_id(build);
    }
    build_afdata_cli(spec)
}

fn visitor_commands() -> Vec<CommandSpec> {
    vec![
        Leaf::new(
            ["sense"],
            "sense",
            "Resolve a CMN URI and show the verified documents",
        )
        .req(uri("URI of a domain, spore, mycelium, or taste report"))
        .opt(
            ArgSpec::option("--id", "SPORE_ID")
                .about("Show the spore that the domain lists under this id"),
        )
        .done(),
        Leaf::new(
            ["taste"],
            "taste_review",
            "Fetch a spore for review, or record a verdict",
        )
        .case("Fetch for review")
        .req(uri("URI of a spore, mycelium, or domain"))
        .opt(
            ArgSpec::option("--path", "PATTERN")
                .nonempty()
                .repeatable()
                .about("Fetch only matching files; written like a line of .gitignore"),
        )
        .opt(
            ArgSpec::option("--max-file-size-bytes", "BYTES")
                .integer_in(0..=i64::MAX)
                .about("Fetch only files up to this size"),
        )
        .synapse()
        .or(Alternative {
            secrets: vec![synapse_token()],
            ..Alternative::new("taste_record", "Record a verdict")
                .req(uri(""))
                .req(
                    ArgSpec::option("--verdict", "VERDICT")
                        .one_of(VERDICTS)
                        .about("Verdict to record"),
                )
                .opt(
                    ArgSpec::option("--notes", "TEXT")
                        .repeatable()
                        .about("Finding behind the verdict; repeat for more"),
                )
                .opt(domain_option("Domain to sign a public report as"))
                .opt(ArgSpec::option("--synapse", "DOMAIN_OR_URL"))
        }),
        Leaf::new(["spawn"], "spawn", "Make a working copy of a spore")
            .req(uri("Spore to copy"))
            .opt(
                ArgSpec::positional("directory", 1, "DIRECTORY")
                    .nonempty()
                    .about("Target directory"),
            )
            .opt(ArgSpec::flag("--git").about("Start a git repository in it"))
            .opt(ArgSpec::flag("--bond").about("Fetch the spore's bonds too"))
            .done(),
        Leaf::new(
            ["grow"],
            "grow",
            "Switch an unmodified working copy to another spore",
        )
        .req(uri("Spore to switch to"))
        .opt(ArgSpec::flag("--bond").about("Fetch its bonds too"))
        .done(),
        Leaf::new(
            ["absorb"],
            "absorb",
            "Lay out spores for merging into this one",
        )
        .case("Absorb the spores named")
        .req(uris("Spores to absorb"))
        .or_each([
            Alternative {
                secrets: vec![synapse_token()],
                ..Alternative::new("absorb_discover", "Absorb what descends from the upstream")
                    .req(
                        ArgSpec::flag("--discover")
                            .about("Ask a Synapse for descendants of the tracked upstream"),
                    )
                    .opt(max_depth())
                    .opt(ArgSpec::option("--synapse", "DOMAIN_OR_URL").about("Synapse node to use"))
            },
            Alternative::new("absorb_clean", "Remove what was laid out")
                .req(ArgSpec::flag("--clean").about("Remove .cmn/absorb")),
        ]),
        Leaf::new(
            ["bond"],
            "bond",
            "Fetch the spores that spore.core.json bonds to",
        )
        .case("Fetch what is missing")
        .or_each([
            Alternative::new("bond_status", "Show which bonds are fetched")
                .req(ArgSpec::flag("--status").about("Show without fetching")),
            Alternative::new("bond_clean", "Remove fetched spores no longer bonded to")
                .req(ArgSpec::flag("--clean").about("Remove what is no longer declared")),
        ]),
        Leaf::new(
            ["lineage"],
            "lineage",
            "Show the descendants or origins of a spore",
        )
        .req(uri("Spore to start from"))
        .opt(
            ArgSpec::option("--direction", "DIRECTION")
                .one_of(["in", "out"])
                .default("in")
                .about("in for descendants, out for origins"),
        )
        .opt(
            relation("Follow this relation instead of spawned_from and absorbed_from").repeatable(),
        )
        .opt(max_depth())
        .synapse()
        .done(),
        Leaf::new(["search"], "search", "Search spores through a Synapse")
            .req(ArgSpec::positional("query", 0, "QUERY").about("Search text"))
            .opt(domain_option("Only spores of this domain"))
            .opt(ArgSpec::option("--license", "SPDX").about("Only spores with this license"))
            .group(
                [
                    ArgSpec::option("--bond-relation", "RELATION")
                        .repeatable()
                        .about("Only spores with this bond; its target follows as --bond-uri"),
                    ArgSpec::option("--bond-uri", "CMN_URL")
                        .repeatable()
                        .about("Target of the relation before it"),
                ],
                ArgGroup::new(["bond_uri"])
                    .repeatable()
                    .keyed_by("bond_relation"),
            )
            .opt(
                ArgSpec::option("--limit", "COUNT")
                    .integer_in(1..=100)
                    .default_integer(20)
                    .about("Most results"),
            )
            .synapse()
            .done(),
    ]
}

fn author_commands() -> Vec<CommandSpec> {
    let (with, with_values) = with_group();
    vec![
        Leaf::new(["hatch"], "hatch", "Create or change spore.core.json")
            .opt(ArgSpec::option("--id", "ID").about("Name that stays the same across releases"))
            .opt(ArgSpec::option("--name", "NAME").about("Display name"))
            .opt(ArgSpec::option("--version", "VERSION").about("Label for people; never compared"))
            .opt(domain_option("Domain that will publish it"))
            .opt(ArgSpec::option("--synopsis", "TEXT").about("Short description"))
            .opt(
                ArgSpec::option("--intent", "TEXT")
                    .repeatable()
                    .about("What it is for; repeat for more"),
            )
            .opt(
                ArgSpec::option("--mutations", "TEXT")
                    .repeatable()
                    .about("Change from the spore before it; repeat for more"),
            )
            .opt(ArgSpec::option("--license", "SPDX").about("SPDX license identifier"))
            .opt(ArgSpec::option("--entry", "PATH").about("File to open first"))
            .opt(ArgSpec::option("--media-type", "TYPE").about("Media type of the content"))
            .done(),
        CommandSpec::new(["hatch", "bond"]).about("Manage the bonds in spore.core.json"),
        Leaf::new(
            ["hatch", "bond", "set"],
            "hatch_bond_set",
            "Add or change a bond",
        )
        .req(ArgSpec::option("--uri", "CMN_URL").about("Target; an existing bond matches by it"))
        .opt(relation("Relation; needed for a new bond"))
        .opt(ArgSpec::option("--id", "ID").about("Id of the target"))
        .opt(ArgSpec::option("--reason", "TEXT").about("Why the bond exists"))
        .group(with, with_values)
        .done(),
        Leaf::new(
            ["hatch", "bond", "remove"],
            "hatch_bond_remove",
            "Remove bonds",
        )
        .case("Match by target, and by relation if given")
        .req(ArgSpec::option("--uri", "CMN_URL").about("Target to match"))
        .opt(relation("Relation to match"))
        .or(Alternative::new(
            "hatch_bond_remove_relation",
            "Remove all bonds of a relation",
        )
        .req(relation(""))),
        Leaf::new(
            ["hatch", "bond", "clear"],
            "hatch_bond_clear",
            "Remove every bond",
        )
        .done(),
        Leaf::new(
            ["hatch", "bond", "sync"],
            "hatch_bond_sync",
            "Make the bonds of one relation equal to a list",
        )
        .req(relation("Relation to change; others stay as they are"))
        .req(ArgSpec::option("--spec", "PATH").nonempty().about(
            "JSON array of {id, uri?, domain?, source?, reason?, with?} in a file, or - for stdin",
        ))
        .opt(domain_option("Domain of entries that name none"))
        .group(
            [
                ArgSpec::option("--site", "DOMAIN")
                    .repeatable()
                    .about("Domain whose site is elsewhere; its directory follows as --path"),
                ArgSpec::option("--path", "PATH")
                    .repeatable()
                    .nonempty()
                    .about("Site directory of the domain before it"),
            ],
            ArgGroup::new(["path"]).repeatable().keyed_by("site"),
        )
        .opt(
            ArgSpec::flag("--check").about(
                "Only compare; exit 1 with `drift: true` in the result if something differs",
            ),
        )
        .done(),
        release(),
        Leaf::new(
            ["replicate"],
            "replicate",
            "Host spores of other domains under the same hash",
        )
        .case("Host the spores named")
        .req(uris("Spores to host"))
        .opt(domain_option("Domain that will host them"))
        .opt(site_path())
        .or(
            Alternative::new("replicate_refs", "Host every spore this one bonds to")
                .req(ArgSpec::flag("--refs").about("Take the spores from spore.core.json"))
                .opt(domain_option(""))
                .opt(site_path()),
        ),
    ]
}

fn release() -> CommandSpec {
    let common = || {
        vec![
            domain_option("Domain to publish on"),
            ArgSpec::option("--source", "PATH")
                .nonempty()
                .about("Directory of the spore instead of this one"),
            site_path(),
            ArgSpec::option("--parent", "CMN_URL")
                .about("Spore this one continues, instead of the previous release"),
            ArgSpec::option("--access", "ACCESS")
                .one_of(["public", "restricted"])
                .about("Who may fetch it; as in the previous release, or public"),
            ArgSpec::option("--replicable", "ANSWER")
                .one_of(["yes", "no"])
                .about("Whether others may host it; as in the previous release, or yes if public"),
            ArgSpec::option("--dist", "WAY")
                .one_of(["archive", "tree"])
                .repeatable()
                .about("Way to fetch it, best first; as in the previous release, or archive"),
            ArgSpec::flag("--expanded").about("Also publish the files under their own names"),
            ArgSpec::flag("--dry-run").about("Show the URI without writing"),
        ]
    };
    let mut leaf = Leaf::new(
        ["release"],
        "release",
        "Sign a spore and publish it on a site",
    )
    .case("Publish from a source directory");
    let mut with_git = Alternative::new("release_git", "Also say where the source repository is")
        .req(
            ArgSpec::option("--git-url", "URL")
                .about("Source repository, for people; never fetched"),
        )
        .opt(ArgSpec::option("--git-ref", "REF").about("Tag, branch, or commit in it"));
    for argument in common() {
        leaf = leaf.opt(argument);
    }
    for argument in common() {
        with_git = with_git.opt(argument);
    }
    leaf.or(with_git)
}

fn site_commands() -> Vec<CommandSpec> {
    let (with, with_values) = with_group();
    let nutrient_type = || ArgSpec::option("--type", "TYPE").about("Type of the method");
    let by_id = || ArgSpec::option("--id", "SPORE_ID").about("The site's own spore with this id");
    let by_hash = || ArgSpec::option("--hash", "HASH").about("Any spore of the site");
    let purge = || ArgSpec::flag("--purge").about("Delete the published files too");
    vec![
        CommandSpec::new(["mycelium"]).about("Manage a site"),
        Leaf::new(
            ["mycelium", "root"],
            "mycelium_root",
            "Establish the site of a domain, or change it",
        )
        .case("Establish or change the site of a domain")
        .req(ArgSpec::positional("domain", 0, "DOMAIN").about("Domain of the site"))
        .opt(site_path())
        .opt(ArgSpec::option("--name", "NAME").about("Name of the site or author"))
        .opt(ArgSpec::option("--synopsis", "TEXT").about("Short description"))
        .opt(ArgSpec::option("--bio", "MARKDOWN").about("Longer description"))
        .opt(
            ArgSpec::option("--endpoints-base-url", "URL")
                .about("Where the public files will be; https://DOMAIN by default"),
        )
        .or(Alternative::new(
            "mycelium_root_hub",
            "Make an identity for taste reports on a hub",
        )
        .req(ArgSpec::option("--hub", "DOMAIN").about("Hub that hosts the identity"))
        .opt(site_path())),
        Leaf::new(
            ["mycelium", "rotate"],
            "mycelium_rotate",
            "Rotate the signing key of a site to a new ML-DSA-87 key",
        )
        .site()
        .done(),
        Leaf::new(
            ["mycelium", "status"],
            "mycelium_status",
            "Show sites, a site, or one of its spores",
        )
        .site()
        .opt(ArgSpec::option("--id", "SPORE_ID").about("Show the site's own spore with this id"))
        .done(),
        Leaf::new(
            ["mycelium", "serve"],
            "mycelium_serve",
            "Serve a site on this computer only",
        )
        .site()
        .opt(
            ArgSpec::option("--port", "PORT")
                .integer_in(0..=i64::from(u16::MAX))
                .default_integer(8080)
                .about("TCP port; 0 for any free one"),
        )
        .done(),
        Leaf::new(
            ["mycelium", "pulse"],
            "mycelium_pulse",
            "Send a signed document to a Synapse",
        )
        .req(
            ArgSpec::option("--file", "PATH")
                .nonempty()
                .about("cmn.json, mycelium, spore, or taste report"),
        )
        .synapse()
        .done(),
        CommandSpec::new(["mycelium", "nutrient"]).about("Manage ways to support the site"),
        Leaf::new(
            ["mycelium", "nutrient", "add"],
            "mycelium_nutrient_add",
            "Add a method, or replace it",
        )
        .site()
        .req(nutrient_type())
        .group(with, with_values)
        .done(),
        Leaf::new(
            ["mycelium", "nutrient", "remove"],
            "mycelium_nutrient_remove",
            "Remove a method",
        )
        .site()
        .req(nutrient_type())
        .done(),
        Leaf::new(
            ["mycelium", "nutrient", "clear"],
            "mycelium_nutrient_clear",
            "Remove every method",
        )
        .site()
        .done(),
        CommandSpec::new(["mycelium", "spore"]).about("Manage the spores a site lists"),
        Leaf::new(
            ["mycelium", "spore", "yank"],
            "mycelium_spore_yank",
            "Take a spore off the list",
        )
        .case("Name the spore by id")
        .req(by_id())
        .opt(domain_option("Domain of the site"))
        .opt(site_path())
        .opt(purge())
        .or(
            Alternative::new("mycelium_spore_yank_hash", "Name the spore by hash")
                .req(by_hash())
                .opt(domain_option(""))
                .opt(site_path())
                .opt(purge()),
        ),
        Leaf::new(
            ["mycelium", "spore", "unyank"],
            "mycelium_spore_unyank",
            "Put a spore whose files are still there back on the list",
        )
        .case("Name the spore by id")
        .req(by_id())
        .opt(domain_option("Domain of the site"))
        .opt(site_path())
        .or(
            Alternative::new("mycelium_spore_unyank_hash", "Name the spore by hash")
                .req(by_hash())
                .opt(domain_option(""))
                .opt(site_path()),
        ),
    ]
}

fn local_commands() -> Vec<CommandSpec> {
    let domain = |about: &str| ArgSpec::positional("domain", 0, "DOMAIN").about(about);
    let key = || ArgSpec::positional("key", 0, "KEY").about("Dotted configuration key");
    vec![
        CommandSpec::new(["synapse"]).about("Manage Synapse nodes"),
        Leaf::new(
            ["synapse", "discover"],
            "synapse_discover",
            "Find other Synapse nodes",
        )
        .opt(
            ArgSpec::option("--strain", "CMN_URL")
                .about("Strain that nodes follow, instead of the one cmn.dev lists"),
        )
        .synapse()
        .done(),
        Leaf::new(["synapse", "list"], "synapse_list", "List configured nodes").done(),
        Leaf::new(
            ["synapse", "health"],
            "synapse_health",
            "Ask a node what it is and offers",
        )
        .synapse()
        .done(),
        Leaf::new(["synapse", "add"], "synapse_add", "Add a node")
            .req(ArgSpec::positional("url", 0, "URL").about("URL of the node"))
            .done(),
        Leaf::new(["synapse", "remove"], "synapse_remove", "Remove a node")
            .req(domain("Domain of the node"))
            .done(),
        Leaf::new(["synapse", "use"], "synapse_use", "Make a node the default")
            .req(domain("Domain of the node"))
            .done(),
        Leaf::new(
            ["synapse", "config"],
            "synapse_config",
            "Store or remove the token of a node",
        )
        .case("Store a token")
        .req(domain("Domain of the node"))
        .secret(&token(), true)
        .or(
            Alternative::new("synapse_config_clear", "Remove the stored token")
                .req(domain(""))
                .req(ArgSpec::flag("--clear-token").about("Remove the stored token")),
        ),
        CommandSpec::new(["credential"]).about("Manage tokens for restricted content"),
        Leaf::new(
            ["credential", "list"],
            "credential_list",
            "List domains with a stored token",
        )
        .done(),
        Leaf::new(
            ["credential", "set"],
            "credential_set",
            "Store the token that a domain asks for; it is sent to that domain only",
        )
        .req(domain("Domain that hosts the content"))
        .secret(&token(), true)
        .done(),
        Leaf::new(
            ["credential", "remove"],
            "credential_remove",
            "Remove a stored token",
        )
        .req(domain("Domain that hosts the content"))
        .done(),
        CommandSpec::new(["trust"]).about("Manage what is remembered about domains"),
        Leaf::new(
            ["trust", "list"],
            "trust_list",
            "List known domains and their keys",
        )
        .done(),
        Leaf::new(
            ["trust", "forget"],
            "trust_forget",
            "Trust the next state of a domain as if it were new; ask its owner first",
        )
        .req(domain("Domain to forget"))
        .done(),
        CommandSpec::new(["cache"]).about("Manage fetched content"),
        Leaf::new(["cache", "list"], "cache_list", "List cached spores").done(),
        Leaf::new(
            ["cache", "clean"],
            "cache_clean",
            "Remove cached content; trust and verdicts stay",
        )
        .case("Remove everything")
        .req(ArgSpec::flag("--all").about("Remove everything"))
        .or(
            Alternative::new("cache_clean_old", "Remove what was not used for some time").req(
                ArgSpec::option("--older-than-days", "DAYS")
                    .integer_in(1..=36_500)
                    .about("Remove what was not used for this long"),
            ),
        ),
        Leaf::new(
            ["cache", "path"],
            "cache_path",
            "Show where a reviewed spore is",
        )
        .req(uri("Spore"))
        .done(),
        CommandSpec::new(["config"]).about("Manage the configuration"),
        Leaf::new(
            ["config", "list"],
            "config_list",
            "Show the effective configuration",
        )
        .done(),
        Leaf::new(["config", "set"], "config_set", "Set a key")
            .req(key())
            .req(ArgSpec::positional("value", 1, "VALUE").about("Value to store"))
            .done(),
        Leaf::new(
            ["config", "unset"],
            "config_unset",
            "Return a key to its default",
        )
        .req(key())
        .done(),
    ]
}

/// The diagnostic categories every command may emit.
fn log_arg() -> ArgSpec {
    ArgSpec::option("--log", "CATEGORY")
        .repeatable()
        .about("Diagnostic category to emit; repeat or use comma-separated values")
}

/// The shared skill verbs, plus the `--log` every Hypha command takes.
fn skill_commands() -> Vec<CommandSpec> {
    agent_first_data::skill::skill_cli_commands(&crate::skill_admin::SPEC, &protocol_output())
        .into_iter()
        .map(|command| {
            if command.combinations.is_empty() {
                return command;
            }
            let mut command = command.arg(log_arg());
            for combination in &mut command.combinations {
                combination.optional.push("log".to_string());
            }
            command
        })
        .collect()
}
