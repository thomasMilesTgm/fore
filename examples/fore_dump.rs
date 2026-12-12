//! Prints one line for every message robots multicast, decoded.
//!
//!   fore_dump <interface> [seconds] [cell]...
//!
//! It joins the ground-truth group, the views group and each cell's state group (cells 0 and 1
//! unless some are given) on `<interface>`, a local address: on the host that is the address on
//! the nodes' network, 172.31.1.1. It stops after `[seconds]`, or runs until killed.
//!
//! Run it on the host only. It binds the state port, 7400, and on a node where one `fored`
//! takes its pings on that port it could take that robot's pings and pongs.

use std::io::ErrorKind;
use std::io::Write;
use std::net::Ipv4Addr;
use std::net::UdpSocket;
use std::thread;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context;
use anyhow::bail;
use fore::net;
use fore::wire;
use fore::wire::Body;
use fore::wire::Message;

const DEFAULT_CELLS: [u8; 2] = [0, 1];
/// How often a silent socket checks whether the time is up.
const POLL: Duration = Duration::from_millis(100);
const NS_PER_US: u64 = 1_000;
const NS_PER_MS: u32 = 1_000_000;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((interface, rest)) = args.split_first() else {
        bail!("usage: fore_dump <interface> [seconds] [cell]...");
    };
    let interface: Ipv4Addr = interface
        .parse()
        .with_context(|| format!("{interface:?} is not an IPv4 address for the interface"))?;
    let (seconds, cells) = match rest.split_first() {
        Some((seconds, cells)) => {
            let seconds = seconds
                .parse::<u64>()
                .with_context(|| format!("{seconds:?} is not a whole number of seconds"))?;
            (Some(seconds), cells)
        }
        None => (None, rest),
    };
    let cells = cells
        .iter()
        .map(|cell| {
            cell.parse::<u8>()
                .with_context(|| format!("{cell:?} is not a cell number"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let cells = match cells.is_empty() {
        true => DEFAULT_CELLS.to_vec(),
        false => cells,
    };
    let groups = cells
        .iter()
        .map(|cell| net::cell_group(*cell))
        .collect::<Result<Vec<_>, _>>()?;
    let until = seconds.map(|seconds| Instant::now() + Duration::from_secs(seconds));

    let sockets = [
        ("state", net::listener(net::STATE_PORT, &groups, interface)?),
        (
            "truth",
            net::listener(net::TRUTH_PORT, &[net::TRUTH_GROUP], interface)?,
        ),
        (
            "view",
            net::listener(net::VIEWS_PORT, &[net::VIEWS_GROUP], interface)?,
        ),
    ];
    let printers =
        sockets.map(|(what, socket)| thread::spawn(move || print_messages(what, &socket, until)));
    printers.into_iter().try_for_each(|printer| {
        printer
            .join()
            .unwrap_or_else(|_| bail!("a printing thread panicked"))
    })
}

/// Prints what arrives on `socket` until `until`, or until stdout is closed.
fn print_messages(what: &str, socket: &UdpSocket, until: Option<Instant>) -> anyhow::Result<()> {
    socket.set_read_timeout(Some(POLL))?;
    let mut datagram = [0; wire::MAX_DATAGRAM];
    while until.is_none_or(|until| Instant::now() < until) {
        let (length, from) = match socket.recv_from(&mut datagram) {
            Ok(received) => received,
            // Nothing arrived within the poll.
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                continue;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("receiving on the {what} socket"));
            }
        };
        let printed = match Message::decode(&datagram[..length]) {
            Ok(message) => writeln!(std::io::stdout(), "{what} from {from}: {}", line(&message)),
            Err(error) => writeln!(
                std::io::stdout(),
                "{what} from {from}: {length} bytes refused: {error}"
            ),
        };
        match printed {
            Err(error) if error.kind() == ErrorKind::BrokenPipe => return Ok(()),
            printed => printed.context("printing to stdout")?,
        }
    }
    Ok(())
}

fn line(message: &Message) -> String {
    let Message {
        robot,
        seq,
        sent_ns,
        body,
    } = message;
    let header = format!("robot {robot} seq {seq} sent_us {}", sent_ns / NS_PER_US);
    match body {
        Body::State(state) => format!(
            "{header} {:?} cell {} pose ({:.3}, {:.3}, {:.3}) joints {:.3?} plan {:.3?} \
             capsules {}",
            state.model,
            state.cell,
            state.pose.x,
            state.pose.y,
            state.pose.yaw,
            state.joints,
            state.plan,
            state.capsules.len()
        ),
        Body::View(entries) => {
            let listed = entries
                .iter()
                .map(|entry| {
                    let age = match entry.age_ns {
                        wire::AGE_UNBOUNDED => "unbounded".to_owned(),
                        age_ns => (age_ns / NS_PER_US).to_string(),
                    };
                    let delay = match entry.delay_ns {
                        wire::DELAY_UNKNOWN => "unknown".to_owned(),
                        delay_ns => (u64::from(delay_ns) / NS_PER_US).to_string(),
                    };
                    format!(
                        " [robot {} seq {} age_us {age} delay_us {delay} injected_ms {}]",
                        entry.robot,
                        entry.seq,
                        entry.injected_ns / NS_PER_MS
                    )
                })
                .collect::<String>();
            format!("{header} holds {}{listed}", entries.len())
        }
        Body::Leave { cell } => format!("{header} leave cell {cell}"),
        Body::Ping => format!("{header} ping"),
        Body::Pong { .. } => format!("{header} pong"),
        Body::SetDelay { hold_ms } => format!("{header} set-delay {hold_ms} ms"),
    }
}
