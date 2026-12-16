//! Percent-decoding of the callback request's path and query.

/// Percent-decode a query-string component: `%XX` → byte, `+` → space.
pub(super) fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes.get(i) {
            Some(b'+') => {
                out.push(b' ');
                i += 1;
            }
            Some(b'%') if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (
                    hex_val(*bytes.get(i + 1).unwrap_or(&0)),
                    hex_val(*bytes.get(i + 2).unwrap_or(&0)),
                ) {
                    out.push(hi * 16 + lo);
                    i += 3;
                } else if let Some(b) = bytes.get(i) {
                    out.push(*b);
                    i += 1;
                }
            }
            Some(b) => {
                out.push(*b);
                i += 1;
            }
            None => break,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
