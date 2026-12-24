//! The warning for destructive shell commands. It only informs.

use std::borrow::Cow;

use brush_parser::{Token, TokenizerOptions, uncached_tokenize_str};

use super::{is_env_assignment, segments, word};
use crate::domain::guard::ToolRequest;

/// A short, factual warning when this shell call runs a destructive command
/// (`rm -rf`, `git push --force`, `git reset --hard`, `git clean -f`,
/// `git branch -D`, `git checkout -- .`, `git restore .`, `sudo`), or `None`.
/// It only informs: the call stays allowed. Quoted text is one word of its
/// command, so `echo "rm -rf /"` does not warn.
///
/// Best effort: git global options that take a separate value are skipped only
/// for `-C`, `-c`, `--git-dir`, `--work-tree` and `--namespace`, and `sudo`
/// options with a value (`sudo -u root rm -rf x`) end the look-through, so the
/// inner command is not inspected (`sudo` itself still warns).
pub(in crate::action::session::guard) fn destructive_warning(req: &ToolRequest) -> Option<String> {
    if !matches!(req.tool.to_ascii_lowercase().as_str(), "bash" | "shell") {
        return None;
    }
    let command = req.input.get("command")?.as_str()?;
    let tokens = uncached_tokenize_str(command, &TokenizerOptions::default()).ok()?;
    let mut found: Vec<(&'static str, &'static str)> = Vec::new();
    for (_, tokens) in segments(command, &tokens) {
        let words: Vec<Cow<'_, str>> = tokens
            .iter()
            .filter(|token| matches!(token, Token::Word(..)))
            .map(word)
            .collect();
        let words: Vec<&str> = words.iter().map(Cow::as_ref).collect();
        let mut rest = words.as_slice();
        // Look through env assignments, `sudo` and `rtk` to the real command.
        while let [first, tail @ ..] = rest {
            let program = first.rsplit('/').next().unwrap_or(first);
            if is_env_assignment(first) {
                rest = tail;
            } else if program == "sudo" {
                let hit = ("sudo", "runs the command with elevated privileges");
                if !found.contains(&hit) {
                    found.push(hit);
                }
                rest = tail;
            } else if program == "rtk" {
                rest = tail;
            } else {
                break;
            }
        }
        if let Some(hit) = destructive_command(rest)
            && !found.contains(&hit)
        {
            found.push(hit);
        }
    }
    if found.is_empty() {
        return None;
    }
    let items: Vec<String> = found
        .iter()
        .map(|(name, effect)| format!("`{name}` {effect}"))
        .collect();
    Some(format!(
        "ivar: this shell call contains a destructive command: {}. The call was allowed.",
        items.join("; ")
    ))
}

fn short_flag(arg: &str, letters: &[char]) -> bool {
    arg.strip_prefix('-')
        .is_some_and(|f| !f.starts_with('-') && f.chars().any(|c| letters.contains(&c)))
}

fn destructive_command(words: &[&str]) -> Option<(&'static str, &'static str)> {
    let (program, args) = words.split_first()?;
    let program = program.rsplit('/').next().unwrap_or(program);
    match program {
        "rm" => {
            let flag = |short: &[char], long: &str| {
                args.iter()
                    .take_while(|a| **a != "--")
                    .any(|a| *a == long || short_flag(a, short))
            };
            (flag(&['r', 'R'], "--recursive") && flag(&['f'], "--force")).then_some((
                "rm -rf",
                "deletes files and directories recursively without prompting",
            ))
        }
        "git" => {
            let mut iter = args.iter();
            let mut sub = None;
            while let Some(arg) = iter.next() {
                match *arg {
                    "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" => {
                        iter.next();
                    }
                    option if option.starts_with('-') => {}
                    other => {
                        sub = Some(other);
                        break;
                    }
                }
            }
            let rest: Vec<&str> = iter.copied().collect();
            match sub? {
                "push" => rest
                    .iter()
                    .any(|a| {
                        *a == "--force"
                            || a.starts_with("--force-with-lease")
                            || short_flag(a, &['f'])
                    })
                    .then_some(("git push --force", "overwrites remote history")),
                "reset" => rest
                    .contains(&"--hard")
                    .then_some(("git reset --hard", "discards uncommitted changes")),
                "clean" => (rest
                    .iter()
                    .any(|a| *a == "--force" || short_flag(a, &['f']))
                    && !rest
                        .iter()
                        .any(|a| *a == "--dry-run" || short_flag(a, &['n'])))
                .then_some(("git clean -f", "deletes untracked files")),
                "branch" => rest
                    .contains(&"-D")
                    .then_some(("git branch -D", "force-deletes a branch even if unmerged")),
                "checkout" => rest
                    .windows(2)
                    .any(|w| w == ["--", "."])
                    .then_some(("git checkout -- .", "discards unstaged changes in the tree")),
                "restore" => (rest.contains(&".")
                    && (!rest.contains(&"--staged") || rest.contains(&"--worktree")))
                .then_some(("git restore .", "discards changes in the tree")),
                _ => None,
            }
        }
        _ => None,
    }
}
