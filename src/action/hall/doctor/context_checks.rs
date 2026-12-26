fn evaluate_checks(
    ctx: &Ctx,
    layout: &Layout,
    manifest: &Manifest,
    existing: &[Finding],
    now_epoch_secs: u64,
) -> Evaluation {
    let mut findings = Vec::new();
    // With the state file gone, a dead URL of ivar's shape still counts.
    let proxy_down = match (
        crate::store::capture_proxy_state::read(layout),
        crate::action::context::capture::settings_base_url(layout),
    ) {
        (Ok(Some(state)), Ok(Some(url))) => url == state.base_url && !state.is_alive(),
        (Ok(None), Ok(Some(url))) => crate::action::context::capture::is_dead_ivar_url(&url),
        _ => false,
    };
    if proxy_down {
        findings.push(
            Finding::new(
                "context.capture_proxy_down",
                ".claude/settings.local.json",
                "Claude Code is pointed at ivar's hall capture proxy, which is not running, so its requests fail.",
                "Run `ivar context capture off`, or `ivar context capture on` to start it again.",
            )
            .with_command("ivar context capture off"),
        );
    }
    findings.extend(super::memory::pricing_diagnosis(
        manifest.context_telemetry(),
        now_epoch_secs,
    ));
    findings.extend(generated_drift(existing));
    let budget = match manifest.context_budget().map(Budget::parse) {
        None => Budget::default(),
        Some(Ok(budget)) => budget,
        Some(Err(reason)) => {
            findings.push(
                Finding::new(
                    "context.budget_invalid",
                    "ivar.json context.budget",
                    format!("the context budget is ignored because it is invalid: {reason}"),
                    "Fix `context.budget` in `ivar.json`.",
                )
                .with_command("ivar doctor"),
            );
            Budget::default()
        }
    };
    let capabilities: Vec<ContextCapabilities> = manifest
        .providers()
        .available()
        .iter()
        .copied()
        .filter(|p| capabilities::supports_context(*p))
        .flat_map(capabilities::for_provider)
        .collect();
    if capabilities.is_empty() {
        return Evaluation {
            findings,
            inventory_ran: false,
        };
    }
    let Ok(scan) = scan_for_doctor(ctx, layout, doctor_home()) else {
        return Evaluation {
            findings,
            inventory_ran: false,
        };
    };
    let inventory = Inventory::new(&scan);
    findings.extend(inventory.size(&capabilities));
    findings.extend(inventory.duplicates(manifest.providers().available()));
    findings.extend(inventory.near_duplicates(manifest.providers().available()));
    findings.extend(inventory.overlaps());
    findings.extend(inventory.references(&scan));
    findings.extend(inventory.outside(&scan));
    findings.extend(inventory.data_imperative(&scan));
    findings.extend(inventory.gaps());
    findings.extend(inventory.budget(&budget, window(layout)));
    findings.extend(inventory.skills(manifest.providers().available()));
    findings.extend(inventory.unused(
        layout,
        manifest.name(),
        manifest.mcp_servers(),
        now_epoch_secs,
    ));
    findings.extend(memory_references(layout));
    Evaluation {
        findings,
        inventory_ran: true,
    }
}

/// Codes of the findings the user may never silence.
const NOT_SUPPRESSIBLE: &[&str] = &[
    "context.symlink_outside",
    "context.budget_invalid",
    "context.suppression_invalid",
    "context.suppression_unused",
];

fn is_policy(finding: &Finding) -> bool {
    finding.subject.starts_with("policy:")
}

/// Silence what `suppressions` name. Pushes a finding for each entry refused
/// and, when `inventory_ran`, for each valid one that silenced nothing. Returns
/// the findings that were silenced. `semantic_ran` says whether the semantic
/// codes were evaluated.
pub(super) fn suppress(
    manifest: &Manifest,
    findings: &mut Vec<Finding>,
    inventory_ran: bool,
    semantic_ran: bool,
) -> Vec<(Suppression, Finding)> {
    let mut valid = Vec::new();
    for (index, entry) in manifest.context_suppressions().iter().enumerate() {
        match Suppression::parse(entry) {
            Ok(suppression) => valid.push((index, suppression)),
            Err(reason) => findings.push(Finding::new(
                "context.suppression_invalid",
                format!("ivar.json context.suppressions[{index}]"),
                format!("the suppression is ignored and its finding stays visible: {reason}"),
                "Give it a `code`, a `scope` and a `reason`, or remove it from `ivar.json`.",
            )),
        }
    }
    let mut silenced = Vec::new();
    let mut used = BTreeSet::new();
    let all = std::mem::take(findings);
    for finding in all {
        match valid.iter().find(|(_, s)| s.silences(&finding)) {
            Some((index, suppression)) => {
                used.insert(*index);
                silenced.push((suppression.clone(), finding));
            }
            None => findings.push(finding),
        }
    }
    if inventory_ran {
        // A suppression of a semantic code can only match in a `--semantic`
        // run, so it is not unused in one that never asked.
        let unused = valid.iter().filter(|(i, s)| {
            !used.contains(i) && (semantic_ran || !semantic::CODES.contains(&s.code.as_str()))
        });
        for (index, suppression) in unused {
            findings.push(Finding::new(
                "context.suppression_unused",
                format!("ivar.json context.suppressions[{index}]"),
                format!(
                    "the suppression of `{}` with scope `{}` matches no finding, so it silences nothing",
                    suppression.code, suppression.scope
                ),
                "Copy the finding's `subject` from `ivar doctor --json` into `scope` (end it with `*` to match a prefix), or remove the entry from `ivar.json`.",
            ));
        }
    }
    silenced
}

/// The model window the budget is measured against: the hall's, else the one
/// the harness last reported. `None` raises nothing.
fn window(layout: &Layout) -> Option<u64> {
    let path = layout.memory_db();
    if !path.exists() {
        return None;
    }
    let Ok(ReadOnlyOpen::Current(conn)) = open_current_read_only(path.as_std_path()) else {
        return None;
    };
    telemetry::latest_context_window(&conn).ok().flatten()
}

/// One finding for the generated files that no longer match the hall. It reads
/// what the existing checks found; it does not look at the files again.
fn generated_drift(existing: &[Finding]) -> Option<Finding> {
    let drifted: Vec<&Finding> = existing
        .iter()
        .filter(|f| DRIFT_CODES.contains(&f.code))
        .collect();
    if drifted.is_empty() {
        return None;
    }
    let codes: BTreeSet<String> = drifted.iter().map(|f| f.code.to_owned()).collect();
    Some(
        Finding::new(
            "context.generated_drift",
            "generated files",
            format!(
                "{} files ivar generates differ from what the hall declares, so sessions read context that does not match `ivar.json`",
                drifted.len()
            ),
            "Run `ivar sync` to regenerate them, or review a file you edited on purpose.",
        )
        .with_command("ivar sync")
        .with_evidence(Evidence::new(
            EvidenceMethod::Exact,
            [("files", drifted.len() as u64)],
            codes,
        )),
    )
}

/// The memory pages' broken links and citations, from `memory lint`.
fn memory_references(layout: &Layout) -> Vec<Finding> {
    crate::action::memory::lint::reference_issues(layout)
        .into_iter()
        .filter(|issue| matches!(issue.code, "lint.link_broken" | "lint.anchor_broken"))
        .map(|issue| {
            Finding::new(
                "context.reference_broken",
                format!("memory:{}", issue.subject),
                format!(
                    "a memory page cites something that is gone, so the brief can point an agent at it: {}",
                    issue.message
                ),
                "Fix or remove the citation.",
            )
            .with_command("ivar memory lint")
            .with_evidence(Evidence::new(
                EvidenceMethod::Exact,
                [("references", 1)],
                [issue.subject],
            ))
        })
        .collect()
}

// The counted inventory the checks read.
