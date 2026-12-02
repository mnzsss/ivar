//! `ivar feature list --remote` and the `remote features` report of
//! `ivar sync`: hall A (`hall_a()` of `feature_remote.rs`) pushes, hall B is
//! a clone of the same hall remote at another root. Exit `0` clean, `2`
//! refused; the sync report never changes sync's exit code.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8PathBuf;
use serde_json::Value;

use crate::common::{git, ivar};
use crate::feature_remote::{Hall, hall_a, json, out, remote_ref};

const SNAPSHOT: &str = "refs/ivar/features/checkout";

/// Hall B: a clone of A's hall remote at a different absolute root, never
/// synced and never pulled.
fn hall_b(a: &Hall) -> Utf8PathBuf {
    let root = a.root.parent().unwrap().join("machine-b/hall");
    std::fs::create_dir_all(root.parent().unwrap()).unwrap();
    git(
        root.parent().unwrap(),
        &["clone", a.remote.as_str(), root.as_str()],
    );
    for (key, value) in [
        ("user.name", "ivar tests"),
        ("user.email", "tests@ivar.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        git(&root, &["config", key, value]);
    }
    root
}

/// Move the hall remote's snapshot ref to the remote's `main`, a commit A
/// has but never recorded as a snapshot: what another machine's push looks
/// like from A.
fn move_remote_snapshot(a: &Hall) {
    let main = remote_ref(&a.remote, "refs/heads/main").unwrap();
    out(
        &a.root,
        &[
            "--git-dir",
            a.remote.as_str(),
            "update-ref",
            SNAPSHOT,
            &main,
        ],
    );
}

fn remote_entries(synced: &Value) -> Vec<Value> {
    synced["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["surface"] == "remote features")
        .cloned()
        .collect()
}

#[test]
fn list_remote_lists_a_pushed_feature_with_its_push_time() {
    let a = hall_a();
    let pushed = json(&a.root, &["feature", "push", "checkout"], 0);
    let sha = pushed["snapshot"].as_str().unwrap();

    let listed = json(&a.root, &["feature", "list", "--remote"], 0);

    assert_eq!(listed["remote"], "origin");
    let features = listed["features"].as_array().unwrap();
    assert_eq!(features.len(), 1, "{listed}");
    assert_eq!(features[0]["name"], "checkout");
    assert_eq!(features[0]["sha"], sha);
    assert_eq!(features[0]["local"], true);
    assert_eq!(features[0]["ahead_of_local"], false);
    let time = out(&a.root, &["show", "-s", "--format=%ct", sha]);
    assert_eq!(features[0]["pushed_at"].as_i64().unwrap().to_string(), time);
}

#[test]
fn list_remote_on_another_hall_marks_the_feature_absent_and_pulls_nothing() {
    let a = hall_a();
    json(&a.root, &["feature", "push", "checkout"], 0);
    let b = hall_b(&a);

    let listed = json(&b, &["feature", "list", "--remote"], 0);

    assert_eq!(listed["features"][0]["name"], "checkout");
    assert_eq!(listed["features"][0]["local"], false);
    assert_eq!(listed["features"][0]["ahead_of_local"], false);
    assert!(listed["features"][0]["pushed_at"].as_i64().unwrap() > 0);
    assert!(
        !b.join(".ivar/features/checkout").exists(),
        "listing never pulls"
    );
}

#[test]
fn list_remote_marks_a_snapshot_another_machine_moved_as_ahead() {
    let a = hall_a();
    json(&a.root, &["feature", "push", "checkout"], 0);
    move_remote_snapshot(&a);

    let listed = json(&a.root, &["feature", "list", "--remote"], 0);

    assert_eq!(listed["features"][0]["local"], true);
    assert_eq!(listed["features"][0]["ahead_of_local"], true);
}

#[test]
fn list_remote_refuses_a_hall_without_upstream() {
    let a = hall_a();
    git(&a.root, &["branch", "--unset-upstream"]);

    let refused = json(&a.root, &["feature", "list", "--remote"], 2);

    assert_eq!(refused["code"], "feature.remote_absent");
}

#[test]
fn list_remote_prints_a_table_for_humans() {
    let a = hall_a();
    json(&a.root, &["feature", "push", "checkout"], 0);

    let human = ivar()
        .current_dir(&a.root)
        .env_remove("IVAR_SESSION_ID")
        .args(["feature", "list", "--remote"])
        .assert()
        .code(0);

    let text = String::from_utf8_lossy(&human.get_output().stdout).into_owned();
    assert!(
        text.contains("Features on the hall remote `origin`:"),
        "{text}"
    );
    assert!(text.contains("checkout"), "{text}");
}

#[test]
fn list_remote_in_sync_reports_a_feature_this_hall_lacks() {
    let a = hall_a();
    json(&a.root, &["feature", "push", "checkout"], 0);
    let b = hall_b(&a);

    let synced = json(&b, &["sync"], 0);

    let entries = remote_entries(&synced);
    assert_eq!(entries.len(), 1, "{synced}");
    assert_eq!(entries[0]["label"], "checkout");
    assert_eq!(entries[0]["change"], "unchanged");
    let detail = entries[0]["detail"].as_str().unwrap();
    assert!(detail.contains("not in this hall"), "{detail}");
    assert!(detail.contains("`ivar feature pull checkout`"), "{detail}");
    assert!(
        !b.join(".ivar/features/checkout").exists(),
        "sync never pulls"
    );
}

#[test]
fn list_remote_in_sync_is_quiet_in_step_and_reports_a_newer_snapshot() {
    let a = hall_a();
    json(&a.root, &["feature", "push", "checkout"], 0);

    let in_step = json(&a.root, &["sync"], 0);
    assert!(remote_entries(&in_step).is_empty(), "{in_step}");

    move_remote_snapshot(&a);
    let behind = json(&a.root, &["sync"], 0);

    let entries = remote_entries(&behind);
    assert_eq!(entries.len(), 1, "{behind}");
    let detail = entries[0]["detail"].as_str().unwrap();
    assert!(detail.contains("newer snapshot"), "{detail}");
}

#[test]
fn list_remote_in_sync_warns_once_offline_and_changes_nothing_else() {
    let a = hall_a();
    let online = json(&a.root, &["sync"], 0);
    let gone = a.root.parent().unwrap().join("gone.git");
    git(&a.root, &["remote", "set-url", "origin", gone.as_str()]);

    let offline = json(&a.root, &["sync"], 0);

    assert_eq!(offline["entries"], online["entries"]);
    let warnings = offline["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{offline}");
    assert_eq!(warnings[0]["code"], "sync.remote_features_unchecked");
}

#[test]
fn list_remote_in_sync_is_silent_without_upstream() {
    let a = hall_a();
    git(&a.root, &["branch", "--unset-upstream"]);

    let synced = json(&a.root, &["sync"], 0);

    assert!(synced.get("warnings").is_none(), "{synced}");
    assert!(remote_entries(&synced).is_empty(), "{synced}");
}

/// A snapshot ref on the hall remote naming an object it lacks: listed by
/// `ls-remote`, but no fetch can bring it.
fn plant_unfetchable_snapshot(a: &Hall) {
    let dir = a.remote.join("refs/ivar/features");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("ghost"), format!("{}\n", "1".repeat(40))).unwrap();
}

#[test]
fn list_remote_skips_a_snapshot_it_cannot_fetch_with_a_warning_and_lists_the_rest() {
    let a = hall_a();
    json(&a.root, &["feature", "push", "checkout"], 0);
    plant_unfetchable_snapshot(&a);
    let b = hall_b(&a);

    let listed = json(&b, &["feature", "list", "--remote"], 1);

    let features = listed["features"].as_array().unwrap();
    assert_eq!(features.len(), 1, "{listed}");
    assert_eq!(features[0]["name"], "checkout");
    let warnings = listed["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{listed}");
    assert_eq!(warnings[0]["code"], "feature.remote_snapshot_unreadable");
    assert_eq!(warnings[0]["subject"], "ghost");
}

#[test]
fn list_remote_in_sync_reports_the_rest_when_one_snapshot_cannot_be_fetched() {
    let a = hall_a();
    json(&a.root, &["feature", "push", "checkout"], 0);
    plant_unfetchable_snapshot(&a);
    let b = hall_b(&a);

    let synced = json(&b, &["sync"], 0);

    let entries = remote_entries(&synced);
    assert_eq!(entries.len(), 1, "{synced}");
    assert_eq!(entries[0]["label"], "checkout");
    let warnings = synced["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{synced}");
    assert_eq!(warnings[0]["code"], "sync.remote_features_unchecked");
    assert_eq!(warnings[0]["subject"], "ghost");
}
