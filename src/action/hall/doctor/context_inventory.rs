struct Inventory<'a> {
    entries: Vec<&'a Entry>,
    sources: Vec<&'a ContextSource>,
    bytes: BTreeMap<String, u64>,
}

impl<'a> Inventory<'a> {
    fn new(scan: &'a DoctorScan) -> Self {
        let mut seen = BTreeSet::new();
        let sources = scan
            .entries
            .iter()
            .map(|e| &e.source)
            .filter(|s| seen.insert(s.id.clone()))
            .collect();
        let mut bytes = BTreeMap::new();
        for entry in &scan.entries {
            *bytes.entry(entry.source.id.to_string()).or_default() += entry.bytes;
        }
        Self {
            entries: counted_entries(&scan.entries),
            sources,
            bytes,
        }
    }

    fn bytes_of(&self, id: &str) -> u64 {
        self.bytes.get(id).copied().unwrap_or_default()
    }

    /// Bytes an instruction file puts in front of the harness, by file.
    fn instruction_files(&self) -> BTreeMap<&str, u64> {
        let mut files = BTreeMap::new();
        for entry in &self.entries {
            let source = &entry.source;
            if matches!(source.class, SourceClass::Instruction | SourceClass::Policy)
                && matches!(source.delivery, Delivery::Always | Delivery::PathScoped)
            {
                *files.entry(source.origin.as_str()).or_default() += entry.bytes;
            }
        }
        files
    }

    /// `context.size`, only against a limit a provider declares.
    fn size(&self, capabilities: &[ContextCapabilities]) -> Vec<Finding> {
        let files = self.instruction_files();
        let mut limits: Vec<(Provider, u64)> = capabilities
            .iter()
            .filter_map(|c| Some((c.provider, c.features.instruction_limit_bytes?)))
            .collect();
        limits.sort_by_key(|(_, limit)| *limit);
        limits.dedup_by_key(|(provider, _)| *provider);
        let mut findings = Vec::new();
        if let Some((provider, limit)) = limits.first().copied() {
            for (origin, bytes) in &files {
                let truncated = bytes.saturating_sub(limit);
                let (severity, message) = if *bytes > limit {
                    (
                        Severity::Error,
                        format!(
                            "{origin} is {bytes} bytes and {provider} loads at most {limit}, so it truncates the last {truncated} bytes"
                        ),
                    )
                } else if bytes * 100 >= limit * NEAR_LIMIT_PERCENT {
                    (
                        Severity::Warning,
                        format!(
                            "{origin} is {bytes} bytes, within {} bytes of the {limit} {provider} loads; growing past it truncates the file",
                            limit - bytes
                        ),
                    )
                } else {
                    continue;
                };
                findings.push(
                    Finding::with_severity(
                        severity,
                        "context.size",
                        *origin,
                        message,
                        "Shorten the file or move detail into skills.",
                    )
                    .with_command("ivar context inspect --detail")
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Exact,
                        [("bytes", *bytes), ("limit_bytes", limit)],
                        [provider.id().to_owned()],
                    )),
                );
            }
        }
        let total: u64 = files.values().sum();
        let mut gaps = BTreeSet::new();
        for c in capabilities {
            if c.features.instruction_limit_bytes.is_none() && gaps.insert(c.provider) {
                findings.push(
                    Finding::new(
                        "context.measurement_gap",
                        format!("provider:{}", c.provider.id()),
                        format!(
                            "{} declares no instruction size limit, so ivar cannot tell whether it truncates the {total} instruction bytes it loads",
                            c.provider
                        ),
                        "Nothing to change; ivar will check size once the provider declares a limit.",
                    )
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Unknown,
                        [("instruction_bytes", total)],
                        [c.provider.id().to_owned()],
                    )),
                );
            }
        }
        findings
    }

    fn duplicates(&self, providers: &[Provider]) -> Vec<Finding> {
        diagnosis::duplicates(&self.sources, providers)
            .into_iter()
            .filter_map(|ids| {
                let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
                let first = ids.first()?.clone();
                let each = self.bytes_of(&first);
                let extra = each * (ids.len() as u64 - 1);
                Some(Finding::new(
                    "context.duplicate",
                    first,
                    format!(
                        "{} sources carry the same {each} bytes, so an edit to one leaves the others stale and a harness that reads both loads it twice",
                        ids.len()
                    ),
                    "Keep one copy and link or remove the others.",
                )
                .with_command("ivar context inspect --detail")
                .with_evidence(Evidence::new(
                    EvidenceMethod::Exact,
                    [("copies", ids.len() as u64), ("duplicated_bytes", extra)],
                    ids,
                )))
            })
            .collect()
    }

    fn overlaps(&self) -> Vec<Finding> {
        let counted: Vec<&ContextSource> = self.entries.iter().map(|e| &e.source).collect();
        diagnosis::scope_overlaps(&counted)
            .into_iter()
            .map(|(scope, class, origins)| {
                Finding::new(
                    "context.scope_overlap",
                    format!("{scope}/{}", class.as_str()),
                    format!(
                        "{} {} files share the {scope} scope and load together, so they can repeat or contradict one another",
                        origins.len(),
                        class.as_str()
                    ),
                    "Merge them if they say the same thing.",
                )
                .with_evidence(Evidence::new(
                    EvidenceMethod::Exact,
                    [("files", origins.len() as u64)],
                    origins,
                ))
            })
            .collect()
    }

    fn references(&self, scan: &DoctorScan) -> Vec<Finding> {
        scan.broken_imports
            .iter()
            .map(|(origin, target)| {
                Finding::new(
                    "context.reference_broken",
                    origin.clone(),
                    format!(
                        "{origin} imports `{target}`, which does not exist, so the harness loads less than the file promises"
                    ),
                    "Create the file or remove the `@` import.",
                )
                .with_command("ivar doctor")
                .with_evidence(Evidence::new(
                    EvidenceMethod::Exact,
                    [("references", 1)],
                    [target.clone()],
                ))
            })
            .collect()
    }

    fn outside(&self, scan: &DoctorScan) -> Vec<Finding> {
        scan.outside_roots
            .iter()
            .map(|path| {
                Finding::new(
                    "context.symlink_outside",
                    path.clone(),
                    format!(
                        "{path} resolves outside the hall, its repos and the home directory (only a user file may link into /nix/store), so ivar did not read it and a harness may load a file ivar cannot account for"
                    ),
                    "Replace the link with a file inside the hall, or remove it.",
                )
                .with_command("ivar context inspect --detail")
                .with_evidence(Evidence::new(
                    EvidenceMethod::Exact,
                    [("links", 1)],
                    [path.clone()],
                ))
            })
            .collect()
    }

    fn data_imperative(&self, scan: &DoctorScan) -> Vec<Finding> {
        self.sources
            .iter()
            .filter(|s| s.trust() == Trust::Data)
            .filter_map(|s| Some((s, *scan.imperative.get(&s.id)?)))
            .map(|(source, lines)| {
                Finding::new(
                    "context.data_imperative",
                    source.id.to_string(),
                    format!(
                        "{} lines of {} are written as commands but the source is data, so an agent may obey text nobody wrote as policy",
                        lines, source.id
                    ),
                    "Rewrite them as statements of fact, or move them to an instruction file.",
                )
                .with_evidence(Evidence::new(
                    EvidenceMethod::Exact,
                    [("lines", lines)],
                    [source.id.to_string()],
                ))
            })
            .collect()
    }

    /// Files outside the hall that a harness may or may not load.
    fn gaps(&self) -> Vec<Finding> {
        self.sources
            .iter()
            .filter(|s| {
                s.origin.starts_with("../")
                    && matches!(s.observability, ObservabilityState::Unknown { .. })
            })
            .map(|source| {
                let bytes = self.bytes_of(source.id.as_str());
                Finding::new(
                    "context.measurement_gap",
                    source.id.to_string(),
                    format!(
                        "{} sits above the hall and ivar cannot tell whether the harness loads its {bytes} bytes",
                        source.origin
                    ),
                    "Check the harness's own context report, or move the file into the hall.",
                )
                .with_command("ivar context inspect --detail")
                .with_evidence(Evidence::new(
                    EvidenceMethod::Unknown,
                    [("bytes", bytes)],
                    [source.id.to_string()],
                ))
            })
            .collect()
    }

    /// Reports inventory sources with no observed use after the session threshold.
    fn unused(
        &self,
        layout: &Layout,
        hall: &HallName,
        servers: &[McpServerDef],
        now_epoch_secs: u64,
    ) -> Vec<Finding> {
        let path = layout.memory_db();
        if !path.exists() {
            return Vec::new();
        }
        let Ok(ReadOnlyOpen::Current(conn)) = open_current_read_only(path.as_std_path()) else {
            return Vec::new();
        };
        let cutoff = cutoff_before(now_epoch_secs, SESSION_RETENTION_DAYS);
        let Ok((sessions, oldest)) = observations::tool_sessions(&conn, &cutoff) else {
            return Vec::new();
        };
        if sessions < UNUSED_MIN_SESSIONS {
            return Vec::new();
        }
        let since = oldest.as_deref().map_or("", |at| at.get(..10).unwrap_or(at));
        // Each candidate has the source ids it covers and the alternative
        // sets of needles that indicate use.
        type Candidate = (Vec<String>, Vec<Vec<String>>);
        let mut candidates: BTreeMap<String, Candidate> = BTreeMap::new();
        // Doctor scans measured files. Build MCP ids from the manifest using
        // the same class and canonical server name as the context catalog.
        for server in servers {
            let id = SourceId::new(SourceClass::ToolSchema, &server.name).to_string();
            let claude = format!("mcp__{}__", claude_name(&server.materialised_name(hall)));
            let codex = claude.replace('-', "_");
            candidates.insert(id.clone(), (vec![id], vec![vec![claude], vec![codex]]));
        }
        for source in self
            .sources
            .iter()
            .filter(|s| matches!(s.class, SourceClass::Skill | SourceClass::External))
        {
            let Some(name) = source
                .origin
                .strip_suffix("/SKILL.md")
                .and_then(|dir| dir.rsplit('/').next())
            else {
                continue;
            };
            candidates
                .entry(format!("skill name {name}"))
                .or_insert_with(|| {
                    (
                        Vec::new(),
                        vec![
                            vec![format!(r#""skill":"{name}""#)],
                            vec![r#""skill":""#.to_owned(), format!(r#":{name}""#)],
                            vec![format!("/{name}/SKILL.md")],
                        ],
                    )
                })
                .0
                .push(source.id.to_string());
        }
        let used = |needles: &[Vec<String>]| {
            needles.iter().any(|all_of| {
                let all_of: Vec<&str> = all_of.iter().map(String::as_str).collect();
                // Treat a failed read as evidence of use to avoid a false finding.
                observations::any_tool_body_contains(&conn, &all_of, &cutoff).unwrap_or(true)
            })
        };
        candidates
            .into_values()
            .filter(|(_, needles)| !used(needles))
            .filter_map(|(mut ids, _)| {
                ids.sort();
                ids.dedup();
                let subject = ids.first()?.clone();
                Some(
                    Finding::new(
                        "context.unused",
                        subject.clone(),
                        format!(
                            "{subject} is loaded, but none of the {sessions} sessions observed since {since} used it, so it costs context for nothing"
                        ),
                        "Remove it or keep it out of this hall's sessions. Suppress the finding if you keep it on purpose.",
                    )
                    .with_command("ivar context optimize")
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Estimate,
                        [("sessions", sessions), ("calls", 0)],
                        ids,
                    )),
                )
            })
            .collect()
    }

    /// `context.budget`, advisory. The initial context is what loads before
    /// the first prompt; a skill's body loads only on use.
    fn budget(&self, budget: &Budget, reported_window: Option<u64>) -> Vec<Finding> {
        let up_front = |class: Option<SourceClass>| {
            self.entries
                .iter()
                .filter(|e| e.part != Part::Body && class.is_none_or(|c| e.source.class == c))
                .map(|e| e.tokens.max)
                .sum::<u64>()
        };
        let mut findings = Vec::new();
        if let Some(window) = budget.window_tokens.or(reported_window) {
            let tokens = up_front(None);
            let limit = budget.initial_limit(window);
            if tokens > limit {
                findings.push(
                    Finding::new(
                        "context.budget",
                        "initial context",
                        format!(
                            "the initial context is up to {tokens} tokens, above {}% of the {window}-token window, so less room is left for the work",
                            budget.initial_percent
                        ),
                        "Trim the largest classes; this budget is advisory and cuts nothing.",
                    )
                    .with_command("ivar context inspect")
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Estimate,
                        [
                            ("tokens_max", tokens),
                            ("window_tokens", window),
                            ("limit_tokens", limit),
                        ],
                        [],
                    )),
                );
            }
        }
        for (class, max) in &budget.classes {
            let tokens = up_front(Some(*class));
            if tokens > *max {
                findings.push(
                    Finding::new(
                        "context.budget",
                        format!("class:{}", class.as_str()),
                        format!(
                            "{} sources are up to {tokens} tokens up front, above the {max} the hall budgets, so they crowd out the work",
                            class.as_str()
                        ),
                        "Trim the class; this budget is advisory and cuts nothing.",
                    )
                    .with_command(format!("ivar context inspect --class {}", class.as_str()))
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Estimate,
                        [("tokens_max", tokens), ("limit_tokens", *max)],
                        [],
                    )),
                );
            }
        }
        findings
    }
}
