//! `ivar mcp proxy` for a stdio server: this process becomes the manifest's
//! command, so no message passes through ivar and the proxy's end is the
//! server's (`R-PROXY-STDIO`).

use crate::domain::mcp::McpServerDef;
use crate::error::Failure;
use crate::infra::proc::{self, Command};
use crate::store::layout::Layout;

/// Run `server`'s command in place of this process. On Linux it returns only
/// when the command could not be started; elsewhere (macOS) the command is
/// spawned and waited on, and its exit code returned.
pub(super) fn serve_stdio(layout: &Layout, server: &McpServerDef) -> Result<Option<i32>, Failure> {
    let command = command(layout, server, |var| std::env::var(var).ok());
    proc::exec(&command).map_err(|error| {
        let proc::Error::Spawn {
            program, source, ..
        } = error;
        Failure::failed(
            "mcp_proxy.spawn_failed",
            format!(
                "could not start `{program}` for `{}`: {source}",
                server.name
            ),
        )
        .expected(format!("`{program}` on PATH"))
    })
}

/// The command `server` declares, run from the hall root, with its `env`
/// references resolved through `lookup`.
fn command(
    layout: &Layout,
    server: &McpServerDef,
    lookup: impl Fn(&str) -> Option<String>,
) -> Command {
    let mut command = Command::new(server.command.as_deref().unwrap_or_default())
        .args(server.args.iter().flatten())
        .cwd(layout.root());
    for (name, value) in server.env.iter().flatten() {
        command = command.env(name, resolve_env(value, &lookup));
    }
    command
}

/// Replace `{env:NAME}`, `${NAME}` and `${NAME:-default}` with `lookup(NAME)`;
/// an unset `NAME` gives nothing, and `default` when one is given (as in a
/// shell, an empty `NAME` does too). An unterminated reference is
/// copied as written. A reference ends at the first `}`, so a default cannot
/// contain `}` or a nested `${…}`.
fn resolve_env(value: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    loop {
        let next = ["{env:", "${"]
            .iter()
            .filter_map(|open| rest.find(open).map(|at| (at, open.len())))
            .min();
        let Some((at, open)) = next else { break };
        let Some(close) = rest[at + open..].find('}') else {
            break;
        };
        out.push_str(&rest[..at]);
        let reference = &rest[at + open..at + open + close];
        let resolved = match reference.split_once(":-") {
            Some((name, default)) if open == 2 => lookup(name)
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| default.to_owned()),
            _ => lookup(reference).unwrap_or_default(),
        };
        out.push_str(&resolved);
        rest = &rest[at + open + close + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/proxy/stdio.rs"]
mod tests;
