//! The hall capture proxy is recorded in its ADR, the amended ADR and the reference docs.

const DOCTOR: &str = include_str!("../../docs/reference/doctor-findings.md");
const ON_DISK: &str = include_str!("../../docs/reference/on-disk-format-context.md");
const LIMITATIONS: &str = include_str!("../../docs/reference/limitations-capture.md");
const ADR_0018: &str = include_str!("../../docs/adr/0018-request-captures-live-in-local-files.md");
const ADR_0019: &str =
    include_str!("../../docs/adr/0019-a-hall-capture-proxy-for-harnesses-ivar-does-not-launch.md");

const ADR_0019_FILE: &str = "0019-a-hall-capture-proxy-for-harnesses-ivar-does-not-launch.md";
const ADR_0018_FILE: &str = "0018-request-captures-live-in-local-files.md";

#[test]
fn the_capture_proxy_down_finding_is_documented() {
    assert!(DOCTOR.contains("`context.capture_proxy_down`"));
}

#[test]
fn adr_0018_is_amended_by_adr_0019_and_adr_0019_links_back() {
    let amended = ADR_0018
        .lines()
        .find(|line| line.contains("Amended by"))
        .unwrap_or_default();
    assert!(
        amended.contains(&format!("[ADR-0019]({ADR_0019_FILE})")),
        "ADR-0018 needs an `Amended by` line linking ADR-0019"
    );
    assert!(ADR_0019.contains(&format!("[ADR-0018]({ADR_0018_FILE})")));
}

#[test]
fn limitations_links_to_the_adr_file_that_exists() {
    assert!(LIMITATIONS.contains(&format!("(../adr/{ADR_0019_FILE})")));
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/adr");
    assert!(dir.join(ADR_0019_FILE).is_file());
    assert!(dir.join(ADR_0018_FILE).is_file());
}

#[test]
fn every_token_location_is_named() {
    for doc in [ON_DISK, LIMITATIONS, ADR_0019] {
        assert!(doc.contains("capture-proxy.json"));
    }
    for doc in [ON_DISK, LIMITATIONS] {
        assert!(doc.contains(".claude/settings.local.json"));
    }
}
