//! The hall capture proxy is recorded in its ADR and in the doctor reference.

const DOCTOR: &str = include_str!("../../docs/reference/doctor-findings.md");
const ADR: &str =
    include_str!("../../docs/adr/0019-a-hall-capture-proxy-for-harnesses-ivar-does-not-launch.md");

#[test]
fn the_capture_proxy_down_finding_is_documented() {
    assert!(DOCTOR.contains("`context.capture_proxy_down`"));
    assert!(ADR.contains("ADR-0018"));
}
