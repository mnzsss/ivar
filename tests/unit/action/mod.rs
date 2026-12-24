#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rstest::rstest;

use super::*;

#[rstest]
#[case::passes_an_absolute_path_through_unchanged("/elsewhere", "/elsewhere")]
#[case::joins_a_relative_path_onto_cwd("child", "/somewhere/child")]
#[case::treats_dot_as_cwd_itself(".", "/somewhere/.")]
fn resolve_is_relative_to_cwd(#[case] path: &str, #[case] expected: &str) {
    let ctx = Ctx::new("/somewhere");
    assert_eq!(
        ctx.resolve(Utf8Path::new(path)),
        Utf8PathBuf::from(expected)
    );
}

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn an_empty_ref_is_looked_up_as_the_default_branch() {
    fn default_branch_only(repo: &str, named: &str) -> Result<String, Failure> {
        assert_eq!((repo, named), ("acme/toolkit", "HEAD"));
        Ok(COMMIT.to_owned())
    }
    let ctx = Ctx::new("/somewhere").with_commit_resolver(default_branch_only);

    assert_eq!(ctx.resolve_commit("acme/toolkit", "").unwrap(), COMMIT);
}

#[test]
fn an_answer_that_is_not_a_commit_is_refused() {
    fn a_path(_: &str, _: &str) -> Result<String, Failure> {
        Ok("../../elsewhere".to_owned())
    }
    let ctx = Ctx::new("/somewhere").with_commit_resolver(a_path);

    let error = ctx.resolve_commit("acme/toolkit", "main").unwrap_err();

    assert_eq!(error.code, "github.commit_invalid");
}

#[rstest]
#[case::a_repository("acme/toolkit/../../user", "main", "github.invalid_repo")]
#[case::an_address("https://me:s3cr3t@host/kit", "main", "github.invalid_repo")]
#[case::a_ref("acme/toolkit", "../../../user", "github.invalid_ref")]
fn github_is_never_asked_for_what_leads_to_another_address(
    #[case] repo: &str,
    #[case] git_ref: &str,
    #[case] code: &str,
) {
    fn no_download(_: &str, _: &str) -> Result<Vec<u8>, Failure> {
        panic!("a download was asked for")
    }
    fn no_lookup(_: &str, _: &str) -> Result<String, Failure> {
        panic!("a commit was asked for")
    }
    let ctx = Ctx::new("/somewhere")
        .with_tarball_fetcher(no_download)
        .with_commit_resolver(no_lookup);

    for refused in [
        ctx.fetch_tarball(repo, git_ref).unwrap_err(),
        ctx.resolve_commit(repo, git_ref).unwrap_err(),
    ] {
        assert_eq!(refused.code, code);
        assert!(!refused.what.contains("s3cr3t"), "{}", refused.what);
    }
}

#[test]
fn a_context_knows_no_home_until_it_is_told_one() {
    assert_eq!(Ctx::new("/somewhere").home(), None);
}
