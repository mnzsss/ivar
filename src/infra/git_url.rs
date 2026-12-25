//! Credentials inside a git remote's address.
//!
//! `https://user:token@host/repo` and `https://token@host/repo` are addresses
//! git accepts, so a credential can reach any text that shows one. What a
//! program says when it fails is covered in [`crate::infra::proc`].

use std::sync::LazyLock;

use regex::{Captures, Regex};

/// What stands where a credential was.
const HIDDEN: &str = "***";

/// `scheme://userinfo@`, in one of two shapes.
///
/// To git the server's name ends at the first `/`, so the user info is what is
/// before the last `@` ahead of it. With no `@` there, only a port (digits) can
/// follow `name:`; anything else is a password pasted with its `/` unescaped,
/// and it runs to the last `@` before a space. A quote, comma, `?` or `#` right
/// after the digits ends a port too. A name holds no `[`, which leaves an IPv6
/// address and its port alone.
///
/// A password with an `@` ahead of its `/` (`name:p@ss/word@host/repo`) reads
/// like a server and a path. It is taken for a password when a later `@`,
/// inside a path segment that does not start with `~`, is followed by a server
/// and a `/`. That shape is tried first and captures the server, which is kept.
/// A path such as `/user@example.org/repo` reads the same after `name:pw@host`,
/// so there the server is hidden with the password.
///
/// Known limits, where a password is shown: digits alone before the `/` look
/// like a port; so do digits followed by one of the delimiters above; and with
/// an `@` ahead of the `/`, the segment of its last `@` must be as above, and
/// the address needs a path.
#[allow(clippy::expect_used)]
static USER_INFO: LazyLock<Regex> = LazyLock::new(|| {
    // How a password starts, as opposed to a port and what may follow one.
    let password = r#"(?:[0-9]+[^0-9/@\s"'`,?#]|[^0-9/@\s])"#;
    let name = r"[^/@:\[\s]*";
    Regex::new(&format!(
        concat!(
            r"(?i)\b([a-z][a-z0-9+.-]*)://(?:",
            // An `@`, then a `/`, then the `@` that ends the user info.
            r"({name}:(?:[0-9]*|{password}[^/@\s]*)@[^/\s]*(?:/\S*)?/[^~/\s][^/\s]*)@([^/@\s]+/)",
            // Up to the server, or a password whose `/` comes first.
            r"|([^/\s@]+(?:@[^/\s@]+)*|{name}:(?:{password}[^/@\s]*)?/\S*)@",
            r")",
        ),
        name = name,
        password = password,
    ))
    .expect("a valid pattern")
});

/// The scheme, the user info, and the server if the match took it too.
fn parts<'t>(found: &Captures<'t>) -> (&'t str, &'t str, &'t str) {
    let group = |index| found.get(index).map(|part| part.as_str());
    (
        group(1).unwrap_or_default(),
        group(2).or_else(|| group(4)).unwrap_or_default(),
        group(3).unwrap_or_default(),
    )
}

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
            let (scheme, user_info, server) = parts(found);
            if is_secret(scheme, user_info) {
                format!("{scheme}://{HIDDEN}@{server}")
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
            let (scheme, user_info, server) = parts(found);
            if is_http(scheme) {
                return format!("{scheme}://{server}");
            }
            let user = user_info.split(':').next().unwrap_or_default();
            format!("{scheme}://{user}@{server}")
        })
        .into_owned()
}

/// Whether `url` carries a credential [`hide_credentials`] would hide.
#[must_use]
pub fn carries_credentials(url: &str) -> bool {
    USER_INFO.captures(url).is_some_and(|found| {
        let (scheme, user_info, _) = parts(&found);
        is_secret(scheme, user_info)
    })
}

#[cfg(test)]
#[path = "../../tests/unit/infra/git_url.rs"]
mod tests;
