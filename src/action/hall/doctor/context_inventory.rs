struct Inventory<'a> {
    scan: &'a DoctorScan,
    /// What totals add up: a shared file once.
    entries: Vec<&'a Entry>,
    /// What each scope loads: a shared file once per scope.
    scoped: Vec<&'a Entry>,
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
            scan,
            entries: counted_entries(&scan.entries),
            scoped: scoped_entries(&scan.entries),
            sources,
            bytes,
        }
    }

    fn bytes_of(&self, id: &str) -> u64 {
        self.bytes.get(id).copied().unwrap_or_default()
    }

    /// Bytes an instruction file puts in front of the harness, by file.
    fn instruction_files<'e>(entries: &[&'e Entry]) -> BTreeMap<&'e str, u64> {
        let mut files = BTreeMap::new();
        for entry in entries {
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
        let files = Self::instruction_files(&self.scoped);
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
        let total: u64 = Self::instruction_files(&self.entries).values().sum();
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
        let scoped: Vec<&ContextSource> = self.scoped.iter().map(|e| &e.source).collect();
        diagnosis::scope_overlaps(&scoped)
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
        let usage = UsageIndex::new(self.scan, &self.sources, hall, servers);
        let mut sessions = BTreeSet::new();
        let mut oldest = String::new();
        let mut used = BTreeSet::new();
        if observations::visit_retained_tools(&conn, &cutoff, None, |session, at, _, body| {
            if !sessions.contains(session) {
                sessions.insert(session.to_owned());
            }
            if oldest.is_empty() || at < oldest.as_str() {
                at.clone_into(&mut oldest);
            }
            used.extend(usage.attribute(body).ids);
        })
        .is_err()
        {
            return Vec::new();
        }
        let sessions = sessions.len() as u64;
        if sessions < UNUSED_MIN_SESSIONS {
            return Vec::new();
        }
        let since = oldest.get(..10).unwrap_or(&oldest);
        usage.candidates
            .into_iter()
            .filter(|(id, _)| !used.contains(id))
            .filter_map(|(_, mut ids)| {
                ids.sort();
                ids.dedup();
                let subject = ids.first()?.clone();
                Some(
                    Finding::new(
                        "context.unused",
                        subject.clone(),
                        format!(
                            "no session of the {sessions} observed since {since} used {subject}: none called it through `Skill`, read its `SKILL.md` or used a tool it declares"
                        ),
                        "Check that no hook or other tool uses it before you remove it or keep it out of this hall's sessions. Suppress the finding if you keep it on purpose.",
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

    /// Deterministic checks over parsed skill metadata and inventoried paths.
    fn skills(&self, providers: &[Provider]) -> Vec<Finding> {
        let mut findings = Vec::new();
        let mut catalog_chars = 0_u64;
        for (id, location) in &self.scan.skill_locations {
            let directory = location.path.parent().and_then(Utf8Path::file_name).unwrap_or_default();
            let Some(name) = location.name.as_deref() else {
                findings.push(Finding::new("context.skill_format", id.to_string(), "skill metadata has no declared name", "Add a valid kebab-case name to the SKILL.md front matter.")
                    .with_evidence(Evidence::new(EvidenceMethod::Exact, [("missing_name", 1)], [id.to_string()])));
                continue;
            };
            if location.description.as_deref().is_none_or(str::is_empty) {
                findings.push(Finding::new("context.skill_format", id.to_string(), "skill metadata has no description", "Add a concise description that says when to use the skill and when to skip it.")
                    .with_evidence(Evidence::new(EvidenceMethod::Exact, [("missing_description", 1)], [id.to_string()])));
            }
            if location.path.as_str().contains(".agents/skills/") {
                catalog_chars = catalog_chars.saturating_add(
                    name.chars().count() as u64 + location.path.as_str().chars().count() as u64,
                );
            }
            let valid = !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !name.starts_with('-') && !name.ends_with('-') && !name.contains("--");
            if !valid {
                findings.push(Finding::new("context.skill_format", id.to_string(), format!("declared skill name `{name}` is not a kebab-case id of at most 64 characters"), "Use a lowercase kebab-case name of at most 64 characters.")
                    .with_evidence(Evidence::new(EvidenceMethod::Exact, [("name_characters", name.chars().count() as u64)], [id.to_string()])));
            }
            if directory != name {
                findings.push(Finding::new("context.skill_directory", id.to_string(), format!("declared name `{name}` differs from directory `{directory}`"), "Align the skill directory and declared name after reviewing references.")
                    .with_evidence(Evidence::new(EvidenceMethod::Exact, [("name_characters", name.chars().count() as u64), ("directory_characters", directory.chars().count() as u64)], [id.to_string()])));
            }
        }
        for provider in providers {
            let mut names: BTreeMap<&str, Vec<String>> = BTreeMap::new();
            for (id, location) in &self.scan.skill_locations {
                let Some(name) = location.name.as_deref() else { continue };
                let path = location.path.as_str();
                let hall_managed = path.contains(".ivar/skills/") || path.contains(".ivar/skills-local/");
                let visible = match provider {
                    Provider::Codex => hall_managed || path.contains(".agents/skills/"),
                    Provider::ClaudeCode => hall_managed || path.contains(".claude/skills/"),
                    Provider::Omp => hall_managed || path.contains(".omp/skills/"),
                    Provider::OpenCode => hall_managed || path.contains(".opencode/skills/"),
                    Provider::T3 => hall_managed || path.contains(".agents/skills/") || path.contains(".claude/skills/"),
                };
                if visible { names.entry(name).or_default().push(id.to_string()); }
            }
            for (name, mut ids) in names.into_iter().filter(|(_, ids)| ids.len() > 1) {
                ids.sort();
                findings.push(Finding::new("context.skill_collision", format!("{}:{name}", provider.id()), format!("{} inventoried skills with the same name may collide for {provider}; actual co-visibility depends on the active harness", ids.len()), "Review the provider-visible skills and give each distinct workflow a distinct name.")
                    .with_evidence(Evidence::new(EvidenceMethod::Estimate, [("skills", ids.len() as u64)], ids)));
            }
        }
        if providers.contains(&Provider::Codex) && catalog_chars > 8_000 {
            findings.push(Finding::new("context.skill_budget", "Codex skill catalog", format!("the estimated name and location catalog is {catalog_chars} characters, above the documented 8,000-character fallback; this signals possible omission only"), "Reduce catalog size or check the active Codex version, configuration, and effective ordering.")
                .with_evidence(Evidence::new(EvidenceMethod::Estimate, [("catalog_characters", catalog_chars), ("fallback_limit_characters", 8_000)], self.scan.skill_locations.keys().map(ToString::to_string))));
        }
        findings
    }
}
