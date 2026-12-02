//! `ivar feature rename` of a feature whose snapshot is on the hall
//! remote: exit `2` when the recorded ref cannot be read, exit `1` when the
//! rename stands but the push of the renamed snapshot after it is refused.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::os::unix::fs::PermissionsExt;

use camino::Utf8PathBuf;

use crate::common::git;
use crate::feature_remote::{json, ok, remote_ref};
use crate::hall_sync::hall_with_remote;

const CHECKOUT_REF: &str = "refs/ivar/features/checkout";
const BILLING_REF: &str = "refs/ivar/features/billing";
const RENAME: &[&str] = &["feature", "rename", "checkout", "--name", "billing"];

/// A hall tracking its bare remote, with `checkout` (no repo) pushed.
fn published() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
    let (guard, root, remote) = hall_with_remote();
    ok(&root, &["feature", "create", "checkout"]);
    json(&root, &["feature", "push", "checkout"], 0);
    (guard, root, remote)
}

#[test]
fn feature_rename_snapshot_refuses_when_the_recorded_ref_cannot_be_read() {
    let (_guard, root, remote) = published();
    let tip = remote_ref(&remote, CHECKOUT_REF);
    assert!(tip.is_some());
    git(
        &root,
        &["remote", "set-url", "origin", "/nonexistent/hall.git"],
    );

    json(&root, RENAME, 2);

    assert!(root.join(".ivar/features/checkout/feature.json").exists());
    assert!(!root.join(".ivar/features/billing").exists());
    assert_eq!(remote_ref(&remote, CHECKOUT_REF), tip);
}

#[test]
fn feature_rename_snapshot_warns_when_the_renamed_snapshot_push_is_refused() {
    let (_guard, root, remote) = published();
    let tip = remote_ref(&remote, CHECKOUT_REF).unwrap();
    // The remote accepts creating `billing` (the move) and refuses any
    // later update of it (the push of the renamed files).
    let hooks = remote.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("pre-receive");
    std::fs::write(
        &hook,
        "#!/bin/sh\nwhile read old new ref; do\n  \
         if [ \"$ref\" = refs/ivar/features/billing ] && \
         [ \"$old\" != 0000000000000000000000000000000000000000 ]; then\n    \
         echo \"refusing $ref\" >&2; exit 1\n  fi\ndone\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(&remote, &["config", "core.hooksPath", hooks.as_str()]);

    let renamed = json(&root, RENAME, 1);

    let code = renamed["warnings"][0]["code"].as_str().unwrap();
    assert!(
        matches!(code, "feature.sync_refused" | "feature.sync_failed"),
        "{renamed}"
    );
    assert_eq!(renamed["warnings"][0]["subject"], "billing");
    assert!(root.join(".ivar/features/billing/feature.json").exists());
    assert!(!root.join(".ivar/features/checkout").exists());
    assert_eq!(remote_ref(&remote, CHECKOUT_REF), None);
    assert_eq!(remote_ref(&remote, BILLING_REF), Some(tip));
}
