---
name: ivar-commit
description: Follow these conventions when creating commits.  Each commit should represent one logical unit of work.
---



# Commit Workflow

This is the full process to follow when committing. Do not skip steps.

## Step 1: Check branch

Ensure you're on a feature branch, not main/master.

```bash
git branch --show-current
```

If on `main` or `master`, create a branch first: `git checkout -b <type>/<short-description>`

## Step 2: Run stop-slop

Before touching any commits, invoke the `stop-slop` skill to clean AI-generated slop from the branch. If the stop-slop skill is not available, warn the user and proceed.

## Step 3: Analyze changes

Review all pending changes to understand the full scope of work:

```bash
git diff --stat
git diff
git diff --cached --stat  # if anything is already staged
```

## Step 3: Group into logical units

Examine the changes and identify distinct logical units of work. A logical unit is a cohesive set of changes that belong together — a complete feature, a single bugfix, a refactor, test additions, etc. Even if multiple files are involved, they form one unit if they serve the same purpose.

**Grouping guidelines:**

- A new feature + its tests = **two commits** (feat + test), unless the tests are trivial enough to include with the feature
- A bugfix + the test that verifies it = **one commit** (fix), because the test proves the fix
- Unrelated formatting/style changes found alongside feature work = **separate commit** (style)
- Documentation updates = **separate commit** (docs)
- Dependency changes = **separate commit** (deps)
- If ALL changes are a single logical unit, just make one commit — don't split artificially

Present the proposed grouping to the user before committing. Example:

> I'll split these into 3 commits:
>
> 1. `feat(auth): Add JWT token validation` — src/auth.ts, src/middleware.ts
> 2. `test(auth): Add tests for JWT validation` — tests/auth.test.ts
> 3. `fix(api): Handle expired token gracefully` — src/api/handlers.ts

## Step 5: Commit each group

For each logical unit, in a sensible order (foundations first, dependents after):

1. Stage only the files for that unit: `git add <specific files>`
2. For partial file changes, use `git add -p <file>` to stage only relevant hunks
3. Create the commit with a properly formatted message

## Step 6: Present summary

After all commits are created, show the user the commit log:

```bash
git log --oneline -<N>  # where N = number of commits created
```

## Message Format

```
<type>(<scope>): <subject>

<body>

<footer>
```

The header is required. Scope is optional. All lines must stay under 100 characters.

## Commit Types

| Type       | Purpose                               |
| ---------- | ------------------------------------- |
| `build`    | Build system or CI changes            |
| `chore`    | Routine maintenance tasks             |
| `ci`       | Continuous integration configuration  |
| `deps`     | Dependency updates                    |
| `docs`     | Documentation changes                 |
| `feat`     | New feature                           |
| `fix`      | Bug fix                               |
| `perf`     | Performance improvement               |
| `refactor` | Code refactoring (no behavior change) |
| `revert`   | Revert a previous commit              |
| `style`    | Code style and formatting             |
| `test`     | Tests added, updated or improved      |

## Subject Line Rules

- Use imperative, present tense: "Add feature" not "Added feature"
- Capitalize the first letter
- No period at the end
- Maximum 70 characters

## Body Guidelines

- Explain **what** and **why**, not how
- Use imperative mood and present tense
- Include motivation for the change
- Contrast with previous behavior when relevant

## Examples

### Single logical change

```
fix(api): Handle null response in user endpoint

The user API could return null for deleted accounts, causing a crash
in the dashboard. Add a null check before accessing user properties.
```

### Splitting a feature session into multiple commits

Suppose you worked on user authentication and the diff contains: new auth middleware, new tests, and an unrelated typo fix. This becomes three commits, in order:

```
feat(auth): Add JWT-based authentication middleware

Implement token validation middleware that checks the Authorization header
and attaches decoded user to request context.
```

```
test(auth): Add tests for JWT authentication

Cover valid tokens, expired tokens, malformed tokens, and missing
Authorization header scenarios.
```

```
fix(docs): Fix typo in API readme

Correct "authetication" to "authentication" in the setup section.
```

### Breaking change

```
feat(api)!: Remove deprecated v1 endpoints

Remove all v1 API endpoints that were deprecated in version 23.1.
Clients should migrate to v2 endpoints.

BREAKING CHANGE: v1 endpoints are no longer available
```

## Revert Format

```
revert: feat(api): Add new endpoint

This reverts commit abc123def456.

Reason: Caused a performance regression in production.
```

## Principles

- **Atomic commits** — each commit is one logical unit of work, independently reviewable
- **Clean before committing** — always run deslop (or equivalent AI slop removal) before creating commits
- **Split, don't squash** — prefer multiple focused commits over one big commit. When in doubt, split.
- The repository should be in a working state after each commit
- **NEVER** add `Co-Authored-By` trailers to commits

## References

- [Conventional Commits Specification](https://www.conventionalcommits.org/en/v1.0.0/#specification)
