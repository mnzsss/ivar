//! OMP's per-hall MCP credential id.

pub(crate) fn credential_id(materialised_name: &str) -> String {
    format!("mcp_oauth_ivar:{materialised_name}")
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/omp/auth.rs"]
mod tests;
