//! Authentication adapter for OMP (Oh My Pi).
//!
//! Reads OMP's credential vault through `omp token`, to report a server's
//! state. ivar never writes there: a token ivar obtains stays in the hall.

use crate::error::{Failure, FixAction};
use crate::infra::proc::{self, Command};
use crate::providers::{Provider, launch_contract};

pub(crate) fn credential_id(materialised_name: &str) -> String {
    format!("mcp_oauth_ivar:{materialised_name}")
}

fn token_command(id: &str) -> Command {
    Command::new(launch_contract(Provider::Omp).binary)
        .arg("token")
        .arg(id)
}

/// Whether omp already holds a usable token for this server.
///
/// omp is keyed by the per-hall credential id that `.omp/mcp.json` declares for
/// the materialised name. A non-zero exit or empty stdout is "no credential",
/// not an error: the caller is asking whether one exists, and "no" is an
/// answer.
pub(crate) fn has_entry(name: &str) -> bool {
    proc::capture(&token_command(&credential_id(name)))
        .is_ok_and(|out| out.code == Some(0) && !out.stdout.trim().is_empty())
}

pub(crate) fn verify_authenticated(name: &str) -> Result<(), Failure> {
    let id = credential_id(name);
    let output = proc::capture(&token_command(&id))?;
    verify_result_from_output(&output, &id)
}

pub(crate) fn verify_result_from_output(
    output: &proc::Output,
    binding: &str,
) -> Result<(), Failure> {
    if output.code == Some(0) && !output.stdout.trim().is_empty() {
        return Ok(());
    }

    let actual_detail = if !output.stderr.is_empty() {
        format!("exit {:?}: {}", output.code, output.stderr)
    } else {
        match output.code {
            Some(code) => format!("exited with status {code}"),
            None => "terminated by signal".to_owned(),
        }
    };

    Err(Failure::failed(
        "mcp.auth_not_verified",
        format!("`omp token {binding}` failed to verify stored token"),
    )
    .expected(format!("an access token for binding `{binding}`"))
    .actual(actual_detail)
    .fix(FixAction::safe(
        "mcp.retry_auth",
        "Run `ivar mcp auth` to authenticate.",
    )))
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/omp/auth.rs"]
mod tests;
