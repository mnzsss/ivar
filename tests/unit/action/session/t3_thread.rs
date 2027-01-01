#![allow(clippy::unwrap_used)]

use super::*;
use crate::domain::name::{FeatureName, SessionId};
use camino::Utf8Path;

const ID: &str = "6f0c9d5f-0000-4000-8000-000000000014";

#[test]
fn a_feature_session_thread_is_titled_with_the_feature() {
    let id = SessionId::new(ID).unwrap();
    let feature = FeatureName::new("checkout").unwrap();
    let view = Utf8Path::new(
        "/hall/.ivar/features/checkout/sessions/6f0c9d5f-0000-4000-8000-000000000014",
    );

    let spec = thread_spec(&id, Some(&feature), view);

    assert_eq!(spec.title, "checkout");
    assert_eq!(
        spec.message,
        format!(
            "This thread works in ivar session {ID} (feature `checkout`).\n\
             Session path: {view}\n\
             Read {view}/CLAUDE.md first and follow it. Write only with absolute paths under the session path; the write guard resolves the session from the target path. Do not run `ivar session connect` or `ivar session start`. Another thread may already coordinate the run of this feature. Before you resume the run or dispatch a packet, run `ivar feature execute status checkout` and `ivar workflow writers checkout`. If there is an active run that this thread did not start, stop and ask the person who continues."
        )
    );
}

#[test]
fn a_discovery_session_thread_is_titled_with_the_short_id() {
    let id = SessionId::new(ID).unwrap();
    let view = Utf8Path::new("/hall/.ivar/sessions/6f0c9d5f-0000-4000-8000-000000000014");

    let spec = thread_spec(&id, None, view);

    assert_eq!(spec.title, "discovery 6f0c9d5f");
    assert!(spec.message.starts_with(&format!(
        "This thread works in ivar discovery session {ID}.\nSession path: {view}\n"
    )));
    assert!(!spec.message.contains("ivar session connect <"));
    assert!(spec.message.ends_with("or `ivar session start`."));
}

#[test]
fn detached_hint_quotes_the_message_and_title() {
    let spec = ThreadSpec {
        title: "it's".to_owned(),
        message: "a 'b'\nc".to_owned(),
    };

    let hint = detached_hint("/x/t3", Utf8Path::new("/my hall"), &spec);

    assert_eq!(
        hint,
        r"/x/t3 app '/my hall' && /x/t3 thread start --title 'it'\''s' -- '/my hall' 'a '\''b'\''
c'"
    );
}
