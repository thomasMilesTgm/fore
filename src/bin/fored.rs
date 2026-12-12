//! The twin daemon: one per robot. `fored --help` lists its options.
//!
//! It turns the joint states its robot reports into capsules and publishes them to the cell's
//! group every 20 ms, holds the states its neighbours publish with a bound on each one's age,
//! and tells its robot's controller how clear the planned motion is.
//!
//! Its threads, in the order `main` starts them and the order of their functions below:
//!
//! | Thread  | Priority        | Woken by                    | Runs            | On QNX         |
//! | ------- | --------------- | --------------------------- | --------------- | -------------- |
//! | queries | 5; the caller's | a controller's query        | `serve`         | named channel, |
//! |         | while serving   |                             |                 | `local/qnx.rs` |
//! | bus     | 10              | a joint state on 127.0.0.1  | `read_bus`      | UDP            |
//! | publish | 50, on one CPU  | a timer pulse every 20 ms   | `publish`       | timer pulse,   |
//! |         |                 |                             |                 | `rt/qnx.rs`    |
//! | receive | 10              | a datagram to its ping port | `receive`       | UDP            |
//! | states  | 10              | a state on port 7400 when   | `receive`       | UDP multicast  |
//! |         |                 | its ping port is another    |                 |                |
//! | ping    | 10              | a timer pulse every second  | `ping`          | timer pulse    |
//! | view    | 10              | a timer pulse every 20 ms   | `publish_views` | timer pulse    |
//! | main    | 10              | every second                | `log_counters`  | sleep          |

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::convert::Infallible;
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::net::SocketAddrV4;
use std::net::UdpSocket;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use anyhow::Context;
use fore::cells;
use fore::cells::Membership;
use fore::cli;
use fore::cli::Args;
use fore::cli::Peer;
use fore::clock::Exchange;
use fore::cone::Limits;
use fore::kinematics::KinematicsError;
use fore::local;
use fore::local::Answer;
use fore::net;
use fore::rt;
use fore::rt::Priority;
use fore::rt::Ticker;
use fore::time;
use fore::twin;
use fore::twin::Heard;
use fore::twin::Neighbours;
use fore::twin::Ponged;
use fore::twin::Received;
use fore::twin::Shape;
use fore::twin::TwinError;
use fore::wire;
use fore::wire::Capsule;
use fore::wire::Message;
use fore::wire::Model;
use fore::wire::WireError;
use socket2::SockAddr;
use socket2::SockRef;

const PROGRAM: &str = "fored";
const USAGE: &str = "\
fored --id <n> --model rebot-arm|rpo --cell <n> --urdf <file>
      [--listen-cell <n>]...           another cell whose states to hear
      [--peer <id>@<address>[:<port>]]...  a robot to ping before it is heard
      [--interface <address>]          the local address multicast uses (default: the system's)
      [--port <n>]                     where pings, pongs and set-delay arrive (default 7400)
      [--bus-port <n>]                 where the robot's joint states arrive (default 7401)
      [--name <name>]                  the name queries are served under (default fore-query-<id>)
      [--cpu <n>]                      the CPU the publish thread is kept on (default: the last)
      [--quiet]                        no line of counters each second

Two daemons on one machine need different --port, --bus-port and --name.
";

const PUBLISH_PERIOD: Duration = cells::UPDATE_BUDGET;
const VIEW_PERIOD: Duration = Duration::from_millis(20);
const PING_PERIOD: Duration = Duration::from_secs(1);
const LOG_PERIOD: Duration = Duration::from_secs(1);
const NS_PER_US: u64 = 1_000;
const LEAVE_REPEATS: u8 = 5;

#[derive(Default)]
struct Counters {
    joined: AtomicU64,
    left: AtomicU64,
    published: AtomicU64,
    /// Publish periods that went by unserved.
    missed: AtomicU64,
    /// Datagrams the system did not take to send.
    send_failed: AtomicU64,
    /// Joint states that passed the bus's checks and still gave no capsules.
    unpublishable: AtomicU64,
    /// Whether the latest publish period had fresh joints to publish.
    publishing: AtomicBool,
    /// Neighbours' states taken in.
    heard: AtomicU64,
    late: AtomicU64,
    duplicates: AtomicU64,
    backlog: AtomicU64,
    table_full: AtomicU64,
    restarts: AtomicU64,
    rejected_joint_states: AtomicU64,
    /// Datagrams that were not a message this daemon takes.
    dropped: AtomicU64,
    pongs: AtomicU64,
    set_delays: AtomicU64,
    queries: AtomicU64,
    /// Queries answered untrusted because the plan gave no capsules.
    untrusted_plans: AtomicU64,
    /// The bits of the gap in the latest answer to the controller, as an `f32`.
    latest_gap: AtomicU32,
}

#[derive(Default)]
struct Handover {
    leaving: BTreeMap<u8, (Message, u8)>,
}

impl Handover {
    fn publish(
        &mut self,
        membership: &mut Membership,
        next: Membership,
        message: &mut Message,
        mut subscription: impl FnMut(u8, bool) -> anyhow::Result<()>,
        mut send: impl FnMut(u8, &Message) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        for cell in next.cells.difference(&membership.cells) {
            subscription(*cell, true)?;
        }
        self.leaving.retain(|cell, _| !next.cells.contains(cell));
        for cell in membership.cells.difference(&next.cells) {
            subscription(*cell, false)?;
            self.leaving.insert(
                *cell,
                (
                    Message {
                        robot: message.robot,
                        seq: message.seq,
                        sent_ns: message.sent_ns,
                        body: wire::Body::Leave { cell: *cell },
                    },
                    LEAVE_REPEATS,
                ),
            );
        }
        *membership = next;
        for cell in &membership.cells {
            if let wire::Body::State(state) = &mut message.body {
                state.cell = *cell;
            }
            send(*cell, message)?;
        }
        for (cell, (leave, remaining)) in &mut self.leaving {
            send(*cell, leave)?;
            *remaining -= 1;
        }
        self.leaving.retain(|_, (_, remaining)| *remaining > 0);
        Ok(())
    }
}

struct Daemon {
    robot: u32,
    cell: u8,
    model: Model,
    interface: Ipv4Addr,
    states: UdpSocket,
    membership: Mutex<Membership>,
    regions: Vec<cells::Cell>,
    listen_cells: BTreeSet<u8>,
    shape: Shape,
    /// Sends everything, and receives what is addressed to this robot alone.
    unicast: UdpSocket,
    /// The latest joint state that passed the bus's checks. Held only to swap or copy the
    /// pointer, so the publish thread never waits on it for longer than that.
    joints: Mutex<Option<Arc<Message>>>,
    neighbours: Mutex<Neighbours>,
    /// Where each other robot takes pings, and whether the command line said so.
    peers: Mutex<BTreeMap<u32, (SocketAddr, bool)>>,
    counters: Counters,
    ping_seq: AtomicU32,
}

/// A joint state stamped later than it arrived, on the clock both programs share.
#[derive(Debug, thiserror::Error)]
#[error("the joint state is stamped {ahead_ns} ns after it arrived")]
struct StampedAhead {
    ahead_ns: u64,
}

/// A panic on any thread aborts the process (`cli::abort_on_panic`), so no thread sees a
/// poisoned lock; taking the value regardless keeps that from being one more way to panic.
fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn main() -> anyhow::Result<()> {
    cli::abort_on_panic();
    let mut args = Args::from_env();
    if args.wants_help() {
        print!("{USAGE}");
        return Ok(());
    }
    let robot: u32 = args.required("--id")?;
    let model: Model = args.required("--model")?;
    let cell: u8 = args.required("--cell")?;
    let urdf_path: String = args.required("--urdf")?;
    let listen_cells: Vec<u8> = args.all("--listen-cell")?;
    let peers: Vec<Peer> = args.all("--peer")?;
    let interface = args
        .optional("--interface")?
        .unwrap_or(Ipv4Addr::UNSPECIFIED);
    let port = args.optional("--port")?.unwrap_or(net::STATE_PORT);
    let bus_port = args.optional("--bus-port")?.unwrap_or(net::BUS_PORT);
    let name = args
        .optional("--name")?
        .unwrap_or_else(|| local::query_name(robot));
    let cpu: Option<usize> = args.optional("--cpu")?;
    let quiet = args.flag("--quiet");
    args.finish().context("fored --help lists the options")?;

    anyhow::ensure!(
        port != 0 && bus_port != 0,
        "--port and --bus-port need a port, not 0"
    );
    anyhow::ensure!(
        port != bus_port,
        "--port and --bus-port are both {port}: they need a port each"
    );
    if let Some(own) = peers.iter().find(|peer| peer.robot == robot) {
        anyhow::bail!("--peer {own:?} names this robot, {robot}: a robot does not ping itself");
    }
    let cpus = rt::cpu_count()?;
    let cpu = cpu.unwrap_or(cpus - 1);
    anyhow::ensure!(
        cpu < cpus,
        "there is no CPU {cpu} for --cpu: this machine has CPUs 0 to {}",
        cpus - 1
    );

    let urdf = std::fs::read_to_string(&urdf_path)
        .with_context(|| format!("reading the URDF {urdf_path}"))?;
    let shape = Shape::from_urdf(model, &urdf).with_context(|| format!("in {urdf_path}"))?;
    let group = net::cell_group(cell)?;
    let groups = [cell]
        .iter()
        .chain(&listen_cells)
        .map(|cell| net::cell_group(*cell))
        .collect::<Result<BTreeSet<_>, _>>()?
        .into_iter()
        .collect::<Vec<_>>();
    // Several daemons on one machine share the state port, and each hears the groups' states
    // there, but a datagram to one robot would reach only one of them: those need a port each.
    let (unicast, states) = match port == net::STATE_PORT {
        true => (net::listener(port, &groups, interface)?, None),
        false => (
            net::listener(port, &[], interface)?,
            Some(net::listener(net::STATE_PORT, &groups, interface)?),
        ),
    };
    let bus = net::loopback_listener(bus_port)?;
    let queries = local::Server::bind(&name)?;

    eprintln!(
        "fored: robot {robot} {model:?} cell {cell} group {group} listening to {groups:?} on \
         {interface}, port {port}, bus port {bus_port}, queries on {name:?}, publish CPU {cpu}, \
         peers {peers:?}, {} joints from {urdf_path}",
        shape.tree().joint_count()
    );
    let state_socket = states.as_ref().unwrap_or(&unicast).try_clone()?;
    let daemon = Arc::new(Daemon {
        robot,
        cell,
        model,
        interface,
        states: state_socket,
        membership: Mutex::new(Membership {
            cells: [cell].into_iter().collect(),
        }),
        regions: cells::demo()?,
        listen_cells: listen_cells.into_iter().collect(),
        shape,
        unicast,
        joints: Mutex::new(None),
        neighbours: Mutex::new(Neighbours::new(robot)),
        peers: Mutex::new(
            peers
                .iter()
                .map(|peer| (peer.robot, (SocketAddr::V4(peer.address), true)))
                .collect(),
        ),
        counters: Counters::default(),
        ping_seq: AtomicU32::new(0),
    });

    // The query thread first: on QNX a controller's connection waits until it is serving.
    spawn("queries", &daemon, move |daemon| daemon.serve(queries))?;
    spawn("bus", &daemon, move |daemon| daemon.read_bus(&bus))?;
    spawn("publish", &daemon, move |daemon| daemon.publish(cpu))?;
    spawn("receive", &daemon, |daemon| daemon.receive(&daemon.unicast))?;
    if let Some(states) = states {
        spawn("states", &daemon, move |daemon| daemon.receive(&states))?;
    }
    spawn("ping", &daemon, Daemon::ping)?;
    spawn("view", &daemon, Daemon::publish_views)?;
    let mut publishing = false;
    loop {
        thread::sleep(LOG_PERIOD);
        daemon.log_counters(quiet, &mut publishing);
    }
}

/// Runs `work` on a named thread. The daemon cannot do its job without any one of its threads,
/// so a thread that fails ends the process.
fn spawn(
    name: &'static str,
    daemon: &Arc<Daemon>,
    work: impl FnOnce(&Daemon) -> anyhow::Result<Infallible> + Send + 'static,
) -> anyhow::Result<()> {
    let daemon = Arc::clone(daemon);
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let Err(error) = work(&daemon);
            eprintln!("fored: the {name} thread failed: {error:#}");
            std::process::exit(1);
        })
        .with_context(|| format!("starting the {name} thread"))?;
    Ok(())
}

/// A short name for why a datagram on the bus was refused, to log each reason once.
fn rejection_kind(error: &anyhow::Error) -> &'static str {
    if error.is::<StampedAhead>() {
        return "stamped ahead";
    }
    if error.is::<WireError>() {
        return "not a message";
    }
    match error.downcast_ref::<TwinError>() {
        Some(TwinError::NotAState) => "not a state",
        Some(TwinError::WrongModel { .. }) => "another model",
        Some(TwinError::Kinematics(KinematicsError::OutOfLimits { .. })) => "outside limits",
        Some(TwinError::Kinematics(KinematicsError::JointCount { .. })) => "joint count",
        Some(TwinError::Kinematics(_)) => "kinematics",
        Some(TwinError::Cone(_)) => "capsules",
        None => "another robot",
    }
}

impl Daemon {
    fn serve(&self, mut queries: local::Server) -> anyhow::Result<Infallible> {
        cli::set_priority(PROGRAM, Priority::QUERY_SERVER)?;
        match queries.serve(|_request| {
            let answer = self.clearance();
            self.counters.queries.fetch_add(1, Ordering::Relaxed);
            let gap = match answer {
                Answer::Measured { gap_m, .. } => gap_m,
                Answer::NoNeighbours => f32::INFINITY,
                Answer::Untrusted { .. } => f32::NEG_INFINITY,
            };
            self.counters
                .latest_gap
                .store(gap.to_bits(), Ordering::Relaxed);
            answer
        })? {}
    }

    /// How clear the robot's planned pose is of its neighbours' cones right now.
    fn clearance(&self) -> Answer {
        let untrusted = Answer::Untrusted {
            neighbour: self.robot,
        };
        // Nothing says where this robot is, so nothing says it is clear.
        let Some(joints) = self.fresh_joints() else {
            return untrusted;
        };
        let planned = self
            .shape
            .checked(&joints)
            .and_then(|state| self.shape.capsules(state.pose, &state.plan));
        if planned.is_err() {
            self.counters
                .untrusted_plans
                .fetch_add(1, Ordering::Relaxed);
        }
        // The lock is held for a copy of pointers and ages; the geometry runs outside it. The
        // clock is read with the lock held, so no state taken in since is newer than it.
        let snapshot = {
            let mut neighbours = locked(&self.neighbours);
            neighbours.snapshot(time::now_ns())
        };
        snapshot.clearance(self.robot, planned.ok().as_deref())
    }

    fn read_bus(&self, bus: &UdpSocket) -> anyhow::Result<Infallible> {
        let mut datagram = [0; wire::MAX_DATAGRAM];
        let mut logged = BTreeSet::new();
        loop {
            let (length, _) = bus
                .recv_from(&mut datagram)
                .context("receiving from the robot's bus")?;
            let received_ns = time::now_ns();
            match self.checked_joint_state(&datagram[..length], received_ns) {
                Ok(joint_state) => {
                    let latest = Some(Arc::new(joint_state));
                    // The one before is dropped after the lock is released.
                    let _previous = std::mem::replace(&mut *locked(&self.joints), latest);
                }
                Err(error) => {
                    self.counters
                        .rejected_joint_states
                        .fetch_add(1, Ordering::Relaxed);
                    if logged.insert(rejection_kind(&error)) {
                        eprintln!("fored: not publishing a joint state: {error:#}");
                    }
                }
            }
        }
    }

    /// The joint state in a datagram from the robot's bus that arrived at `received_ns`, if it
    /// is one this robot could be in. Its capsules are left to the publish thread.
    fn checked_joint_state(&self, datagram: &[u8], received_ns: u64) -> anyhow::Result<Message> {
        let message = Message::decode(datagram)?;
        anyhow::ensure!(
            message.robot == self.robot,
            "the state is from robot {}, and this is robot {}",
            message.robot,
            self.robot
        );
        if message.sent_ns > received_ns {
            return Err(StampedAhead {
                ahead_ns: message.sent_ns - received_ns,
            }
            .into());
        }
        self.shape.checked(&message)?;
        Ok(message)
    }

    /// The real-time loop: every period, the robot's latest joints as capsules, to the cell.
    fn publish(&self, cpu: usize) -> anyhow::Result<Infallible> {
        cli::set_priority(PROGRAM, Priority::PUBLISH)?;
        cli::keep_on_cpu(PROGRAM, cpu)?;
        let mut ticker = Ticker::new(PUBLISH_PERIOD, Priority::PUBLISH)?;
        let socket = SockRef::from(&self.unicast);
        // Each period still allocates the published state's joints, plan and capsules, and
        // the link frames they come from.
        let mut bytes = Vec::with_capacity(wire::MAX_DATAGRAM);
        let mut seq: u32 = 0;
        let mut handover = Handover::default();
        loop {
            let tick = ticker.wait()?;
            self.counters
                .missed
                .fetch_add(tick.missed, Ordering::Relaxed);
            let joints = self.fresh_joints();
            // Silence is the safe thing to send: every neighbour's cone of this robot grows.
            self.counters
                .publishing
                .store(joints.is_some(), Ordering::Relaxed);
            let Some(joints) = joints else {
                continue;
            };
            let Ok(mut message) = self.shape.published(&joints, self.cell, seq) else {
                self.counters.unpublishable.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            let wire::Body::State(state) = &mut message.body else {
                continue;
            };
            let mut membership = locked(&self.membership);
            let mut next = membership.clone();
            next.update(
                &self.regions,
                state.pose,
                self.shape.reach(),
                Limits::of(self.model).base_speed,
                Duration::from_nanos(time::now_ns().saturating_sub(joints.sent_ns)),
            );
            if self.model == Model::RebotArm {
                next.cells.insert(self.cell);
            }
            handover.publish(
                &mut membership,
                next,
                &mut message,
                |cell, joining| {
                    if !self.listen_cells.contains(&cell) {
                        let group = net::cell_group(cell)?;
                        if joining {
                            self.states.join_multicast_v4(&group, &self.interface)?;
                        } else {
                            self.states.leave_multicast_v4(&group, &self.interface)?;
                            locked(&self.neighbours).leave_cell(cell);
                        }
                    }
                    let counter = if joining {
                        &self.counters.joined
                    } else {
                        &self.counters.left
                    };
                    counter.fetch_add(1, Ordering::Relaxed);
                    Ok(())
                },
                |cell, message| {
                    message.encode_into(&mut bytes)?;
                    let to =
                        SockAddr::from(SocketAddrV4::new(net::cell_group(cell)?, net::STATE_PORT));
                    if socket
                        .send_to_with_flags(&bytes, &to, libc::MSG_DONTWAIT)
                        .is_err()
                    {
                        self.counters.send_failed.fetch_add(1, Ordering::Relaxed);
                    } else if matches!(message.body, wire::Body::State(_)) {
                        self.counters.published.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(())
                },
            )?;
            seq = seq.wrapping_add(1);
        }
    }

    fn receive(&self, socket: &UdpSocket) -> anyhow::Result<Infallible> {
        let mut datagram = [0; wire::MAX_DATAGRAM];
        loop {
            let (length, from) = socket
                .recv_from(&mut datagram)
                .context("receiving from the network")?;
            let received_ns = time::now_ns();
            match Message::decode(&datagram[..length]) {
                Ok(message) => self.take_in(message, from, received_ns)?,
                Err(_) => {
                    self.counters.dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }

    fn take_in(&self, message: Message, from: SocketAddr, received_ns: u64) -> anyhow::Result<()> {
        let Message {
            robot,
            seq,
            sent_ns,
            body,
        } = message;
        let counters = &self.counters;
        let count = |counter: &AtomicU64| counter.fetch_add(1, Ordering::Relaxed);
        match body {
            wire::Body::State(state) => {
                let membership = locked(&self.membership);
                if !membership.cells.contains(&state.cell)
                    && !self.listen_cells.contains(&state.cell)
                {
                    return Ok(());
                }
                let newly_heard = !locked(&self.neighbours).contains(robot);
                let capsules: Arc<[Capsule]> = state.capsules.into();
                let heard = locked(&self.neighbours).state(Received {
                    cell: state.cell,
                    robot,
                    seq,
                    sent_ns,
                    received_ns,
                    capsules,
                });
                drop(membership);
                match heard {
                    Heard::Kept | Heard::Restarted => {
                        count(&counters.heard);
                        // States leave from the port their sender takes pings on.
                        let mut peers = locked(&self.peers);
                        let known = peers.entry(robot).or_insert((from, false));
                        if !known.1 {
                            known.0 = from;
                        }
                    }
                    Heard::Own => {}
                    Heard::Duplicate => {
                        count(&counters.duplicates);
                    }
                    Heard::Late => {
                        count(&counters.late);
                    }
                    Heard::Backlog => {
                        count(&counters.backlog);
                    }
                    Heard::TableFull => {
                        if count(&counters.table_full) == 0 {
                            eprintln!(
                                "fored: robot {robot} is one neighbour more than {} and cannot \
                                 be held: every query is untrusted from now on",
                                twin::MAX_NEIGHBOURS
                            );
                        }
                    }
                }
                if robot != self.robot
                    && (newly_heard || heard == Heard::Restarted)
                    && matches!(heard, Heard::Kept | Heard::Restarted)
                {
                    self.ping_one(robot, from)?;
                }
                if heard == Heard::Restarted {
                    count(&counters.restarts);
                }
            }
            wire::Body::Ping => {
                let pong = Message {
                    robot: self.robot,
                    seq,
                    sent_ns: time::now_ns(),
                    body: wire::Body::Pong {
                        ping_sent_ns: sent_ns,
                        ping_received_ns: received_ns,
                    },
                };
                self.send(&pong, from)?;
            }
            wire::Body::Pong {
                ping_sent_ns,
                ping_received_ns,
            } => {
                let exchange = Exchange {
                    ping_sent_ns,
                    ping_received_ns,
                    pong_sent_ns: sent_ns,
                    pong_received_ns: received_ns,
                };
                let ponged = locked(&self.neighbours).pong(robot, exchange);
                match ponged {
                    Ponged::Recorded => count(&counters.pongs),
                    Ponged::Unmatched | Ponged::Refused(_) | Ponged::TableFull => {
                        count(&counters.dropped)
                    }
                };
            }
            wire::Body::SetDelay { hold_ms } => {
                locked(&self.neighbours).set_hold(hold_ms);
                count(&counters.set_delays);
            }
            wire::Body::Leave { cell } => {
                if locked(&self.neighbours).leave(robot, cell, seq) {
                    locked(&self.peers).remove(&robot);
                }
            }
            wire::Body::View(_) => {
                count(&counters.dropped);
            }
        }
        Ok(())
    }

    fn ping(&self) -> anyhow::Result<Infallible> {
        let mut ticker = Ticker::new(PING_PERIOD, rt::current_priority())?;
        loop {
            ticker.wait()?;
            let peers = locked(&self.peers)
                .iter()
                .map(|(robot, (address, _))| (*robot, *address))
                .collect::<Vec<_>>();
            peers
                .into_iter()
                .try_for_each(|(robot, address)| self.ping_one(robot, address))?;
        }
    }

    fn ping_one(&self, robot: u32, address: SocketAddr) -> anyhow::Result<()> {
        let sent_ns = time::now_ns();
        locked(&self.neighbours).ping(robot, sent_ns);
        self.send(
            &Message {
                robot: self.robot,
                seq: self.ping_seq.fetch_add(1, Ordering::Relaxed),
                sent_ns,
                body: wire::Body::Ping,
            },
            address,
        )
    }

    fn publish_views(&self) -> anyhow::Result<Infallible> {
        let to = SocketAddrV4::new(net::VIEWS_GROUP, net::VIEWS_PORT);
        let mut ticker = Ticker::new(VIEW_PERIOD, rt::current_priority())?;
        let mut seq: u32 = 0;
        loop {
            ticker.wait()?;
            let snapshot = {
                let mut neighbours = locked(&self.neighbours);
                neighbours.snapshot(time::now_ns())
            };
            let view = Message {
                robot: self.robot,
                seq,
                sent_ns: snapshot.at_ns,
                body: wire::Body::View(snapshot.view()),
            };
            self.send(&view, to)?;
            seq = seq.wrapping_add(1);
        }
    }

    /// Says when publishing starts or stops, and unless `quiet` prints every counter.
    fn log_counters(&self, quiet: bool, publishing: &mut bool) {
        let counters = &self.counters;
        let now_publishing = counters.publishing.load(Ordering::Relaxed);
        if std::mem::replace(publishing, now_publishing) != now_publishing {
            match now_publishing {
                true => eprintln!("fored: publishing: joint states are arriving"),
                false => eprintln!(
                    "fored: not publishing: no joint state newer than {:?}",
                    Duration::from_nanos(twin::MAX_JOINT_AGE_NS)
                ),
            }
        }
        if quiet {
            return;
        }
        let count = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        let snapshot = {
            let mut neighbours = locked(&self.neighbours);
            neighbours.snapshot(time::now_ns())
        };
        let microseconds =
            |ns: Option<u64>| ns.map_or("none".to_owned(), |ns| (ns / NS_PER_US).to_string());
        let neighbours = snapshot
            .seen
            .iter()
            .map(|seen| {
                format!(
                    " [robot {} age_us {} delay_us {}]",
                    seen.robot,
                    microseconds(seen.age_ns),
                    microseconds(seen.delay_ns)
                )
            })
            .collect::<String>();
        eprintln!(
            "fored: published {} missed {} send_failed {} unpublishable {} heard {} late {} \
             duplicates {} backlog {} table_full {} restarts {} rejected {} dropped {} pongs {} queries {} \
             untrusted_plans {} gap_m {:.3} hold_ms {} set_delays {} neighbours {}{neighbours} \
             joins {} leaves {} cells {:?}",
            count(&counters.published),
            count(&counters.missed),
            count(&counters.send_failed),
            count(&counters.unpublishable),
            count(&counters.heard),
            count(&counters.late),
            count(&counters.duplicates),
            count(&counters.backlog),
            count(&counters.table_full),
            count(&counters.restarts),
            count(&counters.rejected_joint_states),
            count(&counters.dropped),
            count(&counters.pongs),
            count(&counters.queries),
            count(&counters.untrusted_plans),
            f32::from_bits(counters.latest_gap.load(Ordering::Relaxed)),
            Duration::from_nanos(snapshot.hold_ns).as_millis(),
            count(&counters.set_delays),
            snapshot.seen.len(),
            count(&counters.joined),
            count(&counters.left),
            locked(&self.membership).cells,
        );
    }

    /// The latest joint state, if it is fresh.
    fn fresh_joints(&self) -> Option<Arc<Message>> {
        let latest = locked(&self.joints).clone()?;
        // Read once the joint state is in hand, so that an honest stamp is never ahead of it.
        let now_ns = time::now_ns();
        (!twin::joints_are_stale(latest.sent_ns, now_ns)).then_some(latest)
    }

    fn send(&self, message: &Message, to: impl Into<SocketAddr>) -> anyhow::Result<()> {
        let bytes = message.encode().context("encoding a message")?;
        // A send the system refuses is a lost datagram, which every receiver allows for.
        if self.unicast.send_to(&bytes, to.into()).is_err() {
            self.counters.send_failed.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod handover_tests {
    use std::cell::RefCell;

    use super::*;

    fn message() -> Message {
        Message {
            robot: 1,
            seq: 10,
            sent_ns: 100,
            body: wire::Body::State(wire::State {
                model: Model::RebotArm,
                cell: 0,
                pose: wire::Pose {
                    x: 0.,
                    y: 0.,
                    yaw: 0.,
                },
                horizon_ms: 0,
                joints: vec![],
                plan: vec![],
                capsules: vec![],
            }),
        }
    }

    #[test]
    fn subscriptions_precede_identical_sequence_cell_payloads() {
        let events = RefCell::new(Vec::new());
        let mut handover = Handover::default();
        let mut membership = Membership::default();
        let original = message();
        handover
            .publish(
                &mut membership,
                Membership {
                    cells: [0, 1].into(),
                },
                &mut original.clone(),
                |cell, joining| {
                    assert!(joining);
                    events.borrow_mut().push((cell, None));
                    Ok(())
                },
                |cell, message| {
                    events.borrow_mut().push((cell, Some(message.clone())));
                    Ok(())
                },
            )
            .expect("subscriptions and sends succeed");
        let events = events.into_inner();
        assert_eq!(&events[..2], &[(0, None), (1, None)]);
        let expected = (0..=1)
            .map(|cell| {
                let mut message = original.clone();
                if let wire::Body::State(state) = &mut message.body {
                    state.cell = cell;
                }
                (cell, Some(message))
            })
            .collect::<Vec<_>>();
        assert_eq!(&events[2..], expected);
    }

    #[test]
    fn failed_join_aborts_before_sending_or_committing_membership() {
        let mut membership = Membership { cells: [0].into() };
        let result = Handover::default().publish(
            &mut membership,
            Membership {
                cells: [0, 1].into(),
            },
            &mut message(),
            |_, _| anyhow::bail!("join failed"),
            |_, _| panic!("must not send"),
        );
        assert!(result.is_err());
        assert_eq!(membership.cells, [0].into());
    }

    #[test]
    fn five_leave_attempts_even_when_datagrams_are_lost() {
        let mut handover = Handover::default();
        let mut membership = Membership { cells: [0].into() };
        let mut attempts = Vec::new();
        for tick in 0..7 {
            let mut message = message();
            message.seq += tick;
            handover
                .publish(
                    &mut membership,
                    Membership::default(),
                    &mut message,
                    |_, _| Ok(()),
                    |cell, message| {
                        // A send failure is counted as a lost datagram by the socket adapter.
                        attempts.push((cell, message.seq, tick));
                        Ok(())
                    },
                )
                .expect("lost datagrams do not stop retries");
        }
        assert_eq!(
            attempts,
            [(0, 10, 0), (0, 10, 1), (0, 10, 2), (0, 10, 3), (0, 10, 4)]
        );
    }

    #[test]
    fn rejoin_cancels_pending_leaves() {
        let mut handover = Handover::default();
        let mut membership = Membership { cells: [0].into() };
        handover
            .publish(
                &mut membership,
                Membership::default(),
                &mut message(),
                |_, _| Ok(()),
                |_, _| Ok(()),
            )
            .expect("depart");
        let mut bodies = Vec::new();
        for seq in 11..18 {
            let mut message = message();
            message.seq = seq;
            handover
                .publish(
                    &mut membership,
                    Membership { cells: [0].into() },
                    &mut message,
                    |_, _| Ok(()),
                    |_, message| {
                        bodies.push(message.body.clone());
                        Ok(())
                    },
                )
                .expect("rejoin and publish");
        }
        assert_eq!(bodies, vec![message().body; 7]);
    }
}
