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

#[test]
fn global_skill_pause_uses_verified_targets_including_removed_skills() -> Test {
    use serde_json::json;

    let temp = tempfile::tempdir()?;
    let layout = layout(&temp)?;
    assert_eq!(skills_paused(&layout), None);

    let id = "0b0f6a3e-2f0a-4c1d-9a55-4f6f1f0a7c11";
    let oid = "a".repeat(40);
    let identity = format!("origin-sha256:{}", "b".repeat(64));
    let folder = layout.root().join(format!("profile/receipts/{id}"));
    let pointer = layout.root().join("profile/active.json");
    std::fs::create_dir_all(&folder)?;
    let write_pointer = |active: serde_json::Value| {
        std::fs::write(
            &pointer,
            json!({"schema":1,"transaction_id":"t1","active":active}).to_string(),
        )
    };
    write_pointer(serde_json::Value::Null)?;
    assert_eq!(skills_paused(&layout), None);

    write_pointer(json!({"repo_identity":identity,"oid":oid,"receipt_id":id}))?;
    // Unverifiable state pauses writes, even when it cannot identify a skill.
    assert_eq!(skills_paused(&layout), Some(Pause::Unverified));

    let missing = json!({"kind":"missing"});
    let instructions = json!({
        "kind":"instructions", "provider":"claude", "skill_id":null, "path":"/a/CLAUDE.md",
        "before":missing, "after":missing, "file_before":missing, "file_after":missing
    });
    let path = folder.join("receipt.json");
    let write_receipt = |targets: serde_json::Value| {
        std::fs::write(
            &path,
            json!({"schema":1,"receipt_id":id,"repo_identity":identity,"oid":oid,
                "prior_receipt_id":null,"operation":"apply","targets":targets})
            .to_string(),
        )
    };
    write_receipt(json!([instructions]))?;
    assert_eq!(skills_paused(&layout), None);

    let link = json!({"kind":"link","target":"/snapshot/notes"});
    let skill = |before: &serde_json::Value, after: &serde_json::Value| {
        json!({
            "kind":"skill", "provider":"claude", "skill_id":"notes", "path":"/a/skills/notes",
            "before":before, "after":after, "file_before":missing, "file_after":missing
        })
    };
    let paused = Some(Pause::ManagedSkills(BTreeSet::from(["notes".to_owned()])));
    write_receipt(json!([instructions, skill(&missing, &link)]))?;
    assert_eq!(skills_paused(&layout), paused);

    write_receipt(json!([skill(&link, &missing)]))?;
    assert_eq!(skills_paused(&layout), paused);

    std::fs::write(&path, b"{")?;
    assert_eq!(skills_paused(&layout), Some(Pause::Unverified));
    std::fs::write(&pointer, b"{")?;
    assert_eq!(skills_paused(&layout), Some(Pause::Unverified));
    Ok(())
}
