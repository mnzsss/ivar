//! The `sync` warning for a proxied MCP server the hall holds no token for:
//! its entry runs `ivar mcp proxy`, which answers with an error until someone
//! logs in.

use crate::domain::mcp::CredentialState;
use crate::error::Warning;
use crate::infra::clock;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_tokens;

pub(super) fn warn_missing_logins(
    layout: &Layout,
    manifest: &Manifest,
    warnings: &mut Vec<Warning>,
) {
    let now_s = clock::now_epoch_secs() as f64;
    for server in manifest
        .mcp_servers()
        .iter()
        .filter(|s| s.url.is_some() && (s.oauth.is_some() || s.auth.is_some()))
    {
        let name = &server.name;
        let url = server.url.as_deref().unwrap_or_default();
        match mcp_tokens::read(layout, name) {
            Ok(token) => {
                if mcp_tokens::state(token.as_ref(), url, now_s) == CredentialState::Missing {
                    warnings.push(Warning::new(
                        "sync.mcp_login_needed",
                        name.clone(),
                        format!(
                            "`{name}` runs through ivar and this hall has no login for it; \
                             run `ivar mcp auth {name}`"
                        ),
                    ));
                }
            }
            Err(failure) => {
                warnings.push(Warning::new(failure.code, name.clone(), failure.what));
            }
        }
    }
}
