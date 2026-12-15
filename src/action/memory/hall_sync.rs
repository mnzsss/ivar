//! Starting `ivar hall sync` in a process of its own, for the callers that
//! change hall files without a session whose end would commit them: the end
//! of a discovery session and a shared page written through the MCP server.

use crate::action::read_manifest;
use crate::infra::proc;
use crate::store::layout::Layout;

/// The program that runs `ivar hall sync`: this very binary.
///
/// A test build never names itself: it would run the test harness. It names a
/// program that does not exist, which a test redirects to a fake of its own.
#[cfg(not(test))]
pub(crate) fn ivar_program() -> Option<String> {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.into_os_string().into_string().ok())
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn ivar_program() -> Option<String> {
    Some(TEST_IVAR_PROGRAM.to_owned())
}

/// What a test build runs in place of `ivar`; see [`ivar_program`].
#[cfg(test)]
pub(crate) const TEST_IVAR_PROGRAM: &str = "ivar-under-test";

/// Start `ivar hall sync` for the hall, detached, its output going to the
/// hall's sync log, and do not wait for it.
///
/// Nothing here can fail the caller: a hall that turns `auto_commit` off, a
/// manifest that cannot be read, a binary that cannot be found or spawned all
/// end in silence. The child is a manual sync, which ignores `auto_commit`, so
/// the switch is checked here.
pub(crate) fn sync_hall_detached(layout: &Layout) {
    if !read_manifest(layout).is_ok_and(|manifest| manifest.auto_commit()) {
        return;
    }
    let Some(program) = ivar_program() else {
        return;
    };
    let command = proc::Command::new(program)
        .args(["hall", "sync"])
        .cwd(layout.root());
    let _ = proc::detach_to_log(&command, &layout.hall_sync_log());
}
