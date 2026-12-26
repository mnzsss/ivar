//! Which addresses a login opens or sends to. Every one of them is data the
//! remote server published, so none is trusted.

use crate::error::Failure;

/// Refuse `url`, the login's `role` for the server declared at `server_url`,
/// unless it is allowed: `https`, or `http` when the declared URL is `http`.
///
/// # Errors
///
/// Returns [`Failure`] `mcp_oauth.endpoint_refused`, naming the role and the
/// address.
pub fn require(server_url: &str, role: &str, url: &str) -> Result<(), Failure> {
    if is_allowed(server_url, url) {
        return Ok(());
    }
    let allowed = if https_only(server_url) {
        "an https"
    } else {
        "an http or https"
    };
    // Escaped: the address may carry terminal control characters.
    Err(Failure::blocked(
        "mcp_oauth.endpoint_refused",
        format!(
            "the {role} `{}` is not {allowed} address",
            url.escape_debug()
        ),
    ))
}

/// Whether `url` is an `https` address with a host, or an `http` one for a
/// server declared with `http`, with no space or control character.
pub(super) fn is_allowed(server_url: &str, url: &str) -> bool {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let scheme_allowed = scheme.eq_ignore_ascii_case("https")
        || (scheme.eq_ignore_ascii_case("http") && !https_only(server_url));
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    scheme_allowed && !host.is_empty() && !host.starts_with(':')
}

/// Whether the server declared at `server_url` allows `https` addresses only.
pub(super) fn https_only(server_url: &str) -> bool {
    !server_url
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http"))
}

#[cfg(test)]
#[path = "../../../tests/unit/infra/mcp_oauth/endpoint.rs"]
mod tests;
