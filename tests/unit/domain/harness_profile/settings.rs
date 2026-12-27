use super::*;

const OID: &str = "0123456789012345678901234567890123456789";

fn slot() -> Slot {
    Slot {
        command: ("sh '/s/".to_owned(), "/hook.sh'".to_owned()),
        script: ("/s/".to_owned(), "/hook.sh".to_owned()),
    }
}

fn managed() -> Vec<u8> {
    format!(r#"{{"hooks":[{{"command":"sh '/s/{OID}/hook.sh'","type":"command"}}]}}"#).into_bytes()
}

#[test]
fn registers_the_first_handler_beside_a_different_one() -> Result<(), &'static str> {
    let local =
        br#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo local"}]}]}}"#;
    for document in [None, Some(local.as_slice())] {
        assert_eq!(hook(document, &slot())?, None);
        let installed = set_hook(document, &slot(), Some(&managed()))?;
        assert_eq!(hook(Some(&installed), &slot())?, Some(managed()));
        let removed = set_hook(Some(&installed), &slot(), None)?;
        assert_eq!(json(Some(&removed))?, json(document)?);
    }
    Ok(())
}

#[test]
fn refuses_duplicate_colliding_and_incompatible_registrations() {
    let handler = format!(r#"{{"command":"sh '/s/{OID}/hook.sh'"}}"#);
    for commands in [
        format!("{handler},{handler}"),
        format!(r#"{{"command":"/s/{OID}/hook.sh"}}"#),
        format!(r#"{{"command":"bash \"/s/{OID}/hook.sh\" --x"}}"#),
    ] {
        let document = format!(r#"{{"hooks":{{"SessionStart":[{{"hooks":[{commands}]}}]}}}}"#);
        assert!(
            hook(Some(document.as_bytes()), &slot()).is_err(),
            "{document}"
        );
    }
    for document in [
        "[]",
        "{",
        r#"{"hooks":[]}"#,
        r#"{"hooks":{"SessionStart":[1]}}"#,
    ] {
        assert!(
            hook(Some(document.as_bytes()), &slot()).is_err(),
            "{document}"
        );
    }
    let inline =
        format!("[[hooks.SessionStart]]\nhooks = [{{ command = \"sh /s/{OID}/hook.sh\" }}]\n");
    assert!(inline_hook_collides(Some(inline.as_bytes()), &slot()).is_err());
    assert!(inline_hook_collides(Some(b"model = 'x'"), &slot()).is_ok());
}

#[test]
fn owns_only_the_model_key() -> Result<(), &'static str> {
    let toml = b"# kept\nmodel = 'old' # why\n[other]\nvalue = 7\n";
    let edited = set_model(Format::Toml, Some(toml), Some("new"))?;
    assert_eq!(
        String::from_utf8_lossy(&edited),
        "# kept\nmodel = \"new\" # why\n[other]\nvalue = 7\n"
    );
    assert_eq!(model(Format::Toml, Some(&edited))?.as_deref(), Some("new"));
    let edited = set_model(Format::Json, Some(br#"{"key":"kept"}"#), Some("new"))?;
    assert_eq!(model(Format::Json, Some(&edited))?.as_deref(), Some("new"));
    assert!(String::from_utf8_lossy(&edited).contains(r#""key": "kept""#));
    assert!(model(Format::Json, Some(br#"{"model":1}"#)).is_err());
    assert!(model(Format::Toml, Some(b"model = [")).is_err());
    Ok(())
}
