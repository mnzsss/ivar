//! `ivar context capture on|off|status`: a hall-wide capture proxy (ADR-0019).
//!
//! `on` detaches `ivar context capture serve`, which owns the token and the
//! state file, then points `env.ANTHROPIC_BASE_URL` in the hall's
//! `.claude/settings.local.json` at it. `off` undoes only what ivar wrote.
//! This module opens no socket itself: serving goes through
//! [`crate::store::captures::serve_proxy`].

use std::io;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::action::session::request_capture;
use crate::action::{Ctx, discover_hall};
use crate::domain::name::SessionId;
use crate::domain::session::rfc3339_now;
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::infra::fs;
use crate::infra::json;
use crate::infra::proc;
use crate::store::capture_proxy_state::{self, ProxyState};
use crate::store::layout::Layout;
use crate::store::local_overlay;

/// The schema name of `--json`.
pub const SCHEMA: &str = "ivar.context.capture/1";

const KEY: &str = "ANTHROPIC_BASE_URL";
const START_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize)]
pub struct CaptureReport {
    pub schema: &'static str,
    /// `running`, `down` or `off`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// The URL with its token redacted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub already_running: bool,
    pub stopped: bool,
}

impl CaptureReport {
    fn new(state: &'static str, proxy: Option<&ProxyState>) -> Self {
        Self {
            schema: SCHEMA,
            state,
            proxy_id: proxy.map(|p| p.proxy_id.clone()),
            started_at: proxy.map(|p| p.started_at.clone()),
            base_url: proxy.map(|p| redact(p.port)),
            already_running: false,
            stopped: false,
        }
    }
}

impl WriteHuman for CaptureReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        match (self.state, self.stopped, self.already_running) {
            ("running", _, true) => writeln!(w, "Capture proxy already running.")?,
            ("running", _, false) => writeln!(w, "Capture proxy running.")?,
            ("down", ..) => writeln!(w, "Capture proxy is down.")?,
            (_, true, _) => writeln!(w, "Capture proxy stopped.")?,
            _ => writeln!(w, "Capture proxy is off.")?,
        }
        if let Some(id) = &self.proxy_id {
            writeln!(w, "  proxy_id:   {id}")?;
        }
        if let Some(at) = &self.started_at {
            writeln!(w, "  started_at: {at}")?;
        }
        if let Some(url) = &self.base_url {
            writeln!(w, "  base_url:   {url}")?;
        }
        Ok(())
    }
}

fn redact(port: u16) -> String {
    format!("http://127.0.0.1:{port}/<redacted>")
}

/// The CLI entry of `capture on`.
pub fn run_on(ctx: &Ctx) -> Outcome<CaptureReport> {
    on(&discover_hall(ctx)?)
}

/// The CLI entry of `capture off`.
pub fn run_off(ctx: &Ctx) -> Outcome<CaptureReport> {
    off(&discover_hall(ctx)?)
}

/// The CLI entry of `capture status`.
pub fn run_status(ctx: &Ctx) -> Outcome<CaptureReport> {
    status(&discover_hall(ctx)?)
}

fn settings_local(layout: &Layout) -> Utf8PathBuf {
    layout.root().join(".claude/settings.local.json")
}

/// A JSON object file, `None` when absent. Anything else is refused.
fn read_object(path: &Utf8Path) -> Result<Option<Map<String, Value>>, Failure> {
    let Some(text) = fs::read_text(path)? else {
        return Ok(None);
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(map)) => Ok(Some(map)),
        _ => Err(Failure::blocked(
            "context.capture_settings_unreadable",
            format!("{path} is not a JSON object"),
        )
        .fix(FixAction::safe(
            "context.capture_fix_settings",
            "Fix or remove the file, then run `ivar context capture on` again.",
        ))),
    }
}

fn base_url_in(map: &Map<String, Value>) -> Option<String> {
    map.get("env")?
        .get(KEY)?
        .as_str()
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// `env.ANTHROPIC_BASE_URL` of the hall's `.claude/settings.local.json`.
///
/// # Errors
///
/// A blocked [`Failure`] when the file exists and is not a JSON object.
pub(crate) fn settings_base_url(layout: &Layout) -> Result<Option<String>, Failure> {
    Ok(read_object(&settings_local(layout))?.and_then(|map| base_url_in(&map)))
}

fn write_object(path: &Utf8Path, map: Map<String, Value>) -> Result<(), Failure> {
    json::write_canonical(path, &Value::Object(map)).map_err(|e| {
        Failure::failed(
            "context.capture_settings_write_failed",
            format!("could not write {path}: {e}"),
        )
    })
}

fn set_base_url(layout: &Layout, url: &str) -> Result<(), Failure> {
    let path = settings_local(layout);
    let mut map = read_object(&path)?.unwrap_or_default();
    let env = map
        .entry("env")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(env) = env.as_object_mut() else {
        return Err(Failure::blocked(
            "context.capture_settings_unreadable",
            format!("`env` in {path} is not a JSON object"),
        ));
    };
    env.insert(KEY.to_owned(), Value::String(url.to_owned()));
    write_object(&path, map)
}

/// Remove the key when it is still `expected`; `Ok(false)` when it was something else.
fn clear_base_url(layout: &Layout, expected: &str) -> Result<bool, Failure> {
    let path = settings_local(layout);
    let Some(mut map) = read_object(&path)? else {
        return Ok(true);
    };
    let Some(current) = base_url_in(&map) else {
        return Ok(true);
    };
    if current != expected {
        return Ok(false);
    }
    if let Some(env) = map.get_mut("env").and_then(Value::as_object_mut) {
        env.remove(KEY);
        if env.is_empty() {
            map.remove("env");
        }
    }
    write_object(&path, map)?;
    Ok(true)
}

/// The port of a URL of the shape `on` writes: loopback, then the 64-hex token
/// of [`request_capture::new_token`]. A gateway of the user's does not look so.
fn ivar_url_port(url: &str) -> Option<u16> {
    let (port, token) = url.strip_prefix("http://127.0.0.1:")?.split_once('/')?;
    let hex = token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit());
    hex.then(|| port.parse().ok()).flatten()
}

/// Whether `url` is one ivar wrote whose port nothing listens on: what a proxy
/// ivar started and lost leaves behind in the settings.
pub(crate) fn is_dead_ivar_url(url: &str) -> bool {
    use std::net::{SocketAddr, TcpStream};
    let Some(port) = ivar_url_port(url) else {
        return false;
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_err()
}

/// Send SIGTERM (then SIGKILL) and wait for the process to exit.
///
/// Without a recorded start time the pid may belong to an unrelated process
/// by now, so nothing is signalled.
fn terminate(pid: u32, start: Option<&str>) -> Result<(), String> {
    if start.is_none() {
        return Err(format!(
            "the start time of process {pid} was not recorded, so it is not signalled"
        ));
    }
    let signal = |name: &str| {
        proc::capture(&proc::Command::new("kill").args([name, &pid.to_string()]))
            .map_err(|e| format!("could not run kill: {e}"))
            .map(|out| out.success())
    };
    let wait = |limit: Duration| {
        let deadline = Instant::now() + limit;
        while proc::is_alive(pid, start) {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        true
    };
    if !proc::is_alive(pid, start) {
        return Ok(());
    }
    if !signal("-TERM")? && proc::is_alive(pid, start) {
        return Err(format!("kill -TERM {pid} failed"));
    }
    if wait(Duration::from_secs(3)) {
        return Ok(());
    }
    signal("-KILL")?;
    if wait(Duration::from_secs(2)) {
        Ok(())
    } else {
        Err(format!("process {pid} did not exit"))
    }
}

/// Where a foreign base URL is already set, if anywhere.
fn foreign_base_url(layout: &Layout) -> Result<Option<String>, Failure> {
    let mut places: Vec<Utf8PathBuf> = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        places.push(Utf8PathBuf::from(home).join(".claude/settings.json"));
    }
    places.push(layout.root().join(".claude/settings.json"));
    places.push(settings_local(layout));
    for path in places {
        // An unreadable file may set a URL, so it blocks rather than passes.
        let Some(url) = read_object(&path)?.and_then(|m| base_url_in(&m)) else {
            continue;
        };
        // The hall's own file may hold what an earlier `on` wrote.
        if path == settings_local(layout) && ivar_url_port(&url).is_some() {
            continue;
        }
        return Ok(Some(path.to_string()));
    }
    Ok(std::env::var(KEY)
        .ok()
        .filter(|v| !v.is_empty())
        .map(|_| "the environment of ivar".to_owned()))
}

/// Start the proxy and point the hall's Claude Code at it.
///
/// # Errors
///
/// Blocked with `context.capture_not_enabled` or `context.capture_base_url_set`;
/// failed with `context.capture_start_failed`.
pub fn on(layout: &Layout) -> Outcome<CaptureReport> {
    if !local_overlay::read_request_capture(layout)?.enabled {
        return Err(Failure::blocked(
            "context.capture_not_enabled",
            "request capture is not enabled in .ivar/local.json",
        )
        .fix(FixAction::safe(
            "context.capture_enable",
            r#"Put {"context":{"capture":{"enabled":true}}} in .ivar/local.json."#,
        )));
    }
    if let Some(state) = capture_proxy_state::read(layout)? {
        if state.is_alive() {
            let mut report = CaptureReport::new("running", Some(&state));
            report.already_running = true;
            return Ok(Report::new(report));
        }
        clear_base_url(layout, &state.base_url)?;
        capture_proxy_state::remove(layout)?;
    }
    if let Some(place) = foreign_base_url(layout)? {
        return Err(Failure::blocked(
            "context.capture_base_url_set",
            format!("ANTHROPIC_BASE_URL is already set in {place}"),
        )
        .fix(FixAction::safe(
            "context.capture_unset_base_url",
            "Unset ANTHROPIC_BASE_URL there, then run `ivar context capture on` again.",
        )));
    }

    let start_failed = |what: String| {
        Failure::failed("context.capture_start_failed", what).fix(FixAction::safe(
            "context.capture_start_log",
            format!("See {} for the proxy's output.", layout.capture_proxy_log()),
        ))
    };
    let proxy_id = uuid::Uuid::new_v4().to_string();
    let program = crate::action::memory::hall_sync::ivar_program()
        .ok_or_else(|| start_failed("could not find the ivar binary".to_owned()))?;
    let command = proc::Command::new(program)
        .args(["context", "capture", "serve", "--proxy-id", &proxy_id])
        .cwd(layout.root());
    let log = layout.capture_proxy_log();
    if let Some(parent) = log.parent() {
        fs::ensure_dir(parent)?;
    }
    proc::detach_to_log(&command, &log)
        .map_err(|e| start_failed(format!("could not start the proxy: {e}")))?;

    let deadline = Instant::now() + START_TIMEOUT;
    let state = loop {
        if let Ok(Some(state)) = capture_proxy_state::read(layout)
            && state.proxy_id == proxy_id
        {
            break state;
        }
        if Instant::now() >= deadline {
            // The proxy may have announced itself after the last read.
            if let Ok(Some(state)) = capture_proxy_state::read(layout)
                && state.proxy_id == proxy_id
            {
                let _ = terminate(state.pid, state.pid_start.as_deref());
                let _ = capture_proxy_state::remove(layout);
            }
            return Err(start_failed(
                "the proxy did not report a port within 5 seconds".to_owned(),
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if let Err(failure) = set_base_url(layout, &state.base_url) {
        let _ = terminate(state.pid, state.pid_start.as_deref());
        let _ = capture_proxy_state::remove(layout);
        return Err(failure);
    }
    Ok(Report::new(CaptureReport::new("running", Some(&state))))
}

/// Stop the proxy and remove the base URL ivar wrote.
///
/// # Errors
///
/// A [`Failure`] when the settings file cannot be rewritten or the state removed.
pub fn off(layout: &Layout) -> Outcome<CaptureReport> {
    let Some(state) = capture_proxy_state::read(layout)? else {
        return Ok(Report::new(CaptureReport::new("off", None)));
    };
    let mut warnings = Vec::new();
    if state.pid_start.is_none() {
        warnings.push(Warning::new(
            "context.capture_proxy_not_signalled",
            layout.capture_proxy_state().into_string(),
            format!(
                "the start time of process {} was not recorded; it was not signalled and may still run",
                state.pid
            ),
        ));
    } else if let Err(what) = terminate(state.pid, state.pid_start.as_deref()) {
        return Err(Failure::failed(
            "context.capture_stop_failed",
            format!("could not stop the capture proxy: {what}"),
        ));
    }
    if !clear_base_url(layout, &state.base_url)? {
        warnings.push(Warning::new(
            "context.capture_base_url_changed",
            settings_local(layout).into_string(),
            "env.ANTHROPIC_BASE_URL is not the value ivar wrote; left as it is",
        ));
    }
    capture_proxy_state::remove(layout)?;
    let mut value = CaptureReport::new("off", Some(&state));
    value.stopped = true;
    let mut report = Report::new(value);
    for warning in warnings {
        report.warn(warning);
    }
    Ok(report)
}

/// Whether the proxy is `running`, `down` or `off`.
///
/// # Errors
///
/// A [`Failure`] when the state file cannot be read.
pub fn status(layout: &Layout) -> Outcome<CaptureReport> {
    let report = match capture_proxy_state::read(layout)? {
        None => CaptureReport::new("off", None),
        Some(state) if state.is_alive() => CaptureReport::new("running", Some(&state)),
        Some(state) => CaptureReport::new("down", Some(&state)),
    };
    let mut out = Report::new(report);
    // A proxy lost to a crash leaves the settings pointing at a dead port.
    if out.value.state == "down"
        && let Some(state) = capture_proxy_state::read(layout)?
        && read_object(&settings_local(layout))?
            .and_then(|m| base_url_in(&m))
            .is_some_and(|url| url == state.base_url)
    {
        out.warn(Warning::new(
            "context.capture_settings_stale",
            settings_local(layout).into_string(),
            "the settings point at a proxy that is down; run `ivar context capture off`",
        ));
    }
    Ok(out)
}

/// The detached proxy: bind, write the state, serve until killed.
///
/// # Errors
///
/// A [`Failure`] when the id is not a UUID, no port can be bound, the state
/// cannot be written or the listener cannot start.
pub fn serve(ctx: &Ctx, proxy_id: &str) -> Result<(), Failure> {
    use crate::infra::capture_proxy::Upstream;

    let layout = discover_hall(ctx)?;
    let session = SessionId::new(proxy_id)?;
    let bound = request_capture::bind()?;
    let token = request_capture::new_token();
    let port = bound.local_addr().port();
    let pid = std::process::id();
    let state = ProxyState {
        proxy_id: proxy_id.to_owned(),
        pid,
        pid_start: proc::start_time(pid),
        port,
        base_url: format!("http://127.0.0.1:{port}/{token}"),
        started_at: rfc3339_now(),
    };
    // Listen before announcing: `on` trusts the state file.
    let _proxy = crate::store::captures::serve_proxy(
        layout.clone(),
        session,
        bound,
        Upstream::Anthropic,
        token,
    )
    .map_err(|e| {
        Failure::failed(
            "context.capture_start_failed",
            format!("could not start the capture proxy: {e}"),
        )
    })?;
    capture_proxy_state::write(&layout, &state)?;
    // SIGTERM ends the process; `off` waits for that, then removes the state.
    // After a crash `on` clears what is left and `status` warns about it.
    loop {
        std::thread::park();
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/capture.rs"]
mod tests;
