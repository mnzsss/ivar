use super::parse_manifest;

#[test]
fn portable_manifest_rejects_unlisted_settings_and_invalid_asset_labels() {
    assert!(parse_manifest(br#"{"version":1,"instructions":["common"],"skills":["one"]}"#).is_ok());
    assert!(parse_manifest(br#"{"version":1,"settings":{"codex":{"api_key":"x"}}}"#).is_err());
    assert!(parse_manifest(br#"{"version":1,"session_start":["../hook"]}"#).is_err());
    assert!(parse_manifest(br#"{"version":2}"#).is_err());
    assert!(parse_manifest(br#"{"version":1,"skills":["one","one"]}"#).is_err());
}
