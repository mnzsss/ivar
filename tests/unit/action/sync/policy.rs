//! `ivar sync` and explicit `ivar:policy` blocks in `HALL.md`.

use super::*;

const P: &str = "<!-- ivar:policy:start -->";
const PE: &str = "<!-- ivar:policy:end -->";
const M: &str = "<!-- ivar:managed:start -->";
const ME: &str = "<!-- ivar:managed:end -->";

fn hall_md(root: &Utf8PathBuf) -> String {
    fs::read_text(&root.join("HALL.md")).unwrap().unwrap()
}

#[test]
fn sync_updates_the_managed_region_and_keeps_policy_blocks() {
    let (_guard, root) = hall_with_all_providers();
    let ctx = Ctx::new(root.clone());
    sync(&ctx, &SyncInput::default()).unwrap();

    // Stale managed region plus an explicit policy block around it.
    let policy = format!("{P}\nnever lie\n{PE}");
    fs::write_text(
        &root.join("HALL.md"),
        &format!("{policy}\n\n{M}\nOUTDATED-XYZ\n{ME}\n\ntail\n"),
    )
    .unwrap();

    let report = sync(&ctx, &SyncInput::default()).unwrap();
    assert!(report.is_clean());
    let after = hall_md(&root);
    assert!(after.contains(&policy));
    assert!(!after.contains("OUTDATED-XYZ"));
    assert!(after.ends_with("\n\ntail\n"));
    assert_eq!(
        entry(&report.value, "hall", "HALL.md").change,
        Change::Updated
    );
}

#[test]
fn sync_still_updates_an_unmarked_hall_md() {
    let (_guard, root) = hall_with_all_providers();
    let ctx = Ctx::new(root.clone());
    sync(&ctx, &SyncInput::default()).unwrap();
    fs::write_text(&root.join("HALL.md"), "# mine\nrules\n").unwrap();
    let report = sync(&ctx, &SyncInput::default()).unwrap();
    assert!(report.is_clean());
    let after = hall_md(&root);
    assert!(after.contains(M));
    assert!(after.ends_with("# mine\nrules\n"));
}

#[rstest::rstest]
#[case::overlap(
    format!("{M}\nold\n{P}\nx\n{ME}\ny\n{PE}\n"),
    "overlaps the managed region"
)]
#[case::policy_inside_managed(format!("{M}\n{P}\nx\n{PE}\n{ME}\n"), "overlaps")]
#[case::managed_inside_policy(format!("{P}\n{M}\nx\n{ME}\n{PE}\n"), "overlaps")]
#[case::unbalanced_policy(format!("intro\n{P}\nx\n"), "on line 2")]
#[case::unbalanced_managed(format!("{M}\nx\n"), "on line 1")]
fn sync_leaves_hall_md_unchanged_and_names_the_problem(
    #[case] content: String,
    #[case] expected: &str,
) {
    let (_guard, root) = hall_with_all_providers();
    let ctx = Ctx::new(root.clone());
    fs::write_text(&root.join("HALL.md"), &content).unwrap();

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert!(!report.is_clean());
    assert_eq!(hall_md(&root), content);
    assert_eq!(
        entry(&report.value, "hall", "HALL.md").change,
        Change::Failed
    );
    let warning = report
        .warnings
        .iter()
        .find(|w| w.code == "instructions.markers_invalid")
        .expect("a markers_invalid warning");
    assert!(warning.what.contains("HALL.md"), "{}", warning.what);
    assert!(warning.what.contains(expected), "{}", warning.what);
    // The rest of the sync continues: aliases and repos still land.
    assert_eq!(
        entry(&report.value, "providers", "AGENTS.md alias").change,
        Change::Created
    );
    assert!(fs::is_file(&root.join(".mcp.json")).unwrap());
}
