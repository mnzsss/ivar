//! HTTP/1.1 framing for the opt-in loopback capture proxy.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;

use ureq::http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, Uri};

pub(super) const MAX_REQUEST_BODY: u64 = 32 * 1024 * 1024;
pub(super) const MAX_CAPTURE_RESPONSE: usize = 8 * 1024 * 1024;

pub(super) fn read_request(client: &mut TcpStream) -> Result<Request<Vec<u8>>, StatusCode> {
    let mut reader = BufReader::new(client);
    let bad = StatusCode::BAD_REQUEST;
    let mut line = read_line(&mut reader).map_err(|_| bad)?;
    let mut fields = line.split(|byte| *byte == b' ');
    let method = fields
        .next()
        .and_then(|part| Method::from_bytes(part).ok())
        .ok_or(bad)?;
    let target = fields
        .next()
        .filter(|part| part.starts_with(b"/"))
        .ok_or(bad)?;
    let uri = Uri::try_from(target).map_err(|_| bad)?;
    if fields.next() != Some(b"HTTP/1.1") || fields.next().is_some() || uri.authority().is_some() {
        return Err(bad);
    }

    let mut headers = HeaderMap::new();
    let mut size = line.len();
    loop {
        line = read_line(&mut reader).map_err(|_| bad)?;
        size += line.len() + 2;
        if size > 64 * 1024 {
            return Err(StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE);
        }
        if line.is_empty() {
            break;
        }
        let colon = line.iter().position(|byte| *byte == b':').ok_or(bad)?;
        let (name, value) = line.split_at(colon);
        let name = HeaderName::from_bytes(name).map_err(|_| bad)?;
        let value =
            HeaderValue::from_bytes(value.get(1..).ok_or(bad)?.trim_ascii()).map_err(|_| bad)?;
        headers.append(name, value);
    }
    if headers
        .get_all("upgrade")
        .iter()
        .flat_map(|value| value.as_bytes().split(|byte| *byte == b','))
        .any(|protocol| protocol.trim_ascii().eq_ignore_ascii_case(b"websocket"))
    {
        return Err(StatusCode::NOT_IMPLEMENTED);
    }

    let transfer = headers.get_all("transfer-encoding");
    let length = headers.get_all("content-length");
    let chunked = transfer.iter().next().is_some();
    if transfer.iter().count() > 1
        || length.iter().count() > 1
        || (chunked && length.iter().next().is_some())
        || (chunked
            && !transfer
                .iter()
                .next()
                .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"chunked")))
    {
        return Err(bad);
    }
    let length = length
        .iter()
        .next()
        .map(|value| {
            let value = value.to_str().map_err(|_| bad)?;
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(bad);
            }
            value
                .parse::<u64>()
                .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)
        })
        .transpose()?
        .unwrap_or(0);
    if length > MAX_REQUEST_BODY {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if let Some(expect) = headers.get("expect") {
        if !expect.as_bytes().eq_ignore_ascii_case(b"100-continue") {
            return Err(StatusCode::EXPECTATION_FAILED);
        }
        reader
            .get_mut()
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .map_err(|_| bad)?;
    }

    let mut body = Vec::new();
    if chunked {
        read_chunks(&mut reader, &mut body)?;
    } else {
        read_bytes(&mut reader, &mut body, length).map_err(|_| bad)?;
    }
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .body(body)
        .map_err(|_| bad)?;
    *request.headers_mut() = headers;
    Ok(request)
}

fn read_line(reader: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    reader.take(64 * 1024).read_until(b'\n', &mut line)?;
    if !line.ends_with(b"\r\n") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid HTTP line",
        ));
    }
    line.truncate(line.len() - 2);
    Ok(line)
}

fn read_bytes(reader: &mut impl Read, body: &mut Vec<u8>, size: u64) -> io::Result<()> {
    if reader.take(size).read_to_end(body)? as u64 != size {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

fn read_chunks(reader: &mut impl BufRead, body: &mut Vec<u8>) -> Result<(), StatusCode> {
    let bad = StatusCode::BAD_REQUEST;
    let mut remaining = MAX_REQUEST_BODY;
    loop {
        let line = read_line(reader).map_err(|_| bad)?;
        let size = line.split(|byte| *byte == b';').next().ok_or(bad)?;
        if size.is_empty() || !size.iter().all(u8::is_ascii_hexdigit) {
            return Err(bad);
        }
        let size = u64::from_str_radix(std::str::from_utf8(size).map_err(|_| bad)?, 16)
            .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?;
        remaining = remaining
            .checked_sub(size)
            .ok_or(StatusCode::PAYLOAD_TOO_LARGE)?;
        if size == 0 {
            while !read_line(reader).map_err(|_| bad)?.is_empty() {}
            return Ok(());
        }
        read_bytes(reader, body, size).map_err(|_| bad)?;
        let mut end = [0; 2];
        reader.read_exact(&mut end).map_err(|_| bad)?;
        if &end != b"\r\n" {
            return Err(bad);
        }
    }
}

pub(super) fn end_to_end(headers: &HeaderMap) -> impl Iterator<Item = (&HeaderName, &HeaderValue)> {
    headers.iter().filter(move |(name, _)| {
        let name = name.as_str();
        !matches!(
            name,
            "connection" | "keep-alive" | "transfer-encoding" | "upgrade" | "te" | "trailer"
        ) && !name.starts_with("proxy-")
            && !headers.get_all("connection").iter().any(|value| {
                value
                    .as_bytes()
                    .split(|byte| *byte == b',')
                    .any(|part| part.trim_ascii().eq_ignore_ascii_case(name.as_bytes()))
            })
    })
}

pub(super) fn reply(client: &mut TcpStream, status: StatusCode) -> io::Result<()> {
    let reason = status.canonical_reason().unwrap_or_default();
    writeln!(
        client,
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{reason}",
        reason.len() + 1
    )
}

/// `404 Not Found` with no body: a request that does not carry the session token.
pub(super) fn reply_not_found(client: &mut TcpStream) -> io::Result<()> {
    write!(
        client,
        "HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    )
}

/// Streams the response and returns whether the capture fit within its limit.
pub(super) fn write_response(
    client: &mut TcpStream,
    method: &Method,
    response: &mut Response<ureq::Body>,
    mut capture: Option<&mut Vec<u8>>,
) -> io::Result<bool> {
    let status = response.status();
    let has_body = !status.is_informational()
        && !matches!(status.as_u16(), 204 | 304)
        && method != Method::HEAD;
    let mut chunked = has_body;
    let mut head = Vec::new();
    write!(head, "HTTP/1.1 {status}\r\nConnection: close\r\n")?;
    for (name, value) in end_to_end(response.headers()) {
        if name == "content-length" {
            chunked = false;
        }
        write!(head, "{name}: ")?;
        head.extend_from_slice(value.as_bytes());
        head.extend_from_slice(b"\r\n");
    }
    if chunked {
        head.extend_from_slice(b"Transfer-Encoding: chunked\r\n");
    }
    head.extend_from_slice(b"\r\n");
    client.write_all(&head)?;
    if !has_body {
        return Ok(true);
    }

    let mut reader = response.body_mut().as_reader();
    let mut buffer = [0; 8192];
    let mut complete = true;
    loop {
        let size = reader.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        let bytes = buffer.get(..size).ok_or(io::ErrorKind::InvalidData)?;
        if chunked {
            write!(client, "{size:x}\r\n")?;
        }
        let mut pending = bytes;
        while !pending.is_empty() {
            let written = match client.write(pending) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                result => result?,
            };
            let (sent, rest) = pending.split_at(written);
            if let Some(capture) = capture.as_deref_mut() {
                let retained = sent
                    .len()
                    .min(MAX_CAPTURE_RESPONSE.saturating_sub(capture.len()));
                capture.extend_from_slice(sent.split_at(retained).0);
                complete &= retained == sent.len();
            }
            pending = rest;
        }
        if chunked {
            client.write_all(b"\r\n")?;
        }
    }
    if chunked {
        client.write_all(b"0\r\n\r\n")?;
    }
    Ok(complete)
}
