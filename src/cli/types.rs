//! Typed commands produced by the closed-world CLI registry.

use agent_first_data::cli::ValueSource;
use serde::Serialize;
use serde_json::{Map, Value};
use substrate::{BondRelation, TasteVerdict};

pub struct Cli {
    pub output: agent_first_data::OutputFormat,
    pub output_to: agent_first_data::cli::OutputTo,
    pub log: Vec<String>,
    pub command: Command,
}

/// Which Synapse to use, and where its token is.
#[derive(Serialize)]
pub struct SynapseArgs {
    #[serde(rename = "synapse_selector")]
    pub selector: Option<String>,
    #[serde(skip)]
    pub token: Option<ValueSource>,
}

#[derive(Serialize)]
pub struct SiteArgs {
    pub domain: Option<String>,
    pub site_path: Option<String>,
}

/// How a command names a spore of a site.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SporeRef {
    Id(String),
    Hash(String),
}

#[derive(Serialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    Sense {
        cmn_url: String,
        id: Option<String>,
    },
    TasteReview {
        cmn_url: String,
        paths: Vec<String>,
        max_file_size_bytes: Option<u64>,
        #[serde(flatten)]
        synapse: SynapseArgs,
    },
    TasteRecord {
        cmn_url: String,
        verdict: TasteVerdict,
        notes: Vec<String>,
        domain: Option<String>,
        #[serde(flatten)]
        synapse: SynapseArgs,
    },
    Spawn {
        cmn_url: String,
        directory: Option<String>,
        git: bool,
        bond: bool,
    },
    Grow {
        cmn_url: String,
        bond: bool,
    },
    Absorb {
        cmn_urls: Vec<String>,
    },
    AbsorbDiscover {
        max_depth: u32,
        #[serde(flatten)]
        synapse: SynapseArgs,
    },
    AbsorbClean,
    Bond,
    BondStatus,
    BondClean,
    Lineage {
        cmn_url: String,
        direction: substrate::BondDirection,
        relations: Vec<BondRelation>,
        max_depth: u32,
        #[serde(flatten)]
        synapse: SynapseArgs,
    },
    Search {
        query: String,
        domain: Option<String>,
        license: Option<String>,
        bonds: Vec<(BondRelation, String)>,
        limit: u32,
        #[serde(flatten)]
        synapse: SynapseArgs,
    },
    Hatch {
        id: Option<String>,
        name: Option<String>,
        version: Option<String>,
        domain: Option<String>,
        synopsis: Option<String>,
        intent: Vec<String>,
        mutations: Vec<String>,
        license: Option<String>,
        entry: Option<String>,
        media_type: Option<String>,
    },
    HatchBondSet {
        cmn_url: String,
        relation: Option<BondRelation>,
        id: Option<String>,
        reason: Option<String>,
        with: Map<String, Value>,
    },
    HatchBondRemove {
        cmn_url: Option<String>,
        relation: Option<BondRelation>,
    },
    HatchBondClear,
    HatchBondSync {
        relation: BondRelation,
        spec: String,
        domain: Option<String>,
        /// Domain and directory.
        sites: Vec<(String, String)>,
        check: bool,
    },
    Release {
        #[serde(flatten)]
        site: SiteArgs,
        source: Option<String>,
        parent_cmn_url: Option<String>,
        restricted: Option<bool>,
        replicable: Option<bool>,
        dist: Vec<String>,
        git_url: Option<String>,
        git_ref: Option<String>,
        expanded: bool,
        dry_run: bool,
    },
    Replicate {
        #[serde(flatten)]
        site: SiteArgs,
        /// Empty to take them from `spore.core.json`.
        cmn_urls: Vec<String>,
    },
    MyceliumRoot {
        domain: String,
        site_path: Option<String>,
        name: Option<String>,
        synopsis: Option<String>,
        bio: Option<String>,
        endpoints_base_url: Option<String>,
    },
    MyceliumRootHub {
        hub_domain: String,
        site_path: Option<String>,
    },
    MyceliumRotate {
        #[serde(flatten)]
        site: SiteArgs,
    },
    MyceliumStatus {
        #[serde(flatten)]
        site: SiteArgs,
        id: Option<String>,
    },
    MyceliumServe {
        #[serde(flatten)]
        site: SiteArgs,
        port: u16,
    },
    MyceliumPulse {
        file: String,
        #[serde(flatten)]
        synapse: SynapseArgs,
    },
    MyceliumNutrientAdd {
        #[serde(flatten)]
        site: SiteArgs,
        r#type: String,
        with: Map<String, Value>,
    },
    MyceliumNutrientRemove {
        #[serde(flatten)]
        site: SiteArgs,
        r#type: String,
    },
    MyceliumNutrientClear {
        #[serde(flatten)]
        site: SiteArgs,
    },
    MyceliumSporeYank {
        #[serde(flatten)]
        site: SiteArgs,
        spore: SporeRef,
        purge: bool,
    },
    MyceliumSporeUnyank {
        #[serde(flatten)]
        site: SiteArgs,
        spore: SporeRef,
    },
    SynapseDiscover {
        strain_cmn_url: Option<String>,
        #[serde(flatten)]
        synapse: SynapseArgs,
    },
    SynapseList,
    SynapseHealth {
        #[serde(flatten)]
        synapse: SynapseArgs,
    },
    SynapseAdd {
        synapse_url: String,
    },
    SynapseRemove {
        domain: String,
    },
    SynapseUse {
        domain: String,
    },
    SynapseConfig {
        domain: String,
        /// `None` removes the stored token.
        #[serde(skip)]
        token: Option<ValueSource>,
    },
    CredentialList,
    CredentialSet {
        domain: String,
        #[serde(skip)]
        token: ValueSource,
    },
    CredentialRemove {
        domain: String,
    },
    TrustList,
    TrustForget {
        domain: String,
    },
    CacheList,
    CacheClean {
        /// `None` for everything.
        older_than_days: Option<u32>,
    },
    CachePath {
        cmn_url: String,
    },
    ConfigList,
    ConfigSet {
        key: String,
        value: String,
    },
    ConfigUnset {
        key: String,
    },
    Skill {
        action: agent_first_data::skill::SkillAction,
        options: agent_first_data::skill::SkillOptions,
        #[serde(skip)]
        request: agent_first_data::skill::SkillCliRequest,
    },
}
