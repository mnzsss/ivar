# ivar

Local-only Rust CLI. Before calling a change done, run once, at the end:
`cargo fmt --all --check`, `cargo clippy --all-targets --all-features -- -D warnings`,
`cargo test --test static_checks` and the tests that cover what you changed, such as
`cargo test --lib <module>` or `cargo test --test cli <name>`.

Leave the whole suite (`cargo test --all-features`) to CI, which runs it on every pull
request that is ready for review. For agents this replaces the full local gate that
`CONTRIBUTING.md` and the pull request template ask for.

Architecture, test layout and pull request rules are checked by `tests/static_checks/`
and `scripts/check-pr.sh`; their failure messages say what to change.
