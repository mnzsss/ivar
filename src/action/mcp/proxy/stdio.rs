//! `ivar mcp proxy` for a stdio server: the manifest's command runs with
//! this process's stdin, stdout and stderr, so no message passes through ivar.

use std::process::{Command, Stdio};

use crate::domain::mcp::McpServerDef;
use crate::error::Failure;
use crate::store::layout::Layout;

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "`proxy` calls it once every server is proxied")
)]
pub(super) fn serve_stdio(layout: &Layout, server: &McpServerDef) -> Result<i32, Failure> {
    let program = server.command.as_deref().unwrap_or_default();
    let mut command = Command::new(program);
    command
        .args(server.args.as_deref().unwrap_or_default())
        .current_dir(layout.root())
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    for (name, value) in server.env.iter().flatten() {
        command.env(name, resolve_env(value, |var| std::env::var(var).ok()));
    }
    let status = command.status().map_err(|error| {
        Failure::failed(
            "mcp_proxy.spawn_failed",
            format!("could not start `{program}` for `{}`: {error}", server.name),
        )
        .expected(format!("`{program}` on PATH"))
    })?;
    // ponytail: a signal-killed child reports 1; carry the signal if a harness ever cares.
    Ok(status.code().unwrap_or(1))
}

/// Replace `{env:NAME}` and `${NAME}` with `lookup(NAME)`, or nothing when unset.
/// An unterminated reference is copied as written.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "`proxy` calls it once every server is proxied")
)]
pub(super) fn resolve_env(value: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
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
        out.push_str(&lookup(&rest[at + open..at + open + close]).unwrap_or_default());
        rest = &rest[at + open + close + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/proxy/stdio.rs"]
mod tests;
