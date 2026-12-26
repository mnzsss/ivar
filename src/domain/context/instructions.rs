//! Syntax for stand-alone instruction file imports.

pub(crate) fn import_path(line: &str) -> Option<&str> {
    line.trim()
        .strip_prefix('@')
        .filter(|path| !path.is_empty() && !path.contains(char::is_whitespace))
}
