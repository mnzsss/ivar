pub(crate) fn scan_for_doctor(
    ctx: &Ctx,
    layout: &Layout,
    home: Option<Utf8PathBuf>,
) -> Result<DoctorScan, Failure> {
    // The caller resolved the home already: `None` means no home, not `HOME`.
    let input = InspectInput {
        hall_only: home.is_none(),
        home,
        ..InspectInput::default()
    };
    let gathered = gather(ctx, layout, &input, DEFAULT_MODEL)?;
    let home = home_of(&input);
    let shown = |path: &str| {
        let path = Utf8Path::new(path);
        if let Ok(rest) = path.strip_prefix(layout.root()) {
            rest.to_string()
        } else if let Some(rest) = home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
            format!("~/{rest}")
        } else {
            path.to_string()
        }
    };
    let lines = gathered
        .scan
        .items
        .iter()
        .map(|item| {
            let text: Vec<&str> = item.parts.iter().map(|(_, text)| text.as_str()).collect();
            (item.source.id.clone(), lines_of(&text.join("\n")))
        })
        .collect();
    let mut imperative = std::collections::BTreeMap::new();
    for item in &gathered.scan.items {
        let lines: u64 = item
            .parts
            .iter()
            .filter(|(part, _)| *part != crate::domain::context::Part::Catalog)
            .map(|(_, text)| crate::domain::context::diagnosis::imperative_lines(text))
            .sum();
        if lines > 0 {
            imperative.insert(item.source.id.clone(), lines);
        }
    }
    let why = |w: scan::Why| {
        gathered
            .scan
            .exclusions
            .iter()
            .filter(move |e| e.why == w)
            .map(|e| shown(&e.path))
            .collect::<Vec<_>>()
    };
    Ok(DoctorScan {
        entries: gathered.measured.iter().map(|(e, _)| e.clone()).collect(),
        skill_locations: gathered
            .scan
            .items
            .iter()
            .filter(|item| {
                item.parts
                    .iter()
                    .any(|(part, _)| *part == crate::domain::context::Part::Catalog)
            })
            .filter_map(|item| {
                let path = item
                    .path
                    .as_ref()
                    .filter(|path| path.file_name() == Some("SKILL.md"))?;
                let id = &item.source.id;
                let catalog = item
                    .parts
                    .iter()
                    .find(|(part, _)| *part == crate::domain::context::Part::Catalog)
                    .map_or("", |(_, text)| text.as_str());
                Some((
                    id.clone(),
                    SkillLocation {
                        path: path.clone(),
                        name: crate::infra::frontmatter::parse::<super::selection::Metadata>(catalog).ok().and_then(|m| m.name),
                        description: crate::infra::frontmatter::parse::<super::selection::Metadata>(catalog).ok().and_then(|m| m.description),
                        qualified_name: gathered.scan.plugin_skills.get(id).cloned(),
                        uses: super::tool_usage::declared_tools(catalog),
                    },
                ))
            })
            .collect(),
        hook_injected: gathered.scan.hook_injected.clone(),
        imperative,
        lines,
        outside_roots: why(scan::Why::OutsideRoots),
        broken_imports: gathered
            .scan
            .broken_imports
            .iter()
            .map(|b| (b.origin.clone(), b.target.clone()))
            .collect(),
    })
}

/// Keep an export free of absolute paths and full hashes, or add them all.
fn export(
    target: &mut Target,
    sources: &mut [SourceRow],
    exclusions: &mut [ExclusionRow],
    scan: &Scan,
    home: Option<&Utf8Path>,
    full: bool,
) {
    if full {
        target.path = Some(target.root.clone());
        let paths: HashMap<String, &Utf8PathBuf> = scan
            .items
            .iter()
            .filter_map(|i| Some((i.source.id.to_string(), i.path.as_ref()?)))
            .collect();
        for row in sources {
            row.path = paths.get(&row.id).map(|p| (*p).clone());
        }
        return;
    }
    for row in sources {
        row.version = short(&row.version);
    }
    for row in exclusions {
        let path = Utf8Path::new(&row.path);
        if let Ok(rest) = path.strip_prefix(&target.root) {
            row.path = rest.to_string();
        } else if let Some(rest) = home.and_then(|h| path.strip_prefix(h).ok()) {
            row.path = format!("~/{rest}");
        }
    }
}

/// The 12 characters of a hash an export shows.
pub(super) fn short(hash: &str) -> String {
    hash.chars().take(12).collect()
}

fn add_unknown_catalogs(
    rows: &mut Vec<ClassRow>,
    totals: &mut Totals,
    catalogs: &[catalog::Catalog],
    filter: Option<SourceClass>,
    sample: &TokenRow,
) {
    let unknown = catalogs
        .iter()
        .filter(|catalog| catalog.tokens.is_none())
        .count();
    totals.sources += unknown;
    if unknown == 0 || filter.is_some_and(|class| class != SourceClass::ToolSchema) {
        return;
    }
    let class = SourceClass::ToolSchema.as_str();
    if let Some(row) = rows.iter_mut().find(|row| row.class == class) {
        row.sources += unknown;
        row.unknown_sources = unknown;
    } else {
        let zero = row_of(TokenRange::ZERO, sample);
        rows.push(ClassRow {
            class,
            sources: unknown,
            bytes: 0,
            tokens: zero.clone(),
            on_demand: Weight {
                bytes: 0,
                tokens: zero,
            },
            unknown_sources: unknown,
        });
    }
}

fn catalog_record(catalog: &catalog::Catalog) -> Option<Record> {
    let entry = catalog_entry(catalog)?;
    Some(Record {
        id: entry.source.id.to_string(),
        part: entry.part.as_str().to_owned(),
        class: entry.source.class.as_str().to_owned(),
        scope: entry.source.scope.to_string(),
        hash: entry.source.version,
        bytes: entry.bytes,
        tokens: entry.tokens,
        basis: catalog.tokens.as_ref()?.basis.key(),
        counted: true,
    })
}

fn parse_class(name: Option<&str>) -> Result<Option<SourceClass>, Failure> {
    name.map(|name| {
        SourceClass::ALL
            .into_iter()
            .find(|class| class.as_str() == name)
            .ok_or_else(|| {
                Failure::blocked(
                    "context.unknown_class",
                    format!("`{name}` is not a context class"),
                )
            })
    })
    .transpose()
}

/// Build the report. The hall and the repos are never touched; only `--save`
/// writes, and only to `memory.db`.
pub fn inspect(ctx: &Ctx, input: &InspectInput) -> Outcome<InspectReport> {
    inspect_with(ctx, input, catalog::connect).map_err(safe_config_error)
}

fn safe_config_error(mut failure: Failure) -> Failure {
    // Config diagnostics can contain source excerpts or the rejected MCP URL.
    if matches!(
        failure.code,
        "json.parse_failed"
            | "store.schema_mismatch"
            | "manifest.invalid_mcp_definition"
            | "manifest.invalid_mcp_type"
            | "graph.session_error"
    ) {
        "Could not read the hall configuration in ivar.json.".clone_into(&mut failure.what);
        failure.actual = None;
        failure.details = None;
        failure.source = None;
        failure.fix_actions.clear();
    }
    failure
}

/// The tool filters worth suggesting, from the per-tool schema bytes a live
/// catalog measured. Nothing is applied.
fn filter_suggestions(catalogs: &[catalog::Catalog]) -> Vec<tool_filter::Suggestion> {
    catalogs
        .iter()
        .filter_map(|catalog| {
            let tools: Vec<(String, u64)> = catalog
                .evidence
                .tools
                .as_ref()?
                .iter()
                .map(|t| (t.name.clone(), t.schema_bytes))
                .collect();
            tool_filter::suggest(&catalog.source.id.to_string(), &tools)
        })
        .collect()
}

/// Keep the inventory, and the task's dynamic sources, under `name`.
fn save_snapshot(
    layout: &Layout,
    name: &str,
    model: &str,
    input: &InspectInput,
    scan: &Scan,
    measured: &[(Entry, Tokens)],
    catalogs: &[catalog::Catalog],
) -> Result<Vec<Warning>, Failure> {
    let mut records = records(scan, measured);
    records.extend(catalogs.iter().filter_map(catalog_record));
    let (dynamic, warnings) =
        super::task_records::records(layout, name, model, &input.include, &records)?;
    records.extend(dynamic);
    snapshot::save_named(layout, name, model, &records)?;
    Ok(warnings)
}

/// Keep the `agent:<feature>/<task>` snapshot of one packet, as
/// `ivar context inspect --save <name> --include <id>` does, and return what
/// the save warned about. With `keep_existing`, a saved snapshot keeps every
/// hash and only gains the includes it lacks, unless an agent is bound to the
/// task: that one never received them.
pub(crate) fn save_task_snapshot(
    ctx: &Ctx,
    layout: &Layout,
    name: &str,
    includes: &[String],
    keep_existing: bool,
) -> Result<Vec<Warning>, Failure> {
    if keep_existing && let Some(warnings) = add_includes(layout, name, includes)? {
        return Ok(warnings);
    }
    let input = InspectInput {
        save: Some(name.to_owned()),
        include: includes.to_vec(),
        // Unit tests start many runs and must not walk the developer's home.
        hall_only: cfg!(test),
        ..InspectInput::default()
    };
    // ponytail: one walk per packet; share it if plans grow to many packets.
    let Gathered { scan, measured, .. } =
        gather(ctx, layout, &input, DEFAULT_MODEL).map_err(safe_config_error)?;
    let catalogs = catalog::collect(layout, DEFAULT_MODEL, false, catalog::connect)
        .map_err(safe_config_error)?;
    save_snapshot(
        layout,
        name,
        DEFAULT_MODEL,
        &input,
        &scan,
        &measured,
        &catalogs,
    )
}

pub(super) fn inspect_with(
    ctx: &Ctx,
    input: &InspectInput,
    connect: catalog::Connect,
) -> Outcome<InspectReport> {
    let layout = discover_hall(ctx)?;
    let providers = capabilities::inventory_providers(ctx, &layout)?;
    let class_filter = parse_class(input.class.as_deref())?;
    let model = input
        .model
        .clone()
        .unwrap_or_else(|| DEFAULT_MODEL.to_owned());
    let Gathered {
        mut target,
        scan,
        measured,
    } = gather(ctx, &layout, input, &model)?;
    let catalogs = catalog::collect(&layout, &model, input.live_mcp, connect)?;
    let save_warnings = match input.save.as_deref() {
        Some(name) => save_snapshot(&layout, name, &model, input, &scan, &measured, &catalogs)?,
        None if !input.include.is_empty() => {
            return Err(Failure::blocked(
                "context.include_needs_save",
                "`--include` is only valid together with `--save`",
            ));
        }
        None => Vec::new(),
    };
    let entries: Vec<Entry> = measured
        .iter()
        .map(|(e, _)| e.clone())
        .chain(catalogs.iter().filter_map(catalog_entry))
        .collect();
    let counted_ids: HashSet<_> = counted_entries(&entries)
        .iter()
        .map(|e| e.source.id.clone())
        .collect();

    let sample = measured.first().map_or_else(
        || token_row(&tokenize::estimate(&model, "")),
        |(_, t)| token_row(t),
    );
    let (mut by_class_rows, mut totals) = class_rows(&entries, class_filter, &sample);
    add_unknown_catalogs(
        &mut by_class_rows,
        &mut totals,
        &catalogs,
        class_filter,
        &sample,
    );
    let mut sources = source_rows(&measured, class_filter, &counted_ids);
    if class_filter.is_none_or(|class| class == SourceClass::ToolSchema) {
        sources.extend(catalogs.iter().map(catalog_row));
        sources.sort_by(source_order);
    }
    let suggestions = filter_suggestions(&catalogs);
    let selection = selection_rows(&scan, &providers, input);
    let findings: Vec<_> = catalogs
        .into_iter()
        .filter_map(|catalog| catalog.finding)
        .collect();

    let mut exclusions = exclusion_rows(&scan);
    export(
        &mut target,
        &mut sources,
        &mut exclusions,
        &scan,
        home_of(input).as_deref(),
        input.full,
    );
    let warnings = input.full.then(|| {
        Warning::new(
            "context.full_export",
            "export",
            "holds absolute paths: check it before you share it",
        )
    });
    let warnings: Vec<Warning> = warnings.into_iter().chain(save_warnings).collect();
    let report = InspectReport {
        schema: SCHEMA,
        target,
        model,
        capabilities: providers
            .into_iter()
            .flat_map(capabilities::for_provider)
            .collect(),
        totals,
        by_class: by_class_rows,
        by_repo: repo_rows(&entries, class_filter, &sample),
        sources,
        selection,
        not_covered: NOT_COVERED.to_vec(),
        unattributed: "unknown",
        partial: !exclusions.is_empty() || !findings.is_empty(),
        findings,
        suggestions,
        exclusions,
        detail: input.detail || class_filter.is_some(),
    };
    Ok(Report::with_warnings(report, warnings))
}

fn exclusion_rows(scan: &Scan) -> Vec<ExclusionRow> {
    scan.exclusions
        .iter()
        .map(|e| ExclusionRow {
            path: e.path.clone(),
            why: e.why.as_str(),
        })
        .collect()
}

fn selection_rows(
    scan: &Scan,
    providers: &[crate::domain::provider::Provider],
    input: &InspectInput,
) -> Vec<super::selection::SelectionRow> {
    if input.detail && input.class.as_deref().is_none_or(|c| c == SourceClass::Skill.as_str()) {
        super::selection::project(scan, providers, input.full)
    } else {
        Vec::new()
    }
}

fn write_selection(report: &InspectReport, w: &mut impl io::Write) -> io::Result<()> {
    if report.selection.is_empty() {
        return Ok(());
    }
    writeln!(w, "Skill selection catalog (presence and visibility may be unknown):")?;
    for row in &report.selection {
        writeln!(w, "  {} / {}: name={:?}, alias={:?}, description={:?}, descriptions_visible={:?}, implicit={:?}, budget={:?}, exposure={}", row.provider, row.source_id, row.name, row.qualified_name, row.description, row.descriptions_visible, row.implicit, row.budget, row.exposure)?;
        writeln!(w, "    location: {}; {}", row.location, row.reason)?;
    }
    Ok(())
}

fn range(t: &TokenRow) -> String {
    if t.min == t.max {
        format!("{} tokens ({})", t.min, t.method)
    } else {
        format!("{}-{} tokens ({}; {})", t.min, t.max, t.method, t.encoder)
    }
}

impl WriteHuman for InspectReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        match self.target.name.as_deref() {
            Some(name) => writeln!(
                w,
                "Context for {} {name} in the hall at {}",
                self.target.kind, self.target.root
            )?,
            None => writeln!(w, "Context for the hall at {}", self.target.root)?,
        }
        for capability in &self.capabilities {
            capability.write_human(w)?;
        }
        writeln!(
            w,
            "Model {}: {} sources, {} bytes up front, {}. Factors v{}.",
            self.model,
            self.totals.sources,
            self.totals.bytes,
            range(&self.totals.tokens),
            self.totals.tokens.factors_version
        )?;
        writeln!(
            w,
            "Loaded on use: {} bytes, {}.",
            self.totals.on_demand.bytes,
            range(&self.totals.on_demand.tokens)
        )?;
        writeln!(w)?;
        let mut table =
            crate::infra::table::new(&["CLASS", "SOURCES", "BYTES", "TOKENS", "ON USE (BYTES)"]);
        for row in &self.by_class {
            table.add_row(vec![
                row.class.to_owned(),
                row.sources.to_string(),
                if row.unknown_sources == row.sources {
                    "unknown".to_owned()
                } else {
                    row.bytes.to_string()
                },
                match row.unknown_sources {
                    0 => range(&row.tokens),
                    n if n == row.sources => "unknown".to_owned(),
                    n => format!("{} + {n} unknown", range(&row.tokens)),
                },
                row.on_demand.bytes.to_string(),
            ]);
        }
        crate::infra::table::write(w, &table)?;
        self.write_repos(w)?;
        if self.detail && !self.sources.is_empty() {
            writeln!(w)?;
            let mut table =
                crate::infra::table::new(&["SOURCE", "PART", "BYTES", "TOKENS", "NOTE"]);
            for s in &self.sources {
                let note = match (&s.same_file_as, &s.derived_from, s.counted) {
                    (Some(file), _, _) => format!("same file as {file}"),
                    (None, Some(from), false) => format!("copy of {from}"),
                    _ => s.observability.clone(),
                };
                table.add_row(vec![
                    s.id.clone(),
                    s.part.to_owned(),
                    s.bytes
                        .map_or_else(|| "unknown".to_owned(), |n| n.to_string()),
                    s.tokens
                        .as_ref()
                        .map_or_else(|| "unknown".to_owned(), range),
                    note,
                ]);
            }
            crate::infra::table::write(w, &table)?;
        }
        write_selection(self, w)?;
        writeln!(w)?;
        writeln!(w, "Not covered:")?;
        for n in &self.not_covered {
            writeln!(w, "  {}: {}", n.name, n.status)?;
        }
        writeln!(w, "Unattributed: {}", self.unattributed)?;
        for finding in &self.findings {
            writeln!(
                w,
                "  {} ({}): {}",
                finding.code, finding.subject, finding.message
            )?;
        }
        if !self.suggestions.is_empty() {
            writeln!(w, "Suggested tool filters (none applied):")?;
            for suggestion in &self.suggestions {
                writeln!(w, "  {}", suggestion.describe())?;
            }
        }
        if !self.exclusions.is_empty() {
            writeln!(w, "Partial result. Left out:")?;
            for e in &self.exclusions {
                writeln!(w, "  {} ({})", e.path, e.why)?;
            }
        }
        Ok(())
    }
}

/// Inventory access for the MCP tool. Listing stubs skips tokenization, and
/// opening a stub measures only that source.
pub(crate) fn deferred_sources(
    ctx: &Ctx,
    layout: &Layout,
    requested: Option<&str>,
) -> Result<DeferredSources, Failure> {
    // Unit tests must not walk the developer's home, as in `snapshot`.
    let input = InspectInput {
        hall_only: cfg!(test),
        ..InspectInput::default()
    };
    let (_, mut scan) = scan_target(ctx, layout, &input)?;
    let catalogs = catalog::collect(layout, DEFAULT_MODEL, false, catalog::connect)?;
    let Some(requested) = requested else {
        let stubs = scan
            .items
            .iter()
            .map(|item| {
                let bytes = item.parts.iter().map(|(_, text)| text.len() as u64).sum();
                (item.source.clone(), Some(bytes))
            })
            .chain(catalogs.iter().map(|catalog| {
                let bytes = catalog.tokens.as_ref().map(|tokens| tokens.bytes);
                (catalog.source.clone(), bytes)
            }))
            .collect();
        return Ok(DeferredSources::Stubs(stubs));
    };
    let sources: Vec<_> = scan
        .items
        .iter()
        .map(|item| &item.source)
        .chain(catalogs.iter().map(|catalog| &catalog.source))
        .cloned()
        .collect();
    let counted_ids = crate::domain::context::source::counted(&sources)
        .into_iter()
        .map(|source| source.id.clone())
        .collect();
    scan.items
        .retain(|item| item.source.id.as_str() == requested);
    let measured = measure(
        &scan.items,
        DEFAULT_MODEL,
        &known_tokens(layout, DEFAULT_MODEL),
    );
    let mut rows = source_rows(&measured, None, &counted_ids);
    rows.extend(
        catalogs
            .iter()
            .filter(|catalog| catalog.source.id.as_str() == requested)
            .map(catalog_row),
    );
    for row in &mut rows {
        row.version = short(&row.version);
    }
    Ok(DeferredSources::Evidence(rows))
}

#[derive(Debug)]
pub(crate) enum DeferredSources {
    /// Each source with its size; `None` when it was not measured.
    Stubs(Vec<(crate::domain::context::ContextSource, Option<u64>)>),
    Evidence(Vec<SourceRow>),
}
