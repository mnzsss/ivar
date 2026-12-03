//! Unit tests for `crate::infra::proc::streaming`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::error::{Failure, Status};

/// This is the operation. A test that only reads lines after the child has
/// exited would pass against [`capture`] too and prove nothing about
/// [`stream`] existing at all.
#[test]
fn stream_yields_a_line_while_the_child_is_still_running() {
    let mut child_stream = stream(
        &Command::new("sh")
            .arg("-c")
            .arg("echo first; sleep 0.3; echo second"),
    )
    .unwrap();

    let first = child_stream.read_line().unwrap();
    assert_eq!(first.as_deref(), Some("first"));

    // Read while the `sleep 0.3` is still running, not after the process
    // already exited — `try_wait` returning `Ok(None)` is "still alive".
    assert!(
        matches!(child_stream.child.try_wait(), Ok(None)),
        "the child had already exited by the time the first line was read"
    );

    let second = child_stream.read_line().unwrap();
    assert_eq!(second.as_deref(), Some("second"));

    assert_eq!(child_stream.read_line().unwrap(), None);
    assert_eq!(child_stream.wait().unwrap(), Some(0));
}

#[test]
fn stream_reads_multiple_lines_in_order_and_then_ends() {
    let mut child_stream =
        stream(&Command::new("sh").arg("-c").arg("printf 'a\\nb\\nc\\n'")).unwrap();

    assert_eq!(child_stream.read_line().unwrap().as_deref(), Some("a"));
    assert_eq!(child_stream.read_line().unwrap().as_deref(), Some("b"));
    assert_eq!(child_stream.read_line().unwrap().as_deref(), Some("c"));
    assert_eq!(child_stream.read_line().unwrap(), None);
    assert_eq!(child_stream.wait().unwrap(), Some(0));
}

/// A child that writes more to stderr than the pipe buffer holds, before it
/// closes stdout, must not deadlock the reader.
///
/// The shape that hangs: `read_line` blocks waiting for stdout, the child
/// blocks writing a full stderr pipe, and `wait` — the only thing that drains
/// stderr — is never reached because the caller is still reading. A provider
/// logging steadily to stderr during a long session is exactly this, and the
/// symptom is a session command hanging with no output, indistinguishable from
/// a slow provider.
///
/// Run on a worker with a timeout rather than inline: a deadlocked assertion
/// would hang the whole test binary instead of failing it.
#[test]
fn stream_does_not_deadlock_when_the_child_floods_stderr() {
    // 256 KiB, four times the usual 64 KiB pipe buffer, all written before
    // the single stdout line the reader is waiting for.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut child_stream = stream(
            &Command::new("sh")
                .arg("-c")
                .arg("yes stderr-noise | head -c 262144 >&2; echo done"),
        )
        .unwrap();
        let line = child_stream.read_line().unwrap();
        let end = child_stream.read_line().unwrap();
        let code = child_stream.wait().unwrap();
        let _ = tx.send((line, end, code, child_stream.stderr().len()));
    });

    let Ok((line, end, code, stderr_len)) = rx.recv_timeout(std::time::Duration::from_secs(10))
    else {
        panic!(
            "stream deadlocked: the child filled its stderr pipe before closing \
             stdout, so read_line waited for a line the child was blocked from \
             writing. stderr must be drained while stdout is being read."
        );
    };

    assert_eq!(line.as_deref(), Some("done"));
    assert_eq!(end, None);
    assert_eq!(code, Some(0));
    // Trimmed by `decode`, so assert the bulk arrived rather than an exact size.
    assert!(
        stderr_len > 260_000,
        "stderr was truncated: got {stderr_len} bytes of the 262144 written"
    );
}

#[test]
fn stream_wait_returns_the_exit_code_like_inherit() {
    let mut child_stream = stream(&Command::new("sh").arg("-c").arg("exit 7")).unwrap();

    while child_stream.read_line().unwrap().is_some() {}

    assert_eq!(child_stream.wait().unwrap(), Some(7));
}

#[test]
fn stream_captures_stderr_for_explaining_a_failure() {
    let mut child_stream = stream(
        &Command::new("sh")
            .arg("-c")
            .arg("printf trouble >&2; exit 1"),
    )
    .unwrap();

    while child_stream.read_line().unwrap().is_some() {}
    assert_eq!(child_stream.wait().unwrap(), Some(1));

    assert_eq!(child_stream.stderr(), "trouble");
}

/// Mirrors `an_empty_env_value_is_set_rather_than_unset`'s sibling
/// concern for `capture`: a process nobody can see must never block
/// waiting on a prompt. Still the default — only a caller that supplied text
/// with `Command::stdin` gets a pipe.
#[test]
fn stream_stdin_is_null_so_a_read_does_not_block() {
    let mut child_stream =
        stream(&Command::new("sh").arg("-c").arg("read -r line; echo done")).unwrap();

    assert_eq!(child_stream.read_line().unwrap().as_deref(), Some("done"));
    assert_eq!(child_stream.wait().unwrap(), Some(0));
}

#[test]
fn supplied_stdin_reaches_the_child_verbatim() {
    let mut child_stream = stream(&Command::new("cat").stdin("hello ivar")).unwrap();

    assert_eq!(
        child_stream.read_line().unwrap().as_deref(),
        Some("hello ivar")
    );
    assert_eq!(child_stream.read_line().unwrap(), None);
    assert_eq!(child_stream.wait().unwrap(), Some(0));
}

/// The reason the prompt travels this way at all: text that argv would mangle
/// or mistake for a flag arrives byte for byte, newlines and quotes included.
#[test]
fn supplied_stdin_carries_newlines_quotes_and_leading_dashes_untouched() {
    let mut child_stream =
        stream(&Command::new("cat").stdin("--not-a-flag\nwith \"quotes\" and  spaces\n")).unwrap();

    assert_eq!(
        child_stream.read_line().unwrap().as_deref(),
        Some("--not-a-flag")
    );
    assert_eq!(
        child_stream.read_line().unwrap().as_deref(),
        Some("with \"quotes\" and  spaces")
    );
    assert_eq!(child_stream.read_line().unwrap(), None);
    assert_eq!(child_stream.wait().unwrap(), Some(0));
}

/// The child must see EOF, not a pipe held open: `cat` only exits once its
/// input ends, and `wc -c` only answers once it has counted everything.
#[test]
fn supplied_stdin_is_closed_so_the_child_sees_eof() {
    let big = "x".repeat(512 * 1024);
    let mut child_stream = stream(&Command::new("wc").arg("-c").stdin(big)).unwrap();

    let counted: usize = child_stream
        .read_line()
        .unwrap()
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    assert_eq!(counted, 512 * 1024);
    assert_eq!(child_stream.wait().unwrap(), Some(0));
}

/// A child that exits without reading breaks the writer's pipe. That is the
/// child's own exit code to explain, so the write is dropped rather than
/// reported as a second, competing failure.
#[test]
fn a_child_that_never_reads_its_stdin_is_not_a_write_failure() {
    let mut child_stream = stream(
        &Command::new("sh")
            .arg("-c")
            .arg("echo ignored; exit 3")
            .stdin("x".repeat(512 * 1024)),
    )
    .unwrap();

    assert_eq!(
        child_stream.read_line().unwrap().as_deref(),
        Some("ignored")
    );
    assert_eq!(child_stream.wait().unwrap(), Some(3));
}

#[test]
fn stream_reports_a_spawn_error_like_capture_and_inherit() {
    let error =
        stream(&Command::new("ivar-no-such-program-exists-anywhere")).expect_err("no binary");

    assert!(matches!(error, Error::Spawn { .. }));

    let failure: Failure = error.into();
    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "proc.spawn_failed");
}
