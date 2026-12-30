<!-- Generated from clap by tests/static_checks/docs_reference.rs. Do not edit by hand: run
     `IVAR_UPDATE_DOCS=1 cargo test --test static_checks`. -->

# `ivar doctor`

Diagnose problems and suggest fixes. Each orphan worktree is classified: safe to remove (clean, nothing unpushed, its work already on the default branch) or needing a look. A hall whose sync is stuck (diverged from its upstream, a merge, rebase or cherry-pick stopped, commits not pushed) is reported too, from git, with no network. Doctor also lists clones absent from ivar.json and their local blockers. Every finding has a severity: error, warning or info. Exit 1 when there is any error (with `--strict`, any warning too); exit 0 when there are only warnings or info. `--json` prints the `ivar.doctor/1` schema and keeps every finding whatever the exit code. Each code, its severity and how to suppress it: https://ivar.run/docs/reference/context#doctor-codes-context

| flag | value | default | description |
| --- | --- | --- | --- |
| `--github` |  |  | Ask GitHub, through `gh`, whether each orphan branch's pull request merged or closed. A network call, so only on request. Without `gh`, or offline, the classification falls back to comparing the branch's files with the default branch locally. |
| `--fix` |  |  | Remove the orphan worktrees classified safe, and only those. Never touches a worktree with uncommitted changes, with commits not pushed to its upstream, or whose work is not already integrated. |
| `--strict` |  |  | Exit 1 on a warning too, not only on an error. Without it, `ivar doctor` exits 1 when it finds an error and 0 when it finds only warnings or info. |
| `--since` | `<RUN|DATE|last>` |  | Report what changed since an earlier run: `last`, a run id, or a date (`YYYY-MM-DD`). Each finding is resolved, persistent, new, or not evaluable (its check did not run this time). With `--strict`, only new warnings fail; errors always do. A run is recorded in `memory.db` and kept 90 days. |
| `--semantic` |  |  | Ask your own agent for findings that need judgement: contradictions (`context.conflict`), rules scoped too broadly (`context.scope_too_broad`) and knowledge that a later decision supersedes (`context.stale_semantic`). Your consent to send the hall's canonical instruction files, skills and decision, gotcha and procedure pages, with its policy regions as read-only input, to the agent you configured, through `ivar agent run` with the `ivar-audit-context-rules` skill. Nothing else leaves the machine. Its findings are hypotheses with a confidence, never above a warning, and nothing is changed: proposals are saved for `ivar context optimize`. Results are cached by source hash in `.ivar/context/semantic-cache.json`. Without a usable agent, a timeout or an invalid response it prints `semantic analysis unavailable: <reason>` and the exit code does not change. |

