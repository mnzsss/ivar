//! What a retry after `invalid_client` reports when it cannot get a client.

use super::*;

/// The registration's own failure is reported, with the refusal that led to
/// it, so the reader knows why a registration was attempted at all.
#[test]
fn a_retry_that_cannot_register_keeps_the_invalid_client_refusal() {
    let ops = MockOps {
        invalid_client: std::cell::Cell::new(1),
        fail_at: Some(PipelineEvent::RegisterLocal),
        ..Default::default()
    };
    let server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");

    let failure = flow::run_internal_flow_pipeline(&ops, &server, "figma").unwrap_err();

    assert_eq!(failure.failure.code, "mcp.no_registration_endpoint");
    let actual = failure.failure.actual.unwrap_or_default();
    assert!(actual.contains("no `registration_endpoint`"), "{actual}");
    assert!(actual.contains("invalid_client"), "{actual}");
}
