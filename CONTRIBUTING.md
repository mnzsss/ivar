# Contributing to ivar

## Open an issue before a pull request

Not bureaucracy — arithmetic. Turning down an issue costs a comment; turning
down a finished pull request costs a person. Describe what you want to change and
why, and wait for a reply before writing code. Small, obvious fixes (typos, a
broken link, a one-line bug with a clear repro) can skip straight to a PR.

**No response-time promise.** This is maintained alongside other work. Issues are
read; some sit for a while.

## What is out of scope

> `ivar` is local-only: there is no ivar server and no account. Anything that
> requires a hosted service is out of scope.

That line is architectural, not commercial, and you can verify it: every
network call in this repo is one the user asked for, with one exception.
The update check in `src/infra/release.rs` reads a public GitHub redirect and
honours `IVAR_NO_UPDATE_CHECK=1`. With `IVAR_REMOTE_PREFERENCES=1`, the preference check in
`src/action/memory/preference_fetch.rs` reads the hall's upstream branch at most
every ten minutes per session. Either `"auto_push": false` or
`"auto_commit": false` in `ivar.json` disables it. The binary sends no telemetry;
the installer sends one opt-in event, only when `IVAR_INSTALL_ANALYTICS=1` is
set. A pull request that adds a server call, or another unrequested request,
will be declined on that basis, however good it is.

## Writing skills

Every skill must be identifiable by name, selectable by description and
executable from its content. Use one name across providers. For shipped
skills use `ivar-<verb>-<object>` and match the directory to the frontmatter.
Describe the request that should trigger the skill and distinguish nearby
tasks. Include prerequisites, steps, checks and stopping conditions in the
body or its bundled references.

When changing a skill, test a natural request without naming it and a
similar request that should skip it. Check the first skill opened with a
names-only catalog and with descriptions visible. After a rename, sync an
older hall twice and check the installed files on every provider.

## The gate

Three commands. All offline, all reproducing exactly what CI runs:

```sh
cargo fmt --all --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```

To keep the first of those from ever failing on a wrapped line, point git at the
hooks in this repo — once per clone:

```sh
git config core.hooksPath .githooks
```

The pre-commit hook runs `cargo fmt --all` and restages the Rust files you had
staged. To split changes within a Rust file, stage the current unit with
`git add -p -- <file>`, then set aside the remaining edits with
`git stash push --keep-index -- <file>`. Check that `git diff -- <file>` is empty
before running `git commit -s` with the hook enabled. Apply the stash after
committing, resolve any formatting conflicts, and verify the remaining edits
before dropping the stash.

CI never uses credentials, so no test may touch the network. Fake the boundary
instead — GitHub access goes through a trait, and the fake is what tests see.

Coverage is reported, not enforced. Do not let a coverage number push you into
writing a test you do not believe in.

## Measuring test time

```sh
sh scripts/test-timings.sh
```

It builds every test target, then runs the whole suite with libtest's
per-test timing, and prints the incremental build time, each binary's finish
time, the 30 slowest tests, how many tests take over 1s and over 0.3s, and
the summed test time. The full log stays in `target/test-timings.log`, and
`sh scripts/test-timings.sh target/test-timings.log` prints the summary
again without rerunning anything.

Run it before and after a change that claims to speed up the suite, on the
same machine with a warm build cache, and compare the two summaries. The
script sets `RUSTC_BOOTSTRAP=1` to unlock the per-test timing, which makes
cargo rebuild the test targets once the first time you run it.

## Reclaiming disk space

Cargo never deletes old artifacts from `target/`. Every dependency bump,
toolchain bump and profile (`dev`, `release`, `e2e`, `cargo llvm-cov`'s
instrumented build) adds another copy, and each worktree has its own
`target/`, so a checkout that builds and tests for a few weeks reaches
several gigabytes. A clean `cargo build` plus `cargo test --no-run` is
about 1 GB.

[`cargo-sweep`](https://github.com/holmgr/cargo-sweep) removes what is no
longer used without throwing away the rest of the cache:

```sh
cargo install cargo-sweep
cargo sweep --time 14     # artifacts not used in the last 14 days
cargo sweep --installed   # artifacts from toolchains no longer installed
```

Run it from the repository root, in each worktree you keep. `cargo clean`
is the blunt alternative: it removes everything and the next build starts
cold.

## Testing a candidate locally

`cargo test --test personas` runs the persona suite: the compiled binary driven
through throwaway halls with an isolated HOME, local remotes and no network. A
fix for a lifecycle bug lands with a scenario there that fails before the fix.

To try a candidate by hand, install it somewhere that cannot shadow your real
`ivar`, and point it at a scratch hall:

```sh
cargo install --path . --locked --root /tmp/ivar-rc
IVAR_NO_UPDATE_CHECK=1 /tmp/ivar-rc/bin/ivar --version
```

A build from a checkout reports `X.Y.Z-dev+<sha>` and never shows the update
notice, unless `IVAR_RELEASE=1` is set, as the release workflows and the AUR
package do. A build from a crates.io download has no checkout and reports the
plain version.

## Licensing

There is no CLA, and nothing here asks you to assign copyright. Your
contribution is licensed under the same `Apache-2.0` as the project — which is
what §5 of the license already says about anything you deliberately submit.

What is asked instead is a sign-off. Every commit must carry a `Signed-off-by`
line certifying the [Developer Certificate of Origin](https://developercertificate.org/)
— that you wrote the change, or have the right to submit it:

```sh
git commit -s
```

That is one line in a commit message, not a document to sign, and `-s` writes it
for you. A pull request whose commits lack it will be asked to
`git rebase --signoff` before review.

## If you adapt someone else's code

- **Adapted third-party code into a file?** Put a header at the top of that file
  naming the source, the author, the license and what you changed — and add a
  line to `/NOTICE`. The header travels with the file; a root `NOTICE` does not
  survive a copy-paste.
- **Only learned how something works?** Nothing to do. Ideas are not protected;
  expression is. Reading another project and writing your own version is normal
  engineering, not derivation.

`Cargo.toml` is for dependencies, not for vendored code.

## Commit messages

[Conventional Commits](https://www.conventionalcommits.org/) — `release-plz`
reads them to compute the version bump and write the changelog. A wrong prefix
produces a wrong release.

The prefix decides two things. First, the version bump: `feat` moves the minor,
`fix` and `perf` move the patch, and a `!` after the type — or a
`BREAKING CHANGE:` footer — moves the minor while the project is pre-1.0.
Second, where the commit lands in `CHANGELOG.md`:

| Prefix | Changelog section |
| --- | --- |
| `feat` | Added |
| `fix` | Fixed |
| `perf` | Changed |
| `docs` | Documentation |
| any type with `!` | Changed |
| `ci`, `test`, `chore`, `style`, `refactor` | *omitted* |
| anything else | Other |

Those five are omitted because the changelog is read by someone who installed
the binary, and they describe the repository rather than the released artifact.
They are still in git, and they are still reviewed the same way — omission is
not a lower bar. A breaking change is the exception that is never omitted, whatever
its type.

`Other` is not a category to aim for. A commit landing there means its message
did not parse as a conventional commit. The PR title becomes the squash commit,
so `scripts/check-pr.sh` refuses a title that does not parse, and a
`CHANGELOG.md` edit outside release-plz's own branch.

## How a release happens

Nothing is published by hand, and no one pushes a tag.

Every merge to `main` runs CI. When CI passes, `release-plz` opens a draft pull
request labelled `release` and titled `chore: release vX.Y.Z`. The PR holds the
version bump and the generated changelog. As more commits land, `release-plz`
force-pushes updates to the same PR throughout the release cycle.

**To publish, mark the release PR as ready for review and merge it.** Merging
it tags the commit, creates the GitHub Release, and publishes to crates.io.

Marking the release PR as ready for review triggers `ci` through the
`ready_for_review` event, so CI can test the version bump before merging.
Merging runs the whole `ci` gate on `main`. `release` waits for that run and
publishes only when it succeeds. A newer commit on `main` cancels the run of
an older one, but never this run.

A later force-push leaves the release PR ready for review and does not start
`ci` again. To test the new head, convert the PR back to draft and mark it ready
once more.

A red run publishes nothing. Fix it in a pull request from a branch named
`release-plz-<what>`: release-plz publishes only a commit that comes from such
a branch. Merge nothing else until the version is out.

Three things then happen on that tag, in order:

1. `release binaries` builds the four platform binaries the install script
   serves. Each one is smoke-tested before it is uploaded — the right
   architecture, a checksum sidecar in the format `scripts/install.sh` expects,
   and, where the runner can execute what it built, a `--version` that reports
   the version being released. Once all four are up, it adds
   compressed `.xz` and `.gz` copies of each, with their own sidecars, after
   checking that each one decompresses to exactly the binary it came from
   (`scripts/compress-release-assets.sh`).
2. The same workflow then appends an Install section and the SHA-256 of every
   asset to the release body, below release-plz's changelog. It regenerates
   that block rather than appending to it, so re-runs do not stack.
3. `release aur` publishes `ivar` and `ivar-bin` to the Arch User Repository
   from `packaging/aur/`. It is skipped with a warning, not a failure, when
   `AUR_SSH_PRIVATE_KEY` is not configured — see
   [`packaging/aur/README.md`](packaging/aur/README.md).

Before merging the release PR, and right after it publishes, go through the
release checklist. The site and the packages live outside this repository, so
nothing here checks them for you:

- [ ] Before merging the release PR, `cargo test --test personas` passes
      locally on its branch; after merging, the `personas` job passes on the
      `ci` run for the release commit on `main`.
- [ ] In `valhalla`, `apps/heimdall/content/docs/quickstart.mdx` says the
      commands were verified against the version being released.
- [ ] `apps/heimdall/content/docs/changelog.mdx` has an entry for the version,
      including any exit-code or JSON change that `ivar-bb` users need to know
      about.
- [ ] The docs drift check passes against the release binary:
      `node apps/heimdall/scripts/check-ivar-drift.mjs --ivar <binary>`.
- [ ] `release aur` published `ivar` and `ivar-bin`, and
      `yay -S ivar-bin && ivar --version` reports the plain version.

Both take the tag as a `workflow_dispatch` input, so a step that fails after a
release is already out is re-run alone rather than by cutting a new version:

```sh
gh workflow run release-binaries.yml -f tag=vX.Y.Z
gh workflow run release-aur.yml      -f tag=vX.Y.Z
```

Every third-party action in `.github/workflows/` is pinned to a full commit
SHA; `tests/static_checks/workflows.rs` checks it and says how to move a pin.

## Code of Conduct

Participation is governed by the [Code of Conduct](CODE_OF_CONDUCT.md).
