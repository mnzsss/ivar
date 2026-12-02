//! An OpenCode session refuses to launch while a config layer it would load
//! outside the guard sits between its cwd and the hall root.

use camino::{Utf8Path, Utf8PathBuf};

use super::support::{home, isolated_ivar, one_repo_hall, run_ok};
use crate::common::hall_root;

/// `ivar session sandbox -- opencode`, the launch every OpenCode session goes
/// through: its JSON output and whether it succeeded.
fn launch(root: &Utf8Path, session: &str) -> (bool, serde_json::Value) {
    let output = isolated_ivar(&home(root))
        .current_dir(root)
        .args([
            "session",
            "sandbox",
            "--session",
            session,
            "--json",
            "--",
            "opencode",
        ])
        .output()
        .unwrap();
    let json = serde_json::from_slice(&output.stdout).unwrap_or(serde_json::Value::Null);
    (output.status.success(), json)
}

/// A layer planted in the feature dir by a shell write, which the guard never
/// sees, would be walked by OpenCode: every launch is refused until it is gone.
#[test]
fn a_stray_opencode_config_layer_refuses_the_launch_until_it_is_removed() {
    let (_guard, root) = hall_root();
    one_repo_hall(&root);
    let manifest = std::fs::read_to_string(root.join("ivar.json"))
        .unwrap()
        .replace(
            r#""available":["claude-code"]"#,
            r#""available":["claude-code","opencode"]"#,
        )
        .replace(
            r#""version":1"#,
            r#""integration":{"strategy":"squash","via":"local"},"version":5"#,
        );
    std::fs::write(root.join("ivar.json"), manifest).unwrap();
    run_ok(&root, &["sync"]);
    run_ok(&root, &["feature", "create", "layer-feat"]);

    let started = run_ok(
        &root,
        &[
            "session",
            "start",
            "layer-feat",
            "--detached",
            "--provider",
            "opencode",
        ],
    );
    assert!(
        !started.to_string().contains("harness.opencode_"),
        "a clean hall starts clean: {started}"
    );
    let session = started["session_id"].as_str().unwrap().to_owned();
    let view = Utf8PathBuf::from(started["view_dir"].as_str().unwrap());

    let planted = root.join(".ivar/features/layer-feat/.opencode/plugins/x.ts");
    std::fs::create_dir_all(planted.parent().unwrap()).unwrap();
    std::fs::write(&planted, "export default {}\n").unwrap();

    let (ok, refused) = launch(&root, &session);
    assert!(!ok, "the launch must be refused: {refused}");
    assert_eq!(
        refused["code"], "harness.opencode_stray_config_layer",
        "{refused}"
    );

    // A new session is warned about it too, detached or not.
    let warned = run_ok(
        &root,
        &[
            "session",
            "start",
            "layer-feat",
            "--detached",
            "--provider",
            "opencode",
        ],
    );
    assert!(
        warned
            .to_string()
            .contains("harness.opencode_stray_config_layer"),
        "{warned}"
    );

    // Not a launch: with the layer gone it would start the real OpenCode.
    std::fs::remove_file(&planted).unwrap();
    let clean = run_ok(
        &root,
        &[
            "session",
            "start",
            "layer-feat",
            "--detached",
            "--provider",
            "opencode",
        ],
    );
    assert!(!clean.to_string().contains("harness.opencode_"), "{clean}");
    run_ok(&root, &["session", "stop", &session]);
    assert!(!view.exists(), "{view}");
}
