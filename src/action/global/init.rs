//! Set up and link the global skills of this machine.

use std::collections::BTreeSet;
use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction, Outcome, Warning, WriteHuman};
use crate::git::linked;
use crate::infra::git_url::{carries_credentials, hide_credentials};

use super::{super::Ctx, Global, refuse_hall_options, word};

#[derive(Debug, Clone, Default)]
pub struct GlobalInitInput {
    pub providers: Vec<String>,
    pub origin: Option<String>,
    pub hall_options: Vec<(&'static str, bool)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GlobalInitOutcome {
    pub root: Utf8PathBuf,
    pub providers: BTreeSet<Provider>,
    pub origin: Option<String>,
}

impl WriteHuman for GlobalInitOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let providers = self
            .providers
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            w,
            "Global skills ready at {} (agents: {providers})",
            self.root
        )?;
        if let Some(origin) = &self.origin {
            writeln!(
                w,
                "Linked to {origin}. Run `ivar skill sync -g` to bring its skills and send yours."
            )
        } else {
            writeln!(
                w,
                "They stay on this machine. To share them, link a git repository: ivar init -g --origin <url>"
            )
        }
    }
}

pub fn init(ctx: &Ctx, input: &GlobalInitInput) -> Outcome<GlobalInitOutcome> {
    refuse_hall_options(&input.hall_options)?;
    let mut named = BTreeSet::new();
    for name in &input.providers {
        match name.parse::<Provider>() {
            Ok(provider) => {
                named.insert(provider);
            }
            Err(_) => {
                return Err(Failure::blocked(
                    "provider.unknown_id",
                    format!("`{name}` is not a provider"),
                ));
            }
        }
    }
    let origin = match input.origin.as_deref() {
        Some(raw) => Some(validate_origin(ctx, raw)?),
        None => None,
    };
    let mut global = Global::write(ctx)?;
    let repo = global.layout.repo();
    let current = linked::origin(&repo)?;
    if let (Some(wanted), Some(linked)) = (&origin, &current)
        && wanted != linked
    {
        return Err(Failure::blocked("skill.global.origin_conflict", format!("the global skills are already linked to `{}`", hide_credentials(linked)))
            .expected(format!("`{}`, or no repository linked", hide_credentials(wanted))).actual(hide_credentials(linked))
            .fix(FixAction::unsafe_("skill.global.replace_origin", format!("To change it, run `git -C {} remote set-url origin <url>`. The next sync joins the skills of this machine with the ones of the new repository.", word(repo.as_str())))));
    }
    if let Some(url) = &origin {
        linked::link(&repo, url)?;
    }
    let issues = if !named.is_empty() {
        global.configure_and_link(crate::domain::global::GlobalConfig {
            providers: named,
            disabled: global.config.disabled.clone(),
        })?
    } else {
        global.link()?
    };
    global.clear_removals();
    let warnings = issues.into_iter().map(Warning::from).collect();
    Ok(crate::error::Report::with_warnings(
        GlobalInitOutcome {
            root: global.layout.root().to_path_buf(),
            providers: global.config.providers.clone(),
            origin: match origin {
                Some(url) => Some(hide_credentials(&url)),
                None => current.map(|url| hide_credentials(&url)),
            },
        },
        warnings,
    ))
}

fn validate_origin(ctx: &Ctx, raw: &str) -> Result<String, Failure> {
    let trimmed = raw.trim();
    if carries_credentials(trimmed) {
        return Err(Failure::blocked("skill.global.origin_credential", "the repository's address has a credential in it")
            .expected("an address without a user name, password or token")
            .fix(FixAction::safe("skill.global.plain_origin", "Pass the address alone and let git ask its credential helper. For GitHub over HTTPS, ivar uses `$GITHUB_TOKEN` or the `gh` login.")));
    }
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(Failure::blocked(
            "skill.global.origin_invalid",
            format!(
                "`{}` is not the address of a repository",
                hide_credentials(raw)
            ),
        )
        .expected("a git address or a path, not empty and not starting with `-`")
        .fix(FixAction::safe(
            "skill.global.pass_origin",
            "Pass the repository's address, e.g. `--origin git@github.com:me/skills.git`.",
        )));
    }
    if trimmed
        .find(':')
        .is_some_and(|colon| trimmed.find('/').is_none_or(|slash| colon < slash))
    {
        Ok(trimmed.to_owned())
    } else {
        Ok(ctx.resolve(&Utf8PathBuf::from(trimmed)).to_string())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/init.rs"]
mod tests;
