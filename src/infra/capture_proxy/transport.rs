//! Upstream transport for the opt-in capture proxy. The TCP connector retains
//! a downstream socket handle so an idle upstream read can be cancelled.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ureq::config::AutoHeaderValue;
use ureq::http::{Request, Response};
use ureq::tls::{RootCerts, TlsConfig};
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, RustlsConnector, Transport,
};

use super::http::end_to_end;

pub(super) fn forward(
    client: &TcpStream,
    incoming: &Request<Vec<u8>>,
    url: &str,
) -> Result<Response<ureq::Body>, ureq::Error> {
    let client = Arc::new(client.try_clone()?);
    client.set_read_timeout(Some(Duration::from_millis(1)))?;
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .max_redirects(0)
        .allow_non_standard_methods(true)
        .accept_encoding(AutoHeaderValue::None)
        .accept(AutoHeaderValue::None)
        .user_agent(AutoHeaderValue::None)
        .timeout_connect(Some(Duration::from_secs(10)))
        .max_idle_connections(0)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build();
    let connector = ClientConnector(client).chain(RustlsConnector::default());
    let agent = ureq::Agent::with_parts(config, connector, DefaultResolver::default());
    let mut builder = Request::builder()
        .method(incoming.method())
        .uri(url)
        .header("accept-encoding", "identity");
    for (name, value) in end_to_end(incoming.headers()) {
        if !matches!(
            name.as_str(),
            "host" | "accept-encoding" | "content-length" | "expect"
        ) {
            builder = builder.header(name, value);
        }
    }
    if incoming.body().is_empty() && !incoming.headers().contains_key("content-length") {
        agent.run(builder.body(())?)
    } else {
        agent.run(builder.body(incoming.body().as_slice())?)
    }
}

#[derive(Debug)]
struct ClientConnector(Arc<TcpStream>);

impl Connector for ClientConnector {
    type Out = ClientTransport;

    fn connect(
        &self,
        details: &ConnectionDetails,
        _: Option<()>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        let started = Instant::now();
        let timeout = details
            .timeout
            .not_zero()
            .map_or(Duration::from_secs(10), |timeout| *timeout);
        let mut last_error = io::ErrorKind::AddrNotAvailable.into();
        for addr in &details.addrs {
            check_client(&self.0)?;
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(ureq::Error::Timeout(details.timeout.reason));
            }
            match TcpStream::connect_timeout(addr, remaining) {
                Ok(stream) => {
                    stream.set_nodelay(true)?;
                    return Ok(Some(ClientTransport {
                        stream,
                        client: Arc::clone(&self.0),
                        buffers: LazyBuffers::new(
                            details.config.input_buffer_size(),
                            details.config.output_buffer_size(),
                        ),
                    }));
                }
                Err(error) => last_error = error,
            }
        }
        Err(last_error.into())
    }
}

#[derive(Debug)]
struct ClientTransport {
    stream: TcpStream,
    client: Arc<TcpStream>,
    buffers: LazyBuffers,
}

fn check_client(client: &TcpStream) -> io::Result<()> {
    match client.peek(&mut [0]) {
        Ok(0) => Err(io::ErrorKind::BrokenPipe.into()),
        Ok(_) => Ok(()),
        Err(error) if retry(&error) => Ok(()),
        Err(error) => Err(error),
    }
}

impl Transport for ClientTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        let mut pending = self
            .buffers
            .output()
            .get(..amount)
            .ok_or(io::ErrorKind::InvalidData)
            .map_err(io::Error::from)?;
        let started = Instant::now();
        while !pending.is_empty() {
            check_client(&self.client)?;
            self.stream
                .set_write_timeout(Some(poll_interval(started, timeout)?))?;
            match self.stream.write(pending) {
                Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero).into()),
                Ok(amount) => pending = pending.split_at(amount).1,
                Err(error) if retry(&error) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let started = Instant::now();
        loop {
            check_client(&self.client)?;
            self.stream
                .set_read_timeout(Some(poll_interval(started, timeout)?))?;
            match self.stream.read(self.buffers.input_append_buf()) {
                Ok(amount) => {
                    self.buffers.input_appended(amount);
                    return Ok(amount > 0);
                }
                Err(error) if retry(&error) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn is_open(&mut self) -> bool {
        // Agents are per exchange and never pool a connection.
        false
    }
}

fn retry(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

fn poll_interval(started: Instant, timeout: NextTimeout) -> Result<Duration, ureq::Error> {
    let interval = Duration::from_millis(50);
    let wait = timeout.not_zero().map_or(interval, |timeout| {
        timeout.saturating_sub(started.elapsed()).min(interval)
    });
    if wait.is_zero() {
        return Err(ureq::Error::Timeout(timeout.reason));
    }
    Ok(wait)
}
