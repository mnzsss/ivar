//! Ending `ivar mcp proxy` when the harness closes stdin, whatever the server does.

use std::io::{Cursor, ErrorKind, Read};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use crate::error::Failure;

/// How long the replies in flight have once stdin closes. A harness closes it to
/// stop the server and kills one that lingers, so a longer wait buys nothing; a
/// reply or a token refresh that is being answered fits well within.
// ponytail: a refresh slower than this is cut off, and if the server had already
// rotated the refresh token the next call asks for a login. Wait for the token
// lock here if that is ever seen.
pub(super) const GRACE: Duration = Duration::from_millis(4500);

pub(super) enum Event {
    /// stdin reached its end, or could not be read.
    InputEnded,
    /// The loop over stdin returned.
    Served(Result<(), Failure>),
}

/// `input`, read on a thread of its own, so its end is reported on `events` even
/// while the loop is not reading: it waits for the answer to each handshake.
pub(super) fn watch(mut input: impl Read + Send + 'static, events: Sender<Event>) -> Piped {
    let (chunks, received) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0; 8192];
        loop {
            let chunk = match input.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => Ok(buffer.iter().take(read).copied().collect()),
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => Err(error),
            };
            let failed = chunk.is_err();
            if chunks.send(chunk).is_err() || failed {
                break;
            }
        }
        let _ = events.send(Event::InputEnded);
    });
    Piped {
        received,
        chunk: Cursor::default(),
    }
}

/// What [`watch`] has read, in order.
pub(super) struct Piped {
    received: Receiver<std::io::Result<Vec<u8>>>,
    chunk: Cursor<Vec<u8>>,
}

impl Read for Piped {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.chunk.position() >= self.chunk.get_ref().len() as u64 {
            match self.received.recv() {
                Ok(chunk) => self.chunk = Cursor::new(chunk?),
                // The reading thread is done: the end of the input.
                Err(_) => return Ok(0),
            }
        }
        self.chunk.read(buffer)
    }
}

/// The loop's result, or success when `grace` passes after the end of stdin with
/// the loop still waiting for the server.
pub(super) fn wait(events: &Receiver<Event>, grace: Duration) -> Result<(), Failure> {
    let stopped = || {
        Failure::failed(
            "mcp_proxy.stopped",
            "the proxy loop stopped without a result",
        )
    };
    match events.recv().map_err(|_| stopped())? {
        Event::Served(result) => result,
        Event::InputEnded => match events.recv_timeout(grace) {
            Ok(Event::Served(result)) => result,
            Err(RecvTimeoutError::Timeout) => Ok(()),
            _ => Err(stopped()),
        },
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/proxy/stdin.rs"]
mod tests;
