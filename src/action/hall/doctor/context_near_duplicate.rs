impl Inventory<'_> {
    /// `context.near_duplicate`: files one harness loads that almost match.
    fn near_duplicates(&self, providers: &[Provider]) -> Vec<Finding> {
        similarity::near_duplicates(&self.sources, &self.scan.lines, providers)
            .into_iter()
            .filter_map(|group| {
                let ids: Vec<String> = group.ids.iter().map(ToString::to_string).collect();
                let first = ids.first()?.clone();
                Some(
                    Finding::new(
                        "context.near_duplicate",
                        first,
                        format!(
                            "{} sources each share at least {}% of their lines with another of them without being identical, so a rule fixed in one can stay wrong in the others",
                            ids.len(),
                            group.percent
                        ),
                        "Compare them, and where they should agree keep one version and import or link it. Suppress the finding if they differ on purpose.",
                    )
                    .with_command("ivar context inspect --detail")
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Exact,
                        [
                            ("sources", ids.len() as u64),
                            ("shared_percent", group.percent as u64),
                        ],
                        ids,
                    )),
                )
            })
            .collect()
    }
}
