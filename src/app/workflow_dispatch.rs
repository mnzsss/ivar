use std::io;
use std::process::ExitCode;

use super::respond::respond;
use crate::action::Ctx;
use crate::action::workflow as workflow_action;
use crate::action::workflow_route as route;
use crate::action::workflow_writers as writers;
use crate::cli::root::WorkflowCommand;

pub(super) fn dispatch_workflow(
    cmd: WorkflowCommand,
    ctx: &Ctx,
    json: bool,
    stdout: &mut impl io::Write,
    stderr: &mut impl io::Write,
) -> ExitCode {
    match cmd {
        WorkflowCommand::Resolve(args) => respond(
            workflow_action::resolve(ctx, &args.into()),
            json,
            stdout,
            stderr,
        ),
        WorkflowCommand::Select(args) => {
            respond(route::select(ctx, &args.into()), json, stdout, stderr)
        }
        WorkflowCommand::Record(args) => {
            respond(route::record(ctx, &args.into()), json, stdout, stderr)
        }
        WorkflowCommand::Writers(args) => {
            respond(writers::writers(ctx, &args.into()), json, stdout, stderr)
        }
    }
}
