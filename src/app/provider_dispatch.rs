use std::io;
use std::process::ExitCode;

use super::respond::respond;
use crate::action::Ctx;
use crate::action::provider::{
    add as provider_add, default as provider_default, list as provider_list,
    remove as provider_remove,
};
use crate::cli::root::ProviderCommand;

pub(super) fn dispatch_provider(
    cmd: ProviderCommand,
    ctx: &Ctx,
    json: bool,
    stdout: &mut impl io::Write,
    stderr: &mut impl io::Write,
) -> ExitCode {
    match cmd {
        ProviderCommand::List => respond(provider_list::list(ctx), json, stdout, stderr),
        ProviderCommand::Add(args) => {
            respond(provider_add::add(ctx, &args.into()), json, stdout, stderr)
        }
        ProviderCommand::Remove(args) => respond(
            provider_remove::remove(ctx, &args.into()),
            json,
            stdout,
            stderr,
        ),
        ProviderCommand::Default(args) => respond(
            provider_default::set_default(ctx, &args.into()),
            json,
            stdout,
            stderr,
        ),
    }
}
