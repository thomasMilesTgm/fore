//! Robot-side connection, publication and control ticker. A missing answer grants no motion.
use std::time::Duration;

use crate::local::Answer;
use crate::local::LocalError;
use crate::local::{self};
use crate::rt::Priority;
pub use crate::rt::Tick;
pub use crate::rt::Ticker;
use crate::time;
const QUERY_TIMEOUT: Duration = local::QUERY_TIMEOUT;
const RECONNECT_PERIOD: Duration = Duration::from_secs(1);
fn duration_ns(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

/// The controller's connection to the twin daemon, kept or retried.
pub struct Twin {
    name: String,
    client: Option<local::Client>,
    /// When to next try to connect, on [`time::now_ns`]'s clock.
    retry_at_ns: u64,
}

/// What one answered query told the controller.
pub struct Answered {
    pub answer: Answer,
    pub ready: bool,
    pub server_priority: Priority,
    pub round_trip_ns: u64,
}

impl Twin {
    pub fn new(name: String) -> Self {
        Self {
            name,
            client: None,
            retry_at_ns: 0,
        }
    }

    pub fn connected(name: String, client: local::Client) -> Self {
        Self {
            name,
            client: Some(client),
            retry_at_ns: 0,
        }
    }

    pub fn generation(&self) -> Option<u64> {
        self.client.as_ref().map(local::Client::generation)
    }

    /// The daemon's answer, or `None` while there is no connection to it. Without an answer,
    /// nothing is checking the path.
    pub fn ask(
        &mut self,
        now_ns: u64,
        request: local::Request,
        quiet: bool,
    ) -> Option<Result<Answered, LocalError>> {
        if self.client.is_none() && now_ns >= self.retry_at_ns {
            self.retry_at_ns = now_ns.saturating_add(duration_ns(RECONNECT_PERIOD));
            match local::Client::connect(&self.name, QUERY_TIMEOUT) {
                Ok(client) => self.client = Some(client),
                Err(error) if !quiet => eprintln!("fore-robot: holding position: {error}"),
                Err(_) => {}
            }
        }
        let client = self.client.as_mut()?;
        let asked_ns = time::now_ns();
        let reply = client.query(request);
        let round_trip_ns = time::now_ns() - asked_ns;
        // A daemon that has gone needs a new connection; one too slow this time keeps it.
        if let Err(LocalError::NotRunning { .. }) = reply {
            self.client = None;
        }
        Some(reply.map(|reply| Answered {
            answer: reply.answer,
            ready: reply.ready,
            server_priority: reply.server_priority,
            round_trip_ns,
        }))
    }
}

/// Publishes one sample to the local daemon and to passive truth observers.
/// An individual refused datagram is counted, so a controller can keep its ticker running.
pub struct Publisher {
    socket: std::net::UdpSocket,
    destinations: [std::net::SocketAddrV4; 2],
    bytes: Vec<u8>,
}

impl Publisher {
    pub fn new(interface: std::net::Ipv4Addr, bus_port: u16) -> Result<Self, crate::net::NetError> {
        use std::net::Ipv4Addr;
        use std::net::SocketAddrV4;

        use crate::net;
        Ok(Self {
            socket: net::sender(interface)?,
            destinations: [
                SocketAddrV4::new(Ipv4Addr::LOCALHOST, bus_port),
                SocketAddrV4::new(net::TRUTH_GROUP, net::TRUTH_PORT),
            ],
            bytes: Vec::with_capacity(crate::wire::MAX_DATAGRAM),
        })
    }

    pub fn publish(
        &mut self,
        message: &crate::wire::Message,
    ) -> Result<u64, crate::wire::WireError> {
        message.encode_into(&mut self.bytes)?;
        Ok(self
            .destinations
            .iter()
            .filter(|to| self.socket.send_to(&self.bytes, to).is_err())
            .count() as u64)
    }
}
