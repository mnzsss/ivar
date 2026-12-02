use crate::infra::proc::Command;
use crate::providers::{Capabilities, LaunchContract};

/// Measured against codex-cli 0.172.0: `codex [PROMPT]` starts a session with
/// a first message, and `codex resume --last [PROMPT]` continues the most
/// recent one and sends the prompt into it (both confirmed by the rollout
/// file the prompt landed in).
const CAPABILITIES: Capabilities = Capabilities {
    supports_resume: true,
    supports_review: false,
    interactive: true,
    initial_prompt: true,
    resume_prompt: true,
};

const CONTRACT: LaunchContract = LaunchContract {
    binary: "codex",
    capabilities: CAPABILITIES,
};

#[must_use]
pub const fn contract() -> LaunchContract {
    CONTRACT
}

/// The flag that lets project hooks run without Codex's trust review. Codex
/// runs a project hook only once the user has trusted the hash of its
/// declaration (event, matcher, command, timeout), so the trust lapses when
/// ivar changes the guard hook or moves it in `hooks.json`. The flag disables the check for *every* hook, the user's and any
/// that arrive with a cloned hall repo, so it is opt-in: set
/// [`TRUST_HOOKS_ENV`] to `1`. Without it the guard runs only once the user
/// has trusted it in Codex, and [`super::trust::preflight`] refuses a launch
/// until they have.
const BYPASS_HOOK_TRUST: &str = "--dangerously-bypass-hook-trust";

/// The environment variable that opts in to [`BYPASS_HOOK_TRUST`].
pub const TRUST_HOOKS_ENV: &str = "IVAR_CODEX_BYPASS_HOOK_TRUST";

pub(crate) fn trust_opted_in() -> bool {
    std::env::var(TRUST_HOOKS_ENV).is_ok_and(|value| value == "1")
}

/// `codex` or, to continue the last conversation, `codex resume --last`. Not
/// the `--continue` shape: Codex resumes through a subcommand.
#[must_use]
pub fn start_command(resume: bool) -> Command {
    let command = Command::new(CONTRACT.binary);
    let command = if resume {
        command.arg("resume").arg("--last")
    } else {
        command
    };
    if trust_opted_in() {
        command.arg(BYPASS_HOOK_TRUST)
    } else {
        command
    }
}

/// Codex's positional prompt, after `--` so leading dashes stay text
/// (measured: `codex -- "-dash first"` and `codex resume --last -- TEXT`
/// both deliver the text as the first message).
#[must_use]
pub fn prompt_args(prompt: &str) -> Vec<String> {
    vec!["--".to_owned(), prompt.to_owned()]
}
