//! The UDP sockets the programs share: the addresses robots meet on, and how to open them.
//!
//! Sockets come from `socket2` because `std` cannot set `SO_REUSEADDR`, `SO_REUSEPORT` or
//! `IP_MULTICAST_IF`.

use std::io;
use std::net::Ipv4Addr;
use std::net::SocketAddrV4;
use std::net::UdpSocket;

use socket2::Domain;
use socket2::Protocol;
use socket2::Socket;
use socket2::Type;

/// States, pings, pongs and control messages.
pub const STATE_PORT: u16 = 7400;
/// Joint states from the robot's bus, sent to the loopback address: listen with
/// [`loopback_listener`].
pub const BUS_PORT: u16 = 7401;
pub const TRUTH_PORT: u16 = 7402;
pub const VIEWS_PORT: u16 = 7403;
pub const TRUTH_GROUP: Ipv4Addr = Ipv4Addr::new(239, 70, 82, 250);
pub const VIEWS_GROUP: Ipv4Addr = Ipv4Addr::new(239, 70, 82, 251);
/// The highest cell number: the groups after it are kept for [`TRUTH_GROUP`] and
/// [`VIEWS_GROUP`].
pub const MAX_CELL: u8 = 199;

const CELL_GROUP_BASE: [u8; 3] = [239, 70, 82];
const ANY_PORT: u16 = 0;

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("cell {0} is past the last cell, {MAX_CELL}")]
    NoSuchCell(u8),
    #[error("could not {step} (UDP port {port})")]
    Socket {
        step: &'static str,
        port: u16,
        source: io::Error,
    },
}

/// The multicast group that carries the states of the robots in `cell`.
pub fn cell_group(cell: u8) -> Result<Ipv4Addr, NetError> {
    if cell > MAX_CELL {
        return Err(NetError::NoSuchCell(cell));
    }
    let [a, b, c] = CELL_GROUP_BASE;
    Ok(Ipv4Addr::new(a, b, c, 1 + cell))
}

/// A socket bound to `port` on every local address, joined to `groups` on `interface`.
///
/// Several sockets on one machine can listen on the same port, and each hears the multicast
/// sent to the groups it joined. A unicast datagram reaches only one of them. A socket hears
/// its own multicast to a group it has joined. Multicast sent from the socket leaves by
/// `interface`. An `interface` of [`Ipv4Addr::UNSPECIFIED`] is the system's default.
pub fn listener(
    port: u16,
    groups: &[Ipv4Addr],
    interface: Ipv4Addr,
) -> Result<UdpSocket, NetError> {
    let socket = bound(Ipv4Addr::UNSPECIFIED, port, Port::Shared)?;
    // Linux otherwise gives a socket the multicast of every group any socket on the machine
    // has joined.
    #[cfg(target_os = "linux")]
    socket
        .set_multicast_all_v4(false)
        .map_err(failed("turn off IP_MULTICAST_ALL", port))?;
    send_multicast_by(&socket, interface, port)?;
    groups
        .iter()
        .try_for_each(|group| socket.join_multicast_v4(group, &interface))
        .map_err(failed("join a multicast group", port))?;
    Ok(socket.into())
}

/// A socket on a port the system picks, which no other socket shares. Its multicast leaves by
/// `interface`, and sockets on this machine that joined the group hear it too.
pub fn sender(interface: Ipv4Addr) -> Result<UdpSocket, NetError> {
    let socket = bound(Ipv4Addr::UNSPECIFIED, ANY_PORT, Port::Own)?;
    send_multicast_by(&socket, interface, ANY_PORT)?;
    Ok(socket.into())
}

/// A socket that hears only what this machine sends to `port` on the loopback address, and
/// that no other socket shares the port with.
pub fn loopback_listener(port: u16) -> Result<UdpSocket, NetError> {
    Ok(bound(Ipv4Addr::LOCALHOST, port, Port::Own)?.into())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Port {
    /// Other sockets may bind the same port.
    Shared,
    Own,
}

fn failed(step: &'static str, port: u16) -> impl FnOnce(io::Error) -> NetError {
    move |source| NetError::Socket { step, port, source }
}

fn bound(address: Ipv4Addr, port: u16, sharing: Port) -> Result<Socket, NetError> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
        .map_err(failed("open a socket", port))?;
    if sharing == Port::Shared {
        socket
            .set_reuse_address(true)
            .map_err(failed("set SO_REUSEADDR", port))?;
        socket
            .set_reuse_port(true)
            .map_err(failed("set SO_REUSEPORT", port))?;
    }
    socket
        .bind(&SocketAddrV4::new(address, port).into())
        .map_err(failed("bind", port))?;
    Ok(socket)
}

fn send_multicast_by(socket: &Socket, interface: Ipv4Addr, port: u16) -> Result<(), NetError> {
    socket
        .set_multicast_if_v4(&interface)
        .map_err(failed("choose the multicast interface", port))?;
    socket
        .set_multicast_loop_v4(true)
        .map_err(failed("turn on multicast loopback", port))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// Longer than a datagram takes to cross the loopback interface unless the code is broken.
    const DEADLINE: Duration = Duration::from_secs(10);

    fn port_of(socket: &UdpSocket) -> u16 {
        socket
            .local_addr()
            .expect("a bound socket has a local address")
            .port()
    }

    /// The next datagram `socket` receives, and the port it came from.
    fn received(socket: &UdpSocket) -> (Vec<u8>, u16) {
        socket
            .set_read_timeout(Some(DEADLINE))
            .expect("a socket takes a read deadline");
        let mut datagram = [0; 8];
        let (length, from) = socket
            .recv_from(&mut datagram)
            .expect("the datagram sent to the socket arrives");
        (datagram[..length].to_vec(), from.port())
    }

    #[test]
    fn cells_map_to_consecutive_groups_below_the_demo_groups() {
        assert_eq!(
            cell_group(0).expect("cell 0 exists"),
            Ipv4Addr::new(239, 70, 82, 1)
        );
        assert_eq!(
            cell_group(1).expect("cell 1 exists"),
            Ipv4Addr::new(239, 70, 82, 2)
        );
        assert_eq!(
            cell_group(MAX_CELL).expect("the last cell exists"),
            Ipv4Addr::new(239, 70, 82, 200)
        );
        assert!(matches!(cell_group(200), Err(NetError::NoSuchCell(200))));
    }

    #[test]
    fn a_datagram_from_a_sender_reaches_a_listener_on_loopback() {
        let listener =
            listener(ANY_PORT, &[], Ipv4Addr::UNSPECIFIED).expect("a free port can be bound");
        let sender = sender(Ipv4Addr::UNSPECIFIED).expect("a sender needs no fixed port");
        sender
            .send_to(b"fore", (Ipv4Addr::LOCALHOST, port_of(&listener)))
            .expect("loopback accepts a datagram");
        assert_eq!(received(&listener), (b"fore".to_vec(), port_of(&sender)));
    }

    #[test]
    fn two_listeners_share_one_port() {
        let first =
            listener(ANY_PORT, &[], Ipv4Addr::UNSPECIFIED).expect("a free port can be bound");
        let second = listener(port_of(&first), &[], Ipv4Addr::UNSPECIFIED)
            .expect("a port another listener holds can be bound again");
        assert_eq!(port_of(&second), port_of(&first));
    }

    #[test]
    fn a_sender_s_port_and_a_loopback_listener_s_cannot_be_shared() {
        let sender = sender(Ipv4Addr::UNSPECIFIED).expect("a sender needs no fixed port");
        let on_loopback = loopback_listener(ANY_PORT).expect("a free port can be bound");
        for taken in [port_of(&sender), port_of(&on_loopback)] {
            let shared = listener(taken, &[], Ipv4Addr::UNSPECIFIED);
            assert!(
                matches!(shared, Err(NetError::Socket { step: "bind", port, .. }) if port == taken),
                "{shared:?}"
            );
        }
    }

    #[test]
    fn a_loopback_listener_hears_what_is_sent_to_the_loopback_address() {
        let listener = loopback_listener(ANY_PORT).expect("a free port can be bound");
        let sender = sender(Ipv4Addr::UNSPECIFIED).expect("a sender needs no fixed port");
        sender
            .send_to(b"fore", (Ipv4Addr::LOCALHOST, port_of(&listener)))
            .expect("loopback accepts a datagram");
        assert_eq!(received(&listener), (b"fore".to_vec(), port_of(&sender)));
    }

    #[test]
    fn multicast_reaches_every_listener_that_joined_its_group_and_no_other() {
        const GROUP: Ipv4Addr = Ipv4Addr::new(239, 70, 82, 240);
        const OTHER_GROUP: Ipv4Addr = Ipv4Addr::new(239, 70, 82, 241);
        /// How long the listener on the other group is given to wrongly hear the datagram,
        /// after both listeners on the group have it.
        const QUIET: Duration = Duration::from_millis(50);
        let interface = Ipv4Addr::LOCALHOST;
        let first = listener(ANY_PORT, &[GROUP], interface).expect("a free port can be bound");
        let port = port_of(&first);
        let second = listener(port, &[GROUP], interface).expect("listeners share a port");
        let other = listener(port, &[OTHER_GROUP], interface).expect("listeners share a port");
        let sender = sender(interface).expect("a sender needs no fixed port");
        sender
            .send_to(b"fore", (GROUP, port))
            .expect("the loopback interface carries multicast");
        let expected = (b"fore".to_vec(), port_of(&sender));
        assert_eq!(received(&first), expected);
        assert_eq!(received(&second), expected);
        other
            .set_read_timeout(Some(QUIET))
            .expect("a socket takes a read deadline");
        let heard = other.recv_from(&mut [0; 8]);
        assert!(
            matches!(&heard, Err(error) if error.kind() == io::ErrorKind::WouldBlock),
            "{heard:?}"
        );
    }
}
