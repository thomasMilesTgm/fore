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
use fore::joints::Tree;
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
fore-robot --id <n> --model rebot-arm|rpo|golfer|golf-ball|target --cell <n> --base <x>,<y>,<yaw> --urdf <file>
           --script still|reach|walk|figure8|jobs|golf|ball|dodge
           [--layout jobs|five|arms|fore|fore-deaf] mounting layout
           [--restart-gap <metres>]  walker restart hysteresis
           [--yield-to <id> --yield-gap <metres>]  tuck for a watched robot
           [--seed <n>]             makes an arm's cycle longer, so arms drift out of step
           [--rate-scale <0 to 1>]  slows the script and lowers every rate cap
           [--ignore-twin]          never slow down, to show what the twin prevents
           [--interface <address>]  the local address multicast uses
           [--bus-port <n>]         where the twin daemon takes joint states (default 7401)
           [--name <name>]          the daemon's query name (default fore-query-<id>)
           [--quiet]                no status line each second
";

/// How long the controller waits for the daemon's answer before it holds position.
const QUERY_TIMEOUT: Duration = local::QUERY_TIMEOUT;
const RECONNECT_PERIOD: Duration = Duration::from_secs(1);
const STATUS_PERIOD: Duration = Duration::from_secs(1);
const NS_PER_US: f64 = 1_000.;

const STARTUP_TIMEOUT_NS: u64 = 10_000_000_000;

struct Startup {
    started_ns: u64,
    released: bool,
    generation: Option<u64>,
}

impl Startup {
    fn new(started_ns: u64) -> Self {
        Self {
            started_ns,
            released: false,
            generation: None,
        }
    }

    fn connection(&mut self, now_ns: u64, generation: Option<u64>) {
        if self.generation != generation {
            *self = Self::new(now_ns);
            self.generation = generation;
        }
    }

    fn sample(
        &self,
        motion: &mut Motion,
        elapsed_ns: u64,
        speed_scale: f64,
        ignore_twin: bool,
    ) -> Vec<f32> {
        let expired = motion.expire_retreat(elapsed_ns);
        let allowed = if !self.released || expired {
            0.
        } else if ignore_twin {
            1.
        } else {
            speed_scale
        };
        motion.step(elapsed_ns, allowed);
        motion.plan()
    }

    fn answer(&mut self, now_ns: u64, generation: Option<u64>, answered: Option<&Answered>) -> f64 {
        self.connection(now_ns, generation);
        self.update(answered.is_some_and(|answered| answered.ready));
        if self.released {
            answered.map_or(0., |answered| motion::speed_scale(answered.answer))
        } else {
            0.
        }
    }

    fn timed_out(&self, now_ns: u64) -> bool {
        !self.released && now_ns.saturating_sub(self.started_ns) >= STARTUP_TIMEOUT_NS
    }

    fn update(&mut self, ready: bool) -> bool {
        self.released |= ready;
        self.released
    }
}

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
    ready: bool,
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
            ready: reply.ready,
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
    self_untrusted: u64,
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
            self_untrusted: 0,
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
    let layout = args
        .optional::<String>("--layout")?
        .unwrap_or_else(|| "five".into());
    if layout == "fore" || layout == "fore-deaf" {
        return run_fore(args, layout == "fore-deaf");
    }
    anyhow::ensure!(
        ["five", "arms", "jobs"].contains(&layout.as_str()),
        "unknown layout {layout}"
    );
    let jobs = layout == "jobs";
    let robot: u32 = args.required("--id")?;
    let model: Model = args.required("--model")?;
    anyhow::ensure!(
        model != Model::GolfBall,
        "golf-ball needs a controller publishing position and velocity samples"
    );
    let cell: u8 = args.required("--cell")?;
    let base: Pose = args.required("--base")?;
    let urdf_path: String = args.required("--urdf")?;
    let script: String = args.required("--script")?;
    let restart_gap: Option<f64> = args.optional("--restart-gap")?;
    let yield_to: Option<u32> = args.optional("--yield-to")?;
    let yield_gap: f64 = args
        .optional("--yield-gap")?
        .unwrap_or(f64::from(motion::DEFAULT_YIELD_GAP_M));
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
    let model_id = fore::bounds::file_model_id_with_sizes(
        std::path::Path::new(&urdf_path),
        model,
        if jobs && model == Model::RebotArm {
            &fore::model::JOBS_ARM
        } else {
            fore::model::Sizes::of(model)
        },
    )?;
    anyhow::ensure!(
        (script == "jobs") == jobs,
        "jobs needs --layout jobs and --script jobs together"
    );
    let mut motion = Motion::new(
        model,
        &tree,
        base,
        if jobs { "still" } else { &script },
        seed,
        rate_scale,
    )?;
    anyhow::ensure!(
        yield_gap.is_finite() && yield_gap > 0.,
        "--yield-gap must be positive and finite"
    );
    if let Some(gap) = restart_gap {
        motion.set_restart_gap(gap as f32)?;
    }
    if yield_to.is_some() {
        anyhow::ensure!(
            model == Model::RebotArm && script == "reach",
            "yield needs an arm reach script"
        );
        motion.enable_yield(&tree, yield_gap as f32)?;
    }
    if jobs {
        anyhow::ensure!(
            (robot == 10 && model == Model::Rpo)
                || ((1..=4).contains(&robot)
                    && model == Model::RebotArm
                    && cell == ((robot - 1) / 2) as u8),
            "jobs requires arm ids 1..4 in their home cells and humanoid id 10"
        );
        anyhow::ensure!(
            base == fore::jobs::base(robot),
            "jobs base must match the shared layout"
        );
    }
    let mut job = jobs
        .then(|| fore::jobs::Job::new(robot, &tree, &mut motion))
        .transpose()?;
    // Cargo observes the same cell multicast as the twin, never the truth observer channel.
    let cargo_socket = if jobs {
        let cells = if robot == 10 { vec![0, 1] } else { vec![cell] };
        let groups = cells
            .into_iter()
            .map(net::cell_group)
            .collect::<Result<Vec<_>, _>>()?;
        let s = net::listener(net::STATE_PORT, &groups, interface)?;
        s.set_nonblocking(true)?;
        Some(s)
    } else {
        None
    };
    let mut cargo_bytes = [0u8; wire::MAX_DATAGRAM];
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
    let mut startup = Startup::new(time::now_ns());
    // Samples continue while the startup barrier holds motion.
    let mut speed_scale = 0.;
    let mut sampled_ns = None;
    let mut seq: u32 = 0;
    let mut bytes = Vec::with_capacity(wire::MAX_DATAGRAM);
    loop {
        let tick = ticker.wait()?;
        status.missed += tick.missed;
        let now_ns = tick.woke_ns;
        let elapsed_ns = sampled_ns
            .replace(now_ns)
            .map_or(0, |before| now_ns - before);
        if let (Some(job), Some(socket)) = (&mut job, &cargo_socket) {
            // Bound work per tick even under an input flood.
            for _ in 0..64 {
                let Ok((len, _)) = socket.recv_from(&mut cargo_bytes) else {
                    break;
                };
                if let Ok(message) = Message::decode(&cargo_bytes[..len])
                    && let wire::Body::State(state) = message.body
                {
                    job.receive(message.robot, state.box_event);
                }
            }
        }
        let plan = startup.sample(&mut motion, elapsed_ns, speed_scale, ignore_twin);
        if let Some(job) = &mut job {
            job.sync_holder(&motion)?;
        }
        let state = State {
            ballistic: None,
            box_event: job.as_ref().and_then(fore::jobs::Job::event),
            model,
            cell,
            pose: motion.pose(),
            horizon_ms: motion::HORIZON_MS,
            joints: motion.joints().to_vec(),
            plan,
            model_id,
        };
        let request = local::Request::new(seq, now_ns, &state)?;
        let joint_state = Message {
            robot,
            seq,
            sent_ns: now_ns,
            body: wire::Body::State(state),
        };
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
                if answered.answer == (Answer::Untrusted { neighbour: robot }) {
                    status.self_untrusted += 1;
                }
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
        seq = seq.wrapping_add(1);
        let was_released = startup.released;
        speed_scale = startup.answer(
            now_ns,
            twin.client.as_ref().map(local::Client::generation),
            answered.as_ref(),
        );
        speed_scale = speed_scale.min(
            motion.speed_scale(
                answered
                    .as_ref()
                    .map_or(Answer::Untrusted { neighbour: 0 }, |reply| reply.answer),
            ),
        );
        if startup.released && !was_released && !quiet {
            log(format_args!(
                "startup released: expected neighbours have states and clock bounds"
            ));
        }

        if let Some(watched) = yield_to {
            let mut advisory = request;
            advisory.watch = u64::from(watched) + 1;
            advisory.plan[..advisory.joint_count as usize].copy_from_slice(&motion.watch_plan());
            let watched_answer = twin
                .ask(now_ns, advisory, quiet)
                .and_then(Result::ok)
                .map_or(Answer::Untrusted { neighbour: watched }, |r| r.answer);
            if motion.observe(now_ns, watched_answer) {
                speed_scale = 0.;
            }
        }
        if let Some(job) = &mut job {
            if robot < 10 && robot % 2 == 1 {
                let mut advisory = request;
                advisory.watch = 11;
                let watched = twin
                    .ask(now_ns, advisory, quiet)
                    .and_then(Result::ok)
                    .map_or(Answer::Untrusted { neighbour: 10 }, |r| r.answer);
                job.watch(now_ns, watched);
            }
            let before = motion.plan();
            job.update(&mut motion, elapsed_ns, speed_scale)?;
            if before != motion.plan() {
                // Query the new plan using the current sampled pose before its first step.
                let mut revised = request;
                revised.plan[..revised.joint_count as usize].copy_from_slice(&motion.plan());
                speed_scale = twin
                    .ask(now_ns, revised, quiet)
                    .and_then(Result::ok)
                    .map_or(0., |r| motion.speed_scale(r.answer));
                if !startup.released {
                    speed_scale = 0.;
                }
            }
        }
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
                let startup_status = if startup.timed_out(now_ns) {
                    " startup FAILED: readiness timeout; holding"
                } else if !startup.released {
                    " startup waiting; holding"
                } else {
                    ""
                };
                let holding = status
                    .latest_error
                    .as_ref()
                    .map_or(String::new(), |error| format!(" holding: {error}"));
                log(format_args!(
                    "seq {seq} speed {speed_scale:.2} slowest {:.2} {twin_says} queries {} \
                     unanswered {} round trip mean_us {:.1} max_us {:.1} missed {} unsent \
                     {} self_untrusted {}{holding}{startup_status}",
                    status.slowest,
                    status.queries,
                    status.unanswered,
                    status.round_trip_sum_ns as f64 / status.queries.max(1) as f64 / NS_PER_US,
                    status.round_trip_max_ns as f64 / NS_PER_US,
                    status.missed,
                    status.unsent,
                    status.self_untrusted,
                ));
            }
            status = Status::new();
        }
    }
}

fn run_fore(mut args: Args, deaf: bool) -> anyhow::Result<()> {
    let robot: u32 = args.required("--id")?;
    anyhow::ensure!((20..=22).contains(&robot), "fore ids are 20, 21, 22");
    let models = fore::fore_scene::shapes()?;
    let shape = &models[(robot - 20) as usize];
    let contacts = fore::fore_scene::ContactMeshes::new(&models[2], &models[1])?;
    let model: Model = args.required("--model")?;
    anyhow::ensure!(model == shape.model(), "fore model does not match id");
    let cell: u8 = args.required("--cell")?;
    anyhow::ensure!(cell == 0, "fore uses cell 0");
    let _: Option<String> = args.optional("--urdf")?;
    let _: Option<String> = args.optional("--script")?;
    let _: Option<Pose> = args.optional("--base")?;
    let _: Option<u32> = args.optional("--seed")?;
    let interface = args
        .optional("--interface")?
        .unwrap_or(Ipv4Addr::UNSPECIFIED);
    let bus_port = args.optional("--bus-port")?.unwrap_or(net::BUS_PORT);
    let name = args
        .optional("--name")?
        .unwrap_or_else(|| local::query_name(robot));
    let quiet = args.flag("--quiet");
    args.finish()?;
    let truth_in = net::listener(net::TRUTH_PORT, &[net::TRUTH_GROUP], interface)?;
    truth_in.set_nonblocking(true)?;
    let advice_in = net::listener(net::STATE_PORT, &[net::cell_group(0)?], interface)?;
    advice_in.set_nonblocking(true)?;
    let sender = net::sender(interface)?;
    let mut twin = Twin {
        name,
        client: None,
        retry_at_ns: 0,
    };
    let mut ticker = Ticker::new(
        Duration::from_nanos(fore::dodge::REFRESH_NS),
        Priority::CONTROL,
    )?;
    let mut pose = fore::fore_scene::base(robot);
    let mut portion: Option<fore::dodge::Portion> = None;
    let mut ball = fore::ballistic::Sample::resting(fore::fore_scene::TEE.map(|v| v as f32));
    let mut struck = false;
    let mut fall = None;
    let mut advice = None;
    let mut truth: [Option<State>; 3] = [None, None, None];
    let mut bytes = [0; wire::MAX_DATAGRAM];
    let mut output = Vec::new();
    let mut seq = 0;
    let started = time::now_ns();
    let mut previous = started;
    let mut swing_started = None;
    loop {
        let now = ticker.wait()?.woke_ns;
        let t = if robot == 20 {
            swing_started.map_or(0., |at| now.saturating_sub(at) as f64 / 1e9)
        } else {
            now.saturating_sub(started) as f64 / 1e9
        };
        let dt = now.saturating_sub(previous).min(fore::dodge::REFRESH_NS) as f64 / 1e9;
        previous = now;
        if let Some(p) = portion.take().and_then(|p| {
            twin.client
                .as_ref()
                .and_then(|c| p.pose(now, c.generation()))
        }) {
            pose = p;
        }
        for _ in 0..64 {
            let Ok((len, _)) = truth_in.recv_from(&mut bytes) else {
                break;
            };
            if let Ok(Message {
                robot: id,
                body: wire::Body::State(state),
                ..
            }) = Message::decode(&bytes[..len])
                && (20..=22).contains(&id)
            {
                // Inspect every physical sample, including an impact followed by a deflection
                // in the same receive batch. This sensor never supplies motion permission.
                if robot == 22 && id == 21 && fall.is_none() {
                    let target = fore::fore_scene::state(shape, robot, t, pose, None);
                    if contacts.touches(
                        &shape.positioned_state(&target)?,
                        &models[1].positioned_state(&state)?,
                    )? {
                        fall = Some(t);
                        portion = None;
                    }
                }
                truth[(id - 20) as usize] = Some(state);
            }
        }
        for _ in 0..64 {
            let Ok((len, _)) = advice_in.recv_from(&mut bytes) else {
                break;
            };
            if !deaf
                && let Ok(Message {
                    robot: 21,
                    body: wire::Body::State(state),
                    ..
                }) = Message::decode(&bytes[..len])
            {
                advice = state.ballistic.map(|b| (now, b));
            }
        }
        let mut state = fore::fore_scene::state(shape, robot, t, pose, fall);
        if robot == 21 {
            if struck {
                // Substep the plant so a fast ball cannot cross a torso between publications.
                let steps = (dt / 0.005).ceil().max(1.) as usize;
                ball.contact = false;
                for _ in 0..steps {
                    let (p, v, _) = fore::ballistic::flight(
                        ball.position.map(f64::from),
                        ball.velocity.map(f64::from),
                        dt / steps as f64,
                    )
                    .context("flight integration")?;
                    ball.position = p.map(|v| v as f32);
                    ball.velocity = v.map(|v| v as f32);
                    if f64::from(ball.position[2]) <= fore::ballistic::RADIUS {
                        ball.position[2] = fore::ballistic::RADIUS as f32;
                        ball.velocity[2] = ball.velocity[2].abs() * 0.45;
                        ball.velocity[0] *= 0.8;
                        ball.velocity[1] *= 0.8;
                        ball.contact = true;
                    }
                    if fall.is_none()
                        && let Some(target) = &truth[2]
                    {
                        let g = models[2].positioned_state(target)?;
                        let b = models[1].positioned_state(&ball.state(&models[1], 0))?;
                        if contacts.touches(&g, &b)? {
                            fall = Some(t);
                            ball.contact = true;
                            ball.velocity = [
                                -ball.velocity[0].abs() * 0.2,
                                ball.velocity[1] * 0.2,
                                -ball.velocity[2].abs() * 0.2,
                            ];
                            // Publish the mesh-confirmed impact position before integrating
                            // the deflection. Waiting the remainder adds no impact energy.
                            break;
                        }
                    }
                }
            }
            let geometry = models[1].positioned_state(&ball.state(&models[1], 0))?;
            if !struck && let Some(golfer) = &truth[0] {
                let g = models[0].positioned_state(golfer)?;
                if g.physical_gap(&geometry).is_some_and(|g| g <= 0.)
                    && fore::fore_scene::head_contact(&models[0], golfer, ball)?
                {
                    struck = true;
                    ball.contact = false;
                    ball.velocity = fore::fore_scene::LAUNCH.map(|v| v as f32);
                }
            }
            // No contact-free promise is inferred from the plant's unstamped received poses.
            if !ball.contact {
                ball = ball
                    .with_passive_contacts_after(0.)
                    .expect("passive contacts");
            }
            state = ball.state(shape, 0);
        }
        if robot == 22
            && fall.is_none()
            && let Some(ball) = &truth[1]
        {
            let b = models[1].positioned_state(ball)?;
            if contacts.touches(&shape.positioned_state(&state)?, &b)? {
                fall = Some(t);
                portion = None;
            }
        }
        let request = local::Request::new(seq, now, &state)?;
        if robot == 20
            && swing_started.is_none()
            && truth[1].is_some()
            && truth[2].is_some()
            && twin
                .ask(now, request, quiet)
                .and_then(Result::ok)
                .is_some_and(|r| r.ready)
        {
            swing_started = Some(now);
        }
        Message {
            robot,
            seq,
            sent_ns: now,
            body: wire::Body::State(state),
        }
        .encode_into(&mut output)?;
        for destination in [
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, bus_port),
            SocketAddrV4::new(net::TRUTH_GROUP, net::TRUTH_PORT),
        ] {
            let _ = sender.send_to(&output, destination);
        }
        if robot == 22
            && fall.is_none()
            && let Some(direction) = advice
                .filter(|(at, _)| now.saturating_sub(*at) <= 100_000_000)
                .and_then(|(_, b)| fore::dodge::direction(b, pose))
        {
            let projected = fore::dodge::Portion::request(request, direction)?;
            if let Some(Ok(reply)) = twin.ask(now, projected, quiet)
                && let Some(client) = &twin.client
            {
                portion = fore::dodge::Portion::accept(
                    &projected,
                    reply.answer,
                    reply.ready,
                    time::now_ns(),
                    client.generation(),
                );
            }
        }
        seq = seq.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_control_wake_does_not_execute_an_expired_retreat() {
        let tree = Tree::from_urdf(fore::cells::ARM_URDF).expect("arm fixture");
        let pose = Pose {
            x: 0.,
            y: 0.,
            yaw: 0.,
        };
        let mut motion =
            Motion::new(Model::RebotArm, &tree, pose, "still", 0, 1.).expect("controller fixture");
        let mut target = motion.joints().to_vec();
        target[0] = 0.1;
        motion.target(pose, &target);
        let scale = motion.speed_scale(Answer::Measured {
            gap_m: 0.02,
            retreat_gain_m: 0.01,
            neighbour: 2,
            neighbour_age_ns: 0,
            watched_pose: None,
        });
        let before = motion.joints().to_vec();
        let mut startup = Startup::new(0);
        startup.released = true;
        startup.sample(&mut motion, motion::MAX_STEP_NS + 1, scale, false);
        assert_eq!(motion.joints(), before);
    }

    #[test]
    fn clear_stationary_pose_does_not_release_an_obstructed_plan() {
        const TICK_NS: u64 = 10_000_000;
        let tree = Tree::from_urdf(fore::cells::ARM_URDF).expect("arm fixture");
        let pose = Pose {
            x: 0.,
            y: 0.,
            yaw: 0.,
        };
        let mut motion =
            Motion::new(Model::RebotArm, &tree, pose, "reach", 0, 1.).expect("reach joints exist");
        let mut startup = Startup::new(0);
        let mut speed = 0.;
        // Advance the script clock while keeping the joints held.
        for _ in 0..200 {
            startup.sample(&mut motion, TICK_NS, speed, false);
        }
        let stationary = motion.joints().to_vec();
        // A point on a synthetic linear axis driven by joint1, with an obstacle at its plan.
        let obstacle = motion.plan()[0];
        let answer = |joints: &[f32]| Answer::Measured {
            gap_m: (joints[0] - obstacle).abs(),
            neighbour: 2,
            neighbour_age_ns: 0,
            retreat_gain_m: 0.,
            watched_pose: None,
        };
        assert_eq!(motion::speed_scale(answer(&stationary)), 1.);
        for tick in 1..=3 {
            let plan = startup.sample(&mut motion, TICK_NS, speed, false);
            let answered = Answered {
                answer: answer(&plan),
                ready: true,
                server_priority: Priority(0),
                round_trip_ns: 0,
            };
            speed = startup.answer(tick * TICK_NS, Some(1), Some(&answered));
            assert_eq!(speed, 0.);
            assert_eq!(motion.joints(), stationary);
            assert_eq!(motion.pose(), pose);
        }
    }

    #[cfg(not(target_os = "qnx"))]
    #[test]
    fn internal_transport_reconnect_rearms_controller_and_changes_server_session() {
        use std::sync::mpsc;
        use std::thread;

        let name = format!("fore-controller-reconnect-{}", std::process::id());
        let mut server = local::Server::bind(&name).expect("unique server name");
        let (release, gate) = mpsc::channel();
        let serving = thread::spawn(move || {
            let mut sessions = Vec::new();
            server
                .serve_ready_one(|_, session| {
                    sessions.push(session);
                    (Answer::NoNeighbours, true)
                })
                .expect("initial query");
            let mut gated = true;
            while sessions.len() < 3 {
                server
                    .serve_ready_one(|_, session| {
                        sessions.push(session);
                        if gated {
                            gated = false;
                            gate.recv().expect("test releases timed out request");
                        }
                        (Answer::NoNeighbours, false)
                    })
                    .expect("reconnected query");
            }
            sessions
        });
        let mut twin = Twin {
            name: name.clone(),
            client: Some(
                local::Client::connect(&name, Duration::from_millis(100)).expect("server bound"),
            ),
            retry_at_ns: 0,
        };
        let request = local::Request {
            watch: 0,
            waypoint_count: 0,
            waypoints: [local::Waypoint::ZERO; local::MAX_PROJECTED_POSES],
            model_id: [0; 32],
            sample_seq: 42,
            sampled_ns: 123,
            pose: [0.; 3],
            joint_count: 0,
            joints: [0.; wire::MAX_JOINTS],
            plan: [0.; wire::MAX_JOINTS],
        };
        let mut startup = Startup::new(0);
        let first = twin
            .ask(0, request, true)
            .expect("connected")
            .expect("ready reply");
        let generation = twin.client.as_ref().map(local::Client::generation);
        assert_eq!(startup.answer(0, generation, Some(&first)), 1.);
        assert!(matches!(
            twin.ask(1, request, true),
            Some(Err(LocalError::TimedOut))
        ));
        assert!(twin.client.is_some());
        assert_eq!(startup.answer(1, generation, None), 0.);
        release.send(()).expect("release server gate");
        let next = twin
            .ask(2, request, true)
            .expect("still connected")
            .expect("new session reply");
        let reconnected = twin.client.as_ref().map(local::Client::generation);
        assert_ne!(generation, reconnected);
        assert_eq!(startup.answer(2, reconnected, Some(&next)), 0.);
        assert!(!startup.released);
        let sessions = serving.join().expect("server finished");
        assert_eq!(sessions.len(), 3);
        assert_eq!(sessions[0], sessions[1]);
        assert_ne!(sessions[1], sessions[2]);
    }

    #[test]
    fn timeout_with_no_neighbours_keeps_holding() {
        let mut startup = Startup::new(0);
        assert!(!startup.update(false));
        assert!(startup.timed_out(STARTUP_TIMEOUT_NS));
        assert!(!startup.update(false));
    }

    #[test]
    fn long_disconnect_does_not_release_reconnected_controller() {
        let mut startup = Startup::new(0);
        let measured = true;
        assert!(startup.update(measured));
        startup.connection(1, Some(1));
        startup.update(measured);
        startup.connection(2, None);
        startup.connection(STARTUP_TIMEOUT_NS * 3, None);
        assert!(startup.timed_out(STARTUP_TIMEOUT_NS * 3));
        startup.connection(STARTUP_TIMEOUT_NS * 3, Some(2));
        assert!(!startup.timed_out(STARTUP_TIMEOUT_NS * 3));
        assert!(!startup.update(false));
        assert!(!startup.update(false));
        assert!(startup.update(measured));
    }
}
