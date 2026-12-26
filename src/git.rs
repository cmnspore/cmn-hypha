//! The little that Hypha needs from git.

use std::path::Path;
use std::process::Command;

use crate::error::{ErrorCode, HyphaError, Result};

fn run(dir: &Path, args: &[&str]) -> Result<String> {
    let failed = |reason: String| {
        HyphaError::new(
            ErrorCode::GitFailed,
            format!("git {}: {reason}", args.first().unwrap_or(&"")),
        )
    };
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| failed(e.to_string()))?;
    if !output.status.success() {
        return Err(failed(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Make a repository whose first commit is the present content.
pub fn init_with_commit(dir: &Path, message: &str) -> Result<()> {
    run(dir, &["init"])?;
    run(dir, &["add", "--all"])?;
    run(
        dir,
        &[
            "-c",
            "user.name=CMN Hypha",
            "-c",
            "user.email=hypha@cmn.dev",
            "commit",
            "--no-gpg-sign",
            "--message",
            message,
        ],
    )?;
    Ok(())
}

/// Time of the last commit that touched `dir`, if it is in a repository.
pub fn last_commit_epoch_ms(dir: &Path) -> Option<u64> {
    let seconds = run(dir, &["log", "-1", "--format=%ct", "--", "."]).ok()?;
    seconds.parse::<u64>().ok()?.checked_mul(1000)
}
