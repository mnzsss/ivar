//! Shell commands that name a default checkout through the home, an option, a
//! variable or a substitution.

use super::*;

const REPO: &str = ".ivar/repos/api/main";

/// A hall inside a home, and a way to ask the guard about a command there.
struct Setup {
    _guard: tempfile::TempDir,
    root: Utf8PathBuf,
    home: Utf8PathBuf,
    hall: String,
}

fn setup() -> Setup {
    let (guard, root) = hall_with_promoted_feature();
    let home = root.parent().unwrap().to_owned();
    let hall = root.file_name().unwrap().to_owned();
    Setup {
        _guard: guard,
        root,
        home,
        hall,
    }
}

impl Setup {
    fn denied(&self, command: &str) -> bool {
        self.denied_with(command, Some(&self.home))
    }

    fn denied_with(&self, command: &str, home: Option<&Utf8Path>) -> bool {
        let payload = serde_json::json!({
            "tool_name": "Bash",
            "tool_input": { "command": command },
            "cwd": self.root,
        });
        let evaluation =
            super::super::evaluate(Provider::ClaudeCode, &payload.to_string(), None, home).unwrap();
        matches!(evaluation.decision, GuardDecision::Deny { .. })
    }

    /// The checkout path from the home, as `<hall>/.ivar/repos/api/main/<tail>`.
    fn under_home(&self, tail: &str) -> String {
        format!("{}/{REPO}/{tail}", self.hall)
    }
}

/// The four ways to start a path at the home, with the path after it.
fn home_forms(path: &str) -> [String; 4] {
    [
        format!("~/{path}"),
        format!("$HOME/{path}"),
        format!("\"$HOME\"/{path}"),
        format!("\"${{HOME}}/{path}\""),
    ]
}

#[test]
fn a_checkout_named_from_the_home_is_seen() {
    let s = setup();
    for form in home_forms(&s.under_home("README.md")) {
        for command in [
            format!("rm {form}"),
            format!("echo x > {form}"),
            format!("git -C {form} commit -m x"),
            format!("{form} --fix"),
        ] {
            assert!(s.denied(&command), "{command}");
        }
    }
    for form in home_forms(&s.under_home("")) {
        let command = format!("cd {form} && touch x");
        assert!(s.denied(&command), "{command}");
    }
    assert!(s.denied(&format!("cd ~/{}/{REPO} && touch x", s.hall)));
}

#[test]
fn a_checkout_glued_to_an_option_or_a_variable_is_seen() {
    let s = setup();
    for path in [
        format!("{REPO}/x"),
        format!("~/{}", s.under_home("x")),
        format!("$HOME/{}", s.under_home("x")),
    ] {
        for command in [
            format!("git diff --output={path}"),
            format!("git --git-dir={path}/.git commit -m x"),
            format!("cp a --target-directory={path}"),
            format!("GIT_DIR={path}/.git git commit -m x"),
            format!("dd if=a of={path}"),
        ] {
            assert!(s.denied(&command), "{command}");
        }
    }
}

#[test]
fn a_checkout_glued_to_a_substitution_is_seen() {
    let s = setup();
    let home_path = format!("~/{}", s.under_home("script/build.sh"));
    for command in [
        format!("echo $({REPO}/script/build.sh)"),
        format!("echo `{REPO}/script/build.sh`"),
        format!("echo $({home_path})"),
        format!("echo $({home_path} arg)"),
        format!("OUT=$(<{home_path})"),
        format!("echo $(echo x >{home_path})"),
        format!("echo $(\"$HOME\"/{})", s.under_home("script/build.sh")),
        format!("echo $(cat {REPO}/VERSION)"),
        format!("echo $(cat ~/{})", s.under_home("VERSION")),
        format!("for f in a; do cat ~/{}; done", s.under_home("VERSION")),
        format!("echo $(cat {REPO}/VERSION; echo $(x))"),
        format!("echo $(touch {REPO}/x; echo `y`)"),
    ] {
        assert!(s.denied(&command), "{command}");
    }
}

#[test]
fn an_option_of_cd_does_not_hide_the_folder() {
    let s = setup();
    for command in [
        format!("cd -P {REPO} && touch x"),
        format!("cd -- {REPO} && touch x"),
        format!("cd -L -- {REPO} && touch x"),
        format!("cd -P ~/{}/{REPO} && touch x", s.hall),
    ] {
        assert!(s.denied(&command), "{command}");
    }
    assert!(!s.denied("cd - && touch x"));
    assert!(!s.denied("cd && touch x"));
}

#[test]
fn what_only_reads_a_checkout_named_from_the_home_passes() {
    let s = setup();
    for form in home_forms(&s.under_home("README.md")) {
        let command = format!("cat {form}");
        assert!(!s.denied(&command), "{command}");
    }
    for form in home_forms(&s.under_home("")) {
        let command = format!("cd {form} && git status --short");
        assert!(!s.denied(&command), "{command}");
        let command = format!("git clone {form} /tmp/x");
        assert!(!s.denied(&command), "{command}");
        let command = format!("git clone url {form}sub");
        assert!(s.denied(&command), "{command}");
    }
    assert!(s.denied(&format!("git clone url ~/{}", s.under_home("sub"))));
    assert!(!s.denied("rm ~/elsewhere/file"));
    assert!(!s.denied("rm $HOME/elsewhere/file"));
}

#[test]
fn a_word_that_only_looks_like_the_home_is_left_alone() {
    let s = setup();
    let tail = format!("{}/{REPO}/README.md", s.hall);
    for command in [
        format!("rm $HOMEBREW/{tail}"),
        format!("rm ~ana/{tail}"),
        format!("rm ${{HOMEBREW}}/{tail}"),
    ] {
        assert!(!s.denied(&command), "{command}");
    }
}

#[test]
fn a_path_that_is_only_kept_passes() {
    let s = setup();
    for keeper in ["export", "local", "declare", "typeset", "readonly", "alias"] {
        for path in [REPO.to_owned(), format!("~/{}", s.under_home(""))] {
            let command = format!("{keeper} R={path}");
            assert!(!s.denied(&command), "{command}");
        }
    }
    let heredoc = format!("cat <<EOF\nBIN={REPO}/x\nmore\nEOF");
    assert!(!s.denied(&heredoc), "{heredoc}");
}

#[test]
fn without_a_home_the_answer_is_the_one_of_before() {
    let s = setup();
    let from_home = format!("rm ~/{}", s.under_home("README.md"));
    assert!(!s.denied_with(&from_home, None));
    assert!(s.denied_with(&format!("rm {REPO}/README.md"), None));
}
