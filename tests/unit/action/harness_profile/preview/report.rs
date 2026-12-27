use super::*;

#[test]
fn escapes_only_what_could_drive_or_disguise_the_terminal() {
    assert_eq!(
        visible(r#"Say "hi" to 'them' in C:\dir, olá"#),
        r#"Say "hi" to 'them' in C:\dir, olá"#
    );
    assert_eq!(visible("a\u{1b}[2J\tb\u{202e}c"), r"a\u{1b}[2J\tb\u{202e}c");
}
