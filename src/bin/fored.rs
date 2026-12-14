//! The twin daemon: one per robot. `fored --help` lists its options.
//!
//! It publishes the joints and model identity its robot reports to the cell's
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
//! | ingest  | 10              | either network socket       | `receive`       | UDP and poll   |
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
use std::os::fd::AsRawFd;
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
use fore::joints::KinematicsError;
use fore::local;
use fore::local::Answer;
use fore::model::Limits;
use fore::net;
use fore::rt;
use fore::rt::Priority;
use fore::rt::Ticker;
use fore::time;
use fore::twin;
use fore::twin::Heard;
use fore::twin::Neighbours;
use fore::twin::Ponged;
use fore::twin::Shape;
use fore::twin::TwinError;
use fore::wire;
use fore::wire::Message;
use fore::wire::Model;
use fore::wire::WireError;
use socket2::SockAddr;
use socket2::SockRef;

const INGEST_POLL_MS: libc::c_int = 20;

const PROGRAM: &str = "fored";
const USAGE: &str = "\
fored --id <n> --model rebot-arm|rpo|golf-ball|golfer|target --cell <n>
      [--urdf <file>]                 required for arms/walkers; omitted for embedded golf-ball
      [--layout jobs|five|arms|fore|fore-deaf]        mounting layout (default five)
      [--arm-urdf <file>]              other arm model (default models/ or /data on QNX)
      [--humanoid-urdf <file>]         other humanoid model
      [--listen-cell <n>]...           another cell whose states to hear
      [--expect <id>@<model>@<x>,<y>,<yaw>]...  initial fleet required before motion
      [--peer <id>@<address>[:<port>]]...  a robot to ping before it is heard
      [--interface <address>]          the local address multicast uses (default: the system's)
      [--port <n>]                     where pings, pongs and set-delay arrive (default 7400)
      [--bus-port <n>]                 where the robot's joint states arrive (default 7401)
      [--name <name>]                  the name queries are served under (default fore-query-<id>)
      [--cpu <n>]                      the CPU the publish thread is kept on (default: the last)
      [--ground-only <z>]              trusted contract: all bodies listed, only unlisted obstacle is ground
      [--quiet]                        no line of counters each second

Two daemons on one machine need different --port, --bus-port and --name.
";

const PUBLISH_PERIOD: Duration = cells::UPDATE_BUDGET;
const VIEW_PERIOD: Duration = Duration::from_millis(20);
const PING_PERIOD: Duration = Duration::from_secs(1);
const LOG_PERIOD: Duration = Duration::from_secs(1);
const NS_PER_US: u64 = 1_000;
const LEAVE_REPEATS: u8 = 5;

const LATENCY_BINS: usize = 16;

#[derive(Default)]
struct Latency {
    bins: [AtomicU64; LATENCY_BINS],
}

impl Latency {
    fn record(&self, ns: u64) {
        let us = ns.div_ceil(NS_PER_US).max(1);
        let bin = (u64::BITS - (us - 1).leading_zeros()) as usize;
        self.bins[bin.min(LATENCY_BINS - 1)].fetch_add(1, Ordering::Relaxed);
    }

    fn counts(&self) -> [u64; LATENCY_BINS] {
        std::array::from_fn(|index| self.bins[index].load(Ordering::Relaxed))
    }
}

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
    unknown_model: AtomicU64,
    commit_delay_ns: AtomicU64,
    ingest: Latency,
    query_lock_wait: Latency,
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

#[derive(Default)]
struct ControllerSession {
    generation: Option<u64>,
    ready: bool,
}

impl ControllerSession {
    fn begin(&mut self, generation: u64) {
        if self.generation != Some(generation) {
            self.generation = Some(generation);
            self.ready = false;
        }
    }

    fn missing(&mut self, snapshot: &fore::twin::Snapshot, expected: &[u32]) -> Option<u32> {
        if !self.ready {
            if let Some(robot) = snapshot.missing_expected(expected.iter().copied()) {
                return Some(robot);
            }
            self.ready = true;
        }
        None
    }
}

struct Daemon {
    deaf_to: Option<u32>,
    ground_z: Option<f64>,
    robot: u32,
    expected: Vec<u32>,
    cell: u8,
    model: Model,
    interface: Ipv4Addr,
    states: UdpSocket,
    membership: Mutex<[bool; 256]>,
    regions: Vec<cells::Cell>,
    listen_cells: BTreeSet<u8>,
    shape: Shape,
    models: fore::bounds::Models,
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
    let ground_z: Option<f64> = args.optional("--ground-only")?;
    anyhow::ensure!(
        ground_z.is_none_or(f64::is_finite),
        "ground height must be finite"
    );
    let layout = args
        .optional::<String>("--layout")?
        .unwrap_or_else(|| "five".into());
    anyhow::ensure!(
        ["five", "arms", "jobs", "fore", "fore-deaf"].contains(&layout.as_str()),
        "unknown layout {layout}"
    );
    let jobs = layout == "jobs";
    let fore_scene = layout.starts_with("fore");
    let deaf_to = args
        .optional::<u32>("--deaf-to")?
        .or(if layout == "fore-deaf" {
            Some(21)
        } else {
            None
        });
    let robot: u32 = args.required("--id")?;
    let model: Model = args.required("--model")?;
    let cell: u8 = args.required("--cell")?;
    let urdf_path: Option<String> = args.optional("--urdf")?;
    let arm_urdf: Option<String> = args.optional("--arm-urdf")?;
    let humanoid_urdf: Option<String> = args.optional("--humanoid-urdf")?;
    let listen_cells: Vec<u8> = args.all("--listen-cell")?;
    let peers: Vec<Peer> = args.all("--peer")?;
    let expected: Vec<cli::Expected> = args.all("--expect")?;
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
        !expected.is_empty(),
        "--expect must list the fleet, including this robot"
    );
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

    let shape = if matches!(model, Model::Golfer | Model::Target) {
        fore::fore_scene::humanoid(model)?
    } else if model == Model::GolfBall {
        anyhow::ensure!(
            urdf_path.is_none() || fore_scene,
            "golf-ball uses its embedded model; omit --urdf"
        );
        fore::ballistic::shape()?
    } else {
        let urdf_path = urdf_path
            .as_deref()
            .context("--urdf is required for articulated models")?;
        Shape::load_urdf_with_sizes(
            model,
            std::path::Path::new(urdf_path),
            if jobs && model == Model::RebotArm {
                &fore::model::JOBS_ARM
            } else {
                fore::model::Sizes::of(model)
            },
        )
        .with_context(|| format!("in {urdf_path}"))?
    };
    let urdf_path = urdf_path.as_deref().unwrap_or("embedded golf-ball");
    let kinds = if fore_scene {
        vec![Model::Golfer, Model::GolfBall, Model::Target]
    } else {
        vec![Model::RebotArm, Model::Rpo, Model::GolfBall]
    };
    let models = kinds
        .into_iter()
        .map(|kind| {
            if matches!(kind, Model::Golfer | Model::Target) {
                return fore::fore_scene::humanoid(kind).context("golf humanoid");
            }
            if kind == model {
                return Ok(shape.clone());
            }
            let path = match kind {
                Model::RebotArm => arm_urdf.as_deref().unwrap_or(fore::bounds::ARM_URDF_PATH),
                Model::GolfBall => return fore::ballistic::shape().context("golf-ball model"),
                Model::Golfer => "models/rpo/urdf/golfer.urdf",
                Model::Target => "models/rpo/urdf/target.urdf",
                Model::Rpo => humanoid_urdf
                    .as_deref()
                    .unwrap_or(fore::bounds::HUMANOID_URDF_PATH),
            };
            Shape::load_urdf_with_sizes(
                kind,
                std::path::Path::new(path),
                if jobs && kind == Model::RebotArm {
                    &fore::model::JOBS_ARM
                } else {
                    fore::model::Sizes::of(kind)
                },
            )
            .with_context(|| format!("in {path}"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let regions = if fore_scene {
        fore::fore_scene::cells()
    } else if jobs {
        cells::jobs()?
    } else {
        cells::demo()?
    };
    let mut expected = expected_neighbours(robot, &expected, &models, &regions, &listen_cells)?;
    let deaf_to = deaf_to.filter(|_| robot == 22);
    expected.retain(|id| Some(*id) != deaf_to);
    let models = fore::bounds::Models::new(models);
    let group = net::cell_group(cell)?;
    let groups = [cell]
        .iter()
        .chain(&listen_cells)
        .map(|cell| net::cell_group(*cell))
        .collect::<Result<BTreeSet<_>, _>>()?
        .into_iter()
        .collect::<Vec<_>>();
    let neighbours = Neighbours::new(robot);
    let configured_peers = peers
        .iter()
        .filter(|peer| Some(peer.robot) != deaf_to)
        .map(|peer| (peer.robot, (SocketAddr::V4(peer.address), true)))
        .collect();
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
        deaf_to,
        ground_z: if fore_scene { Some(0.) } else { ground_z },
        robot,
        expected,
        cell,
        model,
        interface,
        states: state_socket,
        membership: Mutex::new(std::array::from_fn(|index| index == usize::from(cell))),
        regions,
        listen_cells: listen_cells.into_iter().collect(),
        shape,
        models,
        unicast,
        joints: Mutex::new(None),
        neighbours: Mutex::new(neighbours),
        peers: Mutex::new(configured_peers),
        counters: Counters::default(),
        ping_seq: AtomicU32::new(0),
    });

    // The query thread first: on QNX a controller's connection waits until it is serving.
    spawn("queries", &daemon, move |daemon| daemon.serve(queries))?;
    spawn("bus", &daemon, move |daemon| daemon.read_bus(&bus))?;
    spawn("publish", &daemon, move |daemon| daemon.publish(cpu))?;
    spawn("ingest", &daemon, move |daemon| {
        daemon.receive(states.as_ref())
    })?;
    spawn("ping", &daemon, Daemon::ping)?;
    spawn("view", &daemon, Daemon::publish_views)?;
    eprintln!("fored: ready: sockets open and all workers started");
    let mut publishing = false;
    loop {
        thread::sleep(LOG_PERIOD);
        daemon.log_counters(quiet, &mut publishing);
    }
}

fn expected_neighbours(
    own: u32,
    fleet: &[cli::Expected],
    models: &[Shape],
    regions: &[cells::Cell],
    listen_cells: &[u8],
) -> anyhow::Result<Vec<u32>> {
    for (index, a) in fleet.iter().enumerate() {
        for b in &fleet[index + 1..] {
            if Limits::of(a.model).base_speed == 0.
                && Limits::of(b.model).base_speed == 0.
                && cells::cell_at(regions, a.base) != cells::cell_at(regions, b.base)
            {
                let reach = |model| {
                    models
                        .iter()
                        .find(|shape| shape.model() == model)
                        .map(Shape::reach)
                        .context("expected robot model is not loaded")
                };
                let clearance =
                    cells::fixed_clearance(a.base, reach(a.model)?, b.base, reach(b.model)?);
                anyhow::ensure!(
                    clearance > 0.,
                    concat!(
                        "fixed robots {} and {} in different cells ",
                        "have reach clearance {:.6} m"
                    ),
                    a.robot,
                    b.robot,
                    clearance
                );
            }
        }
    }
    let memberships = fleet
        .iter()
        .map(|expected| {
            let shape = models
                .iter()
                .find(|shape| shape.model() == expected.model)
                .context("expected robot model is not loaded")?;
            let mut membership = Membership::default();
            membership.update(
                regions,
                expected.base,
                shape.reach(),
                Limits::of(expected.model).base_speed,
                Duration::ZERO,
            );
            Ok((expected.robot, membership))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let mut own_cells = memberships
        .iter()
        .find(|(robot, _)| *robot == own)
        .context("--expect must include this robot's initial model and base")?
        .1
        .cells
        .clone();
    own_cells.extend(listen_cells);
    Ok(memberships
        .iter()
        .filter(|(robot, membership)| *robot != own && !membership.cells.is_disjoint(&own_cells))
        .map(|(robot, _)| *robot)
        .collect())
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
        Some(TwinError::WrongModel { .. } | TwinError::ModelMismatch) => "another model",
        Some(TwinError::Kinematics(KinematicsError::OutOfLimits { .. })) => "outside limits",
        Some(TwinError::Kinematics(KinematicsError::JointCount { .. })) => "joint count",
        Some(TwinError::Kinematics(_)) => "kinematics",
        Some(TwinError::Cone(_) | TwinError::TooManyLinks) => "capsules",
        Some(_) => "geometry",
        None => "another robot",
    }
}

impl Daemon {
    fn serve(&self, mut queries: local::Server) -> anyhow::Result<Infallible> {
        cli::set_priority(PROGRAM, Priority::QUERY_SERVER)?;
        let mut workspace = fore::bounds::Workspace::for_shape(&self.shape)?;
        let mut controller = ControllerSession::default();
        match queries.serve_ready(|request, session| {
            controller.begin(session);
            let answer = self.clearance(&mut workspace, &request, &mut controller, time::now_ns);
            self.counters.queries.fetch_add(1, Ordering::Relaxed);
            let gap = match answer {
                Answer::Measured { gap_m, .. } => gap_m,
                Answer::NoNeighbours => f32::INFINITY,
                Answer::Untrusted { .. } => f32::NEG_INFINITY,
            };
            self.counters
                .latest_gap
                .store(gap.to_bits(), Ordering::Relaxed);
            let ready = controller.ready && !matches!(answer, Answer::Untrusted { .. });
            (answer, ready)
        })? {}
    }

    /// How clear the robot's planned pose is of its neighbours' cones right now.
    fn clearance(
        &self,
        workspace: &mut fore::bounds::Workspace,
        request: &local::Request,
        controller: &mut ControllerSession,
        now_ns: impl Fn() -> u64,
    ) -> Answer {
        let untrusted = Answer::Untrusted {
            neighbour: self.robot,
        };
        if request.model_id != self.shape.id()
            || twin::joints_are_stale(request.sampled_ns, now_ns())
            || request.joint_count as usize > wire::MAX_JOINTS
        {
            return untrusted;
        }
        let count = request.joint_count as usize;
        let pose = wire::Pose {
            x: request.pose[0],
            y: request.pose[1],
            yaw: request.pose[2],
        };
        let valid_sample = self.shape.check_pose(pose, &request.joints[..count]);
        let (current, golf) = if valid_sample.is_ok() {
            workspace
                .motion_poses(
                    &self.shape,
                    pose,
                    &request.joints[..count],
                    &request.plan[..count],
                )
                .unwrap_or((None, None))
        } else {
            (None, None)
        };
        if golf.is_none() {
            self.counters
                .untrusted_plans
                .fetch_add(1, Ordering::Relaxed);
        }
        // Clone held state references and ages under the lock; geometry runs outside it.
        // Read the clock under the lock so no state taken in since is newer than it.
        let before_lock = now_ns();
        let (snapshot, waited_ns) = {
            let mut neighbours = locked(&self.neighbours);
            let acquired_ns = now_ns();
            (
                neighbours.snapshot(acquired_ns),
                acquired_ns.saturating_sub(before_lock),
            )
        };
        self.counters.query_lock_wait.record(waited_ns);
        if let Some(neighbour) = controller.missing(&snapshot, &self.expected) {
            return Answer::Untrusted { neighbour };
        }
        if request.waypoint_count != 0 {
            return request.projected_clearance_in_environment(
                self.robot,
                &self.shape,
                &snapshot,
                self.ground_z,
                &mut twin::ProjectedWork::default(),
            );
        }
        if request.watch == 0 {
            snapshot.motion_clearance(self.robot, current, golf)
        } else {
            snapshot.watched_clearance(self.robot, golf, request.watch)
        }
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
    /// is one this robot could be in.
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

    fn publish(&self, cpu: usize) -> anyhow::Result<Infallible> {
        cli::set_priority(PROGRAM, Priority::PUBLISH)?;
        cli::keep_on_cpu(PROGRAM, cpu)?;
        let mut ticker = Ticker::new(PUBLISH_PERIOD, Priority::PUBLISH)?;
        let socket = SockRef::from(&self.unicast);
        let mut membership = Membership {
            cells: [self.cell].into(),
        };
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
            let mut next = membership.clone();
            next.update(
                &self.regions,
                state.pose,
                self.shape.reach(),
                Limits::of(self.model).base_speed,
                Duration::from_nanos(time::now_ns().saturating_sub(joints.sent_ns)),
            );
            if Limits::of(self.model).base_speed == 0. {
                next.cells = [self.cell].into();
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
                        }
                    }
                    {
                        let mut shared = locked(&self.membership);
                        shared[usize::from(cell)] = joining;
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

    fn receive(&self, states: Option<&UdpSocket>) -> anyhow::Result<Infallible> {
        let mut datagram = [0; wire::MAX_DATAGRAM];
        let mut refused_versions = BTreeSet::new();
        let mut workspace = fore::bounds::Workspace::default();
        let sockets = [Some(&self.unicast), states];
        let mut previous = *locked(&self.membership);
        loop {
            let current = *locked(&self.membership);
            previous
                .iter()
                .zip(current)
                .enumerate()
                .for_each(|(cell, (was, is))| {
                    if *was && !is && !self.listen_cells.contains(&(cell as u8)) {
                        locked(&self.neighbours).leave_cell(cell as u8);
                    }
                });
            previous = current;
            let mut polls = sockets.map(|socket| libc::pollfd {
                fd: socket.map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            });
            // SAFETY: polls is a live array of pollfd values for the duration of the call.
            let result =
                unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as _, INGEST_POLL_MS) };
            if result < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            for (socket, poll) in sockets.iter().zip(polls) {
                let Some(socket) = socket.filter(|_| poll.revents & libc::POLLIN != 0) else {
                    continue;
                };
                let (length, from) = socket
                    .recv_from(&mut datagram)
                    .context("receiving from the network")?;
                let received_ns = time::now_ns();
                match Message::decode(&datagram[..length]) {
                    Ok(message) => self.take_in(message, from, received_ns, &mut workspace)?,
                    Err(error) => {
                        if let WireError::UnsupportedVersion(version) = error
                            && refused_versions.insert(version)
                        {
                            eprintln!("fored: {error}");
                        }
                        self.counters.dropped.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
    }

    fn take_in(
        &self,
        message: Message,
        from: SocketAddr,
        received_ns: u64,
        workspace: &mut fore::bounds::Workspace,
    ) -> anyhow::Result<()> {
        if self.deaf_to == Some(message.robot) && !matches!(message.body, wire::Body::Ping) {
            return Ok(());
        }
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
                if robot == self.robot {
                    return Ok(());
                }
                if !locked(&self.membership)[usize::from(state.cell)]
                    && !self.listen_cells.contains(&state.cell)
                {
                    return Ok(());
                }
                let newly_heard = !locked(&self.neighbours).contains(robot);
                let before_ingest = time::now_ns();
                let heard = twin::ingest(
                    &mut &self.neighbours,
                    workspace,
                    &self.models,
                    &Message {
                        robot,
                        seq,
                        sent_ns,
                        body: wire::Body::State(state),
                    },
                    received_ns,
                );
                counters
                    .ingest
                    .record(time::now_ns().saturating_sub(before_ingest));
                let heard = match heard {
                    Ok(heard) => heard,
                    Err(_) => {
                        count(&counters.dropped);
                        return Ok(());
                    }
                };
                counters.commit_delay_ns.store(
                    time::now_ns().saturating_sub(received_ns),
                    Ordering::Relaxed,
                );
                match heard {
                    Heard::Kept | Heard::Restarted | Heard::UnknownModel => {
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
                if heard == Heard::UnknownModel {
                    count(&counters.unknown_model);
                }
                if robot != self.robot
                    && (newly_heard || heard == Heard::Restarted)
                    && matches!(heard, Heard::Kept | Heard::Restarted | Heard::UnknownModel)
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
                twin::ingest(
                    &mut &self.neighbours,
                    workspace,
                    &self.models,
                    &Message {
                        robot,
                        seq,
                        sent_ns,
                        body: wire::Body::Leave { cell },
                    },
                    received_ns,
                )?;
                if !locked(&self.neighbours).contains(robot) {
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
        let diagnostics = locked(&self.neighbours).diagnostics();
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
        let membership = *locked(&self.membership);
        let cells = membership
            .iter()
            .enumerate()
            .filter_map(|(cell, present)| present.then_some(cell))
            .collect::<Vec<_>>();
        eprintln!(
            "fored: published {} missed {} send_failed {} unpublishable {} heard {} late {} \
             duplicates {} backlog {} table_full {} restarts {} rejected {} dropped {} \
             pongs {} queries {} \
             untrusted_plans {} gap_m {:.3} hold_ms {} set_delays {} neighbours {}{neighbours} \
             joins {} leaves {} cells {:?} unknown_model {} commit_delay_ns {} startup {:?} \
             ingest_bins_us {:?} query_lock_wait_bins_us {:?}",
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
            cells,
            count(&counters.unknown_model),
            count(&counters.commit_delay_ns),
            diagnostics,
            counters.ingest.counts(),
            counters.query_lock_wait.counts(),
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
#[path = "../../tests/support/allocation.rs"]
mod allocation;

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
                ballistic: None,
                box_event: None,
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
                model_id: [0; 32],
            }),
        }
    }

    const NOW: u64 = 1_000_000_000;

    fn query_fixture(
        shape: Shape,
        measured: bool,
    ) -> (Daemon, wire::State, Arc<fore::bounds::OwnedState>) {
        let mut neighbours = Neighbours::new(1);
        neighbours.ping(2, NOW);
        assert_eq!(
            neighbours.pong(
                2,
                Exchange {
                    ping_sent_ns: NOW,
                    ping_received_ns: NOW,
                    pong_sent_ns: NOW,
                    pong_received_ns: NOW,
                }
            ),
            Ponged::Recorded
        );
        let obstacle = Arc::new(
            shape
                .positioned(
                    wire::Pose {
                        x: 10.,
                        y: 0.,
                        yaw: 0.,
                    },
                    &vec![0.; shape.tree().joint_count()],
                )
                .expect("obstacle pose"),
        );
        assert_eq!(
            neighbours.state(twin::Received {
                geometry: Some(obstacle.clone()),
                cell: 0,
                robot: 2,
                seq: 1,
                sent_ns: NOW,
                received_ns: NOW,
            }),
            Heard::Kept
        );
        let daemon = Daemon {
            deaf_to: None,
            ground_z: None,
            robot: 1,
            expected: if measured { vec![2] } else { vec![] },
            cell: 0,
            model: Model::RebotArm,
            interface: Ipv4Addr::LOCALHOST,
            states: UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("local socket"),
            unicast: UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("local socket"),
            membership: Mutex::new([false; 256]),
            regions: vec![],
            listen_cells: BTreeSet::new(),
            models: fore::bounds::Models::new(vec![shape.clone()]),
            shape,
            joints: Mutex::new(None),
            neighbours: Mutex::new(if measured {
                neighbours
            } else {
                Neighbours::new(1)
            }),
            peers: Mutex::new(BTreeMap::new()),
            counters: Counters::default(),
            ping_seq: AtomicU32::new(0),
        };
        let state = wire::State {
            ballistic: None,
            box_event: None,
            model: Model::RebotArm,
            cell: 0,
            pose: wire::Pose {
                x: 0.,
                y: 0.,
                yaw: 0.,
            },
            horizon_ms: 200,
            joints: vec![0.; daemon.shape.tree().joint_count()],
            plan: std::iter::once(0.25)
                .chain(std::iter::repeat_n(
                    0.,
                    daemon.shape.tree().joint_count() - 1,
                ))
                .collect(),
            model_id: daemon.shape.id(),
        };
        (daemon, state, obstacle)
    }

    #[test]
    fn deaf_target_still_answers_clock_pings_without_holding_ball_state() {
        let shape = Shape::from_urdf(Model::RebotArm, cells::ARM_URDF).expect("fixture");
        let (mut daemon, state, _) = query_fixture(shape, true);
        daemon.deaf_to = Some(21);
        locked(&daemon.membership)[0] = true;
        let mut work = fore::bounds::Workspace::for_shape(&daemon.shape).expect("workspace");
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("ping socket");
        sender
            .set_read_timeout(Some(Duration::from_millis(100)))
            .expect("timeout");
        let address = sender.local_addr().expect("address");
        daemon
            .take_in(
                Message {
                    robot: 21,
                    seq: 1,
                    sent_ns: NOW,
                    body: wire::Body::State(state),
                },
                address,
                NOW,
                &mut work,
            )
            .expect("ignored state");
        assert!(!locked(&daemon.neighbours).contains(21));
        daemon
            .take_in(
                Message {
                    robot: 21,
                    seq: 2,
                    sent_ns: NOW,
                    body: wire::Body::Ping,
                },
                address,
                NOW,
                &mut work,
            )
            .expect("ping reply");
        let mut bytes = [0; wire::MAX_DATAGRAM];
        let (n, _) = sender.recv_from(&mut bytes).expect("pong received");
        assert!(matches!(
            Message::decode(&bytes[..n]).expect("pong bytes").body,
            wire::Body::Pong {
                ping_sent_ns: NOW,
                ..
            }
        ));
        assert!(!locked(&daemon.neighbours).contains(21));
    }

    #[test]
    fn projected_queries_use_waypoints_and_require_expected_peers() {
        let xml = cells::ARM_URDF.replace(
            "</link>",
            "<collision><geometry><box size='0.1 0.1 0.1'/></geometry></collision></link>",
        );
        let shape = Shape::from_urdf(Model::RebotArm, &xml).expect("arm fixture");
        let (daemon, state, _) = query_fixture(shape, true);
        let mut workspace = fore::bounds::Workspace::for_shape(&daemon.shape).expect("workspace");
        let hold = local::Waypoint::new(0, state.pose, &state.joints).expect("hold");
        let mut end = hold;
        end.offset_ns = 1_500_000_000;
        let request = local::Request::new(42, NOW, &state)
            .expect("request")
            .project(&[hold, end])
            .expect("path");
        let mut controller = ControllerSession::default();
        assert!(
            matches!(daemon.clearance(&mut workspace, &request, &mut controller, || NOW),
            Answer::Measured { gap_m, .. } if gap_m > 0.)
        );
        let mut next = hold;
        next.offset_ns = 10_000_000;
        end.pose[0] = 10.;
        let request = local::Request::new(43, NOW, &state)
            .expect("request")
            .project(&[hold, next, end])
            .expect("path");
        assert!(
            matches!(daemon.clearance(&mut workspace, &request, &mut controller, || NOW),
            Answer::Measured { gap_m, .. } if gap_m < 0.)
        );
        locked(&daemon.neighbours).forget(2);
        assert_eq!(
            daemon.clearance(
                &mut workspace,
                &request,
                &mut ControllerSession::default(),
                || NOW
            ),
            Answer::Untrusted { neighbour: 2 }
        );
    }

    #[test]
    fn overlapping_boxes_with_large_yaw_cannot_report_clearance() {
        const LARGE_YAW: f32 = f32::from_bits(0x60d5d494);
        let xml = cells::ARM_URDF.replacen(
            "</link>",
            concat!(
                "<collision><origin xyz='0.1 0 0'/><geometry>",
                "<box size='0.01 0.01 0.01'/></geometry></collision></link>"
            ),
            1,
        );
        let shape = Shape::from_urdf(Model::RebotArm, &xml).expect("small box geometry");
        let (daemon, mut state, _) = query_fixture(shape, true);
        let (sin, cos) = f64::from(LARGE_YAW).sin_cos();
        // The root boxes have the same centre in the original radian geometry.
        state.pose.x = (10.1 - 0.1 * cos) as f32;
        state.pose.y = (-0.1 * sin) as f32;
        state.pose.yaw = LARGE_YAW;
        state.plan.fill(0.);
        let request = local::Request::new(42, NOW, &state).expect("finite wire sample");
        let mut workspace =
            fore::bounds::Workspace::for_shape(&daemon.shape).expect("query workspace");
        assert_eq!(
            daemon.clearance(
                &mut workspace,
                &request,
                &mut ControllerSession::default(),
                || NOW
            ),
            Answer::Untrusted { neighbour: 1 }
        );
    }

    #[test]
    fn clearance_checks_query_sample_without_waiting_for_the_bus() {
        let xml = cells::ARM_URDF.replace(
            "</link>",
            "<collision><geometry><box size='0.1 0.1 0.1'/></geometry></collision></link>",
        );
        let shape = Shape::from_urdf(Model::RebotArm, &xml).expect("arm fixture");
        let (daemon, state, obstacle) = query_fixture(shape, true);
        let mut workspace =
            fore::bounds::Workspace::for_shape(&daemon.shape).expect("query workspace");
        let mut controller = ControllerSession::default();
        for (seq, x) in [(42, 0.), (43, 5.)] {
            let mut query_state = state.clone();
            query_state.pose.x = x;
            let request = local::Request::new(seq, NOW, &query_state).expect("bounded sample");
            let planned = daemon
                .shape
                .positioned(query_state.pose, &query_state.plan)
                .expect("planned geometry");
            let expected = Answer::Measured {
                gap_m: planned.gap(&obstacle, 0.).expect("finite gap"),
                neighbour: 2,
                neighbour_age_ns: 0,
                retreat_gain_m: 0.,
                watched_pose: None,
            };
            assert_eq!(
                daemon.clearance(&mut workspace, &request, &mut controller, || NOW),
                expected
            );
            // An unrelated bus sample must not change the answer to this query.
            *locked(&daemon.joints) = Some(Arc::new(Message {
                robot: 1,
                seq: seq + 10,
                sent_ns: NOW,
                body: wire::Body::State(state.clone()),
            }));
            assert_eq!(
                daemon.clearance(&mut workspace, &request, &mut controller, || NOW),
                expected
            );
        }
    }

    #[test]
    fn clearance_validates_samples_without_allocating() {
        for measured in [false, true] {
            let xml = cells::ARM_URDF.replace(
                "</link>",
                "<collision><geometry><box size='0.1 0.1 0.1'/></geometry></collision></link>",
            );
            let shape = Shape::from_urdf(Model::RebotArm, &xml).expect("arm fixture");
            let (daemon, state, obstacle) = query_fixture(shape, measured);
            let request = local::Request::new(42, NOW, &state).expect("bounded sample");
            let planned = daemon
                .shape
                .positioned(state.pose, &state.plan)
                .expect("valid plan");
            let accepted = if measured {
                Answer::Measured {
                    gap_m: planned.gap(&obstacle, 0.).expect("gap"),
                    neighbour: 2,
                    neighbour_age_ns: 0,
                    retreat_gain_m: 0.,
                    watched_pose: None,
                }
            } else {
                Answer::NoNeighbours
            };
            let refused = Answer::Untrusted {
                neighbour: daemon.robot,
            };
            let mut workspace =
                fore::bounds::Workspace::for_shape(&daemon.shape).expect("query workspace");
            let mut controller = ControllerSession::default();
            assert_eq!(
                daemon.clearance(&mut workspace, &request, &mut controller, || NOW),
                accepted
            );
            let mut check = |sample: local::Request, expected: Answer| {
                allocation::COUNT.set(Some(0));
                let answer = daemon.clearance(&mut workspace, &sample, &mut controller, || NOW);
                let allocations = allocation::COUNT.replace(None);
                assert_eq!(answer, expected, "sample {sample:?}, measured {measured}");
                assert_eq!(allocations, Some(0));
            };
            check(request, accepted);
            for joint_count in [
                0,
                request.joint_count - 1,
                request.joint_count + 1,
                wire::MAX_JOINTS as u32 + 1,
                u32::MAX,
            ] {
                check(
                    local::Request {
                        joint_count,
                        ..request
                    },
                    refused,
                );
            }
            check(
                local::Request {
                    model_id: [0; 32],
                    ..request
                },
                refused,
            );
            for (sampled_ns, expected) in [
                (NOW + 1, refused),
                (NOW - twin::MAX_JOINT_AGE_NS - 1, refused),
                (NOW - twin::MAX_JOINT_AGE_NS, accepted),
                (NOW - twin::MAX_JOINT_AGE_NS + 1, accepted),
            ] {
                check(
                    local::Request {
                        sampled_ns,
                        ..request
                    },
                    expected,
                );
            }
            for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                for component in 0..3 {
                    let mut invalid = request;
                    invalid.pose[component] = value;
                    check(invalid, refused);
                }
                for index in 0..request.joint_count as usize {
                    let mut invalid = request;
                    invalid.joints[index] = value;
                    check(invalid, refused);
                    let mut invalid = request;
                    invalid.plan[index] = value;
                    check(invalid, refused);
                }
                let mut unused = request;
                unused.joints[request.joint_count as usize..].fill(value);
                unused.plan[request.joint_count as usize..].fill(value);
                check(unused, accepted);
            }
            for (index, (_, joint)) in daemon.shape.tree().moving_joints().iter().enumerate() {
                let (lower, upper) = joint.limits_as_f32();
                for value in [lower.next_down(), upper.next_up()] {
                    let mut invalid = request;
                    invalid.joints[index] = value;
                    check(invalid, refused);
                    let mut invalid = request;
                    invalid.plan[index] = value;
                    check(invalid, refused);
                }
            }
        }
    }

    #[test]
    fn a_new_session_requires_departed_expected_robots_again() {
        let mut snapshot = fore::twin::Snapshot {
            at_ns: 0,
            seen: [fore::twin::Seen {
                geometry: None,
                robot: 2,
                seq: 0,
                state: Some(0),
                age_ns: Some(0),
                delay_ns: Some(0),
            }]
            .into_iter()
            .collect(),
            unlisted: None,
            hold_ns: 0,
        };
        let mut controller = ControllerSession::default();
        controller.begin(1);
        assert_eq!(controller.missing(&snapshot, &[2]), None);
        let present = snapshot.clone();
        snapshot.seen.clear();
        controller.begin(1);
        assert_eq!(controller.missing(&snapshot, &[2]), None);
        controller.begin(2);
        assert_eq!(controller.missing(&snapshot, &[2]), Some(2));
        assert!(!controller.ready);
        assert_eq!(controller.missing(&present, &[2]), None);
        assert!(controller.ready);
    }

    #[test]
    fn startup_expectations_keep_fixed_arms_local_and_include_the_visitor() {
        let models = [
            Shape::from_urdf(Model::RebotArm, cells::ARM_URDF).expect("arm"),
            Shape::from_urdf(Model::Rpo, include_str!("../cells/humanoid.urdf")).expect("humanoid"),
        ];
        let fleet = [
            "1@rebot-arm@-3.05,0,0",
            "2@rebot-arm@-1.35,0,3.1415927",
            "3@rebot-arm@1.35,0,0",
            "4@rebot-arm@3.05,0,3.1415927",
            "10@rpo@0,0,0",
        ]
        .into_iter()
        .map(|text| text.parse().expect("layout robot"))
        .collect::<Vec<cli::Expected>>();
        let regions = cells::demo().expect("regions");
        for (id, expected) in [
            (1, vec![2, 10]),
            (2, vec![1, 10]),
            (3, vec![4, 10]),
            (4, vec![3, 10]),
            (10, vec![1, 2, 3, 4]),
        ] {
            assert_eq!(
                expected_neighbours(id, &fleet, &models, &regions, &[]).expect("fleet"),
                expected
            );
        }
        // The tutorial arms may overlap within their shared home cell.
        let arms = ["1@rebot-arm@-1.7,0,0", "2@rebot-arm@-0.9,0,3.1415927"]
            .into_iter()
            .map(|text| text.parse().expect("arm layout"))
            .collect::<Vec<_>>();
        assert_eq!(
            expected_neighbours(1, &arms, &models, &regions, &[]).expect("arms"),
            [2]
        );
        // Moving the inner bases near the crossing invalidates fixed-cell isolation.
        let mut overlapping = fleet;
        overlapping[1].base.x = -0.1;
        overlapping[2].base.x = 0.1;
        assert!(expected_neighbours(1, &overlapping, &models, &regions, &[]).is_err());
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
