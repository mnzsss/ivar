use super::*;

const CALL: &str =
    "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"x\"}}\n";

/// A sink holding the generations it is to report in turn and what it was given.
struct Sink {
    generations: Mutex<VecDeque<Option<Option<String>>>>,
    kept: Mutex<Vec<(Option<String>, HealthOutcome)>>,
}

impl Sink {
    fn steady() -> Self {
        Self::with(vec![Some(None); 8])
    }

    fn with(generations: Vec<Option<Option<String>>>) -> Self {
        Self {
            generations: Mutex::new(generations.into()),
            kept: Mutex::default(),
        }
    }

    fn kept(&self) -> Vec<HealthOutcome> {
        self.kept.lock().unwrap().iter().map(|(_, o)| *o).collect()
    }
}

impl HealthSink for Sink {
    fn generation(&self) -> Option<Option<String>> {
        self.generations.lock().unwrap().pop_front().flatten()
    }

    fn record(&self, generation: Option<String>, outcome: HealthOutcome) {
        self.kept.lock().unwrap().push((generation, outcome));
    }
}

fn run_with(input: &str, upstream: &Upstream, sink: &Sink) -> Vec<String> {
    let output = Output::default();
    serve_with_health(
        input.as_bytes(),
        output.clone(),
        upstream,
        &FakeTokens::valid(),
        "linear",
        Some(sink),
    )
    .unwrap();
    output.lines()
}

fn outcome_of(body: &'static str) -> Vec<HealthOutcome> {
    let upstream = Upstream::new(move |_| Ok(json_reply(body)));
    let sink = Sink::steady();
    run_with(CALL, &upstream, &sink);
    sink.kept()
}

#[test]
fn a_result_is_a_success_and_the_bytes_are_unchanged() {
    let body = r#"{"jsonrpc":"2.0","id":3,"result":{"content":[]}}"#;
    let upstream = Upstream::new(move |_| Ok(json_reply(body)));
    let sink = Sink::steady();

    let with = run_with(CALL, &upstream, &sink);
    let without = run(CALL, &upstream, &FakeTokens::valid());

    assert_eq!(with, without);
    assert_eq!(sink.kept(), [HealthOutcome::Success]);
}

#[test]
fn an_error_and_an_is_error_result_are_failures() {
    assert_eq!(
        outcome_of(r#"{"jsonrpc":"2.0","id":3,"error":{"code":-1,"message":"m"}}"#),
        [HealthOutcome::Failure]
    );
    assert_eq!(
        outcome_of(r#"{"jsonrpc":"2.0","id":3,"result":{"isError":true}}"#),
        [HealthOutcome::Failure]
    );
    assert_eq!(
        outcome_of(r#"{"jsonrpc":"2.0","id":3,"result":{"isError":false}}"#),
        [HealthOutcome::Success]
    );
}

#[test]
fn an_ambiguous_response_is_ignored() {
    for body in [
        r#"{"jsonrpc":"2.0","id":3}"#,
        r#"{"jsonrpc":"2.0","id":3,"result":{},"error":{"code":1}}"#,
        r#"{"jsonrpc":"2.0","id":3,"result":"text"}"#,
    ] {
        assert_eq!(outcome_of(body), [], "{body}");
    }
}

#[test]
fn only_the_first_terminal_response_counts() {
    let upstream = Upstream::new(|_| {
        Ok(reply(
            200,
            "text/event-stream",
            &format!(
                "data: {NOTE}\n\ndata: {}\n\ndata: {}\n\n",
                r#"{"jsonrpc":"2.0","id":3,"result":{}}"#,
                r#"{"jsonrpc":"2.0","id":3,"error":{"code":1,"message":"m"}}"#
            ),
        ))
    });
    let sink = Sink::steady();

    run_with(CALL, &upstream, &sink);

    assert_eq!(sink.kept(), [HealthOutcome::Success]);
}

#[test]
fn a_transport_error_and_a_silent_close_are_failures() {
    let upstream = Upstream::new(|_| Err(Failure::failed("x", "down")));
    let sink = Sink::steady();
    run_with(CALL, &upstream, &sink);
    assert_eq!(sink.kept(), [HealthOutcome::Failure]);

    let upstream = Upstream::new(|_| Ok(json_reply("not json")));
    let sink = Sink::steady();
    run_with(CALL, &upstream, &sink);
    assert_eq!(sink.kept(), [HealthOutcome::Failure]);

    let upstream = Upstream::new(|_| Ok(reply(500, "text/plain", "boom")));
    let sink = Sink::steady();
    run_with(CALL, &upstream, &sink);
    assert_eq!(sink.kept(), [HealthOutcome::Failure]);
}

#[test]
fn no_login_is_not_an_outcome_of_the_server() {
    let upstream = Upstream::new(|_| panic!("nothing is sent"));
    let sink = Sink::steady();
    let output = Output::default();

    serve_with_health(
        CALL.as_bytes(),
        output,
        &upstream,
        &FakeTokens::new(None, None),
        "linear",
        Some(&sink),
    )
    .unwrap();

    assert_eq!(sink.kept(), []);
}

#[test]
fn other_messages_are_ignored() {
    let upstream = Upstream::new(|_| Ok(json_reply(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#)));
    let sink = Sink::steady();
    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\"}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"tools/call\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"tools/call\"}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
    );

    run_with(input, &upstream, &sink);

    assert_eq!(sink.kept(), []);
}

#[test]
fn a_call_that_crossed_a_login_is_dropped() {
    let upstream = Upstream::new(|_| Ok(json_reply(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#)));
    let before = Some(Some("a".to_owned()));
    let after = Some(Some("b".to_owned()));
    let sink = Sink::with(vec![before.clone(), after]);
    run_with(CALL, &upstream, &sink);
    assert_eq!(sink.kept(), []);

    let sink = Sink::with(vec![before.clone(), None]);
    run_with(CALL, &upstream, &sink);
    assert_eq!(sink.kept(), []);

    let sink = Sink::with(vec![None, before]);
    run_with(CALL, &upstream, &sink);
    assert_eq!(sink.kept(), []);
}
