//! The stand-in for one robot and its controller. `fore-robot --help` lists its options.
//!
//! Every 10 ms, on a timer at priority 40, it moves the robot along its script, reports the
//! joints to its twin daemon and to the ground-truth group, and asks the daemon how clear its
//! planned motion is. It slows as the gap closes and holds position when the gap is under the
//! margin, a neighbour is untrusted or the daemon does not answer.

use std::io::Write;
use std::net::Ipv4Addr;
use std::net::SocketAddrV4;
use std::time::Duration;

use anyhow::Context;
use fore::cli;
use fore::cli::Args;
use fore::kinematics::Tree;
use fore::local;
use fore::local::Answer;
use fore::local::LocalError;
use fore::motion;
use fore::motion::Motion;
use fore::net;
use fore::rt::Priority;
use fore::rt::Ticker;
use fore::time;
use fore::wire;
use fore::wire::Message;
use fore::wire::Model;
use fore::wire::Pose;
use fore::wire::State;

const PROGRAM: &str = "fore-robot";
const USAGE: &str = "\
fore-robot --id <n> --model rebot-arm|rpo --cell <n> --base <x>,<y>,<yaw> --urdf <file>
           --script still|reach|walk
           [--seed <n>]             makes an arm's cycle longer, so arms drift out of step
           [--rate-scale <0 to 1>]  slows the script and lowers every rate cap
           [--ignore-twin]          never slow down, to show what the twin prevents
           [--interface <address>]  the local address multicast uses
           [--bus-port <n>]         where the twin daemon takes joint states (default 7401)
           [--name <name>]          the daemon's query name (default fore-query-<id>)
           [--quiet]                no status line each second
";

/// How long the controller waits for the daemon's answer before it holds position.
const QUERY_TIMEOUT: Duration = Duration::from_millis(5);
const RECONNECT_PERIOD: Duration = Duration::from_secs(1);
const STATUS_PERIOD: Duration = Duration::from_secs(1);
const NS_PER_US: f64 = 1_000.;

/// The controller's connection to the twin daemon, kept or retried.
struct Twin {
    name: String,
    client: Option<local::Client>,
    /// When to next try to connect, on [`time::now_ns`]'s clock.
    retry_at_ns: u64,
}

/// What one answered query told the controller.
struct Answered {
    answer: Answer,
    server_priority: Priority,
    round_trip_ns: u64,
}

impl Twin {
    /// The daemon's answer, or `None` while there is no connection to it. Without an answer,
    /// nothing is checking the path.
    fn ask(
        &mut self,
        now_ns: u64,
        request: local::Request,
        quiet: bool,
    ) -> Option<Result<Answered, LocalError>> {
        if self.client.is_none() && now_ns >= self.retry_at_ns {
            self.retry_at_ns = now_ns.saturating_add(duration_ns(RECONNECT_PERIOD));
            match local::Client::connect(&self.name, QUERY_TIMEOUT) {
                Ok(client) => self.client = Some(client),
                Err(error) if !quiet => log(format_args!("holding position: {error}")),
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
            server_priority: reply.server_priority,
            round_trip_ns,
        }))
    }
}

/// What the status line reports of the second just gone.
struct Status {
    /// The lowest speed scale the controller allowed.
    slowest: f64,
    queries: u64,
    unanswered: u64,
    latest_error: Option<LocalError>,
    round_trip_sum_ns: u64,
    round_trip_max_ns: u64,
    missed: u64,
    unsent: u64,
}

impl Status {
    fn new() -> Self {
        Self {
            slowest: 1.,
            queries: 0,
            unanswered: 0,
            latest_error: None,
            round_trip_sum_ns: 0,
            round_trip_max_ns: 0,
            missed: 0,
            unsent: 0,
        }
    }
}

fn duration_ns(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

/// Writes a line to stderr. A stderr that cannot be written to, such as a full disk's log,
/// is no reason to stop the control loop.
fn log(line: std::fmt::Arguments) {
    let _ = writeln!(std::io::stderr(), "{PROGRAM}: {line}");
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
    let base: Pose = args.required("--base")?;
    let urdf_path: String = args.required("--urdf")?;
    let script: String = args.required("--script")?;
    let seed = args.optional("--seed")?.unwrap_or(0);
    let rate_scale = args.optional("--rate-scale")?.unwrap_or(1.);
    let interface = args
        .optional("--interface")?
        .unwrap_or(Ipv4Addr::UNSPECIFIED);
    let bus_port = args.optional("--bus-port")?.unwrap_or(net::BUS_PORT);
    let name = args
        .optional("--name")?
        .unwrap_or_else(|| local::query_name(robot));
    let ignore_twin = args.flag("--ignore-twin");
    let quiet = args.flag("--quiet");
    args.finish()
        .context("fore-robot --help lists the options")?;
    anyhow::ensure!(bus_port != 0, "--bus-port needs a port, not 0");

    let urdf = std::fs::read_to_string(&urdf_path)
        .with_context(|| format!("reading the URDF {urdf_path}"))?;
    let tree = Tree::from_urdf(&urdf).with_context(|| format!("in {urdf_path}"))?;
    let model_id = fore::bounds::model_id(
        &urdf,
        fore::cone::Sizes::of(model),
        &fore::cone::Limits::of(model),
    );
    let mut motion = Motion::new(model, &tree, base, &script, seed, rate_scale)?;
    let socket = net::sender(interface)?;
    let bus = SocketAddrV4::new(Ipv4Addr::LOCALHOST, bus_port);
    let truth = SocketAddrV4::new(net::TRUTH_GROUP, net::TRUTH_PORT);
    eprintln!(
        "fore-robot: robot {robot} {model:?} cell {cell} at ({}, {}, {}) running {script:?} \
         seed {seed} rate scale {rate_scale}, joint states to {bus} and {truth} on \
         {interface}, queries to {name:?}{}",
        base.x,
        base.y,
        base.yaw,
        if ignore_twin {
            ", ignoring the twin"
        } else {
            ""
        }
    );

    cli::set_priority(PROGRAM, Priority::CONTROL)?;
    let mut twin = Twin {
        name,
        client: None,
        retry_at_ns: 0,
    };
    let mut ticker = Ticker::new(motion::CONTROL_PERIOD, Priority::CONTROL)?;
    let mut status = Status::new();
    let mut status_due_ns = time::now_ns().saturating_add(duration_ns(STATUS_PERIOD));
    // Held until the daemon first answers.
    let mut speed_scale = 0.;
    let mut sampled_ns = None;
    let mut seq: u32 = 0;
    let mut bytes = Vec::with_capacity(wire::MAX_DATAGRAM);
    loop {
        let tick = ticker.wait()?;
        status.missed += tick.missed;
        let now_ns = tick.woke_ns;
        if let Some(before_ns) = sampled_ns.replace(now_ns) {
            let allowed = if ignore_twin { 1. } else { speed_scale };
            motion.step(now_ns - before_ns, allowed);
        }
        let state = State {
            model,
            cell,
            pose: motion.pose(),
            horizon_ms: motion::HORIZON_MS,
            joints: motion.joints().to_vec(),
            plan: motion.plan(),
            model_id,
        };
        let request = local::Request::new(seq, now_ns, &state)?;
        let joint_state = Message {
            robot,
            seq,
            sent_ns: now_ns,
            body: wire::Body::State(state),
        };
        seq = seq.wrapping_add(1);
        joint_state
            .encode_into(&mut bytes)
            .context("encoding a joint state")?;
        // A stopped robot still reports its joints, and a send the system refuses is one lost
        // datagram: the daemon stops publishing if too many are.
        status.unsent += [bus, truth]
            .iter()
            .filter(|to| socket.send_to(&bytes, to).is_err())
            .count() as u64;

        let answered = match twin.ask(now_ns, request, quiet) {
            Some(Ok(answered)) => {
                status.queries += 1;
                status.round_trip_sum_ns += answered.round_trip_ns;
                status.round_trip_max_ns = status.round_trip_max_ns.max(answered.round_trip_ns);
                Some(answered)
            }
            Some(Err(error)) => {
                status.unanswered += 1;
                status.latest_error = Some(error);
                None
            }
            None => {
                status.unanswered += 1;
                None
            }
        };
        speed_scale = answered
            .as_ref()
            .map_or(0., |answered| motion::speed_scale(answered.answer));
        status.slowest = status.slowest.min(speed_scale);
        if now_ns >= status_due_ns {
            // From now, so that a stalled loop prints one line, not a burst.
            status_due_ns = now_ns.saturating_add(duration_ns(STATUS_PERIOD));
            if !quiet {
                let twin_says = answered.as_ref().map_or_else(
                    || "twin not answering".to_owned(),
                    |answered| {
                        format!(
                            "{:?} server priority {}",
                            answered.answer, answered.server_priority.0
                        )
                    },
                );
                let holding = status
                    .latest_error
                    .as_ref()
                    .map_or(String::new(), |error| format!(" holding: {error}"));
                log(format_args!(
                    "seq {seq} speed {speed_scale:.2} slowest {:.2} {twin_says} queries {} \
                     unanswered {} round trip mean_us {:.1} max_us {:.1} missed {} unsent \
                     {}{holding}",
                    status.slowest,
                    status.queries,
                    status.unanswered,
                    status.round_trip_sum_ns as f64 / status.queries.max(1) as f64 / NS_PER_US,
                    status.round_trip_max_ns as f64 / NS_PER_US,
                    status.missed,
                    status.unsent,
                ));
            }
            status = Status::new();
        }
    }
}
