//! Files that more than one scope reaches: one source per scope, one file.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;

use super::{Walker, canon};
use crate::domain::context::{Delivery, Part};

impl Walker {
    /// Point each source at the source of another scope that is the same file.
    ///
    /// A harness loads an instruction file once, so one source counts: the one
    /// loaded at session start when there is one, else the first. A skill gets
    /// a catalog entry in each scope, so each of its sources counts.
    pub(super) fn link_shared(&mut self) {
        let mut files: BTreeMap<Utf8PathBuf, Vec<usize>> = BTreeMap::new();
        for (index, item) in self.scan.items.iter().enumerate() {
            if let Some(path) = &item.path {
                files.entry(canon(path)).or_default().push(index);
            }
        }
        for members in files.into_values().filter(|m| m.len() > 1) {
            self.link(&members, false);
            let instructions: Vec<usize> = members
                .into_iter()
                .filter(|index| !self.is_skill(*index))
                .collect();
            self.link(&instructions, true);
        }
    }

    fn is_skill(&self, index: usize) -> bool {
        self.scan
            .items
            .get(index)
            .is_some_and(|item| item.parts.iter().any(|(part, _)| *part == Part::Catalog))
    }

    fn link(&mut self, members: &[usize], counts_once: bool) {
        let mut sources = members
            .iter()
            .filter_map(|index| self.scan.items.get(*index))
            .map(|item| &item.source);
        let Some(first) = sources
            .clone()
            .find(|source| source.delivery == Delivery::Always)
            .or_else(|| sources.next())
        else {
            return;
        };
        let (id, scope) = (first.id.clone(), first.scope.clone());
        let counted = first.derived_from.clone().unwrap_or_else(|| id.clone());
        for index in members {
            let Some(item) = self.scan.items.get_mut(*index) else {
                continue;
            };
            if item.source.scope == scope {
                continue;
            }
            item.source.same_file_as = Some(id.clone());
            if counts_once {
                item.source.derived_from = Some(counted.clone());
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/context/scan/shared.rs"]
mod tests;
