//! The host's bridge: hears every robot, checks the claim, and feeds the viewer.
//!
//! Everything the bridge knows arrives as an [`Event`], from the network ([`live`]) or from a
//! simulation in this process ([`sim`]). [`world::World`] is all that happens after one arrives,
//! so both sources are checked and shown by the same code.

use std::net::SocketAddrV4;

pub use crate::bounds::check;
use crate::wire::Body;
use crate::wire::Message;
use crate::wire::State;
use crate::wire::ViewEntry;
pub mod frame;
pub mod live;
pub mod recording;
pub mod scene;
pub mod server;
pub mod world;

/// One thing the bridge heard.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Leave {
        robot: u32,
        cell: u8,
        seq: u32,
    },
    /// What a robot is really doing, from its controller.
    Truth {
        robot: u32,
        /// On the robot's clock, which its twin daemon shares.
        sent_ns: u64,
        state: State,
    },
    /// The twin a robot published to its cell.
    Published {
        robot: u32,
        seq: u32,
        /// When the joints it was computed from were sampled, on the robot's clock.
        sent_ns: u64,
        state: State,
    },
    /// The neighbor states a robot holds.
    View {
        viewer: u32,
        entries: Vec<ViewEntry>,
    },
    /// A datagram that did not decode, or of a kind its port does not carry.
    Invalid,
}

/// Where a datagram arrived, which says what its message means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Truth,
    States,
    Views,
}

impl Event {
    pub fn heard(channel: Channel, message: Message) -> Self {
        let Message {
            robot,
            seq,
            sent_ns,
            body,
        } = message;
        match (channel, body) {
            (Channel::States, Body::Leave { cell }) => Self::Leave { robot, cell, seq },
            (Channel::Truth, Body::State(state)) => Self::Truth {
                robot,
                sent_ns,
                state,
            },
            (Channel::States, Body::State(state)) => Self::Published {
                robot,
                seq,
                sent_ns,
                state,
            },
            (Channel::Views, Body::View(entries)) => Self::View {
                viewer: robot,
                entries,
            },
            _ => Self::Invalid,
        }
    }
}

/// The viewer's request to hold every state `robot` receives for `hold_ms` before using it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DelayCommand {
    pub robot: u32,
    pub hold_ms: u32,
}

/// What reaches the bridge's main loop from its threads.
#[derive(Debug)]
pub enum Input {
    Arrival {
        event: Event,
        /// On the bridge's clock.
        at_ns: u64,
        /// Where the datagram came from. `None` from a simulation.
        from: Option<SocketAddrV4>,
    },
    Command {
        command: DelayCommand,
        reply: std::sync::mpsc::SyncSender<String>,
    },
    SourceFailed(live::LiveError),
}

#[derive(Clone)]
pub struct Inputs {
    pub sender: std::sync::mpsc::SyncSender<Input>,
    pub dropped: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl Inputs {
    pub fn try_send(&self, input: Input) -> bool {
        match self.sender.try_send(input) {
            Ok(()) => true,
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                self.dropped
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                false
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => false,
        }
    }
}

pub mod runner;
pub use runner::Demo;
pub use runner::Simulation;
