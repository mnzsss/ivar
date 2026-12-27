use camino::Utf8Path;

use super::*;

type Test = Result<(), Box<dyn std::error::Error>>;

fn layout(temp: &tempfile::TempDir) -> Result<GlobalLayout, &'static str> {
    Utf8Path::from_path(temp.path())
        .map(GlobalLayout::at)
        .ok_or("utf-8")
}

#[test]
fn previews_round_trip_and_refuse_links_and_bad_records() -> Test {
    let temp = tempfile::tempdir()?;
    let layout = layout(&temp)?;
    let fingerprint = "a".repeat(64);
    let record = PreviewRecord {
        schema: 1,
        fingerprint: fingerprint.clone(),
        operation: Operation::Rollback,
        request: PreviewRequest { revision: None },
    };
    assert!(read_preview(&layout, &fingerprint).is_err());
    assert!(read_preview(&layout, "../active").is_err());
    write_preview(&layout, &record)?;
    assert_eq!(read_preview(&layout, &fingerprint)?, record);
    let path = layout
        .root()
        .join(format!("profile/previews/{fingerprint}.json"));
    std::fs::write(
        &path,
        std::fs::read_to_string(&path)?.replace("rollback", "apply"),
    )?;
    assert!(read_preview(&layout, &fingerprint).is_err());
    std::fs::remove_dir_all(layout.root().join("profile/previews"))?;
    std::os::unix::fs::symlink(temp.path(), layout.root().join("profile/previews"))?;
    assert!(write_preview(&layout, &record).is_err());
    Ok(())
}

#[test]
fn any_journal_entry_asks_for_recovery() -> Test {
    let temp = tempfile::tempdir()?;
    let layout = layout(&temp)?;
    assert!(!journal_pending(&layout));
    let journal = layout.root().join("profile/journal");
    std::fs::create_dir_all(&journal)?;
    assert!(!journal_pending(&layout));
    std::os::unix::fs::symlink("nowhere", journal.join("current.json"))?;
    assert!(journal_pending(&layout));
    Ok(())
}
