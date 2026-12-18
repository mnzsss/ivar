use super::SuggestReport;

pub(super) fn references(packet: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut list = false;
    for line in packet.lines() {
        let line = line.trim();
        if let Some(c) = line.chars().next().filter(|c| *c == '`' || *c == '~') {
            let count = line.chars().take_while(|x| *x == c).count();
            if count >= 3 {
                if let Some((open, len)) = fence {
                    if c == open && count >= len && line[count..].trim().is_empty() {
                        fence = None;
                    }
                } else {
                    fence = Some((c, count));
                }
                list = false;
                continue;
            }
        }
        if fence.is_some() {
            continue;
        }
        let content = if let Some(rest) = line.strip_prefix("**Memory refs:**") {
            list = true;
            Some(rest.trim())
        } else if list {
            if let Some(rest) = line
                .strip_prefix("- ")
                .or_else(|| line.strip_prefix("+ "))
                .or_else(|| line.strip_prefix("* "))
            {
                Some(rest.trim())
            } else {
                list = false;
                None
            }
        } else {
            None
        };
        if let Some(content) = content {
            for token in content.split(',') {
                let token = token.trim();
                let token = token
                    .strip_prefix('`')
                    .and_then(|t| t.strip_suffix('`'))
                    .unwrap_or(token)
                    .trim();
                if !token.is_empty() && token != "none" {
                    out.push(token.to_owned());
                }
            }
        }
    }
    out
}

pub(super) fn allocate(report: &mut SuggestReport) {
    let Some(mut remaining) = report.budget_tokens else {
        return;
    };
    let mut unknown = false;
    for item in &report.candidates {
        if item.required
            || (matches!(item.status, "included" | "available") && !item.id.starts_with("memory:"))
        {
            if let Some(cost) = item.tokens {
                remaining = remaining.saturating_sub(cost.max);
            } else {
                unknown = true;
            }
        }
    }
    if unknown {
        remaining = 0;
        report.note(
            "ivar.json context.budget",
            "advisory",
            "Context cost is unavailable; no memory budget can be reserved",
        );
    }
    for item in &mut report.candidates {
        if !item.required && item.status == "included" && item.id.starts_with("memory:") {
            if let Some(cost) = item.tokens.filter(|t| t.max <= remaining) {
                remaining -= cost.max;
            } else {
                item.status = "excluded";
                item.reasons.insert("Outside advisory memory budget".into());
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/context/suggest/memories.rs"]
mod tests;
