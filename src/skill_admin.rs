use std::process::ExitCode;

use agent_first_data::cli::ProcessEmitter;
use agent_first_data::skill::{SkillCliRequest, SkillSpec};

const HYPHA_SKILL: &str = include_str!("../skills/cmn-hypha/SKILL.md");

/// The skill `hypha skill install` ships.
pub const SPEC: SkillSpec<'static> = SkillSpec {
    name: "cmn-hypha",
    source: HYPHA_SKILL,
    title: "CMN Hypha",
    marker_slug: "cmn-hypha",
    assets: &[],
};

/// Run a resolved `skill status|install|uninstall` verb; the shared skill CLI
/// writes its report or error.
pub fn handle_skill(request: &SkillCliRequest, emitter: &mut ProcessEmitter) -> ExitCode {
    ExitCode::from(request.run(&SPEC, emitter))
}
