use std::fs;
use std::os::unix::fs::PermissionsExt;

use camino::Utf8Path;

use super::*;

type Test = Result<(), Box<dyn std::error::Error>>;

const ID: &str = "0b0f6a3e-2f0a-4c1d-9a55-4f6f1f0a7c11";
const IDENTITY: &str =
    "origin-sha256:1111111111111111111111111111111111111111111111111111111111111111";
const OID: &str = "0123456789012345678901234567890123456789";

fn write(layout: &GlobalLayout, path: &str, bytes: &str) -> Test {
    let path = layout.root().join("profile").join(path);
    fs::create_dir_all(path.parent().ok_or("parent")?)?;
    fs::write(&path, bytes)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

/// The bytes activation is to write for one model and one skill.
fn fixture(layout: &GlobalLayout) -> Test {
    let file = format!(r#"{{"kind":"file","sha256":"{}"}}"#, hash::text("opus"));
    let receipt = format!(
        r#"{{"schema":1,"receipt_id":"{ID}","repo_identity":"{IDENTITY}","oid":"{OID}","prior_receipt_id":null,"operation":"apply","targets":[
{{"provider":"claude","kind":"model","skill_id":null,"path":"/h/.claude/settings.json","before":{{"kind":"missing"}},"after":{file},"file_before":{{"kind":"missing"}},"file_after":{file}}},
{{"provider":"claude","kind":"skill","skill_id":"one","path":"/h/.claude/skills/one","before":{{"kind":"missing"}},"after":{{"kind":"link","target":"/h/snapshot"}},"file_before":{{"kind":"missing"}},"file_after":{{"kind":"link","target":"/h/snapshot"}}}}]}}"#
    );
    write(layout, &format!("receipts/{ID}/receipt.json"), &receipt)?;
    for field in ["after", "file_after"] {
        write(layout, &format!("receipts/{ID}/images/0/{field}"), "opus")?;
    }
    write(
        layout,
        "active.json",
        &format!(
            r#"{{"schema":1,"transaction_id":"t1","active":{{"repo_identity":"{IDENTITY}","oid":"{OID}","receipt_id":"{ID}"}}}}"#
        ),
    )
}

fn code(layout: &GlobalLayout) -> Option<&'static str> {
    read_installed(layout).err().map(|failure| failure.code)
}

#[test]
fn reads_missing_file_and_link_values() -> Test {
    let temp = tempfile::tempdir()?;
    let layout = GlobalLayout::at(Utf8Path::from_path(temp.path()).ok_or("utf-8")?);
    assert!(read_installed(&layout)?.is_none());
    write(
        &layout,
        "active.json",
        r#"{"schema":1,"transaction_id":"t","active":null}"#,
    )?;
    assert!(read_installed(&layout)?.is_none());
    let pointer = read_active(&layout)?.ok_or("recorded pointer")?;
    assert_eq!(pointer.transaction_id, "t");
    assert!(pointer.active.is_none());
    fixture(&layout)?;
    let installed = read_installed(&layout)?.ok_or("active")?;
    let targets = installed.receipt.targets;
    assert_eq!(
        targets.iter().map(|t| &t.after).collect::<Vec<_>>(),
        [
            &Stored::File(b"opus".to_vec()),
            &Stored::Link("/h/snapshot".to_owned())
        ]
    );
    assert!(targets.iter().all(|t| t.before == Stored::Missing));
    Ok(())
}

#[test]
fn refuses_broken_state_instead_of_adopting() -> Test {
    let temp = tempfile::tempdir()?;
    let layout = GlobalLayout::at(Utf8Path::from_path(temp.path()).ok_or("utf-8")?);
    let conflict = Some("profile.state_conflict");
    for pointer in [
        "{",
        r#"{"schema":2,"transaction_id":"t","active":null}"#,
        r#"{"schema":1,"transaction_id":"t"}"#,
        &format!(
            r#"{{"schema":1,"transaction_id":"t","active":{{"repo_identity":"{IDENTITY}","oid":"{OID}","receipt_id":"../x"}}}}"#
        ),
    ] {
        write(&layout, "active.json", pointer)?;
        assert_eq!(code(&layout), conflict, "{pointer}");
    }
    fixture(&layout)?;
    let image = format!("receipts/{ID}/images/0/after");
    write(&layout, &image, "altered")?;
    assert_eq!(code(&layout), conflict);
    let path = layout.root().join("profile").join(&image);
    fs::remove_file(&path)?;
    assert_eq!(code(&layout), conflict);
    std::os::unix::fs::symlink("../file_after", &path)?;
    assert_eq!(code(&layout), conflict);
    fs::remove_file(&path)?;
    write(&layout, &image, "opus")?;
    assert_eq!(code(&layout), None);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
    assert_eq!(code(&layout), conflict);
    fs::remove_dir_all(layout.root().join(format!("profile/receipts/{ID}")))?;
    assert_eq!(code(&layout), conflict);
    Ok(())
}
