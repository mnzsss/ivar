/// A file shared with another scope is in each repo's row, so the rows can add
/// up to more than `totals`.
#[derive(Debug, Clone, Serialize)]
pub struct RepoRow {
    pub repo: String,
    pub sources: usize,
    pub bytes: u64,
    pub tokens: TokenRow,
    pub on_demand: Weight,
    /// Bytes, up front and on demand, of files another scope also lists.
    pub shared_bytes: u64,
}

/// One row per repo, over the sources of `only` when a class is given.
fn repo_rows(entries: &[Entry], only: Option<SourceClass>, sample: &TokenRow) -> Vec<RepoRow> {
    let entries: Vec<Entry> = entries
        .iter()
        .filter(|e| only.is_none_or(|c| c == e.source.class))
        .cloned()
        .collect();
    by_repo(&entries)
        .into_iter()
        .map(|t| RepoRow {
            repo: t.repo,
            sources: t.sources,
            bytes: t.bytes,
            tokens: row_of(t.tokens, sample),
            on_demand: Weight {
                bytes: t.on_demand_bytes,
                tokens: row_of(t.on_demand_tokens, sample),
            },
            shared_bytes: t.shared_bytes,
        })
        .collect()
}

impl InspectReport {
    fn write_repos(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.by_repo.is_empty() {
            return Ok(());
        }
        writeln!(w)?;
        let mut table = crate::infra::table::new(&[
            "REPO",
            "SOURCES",
            "BYTES",
            "TOKENS",
            "ON USE (BYTES)",
            "SHARED (BYTES)",
        ]);
        for row in &self.by_repo {
            table.add_row(vec![
                row.repo.clone(),
                row.sources.to_string(),
                row.bytes.to_string(),
                range(&row.tokens),
                row.on_demand.bytes.to_string(),
                row.shared_bytes.to_string(),
            ]);
        }
        crate::infra::table::write(w, &table)
    }
}
