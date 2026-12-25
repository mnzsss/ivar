//! Credentials inside a git remote's address.
//!
//! `https://user:token@host/repo` and `https://token@host/repo` are addresses
//! git accepts, so a credential can reach any text that shows one. What a
//! program says when it fails is covered in [`crate::infra::proc`].

use std::sync::LazyLock;

use regex::{Captures, Regex};

/// What stands where a credential was.
const HIDDEN: &str = "***";

/// `scheme://userinfo@`, with the user info in its own group.
///
/// To git the server's name ends at the first `/`, so the user info is what is
/// before the last `@` ahead of it. With no `@` there, only a port (digits) can
/// follow `name:`; anything else is a password pasted with its `/` unescaped,
/// and it runs to the last `@` before a space. A name holds no `[`, which
/// leaves an IPv6 address and its port alone.
#[allow(clippy::expect_used)]
static USER_INFO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b([a-z][a-z0-9+.-]*)://(",
        r"[^/\s@]+(?:@[^/\s@]+)*",
        r"|[^/@:\[\s]*:[0-9]*[^0-9/@\s][^/@\s]*/\S*",
        r")@",
    ))
    .expect("a valid pattern")
});

fn is_http(scheme: &str) -> bool {
    scheme.to_ascii_lowercase().starts_with("http")
}

/// Whether `user_info` can hold a secret: always over HTTP, where a token may
/// stand alone, and elsewhere only with a password (`ssh://git@host` is a name).
fn is_secret(scheme: &str, user_info: &str) -> bool {
    is_http(scheme) || user_info.contains(':')
}

/// `text` with the credential of every address in it replaced by `***`.
#[must_use]
pub fn hide_credentials(text: &str) -> String {
    USER_INFO
        .replace_all(text, |found: &Captures<'_>| {
            let (scheme, user_info) = (&found[1], &found[2]);
            if is_secret(scheme, user_info) {
                format!("{scheme}://{HIDDEN}@")
            } else {
                found[0].to_owned()
            }
        })
        .into_owned()
}

/// `url` as a file others read may hold it. Over HTTP the whole user info goes;
/// elsewhere only the password, since `ssh://git@host` needs its user name.
#[must_use]
pub fn drop_credentials(url: &str) -> String {
    USER_INFO
        .replace(url, |found: &Captures<'_>| {
            let (scheme, user_info) = (&found[1], &found[2]);
            if is_http(scheme) {
                return format!("{scheme}://");
            }
            let user = user_info.split(':').next().unwrap_or_default();
            format!("{scheme}://{user}@")
        })
        .into_owned()
}

/// Whether `url` carries a credential [`hide_credentials`] would hide.
#[must_use]
pub fn carries_credentials(url: &str) -> bool {
    USER_INFO
        .captures(url)
        .is_some_and(|found| is_secret(&found[1], &found[2]))
}

#[cfg(test)]
#[path = "../../tests/unit/infra/git_url.rs"]
mod tests;
