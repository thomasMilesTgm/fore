//! The bridge's ears on the robots' network, and its one message to them.

use std::io;
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::net::SocketAddrV4;
use std::net::UdpSocket;
use std::thread;

use crate::bridge::Channel;
use crate::bridge::DelayCommand;
use crate::bridge::Event;
use crate::bridge::Input;
use crate::bridge::Inputs;
use crate::net;
use crate::net::NetError;
use crate::time::now_ns;
use crate::wire::Body;
use crate::wire::Message;
use crate::wire::WireError;

/// The robot id the bridge signs its messages with. No robot has it.
pub const BRIDGE_ID: u32 = 0;

/// Longer than any datagram a robot sends, so that one too long still fails to decode.
const RECEIVE_BUFFER_LEN: usize = 2048;

#[derive(Debug, thiserror::Error)]
pub enum LiveError {
    #[error(transparent)]
    Net(#[from] NetError),
    #[error("could not receive on port {port}")]
    Receive { port: u16, source: io::Error },
    #[error("could not start a thread to listen on port {port}")]
    Thread { port: u16, source: io::Error },
    #[error("could not send to {to}")]
    Send { to: SocketAddrV4, source: io::Error },
    #[error("could not encode a set-delay message")]
    Encode(#[from] WireError),
}

/// Starts listening on `interface` to the ground truth, the views and the states of `cells`.
///
/// Each datagram reaches `inputs` as an [`Input::Arrival`], stamped as it is received. A thread
/// that can no longer receive sends an [`Input::SourceFailed`] and stops.
pub fn listen(interface: Ipv4Addr, cells: &[u8], inputs: &Inputs) -> Result<(), LiveError> {
    let cell_groups = cells
        .iter()
        .map(|cell| net::cell_group(*cell))
        .collect::<Result<Vec<_>, _>>()?;
    [
        (Channel::States, net::STATE_PORT, cell_groups),
        (Channel::Truth, net::TRUTH_PORT, vec![net::TRUTH_GROUP]),
        (Channel::Views, net::VIEWS_PORT, vec![net::VIEWS_GROUP]),
    ]
    .into_iter()
    .try_for_each(|(channel, port, groups)| {
        let socket = net::listener(port, &groups, interface)?;
        let inputs = inputs.clone();
        thread::Builder::new()
            .name(format!("listen-{port}"))
            .spawn(move || {
                if let Err(source) = receive(channel, &socket, &inputs) {
                    // The main loop has gone if this fails, and nothing is left to tell.
                    let _ = terminal_error(&inputs.sender, port, source);
                }
            })
            .map(drop)
            .map_err(|source| LiveError::Thread { port, source })
    })
}

fn terminal_error(
    sender: &std::sync::mpsc::SyncSender<Input>,
    port: u16,
    source: io::Error,
) -> bool {
    sender
        .send(Input::SourceFailed(LiveError::Receive { port, source }))
        .is_ok()
}

/// Forwards datagrams until the main loop has gone.
fn receive(channel: Channel, socket: &UdpSocket, inputs: &Inputs) -> io::Result<()> {
    let mut datagram = [0; RECEIVE_BUFFER_LEN];
    let mut refused_versions = std::collections::BTreeSet::new();
    loop {
        let (length, from) = socket.recv_from(&mut datagram)?;
        let at_ns = now_ns();
        let event = match Message::decode(&datagram[..length]) {
            Ok(message) => Event::heard(channel, message),
            Err(error) => {
                if let WireError::UnsupportedVersion(version) = error
                    && refused_versions.insert(version)
                {
                    eprintln!("fore-bridge: {error}");
                }
                Event::Invalid
            }
        };
        let from = match from {
            SocketAddr::V4(from) => Some(from),
            SocketAddr::V6(_) => None,
        };
        inputs.try_send(Input::Arrival { event, at_ns, from });
    }
}

/// Sends set-delay messages to robots.
pub struct Commander {
    socket: UdpSocket,
    seq: u32,
}

impl Commander {
    pub fn new(interface: Ipv4Addr) -> Result<Self, LiveError> {
        Ok(Self {
            socket: net::sender(interface)?,
            seq: 0,
        })
    }

    pub fn set_delay(&mut self, command: DelayCommand, to: SocketAddrV4) -> Result<(), LiveError> {
        let message = Message {
            robot: BRIDGE_ID,
            seq: self.seq,
            sent_ns: now_ns(),
            body: Body::SetDelay {
                hold_ms: command.hold_ms,
            },
        };
        self.seq = self.seq.wrapping_add(1);
        self.socket
            .send_to(&message.encode()?, to)
            .map(drop)
            .map_err(|source| LiveError::Send { to, source })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_error_handles_a_disconnected_receiver() {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        drop(receiver);
        assert!(!terminal_error(&sender, 7400, io::Error::other("failed")));
    }

    #[test]
    fn terminal_error_survives_a_full_input_queue() {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        sender
            .send(Input::Arrival {
                event: Event::Invalid,
                at_ns: 0,
                from: None,
            })
            .expect("queue has one slot");
        let thread = std::thread::spawn(move || {
            terminal_error(&sender, 7400, io::Error::other("listener failed"))
        });
        assert!(matches!(receiver.recv(), Ok(Input::Arrival { .. })));
        assert!(matches!(
            receiver.recv(),
            Ok(Input::SourceFailed(LiveError::Receive { port: 7400, .. }))
        ));
        assert!(thread.join().expect("sender completes"));
    }
}
