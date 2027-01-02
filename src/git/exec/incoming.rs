//! Read remote changes without writing objects or refs into the hall.

use camino::Utf8Path;

use super::remote::NETWORK_DEADLINE;
use super::{git, refused, run, run_with_deadline_group};
use crate::git::{Error, IncomingFile, IncomingFilter, Upstream};
use crate::infra::{fs, proc};

/// Compare the remote tip with its fork point from HEAD, omitting local work.
/// Download into a separate object cache so the fetch can coexist with hall sync.
pub(crate) fn visit_incoming_files(
    worktree: &Utf8Path,
    upstream: &Upstream,
    objects: &Utf8Path,
    head: &str,
    filter: &IncomingFilter<'_>,
    visit: &mut dyn FnMut(IncomingFile),
) -> Result<(), Error> {
    let command = || git().cwd(worktree).env("GIT_NO_LAZY_FETCH", "1");
    let own = run(&command().args([
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "objects",
    ]))?;
    let listed = run_with_deadline_group(
        &command().args(["ls-remote", "--", &upstream.remote, &upstream.branch_ref]),
        NETWORK_DEADLINE,
    )?;
    // The deadline runner merges stderr into stdout. Only an exact ref line counts.
    let Some(tip) = listed.lines().find_map(|line| {
        let (oid, name) = line.split_once('\t')?;
        (name == upstream.branch_ref
            && matches!(oid.len(), 40 | 64)
            && oid.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(oid)
    }) else {
        return Ok(());
    };
    let known = command().args(["merge-base", "--is-ancestor", tip, head]);
    if proc::capture(&known)?.success() {
        return Ok(());
    }

    let borrowing = || {
        command().env("GIT_OBJECT_DIRECTORY", objects.as_str()).env(
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            own.trim_end_matches('\n'),
        )
    };
    let merge_base = || borrowing().args(["merge-base", head, tip]);
    let base = match run(&merge_base()) {
        Ok(base) => base,
        Err(_) => {
            // Keep one download. If it cannot serve this comparison, replace it.
            fs::remove_path(objects)?;
            fs::ensure_dir(objects)?;
            // An empty refmap and a refspec without a destination leave refs alone.
            // A configured bundle URI can write its own refs independently of that refmap.
            run_with_deadline_group(
                &borrowing()
                    .args([
                        "-c",
                        "fetch.writeCommitGraph=false",
                        "-c",
                        "fetch.bundleURI=",
                    ])
                    .args([
                        "fetch",
                        "--quiet",
                        "--no-tags",
                        "--no-prune",
                        "--no-prune-tags",
                        "--no-write-fetch-head",
                        "--no-auto-maintenance",
                        "--no-recurse-submodules",
                        "--no-update-shallow",
                        "--refmap=",
                        "--",
                    ])
                    .args([&upstream.remote, &upstream.branch_ref]),
                NETWORK_DEADLINE,
            )?;
            run(&merge_base())?
        }
    };
    let raw = stdout(
        &borrowing()
            .args([
                "--literal-pathspecs",
                "diff",
                "--raw",
                "-z",
                "--no-renames",
                "--no-abbrev",
                base.trim(),
                tip,
                "--",
            ])
            .arg(filter.under.as_str()),
    )?;
    for (path, blob) in changed_blobs(&raw).filter(|(path, _)| (filter.accepts)(path)) {
        let content = if let Some(blob) = blob {
            let size_command = borrowing().args(["cat-file", "-s", blob]);
            let size = run(&size_command)?;
            let size = size
                .trim()
                .parse::<u64>()
                .map_err(|_| refused(&size_command, "expected a blob size"))?;
            if size > filter.max_blob_bytes {
                continue;
            }
            Some(stdout(&borrowing().args(["cat-file", "blob", blob]))?)
        } else {
            None
        };
        visit(IncomingFile {
            path: path.into(),
            content,
        });
    }
    Ok(())
}

/// Local object reads keep stderr separate and preserve the exact bytes.
fn stdout(command: &proc::Command) -> Result<Vec<u8>, Error> {
    let output = proc::capture_raw(command)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(refused(command, &String::from_utf8_lossy(&output.stderr)))
    }
}

/// Links and submodules are left out. Paths that cannot be represented as UTF-8
/// cannot name a preference page.
fn changed_blobs(raw: &[u8]) -> impl Iterator<Item = (&str, Option<&str>)> {
    let mut fields = raw.split(|byte| *byte == 0);
    std::iter::from_fn(move || Some((fields.next()?, fields.next()?))).filter_map(|(head, path)| {
        let path = std::str::from_utf8(path).ok()?;
        let mut parts = std::str::from_utf8(head)
            .ok()?
            .strip_prefix(':')?
            .split(' ');
        let (old, mode) = (parts.next()?, parts.next()?);
        let (_, blob) = (parts.next()?, parts.next()?);
        match mode {
            "000000" if matches!(old, "100644" | "100755") => Some((path, None)),
            "100644" | "100755" => Some((path, Some(blob))),
            _ => None,
        }
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/git/incoming.rs"]
mod tests;
