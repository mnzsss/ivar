use super::*;

#[test]
fn refuses_an_unadopted_target_and_detects_divergent_edits() {
    let f = |s: &str| TargetValue::File(s.as_bytes().to_vec());
    let absent = TargetValue::Missing;
    assert!(untracked_conflict(None, &f("local"), &f("profile")));
    assert!(!untracked_conflict(None, &absent, &f("profile")));
    assert!(!untracked_conflict(None, &f("same"), &f("same")));
    assert!(untracked_conflict(
        Some(&f("base")),
        &f("changed"),
        &f("new")
    ));
    assert!(!untracked_conflict(Some(&f("base")), &f("base"), &f("new")));
    assert!(!untracked_conflict(Some(&f("base")), &f("new"), &f("new")));
}

mod rollback {
    use super::*;
    use crate::store::harness_profile::receipt::{Receipt, ReceiptTarget};

    type Test = Result<(), Box<dyn std::error::Error>>;

    fn destinations(home: &Utf8Path) -> Destinations {
        let root = home.join(".claude");
        Destinations {
            layout: GlobalLayout::at(home),
            roots: BTreeMap::from([(Provider::Claude, Ok(root.clone()))]),
            skills: BTreeMap::from([(Provider::Claude, Ok(root.join("skills")))]),
        }
    }

    fn installed(path: Utf8PathBuf, kind: Kind, images: [Option<&str>; 4]) -> Installed {
        let [before, after, file_before, file_after] = images.map(|image| {
            image.map_or(Stored::Missing, |text| {
                Stored::File(text.as_bytes().to_vec())
            })
        });
        Installed {
            transaction_id: "t".to_owned(),
            receipt: Receipt {
                receipt_id: "r".to_owned(),
                repo_identity: "i".to_owned(),
                oid: "o".to_owned(),
                prior_receipt_id: None,
                targets: vec![ReceiptTarget {
                    provider: Provider::Claude,
                    kind,
                    skill_id: None,
                    path,
                    before,
                    after,
                    file_before,
                    file_after,
                }],
            },
        }
    }

    fn restore(home: &Utf8Path, installed: &Installed) -> Projection {
        let wanted = installed
            .receipt
            .targets
            .iter()
            .map(|t| {
                (
                    (t.provider, t.kind, t.skill_id.clone()),
                    TargetValue::from(&t.before),
                )
            })
            .collect();
        Request {
            destinations: destinations(home),
            installed: Some(installed),
            pointer: None,
            revision: None,
            wanted,
        }
        .project()
    }

    fn after(projection: &Projection) -> Option<String> {
        let document = projection.documents.values().next()?;
        document
            .after
            .as_ref()
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }

    #[test]
    fn keeps_a_local_handler_added_after_activation() -> Test {
        let temp = tempfile::tempdir()?;
        let home = Utf8Path::from_path(temp.path())
            .ok_or("utf-8")?
            .canonicalize_utf8()?;
        let destinations = destinations(&home);
        let slot = destinations.slot(Provider::Claude);
        let script = destinations.script(&"a".repeat(40), Provider::Claude);
        let group = serde_json::json!({
            "matcher": "",
            "hooks": [{"type": "command", "command": hook_command(&script)}],
        })
        .to_string();
        let installed_document = settings::set_hook(None, &slot, Some(group.as_bytes()))?;
        let installed_document = String::from_utf8(installed_document)?;
        let local = serde_json::json!({"type": "command", "command": "echo local"});
        let mut edited: serde_json::Value = serde_json::from_str(&installed_document)?;
        edited
            .pointer_mut("/hooks/SessionStart")
            .and_then(|groups| groups.as_array_mut())
            .ok_or("groups")?
            .push(serde_json::json!({"hooks": [local]}));
        std::fs::create_dir_all(home.join(".claude"))?;
        let path = home.join(".claude/settings.json");
        std::fs::write(&path, edited.to_string())?;

        let installed = installed(
            path,
            Kind::SessionStart,
            [None, Some(&group), None, Some(&installed_document)],
        );
        let projection = restore(&home, &installed);
        assert!(projection.conflicts.is_empty());
        let restored: serde_json::Value =
            serde_json::from_str(&after(&projection).ok_or("document")?)?;
        assert_eq!(
            restored,
            serde_json::json!({"hooks": {"SessionStart": [{"hooks": [local]}]}})
        );
        Ok(())
    }

    #[test]
    fn removes_only_the_block_and_the_separator_it_added() -> Test {
        let temp = tempfile::tempdir()?;
        let home = Utf8Path::from_path(temp.path())
            .ok_or("utf-8")?
            .canonicalize_utf8()?;
        std::fs::create_dir_all(home.join(".claude"))?;
        let path = home.join(".claude/CLAUDE.md");
        let block = block::compose(Instructions::Claude, &["Shared"])?;
        let installed_document = format!("Local\n\n{block}\n");
        let installed = installed(
            path.clone(),
            Kind::Instructions,
            [
                None,
                Some(&block),
                Some("Local\n"),
                Some(&installed_document),
            ],
        );
        for (current, restored) in [
            (installed_document.clone(), "Local\n"),
            (format!("Edited\n\n{block}\nMore\n"), "Edited\nMore\n"),
        ] {
            std::fs::write(&path, current)?;
            let projection = restore(&home, &installed);
            assert!(projection.conflicts.is_empty());
            assert_eq!(after(&projection).as_deref(), Some(restored));
        }
        Ok(())
    }

    #[test]
    fn puts_back_the_text_the_block_replaced_in_an_edited_file() -> Test {
        let temp = tempfile::tempdir()?;
        let home = Utf8Path::from_path(temp.path())
            .ok_or("utf-8")?
            .canonicalize_utf8()?;
        std::fs::create_dir_all(home.join(".claude"))?;
        let path = home.join(".claude/CLAUDE.md");
        let block = block::compose(Instructions::Claude, &["Shared"])?;
        let installed_document = format!("{block}\n");
        for (original, restored) in [
            ("Shared", "Edited\nShared\nMore\n"),
            ("Shared\r\n", "Edited\nShared\r\nMore\n"),
            // An empty file had no text to replace.
            ("", "Edited\nMore\n"),
        ] {
            let installed = installed(
                path.clone(),
                Kind::Instructions,
                [
                    None,
                    Some(&block),
                    Some(original),
                    Some(&installed_document),
                ],
            );
            std::fs::write(&path, format!("Edited\n{block}\nMore\n"))?;
            let projection = restore(&home, &installed);
            assert!(projection.conflicts.is_empty());
            assert_eq!(after(&projection).as_deref(), Some(restored));
        }
        Ok(())
    }

    #[test]
    fn a_later_activation_still_knows_what_the_first_one_added() -> Test {
        use std::os::unix::fs::PermissionsExt;

        const FIRST: &str = "0b0f6a3e-2f0a-4c1d-9a55-4f6f1f0a7c11";
        let temp = tempfile::tempdir()?;
        let home = Utf8Path::from_path(temp.path())
            .ok_or("utf-8")?
            .canonicalize_utf8()?;
        std::fs::create_dir_all(home.join(".claude"))?;
        let path = home.join(".claude/CLAUDE.md");
        let old = block::compose(Instructions::Claude, &["Old"])?;
        let new = block::compose(Instructions::Claude, &["New"])?;

        for (before, kept) in [
            (None, ""),
            (Some("Local\n"), "Local\n\n"),
            // The block took the place of this text.
            (Some("Old\n"), ""),
        ] {
            let first = format!("{kept}{old}\n");
            let second = first.replace(&old, &new);

            let folder = GlobalLayout::at(&home)
                .root()
                .join(format!("profile/receipts/{FIRST}"));
            std::fs::create_dir_all(folder.join("images/0"))?;
            let descriptor = |field: &str, text: Option<&str>| -> std::io::Result<_> {
                let Some(text) = text else {
                    return Ok(serde_json::json!({"kind": "missing"}));
                };
                let image = folder.join("images/0").join(field);
                std::fs::write(&image, text)?;
                std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o600))?;
                Ok(serde_json::json!({"kind": "file", "sha256": hash::text(text)}))
            };
            let record = serde_json::json!({
                "schema": 1,
                "receipt_id": FIRST,
                "repo_identity": format!("origin-sha256:{}", "a".repeat(64)),
                "oid": "a".repeat(40),
                "prior_receipt_id": null,
                "operation": "apply",
                "targets": [{
                    "provider": "claude",
                    "kind": "instructions",
                    "skill_id": null,
                    "path": path,
                    "before": descriptor("before", None)?,
                    "after": descriptor("after", Some(&old))?,
                    "file_before": descriptor("file_before", before)?,
                    "file_after": descriptor("file_after", Some(&first))?,
                }],
            });
            std::fs::write(folder.join("receipt.json"), record.to_string())?;

            let mut current = installed(
                path.clone(),
                Kind::Instructions,
                [Some(&old), Some(&new), Some(&first), Some(&second)],
            );
            current.receipt.repo_identity = format!("origin-sha256:{}", "a".repeat(64));
            current.receipt.prior_receipt_id = Some(FIRST.to_owned());
            let request = Request {
                destinations: destinations(&home),
                installed: Some(&current),
                pointer: None,
                revision: None,
                wanted: BTreeMap::new(),
            };
            // What a revision without instructions asks of the file.
            let key = (Provider::Claude, Kind::Instructions, None);
            let removed = request.placed_block(&key, &path, &second, None)?;
            assert_eq!(removed.as_deref(), before.map(str::as_bytes));

            // The same removal keeps what was written around the block since.
            let edited = format!("{second}More\n");
            let removed = request.placed_block(&key, &path, &edited, None)?;
            let restored = format!("{}More\n", before.unwrap_or_default());
            assert_eq!(removed.as_deref(), Some(restored.as_bytes()));
        }
        Ok(())
    }
}
