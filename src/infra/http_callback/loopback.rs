//! Which bind errors mean this host has no loopback address of a family.

use std::io;

pub(super) fn loopback_unavailable(error: &io::Error) -> bool {
    if matches!(
        error.kind(),
        io::ErrorKind::AddrNotAvailable | io::ErrorKind::Unsupported
    ) {
        return true;
    }
    #[cfg(unix)]
    let address_family_unsupported = rustix::io::Errno::AFNOSUPPORT.raw_os_error();
    #[cfg(windows)]
    let address_family_unsupported = 10047; // WSAEAFNOSUPPORT

    #[cfg(any(unix, windows))]
    {
        error.raw_os_error() == Some(address_family_unsupported)
    }
    #[cfg(not(any(unix, windows)))]
    false
}
