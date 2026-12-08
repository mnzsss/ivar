# Synthetic M1 context hall

The CLI test uses the manifest here and seeds the files in
[`tests/cli/context_m1.rs`](../../cli/context_m1.rs) under a temporary hall and
home. It recreates an untrusted Codex project, an unprojected hall skill, two
copies of a personal skill, a parent instruction file and a legacy
`HALL.md`. The local MCP command is a stub. Static inspection never invokes it.

The snapshots replace temporary paths and snapshot timestamps with placeholders.
Doctor's pricing-age advisory depends on the day the test runs and is omitted.
To regenerate the snapshots after an intentional output change, run

```sh
IVAR_UPDATE_CONTEXT_FIXTURE=1 cargo test --all-features --test cli context_m1::public_context_fixture
```
