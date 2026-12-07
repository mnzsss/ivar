use super::*;
use crate::domain::finding::Severity;

#[test]
fn checks_trust_in_user_config() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let root = Utf8Path::from_path(temp.path()).ok_or("non-UTF-8 temporary path")?;
    let config = root.join("config.toml");
    let missing = codex_trust_at(root, &config);
    assert_eq!(
        missing.first().map(|finding| finding.code),
        Some("codex.trust_unverified")
    );
    assert_eq!(
        missing.first().map(|finding| finding.severity),
        Some(Severity::Warning)
    );

    std::fs::write(&config, "")?;
    let absent = codex_trust_at(root, &config);
    let finding = absent.first().ok_or("missing finding")?;
    assert_eq!(finding.code, "codex.hall_untrusted");
    assert_eq!(finding.severity, Severity::Error);
    assert!(finding.fix.action.contains(root.as_str()));
    let entry = format!(
        "[projects.{}]\ntrust_level = ",
        toml_edit::Value::from(root.as_str())
    );
    std::fs::write(&config, format!("{entry}\"untrusted\"\n"))?;
    let untrusted = codex_trust_at(root, &config);
    let finding = untrusted.first().ok_or("missing finding")?;
    assert_eq!(finding.code, "codex.hall_untrusted");
    assert!(finding.fix.action.contains("Set `trust_level"));
    assert!(finding.fix.action.contains("create the table if needed"));
    assert_eq!(
        codex_trust_at(root, root)
            .first()
            .map(|finding| finding.code),
        Some("codex.trust_unverified")
    );
    std::fs::write(&config, format!("{entry}\"trusted\"\n"))?;
    assert!(codex_trust_at(root, &config).is_empty());
    Ok(())
}
