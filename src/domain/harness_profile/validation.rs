//! Validation shared by local export and pinned revision reads.

use brush_parser::ast::{
    AssignmentName, AssignmentValue, Command, CommandPrefixOrSuffixItem as Item, CompoundCommand,
    CompoundList, IoFileRedirectTarget, IoRedirect, RedirectList, SimpleCommand,
};
use brush_parser::word::{self, Parameter, ParameterExpr, WordPiece, WordPieceWithSource};
use brush_parser::{Parser, ParserOptions, Token, uncached_tokenize_str};
use std::collections::BTreeSet;
use std::ops::Range;

use super::{BLOB_LIMIT, Instructions};
use crate::domain::context::instructions::{import_lines, opened_fence};
use crate::domain::sanitize::find_secrets;

pub(crate) fn instruction(kind: Instructions, bytes: &[u8]) -> Result<(), &'static str> {
    let text = portable_text(bytes)?;
    if has_import(kind, text) {
        return Err("external import");
    }
    Ok(())
}

fn portable_text(bytes: &[u8]) -> Result<&str, &'static str> {
    if bytes.len() > BLOB_LIMIT {
        return Err("size");
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "format")?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return Err("format");
    }
    if !find_secrets(text).is_empty() {
        return Err("secret marker");
    }
    Ok(text)
}

fn has_import(kind: Instructions, text: &str) -> bool {
    !analyze(kind, text).imports.is_empty()
}

/// Where a provider reads Markdown as something other than prose.
#[derive(Debug, Default)]
pub(crate) struct Markdown {
    /// Byte ranges of the imports that are active.
    pub imports: Vec<Range<usize>>,
    /// Byte ranges of fenced code blocks, delimiters included.
    pub fences: Vec<Range<usize>>,
    /// Whether the text ends inside a fenced block.
    pub open_fence: bool,
}

pub(crate) fn analyze(kind: Instructions, text: &str) -> Markdown {
    let mut found = Markdown::default();
    let mut fence = None;
    let mut fence_start = 0;
    let mut prose_start = 0;
    let mut offset = 0;
    for piece in text.split_inclusive('\n') {
        let start = offset;
        offset += piece.len();
        let line = piece.strip_suffix('\n').unwrap_or(piece);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some((open_mark, open_run)) = fence {
            if closes_fence(kind, line, open_mark, open_run) {
                fence = None;
                found.fences.push(fence_start..offset);
                prose_start = offset;
            }
            continue;
        }
        let opened = if kind == Instructions::Codex {
            opened_fence(line)
        } else {
            claude_fence(line)
        };
        if let Some(opened) = opened {
            if kind != Instructions::Codex {
                prose_imports(text, prose_start..start, &mut found.imports);
            }
            fence = Some(opened);
            fence_start = start;
        } else if kind == Instructions::Codex && import_lines(line).next().is_some() {
            found.imports.push(start..start + line.len());
        }
    }
    if fence.is_some() {
        found.open_fence = true;
        found.fences.push(fence_start..text.len());
    } else if kind != Instructions::Codex {
        prose_imports(text, prose_start..text.len(), &mut found.imports);
    }
    found
}

fn claude_fence(line: &str) -> Option<(char, usize)> {
    let trimmed = fence_line(line);
    let mark = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run = trimmed.chars().take_while(|&c| c == mark).count();
    (run >= 3 && (mark == '~' || !trimmed.get(run..).is_some_and(|tail| tail.contains('`'))))
        .then_some((mark, run))
}

fn closes_fence(kind: Instructions, line: &str, open_mark: char, open_run: usize) -> bool {
    if kind == Instructions::Codex {
        let line = line.trim();
        return line.len() >= open_run && line.chars().all(|c| c == open_mark);
    }
    let trimmed = fence_line(line);
    let run = trimmed.chars().take_while(|&c| c == open_mark).count();
    run >= open_run
        && trimmed
            .get(run..)
            .is_some_and(|tail| tail.trim().is_empty())
}

fn fence_line(mut line: &str) -> &str {
    loop {
        line = line.trim_start();
        if let Some(quoted) = line.strip_prefix('>') {
            line = quoted;
            continue;
        }
        let Some((marker, rest)) = line.split_once([' ', '\t']) else {
            return line;
        };
        if matches!(marker, "-" | "+" | "*")
            || marker.strip_suffix(['.', ')']).is_some_and(|ordinal| {
                !ordinal.is_empty() && ordinal.bytes().all(|byte| byte.is_ascii_digit())
            })
        {
            line = rest;
        } else {
            return line;
        }
    }
}

/// Find the active imports of one stretch of prose. Code spans are masked in
/// place, so that positions keep referring to `text`.
fn prose_imports(text: &str, range: Range<usize>, imports: &mut Vec<Range<usize>>) {
    let base = range.start;
    let prose = text.get(range).unwrap_or_default();
    let mut outside = String::with_capacity(prose.len());
    let mut tail = prose;
    while let Some(index) = tail.find('`') {
        let (before, rest) = tail.split_at(index);
        outside.push_str(before);
        let run = rest.bytes().take_while(|&b| b == b'`').count();
        tail = rest.get(run..).unwrap_or_default();
        let escaped = before
            .bytes()
            .rev()
            .take_while(|&byte| byte == b'\\')
            .count()
            % 2
            == 1;
        if let Some(close) = (!escaped).then(|| closing_span(tail, run)).flatten() {
            // Keep the text on each line from looking like a stand-alone import
            // merely because a code span on that line was skipped.
            let span = rest.get(..run + close + run).unwrap_or_default();
            outside.extend(span.bytes().map(|b| if b == b'\n' { '\n' } else { 'x' }));
            tail = tail.get(close + run..).unwrap_or_default();
        } else {
            outside.push_str(rest.get(..run).unwrap_or_default());
        }
    }
    outside.push_str(tail);
    imports.extend(imports_in_text(&outside).map(|found| base + found.start..base + found.end));
}

fn closing_span(text: &str, run: usize) -> Option<usize> {
    let mut offset = 0;
    while let Some(index) = text.get(offset..)?.find('`') {
        let start = offset + index;
        let count = text
            .get(start..)?
            .bytes()
            .take_while(|&b| b == b'`')
            .count();
        if count == run {
            return Some(start);
        }
        offset = start + count;
    }
    None
}

fn path_start(text: &str) -> bool {
    text.starts_with(|c: char| {
        !c.is_whitespace()
            && !matches!(
                c,
                '"' | '\'' | '`' | '[' | ']' | '(' | ')' | '<' | '>' | ',' | ';'
            )
    })
}

fn imports_in_text(text: &str) -> impl Iterator<Item = Range<usize>> {
    text.match_indices('@').filter_map(|(index, _)| {
        let (prefix, token) = text.split_at(index);
        let boundary = prefix
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || "()[]{}:;,!?<>=\"'".contains(c));
        (boundary && token.strip_prefix('@').is_some_and(path_start)).then(|| {
            let length = token.find(char::is_whitespace).unwrap_or(token.len());
            index..index + length
        })
    })
}

/// The words of a command that need no expansion to be read. Nothing is run.
pub(crate) fn literal_words(command: &str) -> Vec<String> {
    let options = ParserOptions {
        posix_mode: true,
        sh_mode: true,
        ..ParserOptions::default()
    };
    let Ok(tokens) = uncached_tokenize_str(command, &options.tokenizer_options()) else {
        return Vec::new();
    };
    tokens
        .iter()
        .filter_map(|token| {
            let Token::Word(word, _) = token else {
                return None;
            };
            let pieces = word::parse(word, &options).ok()?;
            let mut output = String::new();
            literal(&pieces, false, &mut output).ok()?;
            Some(output)
        })
        .collect()
}

pub(crate) fn session_start(bytes: &[u8]) -> Result<(), &'static str> {
    let text = portable_text(bytes)?;
    if let Some(shebang) = text.lines().next().and_then(|line| line.strip_prefix("#!")) {
        let parts = shebang
            .split([' ', '\t'])
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>();
        if !matches!(
            parts.as_slice(),
            ["/bin/sh" | "/usr/bin/sh"] | ["/usr/bin/env", "sh"]
        ) {
            return Err("format");
        }
    }
    Shell {
        function_extensions: BTreeSet::new(),
        options: ParserOptions {
            enable_extended_globbing: false,
            posix_mode: true,
            sh_mode: true,
            ..ParserOptions::default()
        },
    }
    .program(text, 0)
}

const SYNTAX: &str = "syntax";
const UNKNOWN: &str = "uninspectable construction";
const FORBIDDEN: &str = "forbidden command";

struct Shell {
    options: ParserOptions,
    function_extensions: BTreeSet<usize>,
}

impl Shell {
    fn program(&self, text: &str, depth: usize) -> Result<(), &'static str> {
        if depth > 32 {
            return Err(UNKNOWN);
        }
        let program = Parser::new(text.as_bytes(), &self.options)
            .parse_program()
            .map_err(|_| SYNTAX)?;
        // The parser accepts the Bash function keyword even in POSIX mode,
        // and omits it from the AST. Match its token against function names.
        let mut function_extensions = BTreeSet::new();
        if text.contains("function") {
            let tokens = uncached_tokenize_str(text, &self.options.tokenizer_options())
                .map_err(|_| SYNTAX)?;
            for pair in tokens.windows(2) {
                if let [Token::Word(keyword, _), Token::Word(_, location)] = pair
                    && keyword == "function"
                {
                    function_extensions.insert(location.start.index);
                }
            }
        }
        let scope = Self {
            options: self.options.clone(),
            function_extensions,
        };
        for list in &program.complete_commands {
            scope.list(list, depth)?;
        }
        Ok(())
    }

    fn list(&self, list: &CompoundList, depth: usize) -> Result<(), &'static str> {
        if depth > 128 {
            return Err(UNKNOWN);
        }
        for item in &list.0 {
            for (_, pipeline) in &item.0 {
                if pipeline.timed.is_some() {
                    return Err(UNKNOWN);
                }
                for command in &pipeline.seq {
                    match command {
                        Command::Simple(command) => self.simple(command, depth)?,
                        Command::Compound(body, redirects) => {
                            self.compound(body, depth + 1)?;
                            self.redirects(redirects.as_ref(), depth)?;
                        }
                        Command::Function(function) => {
                            if !variable_name(&function.fname.value)
                                || function.fname.loc.as_ref().is_none_or(|span| {
                                    self.function_extensions.contains(&span.start.index)
                                })
                            {
                                return Err(SYNTAX);
                            }
                            self.compound(&function.body.0, depth + 1)?;
                            self.redirects(function.body.1.as_ref(), depth)?;
                        }
                        Command::ExtendedTest(..) => return Err(UNKNOWN),
                    }
                }
            }
        }
        Ok(())
    }

    fn compound(&self, command: &CompoundCommand, depth: usize) -> Result<(), &'static str> {
        match command {
            CompoundCommand::BraceGroup(group) => self.list(&group.list, depth),
            CompoundCommand::Subshell(group) => self.list(&group.list, depth),
            CompoundCommand::WhileClause(group) | CompoundCommand::UntilClause(group) => {
                self.list(&group.0, depth)?;
                self.list(&group.1.list, depth)
            }
            CompoundCommand::ForClause(group) => {
                for word in group.values.iter().flatten() {
                    self.inspect(&word.value, depth)?;
                }
                self.list(&group.body.list, depth)
            }
            CompoundCommand::IfClause(group) => {
                self.list(&group.condition, depth)?;
                self.list(&group.then, depth)?;
                for branch in group.elses.iter().flatten() {
                    if let Some(condition) = &branch.condition {
                        self.list(condition, depth)?;
                    }
                    self.list(&branch.body, depth)?;
                }
                Ok(())
            }
            CompoundCommand::CaseClause(group) => {
                self.inspect(&group.value.value, depth)?;
                for branch in &group.cases {
                    if !matches!(
                        branch.post_action,
                        brush_parser::ast::CaseItemPostAction::ExitCase
                    ) {
                        return Err(UNKNOWN);
                    }
                    for pattern in &branch.patterns {
                        self.inspect(&pattern.value, depth)?;
                    }
                    if let Some(body) = &branch.cmd {
                        self.list(body, depth)?;
                    }
                }
                Ok(())
            }
            _ => Err(UNKNOWN),
        }
    }

    fn simple(&self, command: &SimpleCommand, depth: usize) -> Result<(), &'static str> {
        let mut args = Vec::new();
        for item in command
            .prefix
            .iter()
            .flat_map(|p| &p.0)
            .chain(command.suffix.iter().flat_map(|s| &s.0))
        {
            match item {
                Item::IoRedirect(redirect) => self.redirect(redirect, depth)?,
                Item::Word(word) => {
                    self.inspect(&word.value, depth)?;
                    args.push(word.value.as_str());
                }
                Item::AssignmentWord(assignment, word) => {
                    if assignment.append
                        || !matches!(assignment.name, AssignmentName::VariableName(_))
                    {
                        return Err(UNKNOWN);
                    }
                    let AssignmentValue::Scalar(value) = &assignment.value else {
                        return Err(UNKNOWN);
                    };
                    self.inspect(&value.value, depth)?;
                    if command.word_or_name.is_some() {
                        args.push(&word.value);
                    }
                }
                Item::ProcessSubstitution(..) => return Err(UNKNOWN),
            }
        }
        if let Some(name) = &command.word_or_name {
            self.effective(&name.value, &args)?;
        }
        Ok(())
    }

    fn effective(&self, name: &str, mut args: &[&str]) -> Result<(), &'static str> {
        let mut executable = self.literal_word(name)?;
        loop {
            let basename = executable.rsplit('/').next().ok_or(UNKNOWN)?;
            if forbidden(basename) {
                return Err(FORBIDDEN);
            }
            if matches!(basename, "alias" | "trap" | "builtin" | "enable") {
                return Err(UNKNOWN);
            }
            if !matches!(basename, "command" | "env" | "exec") {
                return Ok(());
            }
            let env = basename == "env";
            loop {
                let Some((next, rest)) = args.split_first() else {
                    return Ok(());
                };
                args = rest;
                executable = self.literal_word(next)?;
                if executable.starts_with('-') || executable.is_empty() {
                    return Err(UNKNOWN);
                }
                if !(env
                    && executable
                        .split_once('=')
                        .is_some_and(|(name, _)| variable_name(name)))
                {
                    break;
                }
            }
        }
    }

    fn literal_word(&self, word: &str) -> Result<String, &'static str> {
        let pieces = word::parse(word, &self.options).map_err(|_| UNKNOWN)?;
        let mut expanded = String::new();
        literal(&pieces, false, &mut expanded)?;
        Ok(expanded)
    }

    fn redirects(
        &self,
        redirects: Option<&RedirectList>,
        depth: usize,
    ) -> Result<(), &'static str> {
        for redirect in redirects.iter().flat_map(|entries| &entries.0) {
            self.redirect(redirect, depth)?;
        }
        Ok(())
    }

    fn redirect(&self, redirect: &IoRedirect, depth: usize) -> Result<(), &'static str> {
        match redirect {
            IoRedirect::HereDocument(_, doc) if doc.requires_expansion => {
                let parts =
                    word::parse_heredoc(&doc.doc.value, &self.options).map_err(|_| UNKNOWN)?;
                self.pieces(&parts, depth)
            }
            IoRedirect::HereDocument(..) | IoRedirect::File(_, _, IoFileRedirectTarget::Fd(_)) => {
                Ok(())
            }
            IoRedirect::File(
                _,
                _,
                IoFileRedirectTarget::Filename(word) | IoFileRedirectTarget::Duplicate(word),
            ) => self.inspect(&word.value, depth),
            _ => Err(UNKNOWN),
        }
    }

    fn inspect(&self, text: &str, depth: usize) -> Result<(), &'static str> {
        let parts = word::parse(text, &self.options).map_err(|_| UNKNOWN)?;
        self.pieces(&parts, depth)
    }

    fn pieces(&self, pieces: &[WordPieceWithSource], depth: usize) -> Result<(), &'static str> {
        if depth > 128 {
            return Err(UNKNOWN);
        }
        for part in pieces {
            match &part.piece {
                WordPiece::CommandSubstitution(body)
                | WordPiece::BackquotedCommandSubstitution(body) => {
                    self.program(body, depth + 1)?;
                }
                WordPiece::DoubleQuotedSequence(parts) => self.pieces(parts, depth + 1)?,
                WordPiece::ParameterExpansion(
                    ParameterExpr::Parameter {
                        parameter,
                        indirect: false,
                    }
                    | ParameterExpr::ParameterLength {
                        parameter,
                        indirect: false,
                    },
                ) if !matches!(
                    parameter,
                    Parameter::NamedWithIndex { .. } | Parameter::NamedWithAllIndices { .. }
                ) => {}
                WordPiece::TildeExpansion(word::TildeExpr::Home | word::TildeExpr::UserHome(_))
                | WordPiece::Text(_)
                | WordPiece::SingleQuotedText(_)
                | WordPiece::EscapeSequence(_) => (),
                _ => return Err(UNKNOWN),
            }
        }
        Ok(())
    }
}

fn variable_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn forbidden(name: &str) -> bool {
    matches!(
        name,
        "." | "source"
            | "eval"
            | "sh"
            | "dash"
            | "ash"
            | "bash"
            | "ksh"
            | "zsh"
            | "fish"
            | "node"
            | "nodejs"
            | "deno"
            | "ruby"
            | "perl"
            | "lua"
            | "php"
    ) || name.strip_prefix("python").is_some_and(|version| {
        version.is_empty()
            || version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn literal(
    parts: &[WordPieceWithSource],
    quoted: bool,
    output: &mut String,
) -> Result<(), &'static str> {
    for part in parts {
        match &part.piece {
            WordPiece::Text(text) if quoted || !text.contains(['*', '?', '[']) => {
                output.push_str(text)
            }
            WordPiece::SingleQuotedText(text) => output.push_str(text),
            WordPiece::EscapeSequence(text) => {
                let escaped = text.strip_prefix('\\').ok_or(UNKNOWN)?;
                if quoted && !escaped.starts_with(['$', '`', '"', '\\', '\n']) {
                    output.push('\\');
                }
                if escaped != "\n" {
                    output.push_str(escaped);
                }
            }
            WordPiece::DoubleQuotedSequence(parts) => literal(parts, true, output)?,
            _ => return Err(UNKNOWN),
        }
    }
    Ok(())
}
