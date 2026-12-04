# ivar

Local-only Rust CLI. Before calling a change done, run the gate CI runs:
`cargo fmt --all --check`, `cargo clippy --all-targets --all-features -- -D warnings`,
`cargo test --all-features`.

Architecture, test layout and pull request rules are checked by `tests/static_checks/`
and `scripts/check-pr.sh`; their failure messages say what to change.
