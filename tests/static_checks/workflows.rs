//! Every third-party action runs at a full commit SHA. A tag can move; the
//! SHA names the code that runs. Move a pin by resolving the new ref
//! (`gh api repos/<owner>/<repo>/commits/<ref> --jq .sha`) and updating the
//! trailing `# <ref>` comment in the same edit.
#![allow(clippy::unwrap_used)]

fn unpinned(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim().trim_start_matches("- ").strip_prefix("uses:"))
        .map(str::trim)
        .filter(|target| !target.starts_with("./"))
        .filter(|target| {
            let Some((_, rest)) = target.split_once('@') else {
                return true;
            };
            let (sha, comment) = rest.split_once(" # ").unwrap_or((rest, ""));
            !(sha.len() == 40
                && sha.bytes().all(|b| b.is_ascii_hexdigit())
                && !comment.trim().is_empty())
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_pin_scan_tells_a_sha_from_a_tag() {
    let text = "      - uses: actions/checkout@v4\n\
                      - uses: a/b@0123456789abcdef0123456789abcdef01234567 # v1\n\
                      - uses: a/b@0123456789abcdef0123456789abcdef01234567\n\
                    uses: ./.github/workflows/release-aur.yml\n";
    assert_eq!(
        unpinned(text),
        [
            "actions/checkout@v4",
            "a/b@0123456789abcdef0123456789abcdef01234567"
        ]
    );
}

#[test]
fn every_action_is_pinned_to_a_commit_sha() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows");
    let mut problems = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        for target in unpinned(&std::fs::read_to_string(&path).unwrap()) {
            problems.push(format!(
                "{}: {target}",
                path.file_name().unwrap().to_string_lossy()
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "pin each action to a 40-character SHA with its ref in a trailing `# <ref>` comment:\n  {}",
        problems.join("\n  ")
    );
}
