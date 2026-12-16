//! Agent definitions under `<hall>/agents/` and their run receipts.

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::agent::current::CurrentRun;
use crate::domain::agent::receipt::{AgentRunReceipt, RECEIPT_VERSION};
use crate::domain::agent::spec::{AgentFrontmatter, AgentSpec};
use crate::error::Failure;
use crate::infra::{frontmatter, fs};
use crate::store::layout::Layout;
use crate::store::versioned::{Policy, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentFile {
    pub name: String,
    pub path: Utf8PathBuf,
    pub source: String,
}

fn entries(dir: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Failure> {
    if !fs::is_dir(dir)? {
        return Ok(Vec::new());
    }
    let mut paths = fs::read_dir(dir)?;
    paths.sort();
    Ok(paths)
}

fn stems_with(dir: &Utf8Path, extension: &str) -> Result<Vec<(String, Utf8PathBuf)>, Failure> {
    Ok(entries(dir)?
        .into_iter()
        .filter(|path| path.extension() == Some(extension))
        .filter_map(|path| Some((path.file_stem()?.to_owned(), path)))
        .collect())
}

/// Every `<hall>/agents/*.md`, sorted by name; empty when the directory is missing.
///
/// # Errors
///
/// Returns a [`Failure`] when the directory or a file cannot be read.
pub fn list_files(layout: &Layout) -> Result<Vec<AgentFile>, Failure> {
    stems_with(&layout.agents_dir(), "md")?
        .into_iter()
        .filter_map(|(name, path)| match fs::read_text(&path) {
            Ok(Some(source)) => Some(Ok(AgentFile { name, path, source })),
            Ok(None) => None,
            Err(e) => Some(Err(e.into())),
        })
        .collect()
}

/// # Errors
///
/// Returns `agent.invalid` naming the file and the failing field. A script
/// listed in `scripts` that is not a file under the hall (the directory above
/// `agents/`) fails `scripts`.
pub fn parse(file: &AgentFile) -> Result<AgentSpec, Failure> {
    let invalid = |field: &str, reason: &str| {
        Failure::failed(
            "agent.invalid",
            format!("{}: `{field}`: {reason}", file.path),
        )
    };
    let fm: AgentFrontmatter = frontmatter::parse_at(&file.path, &file.source).map_err(|f| {
        // serde_saphyr reports deny_unknown_fields as "unknown field `x`, expected one of …".
        let field = f.what.split('`').nth(1).unwrap_or("frontmatter");
        invalid(field, &f.what)
    })?;
    let body = frontmatter::split(&file.source)?.body;
    let spec = AgentSpec::from_parts(&file.name, fm, body).map_err(|e| {
        invalid(e.field, &e.reason)
            .expected(format!("a valid `{}`", e.field))
            .actual(e.reason)
    })?;
    if let Some(root) = file.path.parent().and_then(Utf8Path::parent) {
        for script in &spec.scripts {
            if !fs::is_file(&root.join(script))? {
                let reason = format!("`{script}` is not a file in the hall");
                return Err(invalid("scripts", &reason)
                    .expected("a script that exists")
                    .actual(reason));
            }
        }
    }
    Ok(spec)
}

/// # Errors
///
/// Returns `agent.not_found` when `<hall>/agents/<name>.md` is absent, or
/// `agent.invalid` when it does not validate.
pub fn load(layout: &Layout, name: &str) -> Result<AgentSpec, Failure> {
    let path = layout.agent_file(name);
    let Some(source) = fs::read_text(&path)? else {
        let hint = latest_done_file(layout, name)?
            .map(|done| {
                format!(
                    "; a concluded copy exists at {done}. To run it again: `mv {done} {path}` and set a new `at`"
                )
            })
            .unwrap_or_default();
        let what = format!("no agent `{name}` at {path}{hint}");
        return Err(Failure::failed("agent.not_found", what));
    };
    parse(&AgentFile {
        name: name.to_owned(),
        path,
        source,
    })
}

/// The most recent concluded file of `name` in `agents/done/`.
fn latest_done_file(layout: &Layout, name: &str) -> Result<Option<Utf8PathBuf>, Failure> {
    Ok(entries(&layout.agents_done_dir())?
        .into_iter()
        .filter(|path| path.file_name().is_some_and(|f| is_done_file_of(f, name)))
        .max())
}

/// True when `file` is `<name>.<YYYY-MM-DDTHHMM>.md` or `<name>.<stamp>.<run id>.md`,
/// the names `move_to_done` gives a concluded task. Another task's name that
/// merely starts with `<name>.` does not match.
fn is_done_file_of(file: &str, name: &str) -> bool {
    let Some(rest) = file
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.strip_suffix(".md"))
    else {
        return false;
    };
    let Some((stamp, tail)) = rest.split_at_checked(15) else {
        return false;
    };
    let digits = |range: std::ops::Range<usize>| {
        stamp
            .get(range)
            .is_some_and(|part| part.bytes().all(|b| b.is_ascii_digit()))
    };
    let shaped = digits(0..4)
        && stamp.get(4..5) == Some("-")
        && digits(5..7)
        && stamp.get(7..8) == Some("-")
        && digits(8..10)
        && stamp.get(10..11) == Some("T")
        && digits(11..15);
    shaped && (tail.is_empty() || tail.strip_prefix('.').is_some_and(|id| !id.is_empty()))
}

/// Whether `name` belongs to an agent that exists or once existed: a live
/// `agents/<name>.md`, a concluded `agents/done/<name>.<stamp>[.<run id>].md`,
/// or a runs directory. `name` must already be a valid agent name.
///
/// # Errors
///
/// Returns a [`Failure`] when a directory cannot be read.
pub fn name_exists(layout: &Layout, name: &str) -> Result<bool, Failure> {
    if fs::is_file(&layout.agent_file(name))? || fs::is_dir(&layout.agent_runs_dir(name))? {
        return Ok(true);
    }
    Ok(entries(&layout.agents_done_dir())?
        .iter()
        .filter_map(|path| path.file_name())
        .any(|file| is_done_file_of(file, name)))
}

fn with_notify(source: &str, value: &str) -> Result<String, Failure> {
    let split = frontmatter::split(source)?;
    let Some(block) = split.frontmatter else {
        return Err(Failure::failed(
            "agent.no_frontmatter",
            "the agent file has no frontmatter to hold `notify`",
        ));
    };
    let newline = if source.starts_with("---\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let line = format!("notify: {value}");
    let mut lines: Vec<&str> = block.lines().collect();
    match lines.iter_mut().find(|l| l.starts_with("notify:")) {
        Some(existing) => *existing = &line,
        None => lines.push(&line),
    }
    let block = lines.join(newline);
    Ok(format!(
        "---{newline}{block}{newline}---{newline}{}",
        split.body
    ))
}

/// Set `notify: <value>` in the agent's frontmatter, leaving the rest of the file as it was.
///
/// # Errors
///
/// `agent.invalid` when the edited file would not validate (nothing is written),
/// `agent.no_frontmatter`, or a write failure.
pub fn set_notify(file: &AgentFile, value: &str) -> Result<(), Failure> {
    let source = with_notify(&file.source, value)?;
    parse(&AgentFile {
        source: source.clone(),
        ..file.clone()
    })?;
    #[cfg(unix)]
    let mode = fs::unix_mode(&file.path)?;
    fs::write_atomic(&file.path, source.as_bytes())?;
    #[cfg(unix)]
    if let Some(mode) = mode {
        fs::chmod(&file.path, mode & 0o7777)?;
    }
    Ok(())
}

fn receipt_store(path: Utf8PathBuf) -> Store<AgentRunReceipt> {
    Store::new(path, Vec::new(), RECEIPT_VERSION, Policy::Local)
}

/// # Errors
///
/// Returns a [`Failure`] when the receipt cannot be written.
pub fn write_receipt(layout: &Layout, receipt: &AgentRunReceipt) -> Result<(), Failure> {
    fs::ensure_dir(&layout.agent_runs_dir(&receipt.agent))?;
    receipt_store(layout.agent_run_receipt(&receipt.agent, &receipt.run_id)).write(receipt)?;
    Ok(())
}

/// # Errors
///
/// Returns a [`Failure`] when the receipt exists but cannot be read.
pub fn read_receipt(
    layout: &Layout,
    agent: &str,
    run_id: &str,
) -> Result<Option<AgentRunReceipt>, Failure> {
    Ok(receipt_store(layout.agent_run_receipt(agent, run_id)).read()?)
}

/// The receipt with the greatest run id: run ids start with a UTC timestamp.
///
/// # Errors
///
/// Returns a [`Failure`] when the runs directory or the receipt cannot be read.
pub fn latest_receipt(layout: &Layout, agent: &str) -> Result<Option<AgentRunReceipt>, Failure> {
    match stems_with(&layout.agent_runs_dir(agent), "json")?.pop() {
        Some((run_id, _)) => read_receipt(layout, agent, &run_id),
        None => Ok(None),
    }
}

/// Every readable receipt of `agent`, oldest first. A receipt that cannot be
/// read or parsed is left out.
///
/// # Errors
///
/// Returns a [`Failure`] when the runs directory cannot be read.
pub fn receipts(layout: &Layout, agent: &str) -> Result<Vec<AgentRunReceipt>, Failure> {
    Ok(stems_with(&layout.agent_runs_dir(agent), "json")?
        .into_iter()
        .filter_map(|(run_id, _)| read_receipt(layout, agent, &run_id).ok().flatten())
        .collect())
}

/// # Errors
///
/// Returns a [`Failure`] when a runs directory or the receipt cannot be read.
pub fn find_receipt(layout: &Layout, run_id: &str) -> Result<Option<AgentRunReceipt>, Failure> {
    for agent_dir in entries(&layout.agent_state_dir().join("runs"))? {
        let Some(agent) = agent_dir.file_name() else {
            continue;
        };
        if let Some(receipt) = read_receipt(layout, agent, run_id)? {
            return Ok(Some(receipt));
        }
    }
    Ok(None)
}

/// Record `run` as the one going on for `agent`, replacing whatever a run that
/// died left behind. Written whole, so a reader never sees half of it.
///
/// # Errors
///
/// Returns a [`Failure`] when the record cannot be written.
pub fn write_current_run(layout: &Layout, agent: &str, run: &CurrentRun) -> Result<(), Failure> {
    let path = layout.agent_current_run(agent);
    if let Some(dir) = path.parent() {
        fs::ensure_dir(dir)?;
    }
    let json = serde_json::to_vec_pretty(run).map_err(|e| {
        Failure::failed(
            "agent.current_run_unwritable",
            format!("cannot encode the current run of `{agent}`: {e}"),
        )
    })?;
    fs::write_atomic(&path, &json)?;
    Ok(())
}

/// The record of the run in progress, as written; whether that run is alive is
/// for the caller to check. An unreadable or malformed record is `None`: the
/// record is a hint, never something a run or a status can fail on.
#[must_use]
pub fn read_current_run(layout: &Layout, agent: &str) -> Option<CurrentRun> {
    let text = fs::read_text(&layout.agent_current_run(agent)).ok()??;
    serde_json::from_str(&text).ok()
}

/// Remove the record, but only the one `run_id` wrote.
///
/// # Errors
///
/// Returns a [`Failure`] when the record exists and cannot be removed.
pub fn remove_current_run(layout: &Layout, agent: &str, run_id: &str) -> Result<(), Failure> {
    if read_current_run(layout, agent).is_some_and(|current| current.run_id == run_id) {
        fs::remove_path(&layout.agent_current_run(agent))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/store/agent.rs"]
mod tests;
