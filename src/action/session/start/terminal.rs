//! The agent's session in the TUI: its PTY, and the hall's features beside it.
//!
//! The real PTY is `tui::pty::PtsPty` (`portable-pty`), shared with
//! `ivar feature view`.

use crate::domain::feature::Feature;
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::tui;
use crate::tui::driver::{Driver, ShellSpec};
use crate::tui::pty::PtsPty;

/// Run the TUI over the agent's PTY: pump its output, render one frame, and
/// hand control back.
///
/// This slice wires the *structure*: the agent spawns in the view dir, its
/// output flows through the driver's `screen` seam, and the widget renders
/// the hall snapshot. The full interactive loop (raw mode, event reading,
/// pumping, quit cleanup) lives in `tui::master_detail` and is what
/// `ivar feature view` runs; here the TUI renders once and returns, which is
/// what keeps the agent's session scriptable without a live loop.
pub(super) fn run_tui(
    command: crate::infra::proc::Command,
    view_dir: &camino::Utf8Path,
    layout: &Layout,
    width: u16,
    height: u16,
) -> Result<(), Failure> {
    // One shell — the agent — running in the view dir. The driver spawns the
    // initially focused shell eagerly, so the agent starts here.
    let shells = vec![ShellSpec {
        cwd: view_dir.to_path_buf(),
        command,
        unavailable: None,
    }];
    // Sized to the panel, not to the terminal: the agent draws inside the
    // right-hand box, so that is the width its lines have to wrap at.
    let area = ratatui::layout::Rect::new(0, 0, width, height);
    let (panel_width, panel_height) = tui::widget::panel_size(area);
    let mut driver = Driver::new(shells, PtsPty::new, panel_width, panel_height);

    // Drain whatever the agent produced at startup, then render one frame.
    let _ = driver.pump();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
        .map_err(|source| {
            Failure::failed(
                "session.terminal_failed",
                format!("could not open a terminal: {source}"),
            )
            .fix(FixAction::safe(
                "session.retry",
                "Try again in a real terminal.",
            ))
        })?;

    let feature_names = collect_features(layout);
    let rows = feature_rows(layout, &feature_names);
    let prefix = tui::master_detail::Prefix::from_env();
    let snapshot = driver.snapshot(layout.root().as_str(), &rows, prefix.label());
    let _ = terminal.draw(|frame| tui::widget::render(&snapshot, frame.area(), frame.buffer_mut()));

    Ok(())
}

/// The features in the hall, sorted, for the TUI's left list.
fn collect_features(layout: &Layout) -> Vec<FeatureName> {
    let mut names = Vec::new();
    let dir = layout.features_dir();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries {
            if let Some(name) = entry.file_name()
                && let Ok(name) = FeatureName::new(name)
            {
                names.push(name);
            }
        }
    }
    names.sort();
    names
}

/// The ready-made [`tui::widget::Row`]s for the TUI's left list: one per
/// feature, with a one-word status. Reading the hall is the action's job —
/// the TUI must not touch the store (ARCHITECTURE.md's layering table).
fn feature_rows(layout: &Layout, names: &[FeatureName]) -> Vec<tui::widget::Row> {
    names
        .iter()
        .map(|name| {
            let status = Feature::read(layout, name)
                .ok()
                .flatten()
                .map(|feature| {
                    if feature.promotions.is_empty() {
                        "empty".to_owned()
                    } else {
                        format!(
                            "{}/{}",
                            feature.count_worktrees(crate::domain::feature::WorktreeState::Ready),
                            feature.promotions.len()
                        )
                    }
                })
                .unwrap_or_else(|| "unreadable".to_owned());
            tui::widget::Row {
                label: name.to_string(),
                status,
            }
        })
        .collect()
}
