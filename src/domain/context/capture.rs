//! Render captured model exchanges for local inspection.

use std::fmt::Write as _;

use serde::Serialize;
use serde_json::Value;

use crate::domain::session::rfc3339_from_parts;

#[derive(Serialize)]
pub(crate) struct Metadata<'a> {
    pub schema_version: u8,
    pub provider: &'a str,
    pub upstream: &'a str,
    pub ivar_session_id: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub status: u16,
    pub header_names: &'a [String],
    pub complete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_request_id: Option<&'a str>,
}

#[derive(Serialize)]
pub(crate) struct Envelope<'a> {
    pub meta: Metadata<'a>,
    pub encoding: Option<&'a str>,
    pub decoded: bool,
    pub body: Option<Value>,
    pub body_text: Option<&'a str>,
    #[serde(skip)]
    request_text: Option<&'a str>,
}

impl<'a> Envelope<'a> {
    pub(crate) fn new(meta: Metadata<'a>, encoding: Option<&'a str>, request: &'a [u8]) -> Self {
        // The existing HTTP client exposes gzip decoding only for upstream
        // responses. Request encodings other than identity stay opaque.
        let decoded = encoding.is_none_or(|value| value.eq_ignore_ascii_case("identity"));
        let text = decoded.then(|| std::str::from_utf8(request).ok()).flatten();
        let body = text.and_then(|text| serde_json::from_str(text).ok());
        let body_text = if body.is_some() { None } else { text };
        Self {
            meta,
            encoding,
            decoded,
            body,
            body_text,
            request_text: text,
        }
    }

    pub(crate) fn markdown(
        &self,
        metadata_json: &str,
        response: &[u8],
    ) -> Result<String, serde_json::Error> {
        let mut out = format!("```json\n{metadata_json}\n```\n\n");
        let request = self.request_text.unwrap_or(if self.decoded {
            "Request body is not valid UTF-8."
        } else {
            "Request body encoding is unsupported."
        });
        section(&mut out, "request", request);

        let (system_fields, message_field) = if self.meta.provider == "anthropic" {
            (&["system"][..], "messages")
        } else {
            (&["instructions", "system"][..], "input")
        };
        let system = self
            .body
            .as_ref()
            .and_then(|body| system_fields.iter().find_map(|key| body.get(key)));
        render_field(&mut out, "system-prompt", system)?;
        render_field(
            &mut out,
            "tools",
            self.body.as_ref().and_then(|body| body.get("tools")),
        )?;
        render_field(
            &mut out,
            "messages",
            self.body.as_ref().and_then(|body| body.get(message_field)),
        )?;

        if let Ok(text) = std::str::from_utf8(response) {
            section(&mut out, "response", text);
        } else {
            let mut escaped = String::from("Response bytes (escaped):\n");
            escaped.extend(
                response
                    .iter()
                    .flat_map(|byte| std::ascii::escape_default(*byte))
                    .map(char::from),
            );
            section(&mut out, "response", &escaped);
        }
        Ok(out)
    }
}

fn render_field(
    out: &mut String,
    tag: &str,
    value: Option<&Value>,
) -> Result<(), serde_json::Error> {
    match value {
        Some(Value::String(text)) => section(out, tag, text),
        Some(value) => section(out, tag, &serde_json::to_string_pretty(value)?),
        None => section(out, tag, ""),
    }
    Ok(())
}

fn section(out: &mut String, tag: &str, contents: &str) {
    let _ = write!(out, "<{tag}>\n{contents}\n</{tag}>\n\n");
}

pub(crate) fn file_base(seconds: i64, millis: u32, sequence: u64) -> String {
    let iso = rfc3339_from_parts(seconds, millis * 1_000_000);
    let compact: String = iso
        .chars()
        .filter(|character| !matches!(character, '-' | ':'))
        .collect();
    let end = compact
        .split_once('.')
        .map_or(compact.as_str(), |(prefix, _)| prefix);
    format!("{end}.{millis:03}Z-{sequence:04}")
}
