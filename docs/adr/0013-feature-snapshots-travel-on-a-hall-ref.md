# ADR-0013 — Feature snapshots travel on a hall ref

- **Status:** accepted
- **Date:** 2026-12-01
- **Supersedes:** one consequence of [ADR-0005](0005-local-working-documents.md), "Working documents are gitignored, so `git pull` does not carry them between machines". Everything else in ADR-0005 stands.
- **Amended by:** [ADR-0021](0021-linear-holds-the-text-ivar-holds-the-approval.md)

## Context

ADR-0005 moved every working document into gitignored `.ivar/features/<name>/`, so half-finished thinking stays out of the hall's history. That had a cost: a feature started on one machine could not be continued on another. Its plan, task packets, gate approvals and Run Receipt stayed behind. The promoted repos' feature branches existed only where they were made, because `ivar feature deliver` was the only verb that pushed them.

The person who needs this is the same human on a second machine. Sharing a feature between people, and approvals from another human, are out of scope.

## Decisions

### D1 — A snapshot commit on `refs/ivar/features/<feature>` of the hall remote

A feature's portable files are committed as a snapshot on `refs/ivar/features/<feature>` of the hall's remote, the remote of the hall branch's upstream. The portable set is `feature.json`, `discovery.md`, `requirements.md`, `analysis.md`, `plan.md`, `tasks/`, `planning/approvals.json`, `planning/linear.json`, `execution/` and `review/comments.json`, without any `*.lock` file. Sessions, `integration/`, logs, `remote.json`, `.ivar/secrets/` and `state.json` never enter it: a path not in the set never reaches the index the snapshot is built from. Each push of changed files adds a commit whose parent is the previous snapshot, and a push of unchanged files adds none.

The hall's `main` never receives these files, so ADR-0005 D1 still holds for the hall's history. Rejected: committing `.ivar/features/` on `main`, which is what ADR-0005 removed.

### D2 — Built with the `git` binary and a temporary index

The snapshot is built with `git add`, `write-tree` and `commit-tree` against a temporary `GIT_INDEX_FILE`, with `--work-tree` set to the feature's directory. The hall's own index and `HEAD` are never written. Rejected: `git2`'s `TreeBuilder`, because `ivar` writes to git only through the `git` binary and keeps `git2` read-only.

### D3 — Leases come from a local `remote.json`

`.ivar/features/<feature>/remote.json` (local, version 1) records the snapshot, the tree of the files at that moment, and each repo branch tip that this machine last pushed or pulled. Push leases on it and refuses when the remote moved (`feature.push_remote_moved`). Pull refuses local changes not yet pushed (`feature.pull_local_changes`). `--force` replaces the tip read in the same run and never pushes blind. There is no lock and no owner record. Rejected: remote-tracking refs. The hall has none for custom refs, and repo tracking refs move on every fetch.

### D4 — Pull rewrites this machine's paths

The Run Receipt stores absolute paths. `ivar feature pull <feature>` rewrites its `plan_path` and baseline worktrees for the hall it runs in, and sets each promotion's `worktree` state from this machine's disk. "Changed since the last push" compares the files with the tree `remote.json` recorded after that rewrite, so a feature pulled and left alone is not pushed back. Rejected: storing relative paths, which would change the receipt schema and every reader of it.

### D5 — Who pushes

`ivar feature push <feature>` sends every promoted repo's branch, then the snapshot. It opens no pull request. Every wave checkpoint and every `execute pause` run the same push best-effort: a failure is a warning, and the checkpoint stands. `ivar hall sync` pushes the snapshot of every feature already published whose files changed since this machine last pushed or pulled it. It never publishes a feature for the first time, and it never pushes a repo branch, because it runs on its own and must not publish code the human did not choose to push. `"auto_push": false` in `ivar.json` turns the automatic pushes off. `feature cleanup` and `feature delete` remove the ref whenever the hall has an upstream: they ask the remote whether `refs/ivar/features/<feature>` exists, whatever this machine recorded in `remote.json`, so a feature another machine pushed and this one never pulled loses its ref too. The ref is deleted with a lease on the tip that question returned. A remote that cannot be reached or refuses is a warning (`feature.ref_delete_failed`) and the teardown still completes; a hall without upstream makes no network call. `feature rename` moves the ref when this machine recorded a snapshot, refuses when the move cannot be planned or fails, and then pushes the renamed files over it.

## Consequences

- ADR-0005's consequence "Working documents are gitignored, so `git pull` does not carry them between machines" is superseded. `git pull` still does not carry them; `ivar feature pull <feature>` does.
- `planning/approvals.json` travels with the snapshot, so approvals are no longer per-machine. Each gate still checks its artifact's content fingerprint, so an artifact changed after approval still fails its gate.
- An active or paused Run continues on the other machine from its next wave with `ivar feature execute start <feature> --resume`. No session, agent conversation or executor process travels.
- Two machines can still run the same Run while offline. The next push from the second one is refused as a moved remote.
- A hall remote whose server rejects `refs/ivar/*` refuses the push, with git's own message.
