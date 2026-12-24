//! Dispatch the two scopes supported by `ivar init`.

use std::io;
use std::process::ExitCode;

use crate::action::hall;
use crate::action::{Ctx, global};
use crate::cli::root::InitArgs;
use crate::error::{Failure, FixAction};

use super::respond::{respond, respond_failure};

pub(super) fn dispatch_init(
    args: InitArgs,
    ctx: &Ctx,
    json: bool,
    stdout: &mut impl io::Write,
    stderr: &mut impl io::Write,
) -> ExitCode {
    if args.global {
        return respond(global::initialize(ctx, &args.into()), json, stdout, stderr);
    }
    if args.provider.len() > 1 {
        let given = args.provider.join(", ");
        let failure = Failure::blocked(
            "hall.one_provider",
            "a hall is created with one provider, and more than one was given",
        )
        .expected("`--provider` once")
        .actual(given)
        .fix(
            FixAction::safe(
                "hall.add_providers",
                "Create the hall with one, then add each of the others.",
            )
            .command("ivar provider add <name>"),
        );
        return respond_failure(&failure, json, stdout, stderr);
    }
    respond(hall::init(ctx, &args.into()), json, stdout, stderr)
}
