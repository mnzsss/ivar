//! The promote module stays splittable by the commit hook: every file it is
//! made of must be stageable, and the hook refuses one at or above
//! `HOOK_LIMIT_BYTES`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use ivar::domain::plan_lint::HOOK_LIMIT_BYTES;

#[test]
fn promote_module_files_fit_the_commit_hook_limit() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(
        !manifest.join("src/action/feature/promote.rs").exists(),
        "src/action/feature/promote.rs must be split into src/action/feature/promote/"
    );
    for rel in [
        "src/action/feature/promote/mod.rs",
        "src/action/feature/promote/branch.rs",
    ] {
        let bytes = std::fs::metadata(manifest.join(rel))
            .unwrap_or_else(|_| panic!("{rel} missing"))
            .len();
        assert!(
            bytes < HOOK_LIMIT_BYTES,
            "{rel} is {bytes} bytes, at or above the {HOOK_LIMIT_BYTES}-byte hook limit"
        );
    }
}
