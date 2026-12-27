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
    assert_eq!(
        String::from_utf8_lossy(&edited),
        r#"{"key":"kept","model":"new"}"#
    );
    assert!(model(Format::Json, Some(br#"{"model":1}"#)).is_err());
    assert!(model(Format::Toml, Some(b"model = [")).is_err());
    Ok(())
}

#[test]
fn json_edits_keep_the_order_and_layout_of_everything_else() -> Result<(), &'static str> {
    let original = "{\n    \"zeta\": [1, 2.50, \"\\u00e9\"],\n    \"model\": \"old\",\n    \"hooks\": {\n        \"Stop\": [],\n        \"SessionStart\": [\n            {\"matcher\": \"x\", \"hooks\": [{\"type\": \"command\", \"command\": \"echo local\"}]}\n        ]\n    },\n    \"alpha\": {\"b\": 1, \"a\": 2}\n}\n";
    let edited = set_model(Format::Json, Some(original.as_bytes()), Some("new"))?;
    assert_eq!(
        String::from_utf8_lossy(&edited),
        original.replace("\"old\"", "\"new\"")
    );

    let installed = set_hook(Some(original.as_bytes()), &slot(), Some(&managed()))?;
    assert_eq!(hook(Some(&installed), &slot())?, Some(managed()));
    let text = String::from_utf8_lossy(&installed);
    let (head, tail) = original.split_at(original.find("\n        ]").ok_or("array")?);
    assert!(text.starts_with(head), "{text}");
    assert!(text.ends_with(tail), "{text}");
    let removed = set_hook(Some(&installed), &slot(), None)?;
    assert_eq!(String::from_utf8_lossy(&removed), original);
    Ok(())
}

#[test]
fn json_members_are_added_and_removed_in_place() -> Result<(), &'static str> {
    for (original, added) in [
        ("{}\n", "{\n  \"model\": \"m\"\n}\n"),
        (r#"{"z":1,"a":2}"#, r#"{"z":1,"a":2,"model":"m"}"#),
        (
            "{\r\n\t\"z\": 1\r\n}",
            "{\r\n\t\"z\": 1,\r\n\t\"model\": \"m\"\r\n}",
        ),
    ] {
        let edited = set_model(Format::Json, Some(original.as_bytes()), Some("m"))?;
        assert_eq!(String::from_utf8_lossy(&edited), added);
        let restored = set_model(Format::Json, Some(&edited), None)?;
        assert_eq!(json(Some(&restored))?, json(Some(original.as_bytes()))?);
    }
    let first = br#"{"model":"m","z":1,"a":2}"#;
    let edited = set_model(Format::Json, Some(first), None)?;
    assert_eq!(String::from_utf8_lossy(&edited), r#"{"z":1,"a":2}"#);
    Ok(())
}
