//! What `ivar mcp auth` says about this machine's client (`R-HONEST`): a
//! registration or a move is never an authentication, and a local
//! `client_id` never reaches the output.

use super::*;

fn outcome(preregistration: Preregistration) -> AuthOutcome {
    AuthOutcome {
        server: "figma".to_owned(),
        runs: vec![ProviderRun {
            provider: Provider::ClaudeCode,
            preregistration,
            auth_method: AuthMethod::InternalOAuthFlow,
            command: String::new(),
            authenticated: false,
            error: Some("the login was cancelled".to_owned()),
        }],
    }
}

fn human(preregistration: Preregistration) -> String {
    let mut out = Vec::new();
    outcome(preregistration).write_human(&mut out).unwrap();
    String::from_utf8(out).unwrap()
}

fn json(preregistration: Preregistration) -> serde_json::Value {
    serde_json::to_value(outcome(preregistration)).unwrap()["runs"][0]["preregistration"].clone()
}

#[test]
fn a_local_registration_says_so_without_its_client_id() {
    assert_eq!(
        human(Preregistration::RegisteredLocally),
        "[claude-code] registered a client for this machine for `figma`. A registration is \
         not an authentication.\n\
         [claude-code] failed to authenticate `figma`: the login was cancelled\n"
    );
    assert_eq!(
        json(Preregistration::RegisteredLocally),
        "registered_locally"
    );
}

#[test]
fn a_reused_local_client_is_not_reported_as_a_login() {
    assert_eq!(
        human(Preregistration::ReusedLocal),
        "[claude-code] reused this machine's client for `figma`.\n\
         [claude-code] failed to authenticate `figma`: the login was cancelled\n"
    );
    assert_eq!(json(Preregistration::ReusedLocal), "reused_local");
}

#[test]
fn a_migration_says_nothing_was_registered() {
    assert_eq!(
        human(Preregistration::Migrated),
        "[claude-code] moved the OAuth client of `figma` from ivar.json to this machine; \
         nothing was registered.\n\
         [claude-code] failed to authenticate `figma`: the login was cancelled\n"
    );
    assert_eq!(json(Preregistration::Migrated), "migrated");
}
