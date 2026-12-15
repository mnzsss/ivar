//! `ivar mcp` dispatch.

use std::io::Write;
use std::process::ExitCode;

use crate::action::Ctx;
use crate::action::mcp::{add, auth, edit, proxy, remove, status};
use crate::app::respond::{respond, respond_failure};
use crate::cli::root::McpCommand;

pub(super) fn dispatch_mcp(
    cmd: McpCommand,
    ctx: &Ctx,
    json: bool,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> ExitCode {
    match cmd {
        McpCommand::Add(args) => respond(add::add(ctx, &args.into()), json, stdout, stderr),
        McpCommand::Edit(args) => respond(edit::edit(ctx, &args.into()), json, stdout, stderr),
        McpCommand::Remove(args) => {
            respond(remove::remove(ctx, &args.into()), json, stdout, stderr)
        }
        McpCommand::Auth(args) => respond(auth::auth(ctx, &args.into()), json, stdout, stderr),
        McpCommand::Status(args) => {
            respond(status::status(ctx, &args.into()), json, stdout, stderr)
        }
        McpCommand::Proxy(args) => match proxy::proxy(ctx, &args.server) {
            Ok(code) => ExitCode::from(code),
            // stdout is the protocol, so even `--json` reports on stderr.
            Err(failure) => respond_failure(&failure, false, stdout, stderr),
        },
    }
}
