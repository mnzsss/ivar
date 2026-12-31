//! Local-only diagnosis of clone stores absent from the manifest.

use crate::action::sync::undeclared::{assess_local, candidates};
use crate::domain::finding::Finding;
use crate::git::Git;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

pub(super) fn diagnose(git: &impl Git, layout: &Layout, manifest: &Manifest) -> Vec<Finding> {
    let paths = match candidates(layout, manifest) {
        Ok(paths) => paths,
        Err(error) => {
            return vec![Finding::new(
                "repo.undeclared_clone",
                layout.repos_dir().to_string(),
                format!("Cannot inspect the repo store: {}", error.what),
                "Inspect the repo store, then run `ivar cleanup`.",
            )];
        }
    };
    paths
        .iter()
        .filter_map(|path| {
            let name = path.file_name()?;
            let assessment = assess_local(git, layout, name);
            let mut detail = format!("Clone `{path}` is absent from ivar.json");
            if !assessment.blockers.is_empty() {
                detail.push_str("; ");
                detail.push_str(&assessment.facts());
            }
            Some(Finding::new(
                "repo.undeclared_clone",
                format!("repo {name}"),
                detail,
                "Run `ivar sync` to remove it, or `ivar cleanup`.",
            ))
        })
        .collect()
}
