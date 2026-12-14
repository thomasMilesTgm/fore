//! Compute sizing for publish and controller query work, without UDP syscalls or IPC.
//! Usage: sizing [ops|threads|all] [--arm <urdf>] [--humanoid <urdf>]
//!        [--op-ms <ms>] [--trial-ms <ms>]
//!
//! Host results make no real-time guarantee. On QNX, CPU 0 is reserved from this example's
//! FIFO work; a failed affinity setup aborts before entering FIFO. At least two CPUs are needed.
//! Each worker changes to PUBLISH for publishing and CONTROL for queries on its assigned CPU.
//! Neighbours have fixed geometry and a synthetic 30 ms age, bounded by the real clock estimate.
//! Own poses cycle through 64 deterministic postures. No runtime estimate is promised.

use std::f32::consts::PI;
use std::ffi::CStr;
use std::fmt::Write as _;
use std::hint::black_box;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use fore::clock;
use fore::local::Answer;
use fore::rt;
use fore::rt::Priority;
use fore::rt::Ticker;
use fore::time;
use fore::twin::Neighbours;
use fore::twin::Received;
use fore::twin::Shape;
use fore::twin::{self};
use fore::wire;
use fore::wire::Message;
use fore::wire::Model;
use fore::wire::Pose;
use fore::wire::State;

#[cfg(target_os = "qnx")]
const ARM_URDF: &str = "/data/ReBot_Arm_DM.urdf";
#[cfg(target_os = "qnx")]
const HUMANOID_URDF: &str = "/data/rpo.urdf";
#[cfg(not(target_os = "qnx"))]
const ARM_URDF: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/models/rebot_arm/urdf/ReBot_Arm_DM.urdf"
);
#[cfg(not(target_os = "qnx"))]
const HUMANOID_URDF: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/models/rpo/urdf/rpo.urdf");

const DEFAULT_OP_MS: u64 = 400;
const DEFAULT_TRIAL_MS: u64 = 1000;
const NEIGHBOUR_COUNTS: [usize; 5] = [1, 2, 4, 8, 16];
/// The neighbourhood every robot has in `threads`, all of its own model.
const SCALING_NEIGHBOURS: usize = 8;
const THREAD_COUNTS: [usize; 4] = [1, 2, 4, 8];
const PUBLISH_PERIOD: Duration = Duration::from_millis(20);
const QUERY_PERIOD: Duration = Duration::from_millis(10);
const QUERIES_PER_PUBLISH: usize = 2;
/// The share of a query period one period's work may take, in percent.
const BUDGET_PERCENT: u64 = 50;
/// The ramp stops when the robots per thread are known to within this fraction, as 1 in N.
const RAMP_RESOLUTION: usize = 20;
/// How many different joint states each robot cycles through.
const POSTURES: usize = 64;
// Odd strides permute all 64 samples, with a different phase for each joint.
const POSTURE_STRIDE: usize = 7;
const JOINT_PHASE: usize = 3;
// At least ten observations lie in the top percentile.
const MIN_SAMPLES: usize = 1000;
const MAX_FLEET: usize = 256;
const START_LEAD: Duration = Duration::from_millis(50);
const FIXTURE_NOW_NS: u64 = 1_000_000_000;
const MAX_SAMPLES: usize = 100_000;
const PERCENTILE: usize = 99;
/// How far neighbours stand from the robot, in metres: close enough to matter.
const NEIGHBOUR_DISTANCE_M: f32 = 1.5;
/// How old each neighbour's state is when a query reads it.
const NEIGHBOUR_AGE_NS: u64 = 30_000_000;
const HORIZON_MS: u16 = 200;
const CELL: u8 = 0;
const NANOSECONDS_PER_MICROSECOND: f64 = 1000.;
const NANOSECONDS_PER_MILLISECOND: f64 = 1e6;
const NANOSECONDS_PER_SECOND: f64 = 1e9;
const MODELS: [Model; 2] = [Model::RebotArm, Model::Rpo];

fn main() -> anyhow::Result<()> {
    let options = Options::parse()?;
    let urdf = |model| match model {
        Model::RebotArm => &options.arm,
        Model::Rpo => &options.humanoid,
        Model::Golfer | Model::Target | Model::GolfBall => {
            unreachable!("sizing covers articulated models")
        }
    };
    let bodies = MODELS
        .iter()
        .map(|&model| {
            let path = urdf(model);
            Ok(Body {
                model,
                shape: Shape::load_urdf(model, path)?,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let machine = Machine::here()?;
    println!("{machine}");
    anyhow::ensure!(
        machine.cpus > 1,
        "need two CPUs to reserve CPU 0 from FIFO work"
    );
    let ops = match options.part {
        Part::Threads => None,
        Part::Ops | Part::All => Some(time_operations(&bodies, options.op_time)?),
    };
    let fleets = match options.part {
        Part::Ops => None,
        Part::Threads | Part::All => Some(scale(&bodies, machine.cpus, options.trial)?),
    };
    println!();
    println!(
        "{}",
        sizing_table(&machine, &bodies, ops.as_ref(), fleets.as_deref())
    );
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Ops,
    Threads,
    All,
}

struct Options {
    part: Part,
    arm: PathBuf,
    humanoid: PathBuf,
    op_time: Duration,
    trial: Duration,
}

impl Options {
    fn parse() -> anyhow::Result<Self> {
        let mut options = Self {
            part: Part::All,
            arm: ARM_URDF.into(),
            humanoid: HUMANOID_URDF.into(),
            op_time: Duration::from_millis(DEFAULT_OP_MS),
            trial: Duration::from_millis(DEFAULT_TRIAL_MS),
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().with_context(|| format!("{arg} takes a value"));
            let milliseconds = |text: String| -> anyhow::Result<Duration> {
                Ok(Duration::from_millis(text.parse().context("milliseconds")?))
            };
            match arg.as_str() {
                "ops" => options.part = Part::Ops,
                "threads" => options.part = Part::Threads,
                "all" => options.part = Part::All,
                "--arm" => options.arm = value()?.into(),
                "--humanoid" => options.humanoid = value()?.into(),
                "--op-ms" => options.op_time = milliseconds(value()?)?,
                "--trial-ms" => options.trial = milliseconds(value()?)?,
                _ => bail!(
                    "usage: sizing [ops|threads|all] [--arm <urdf>] [--humanoid <urdf>] \
                     [--op-ms <ms>] [--trial-ms <ms>]"
                ),
            }
        }
        validate_durations(options.op_time, options.trial)?;
        Ok(options)
    }
}

struct Machine {
    cpus: usize,
    os: String,
}

impl Machine {
    fn here() -> anyhow::Result<Self> {
        // SAFETY: `utsname` is arrays of bytes, for which zero is a valid value.
        let mut names: libc::utsname = unsafe { std::mem::zeroed() };
        // SAFETY: `names` is valid to write to.
        if unsafe { libc::uname(&mut names) } == -1 {
            bail!("uname: {}", std::io::Error::last_os_error());
        }
        let field = |chars: &[libc::c_char]| {
            // SAFETY: `uname` ends each field with a nul within it.
            unsafe { CStr::from_ptr(chars.as_ptr()) }
                .to_string_lossy()
                .into_owned()
        };
        // Linux names the processor; QNX gives no such name without a tool.
        let processor = std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|info| {
                info.lines()
                    .find_map(|line| line.strip_prefix("model name"))
                    .and_then(|rest| rest.split_once(':'))
                    .map(|(_, name)| format!(", {}", name.trim()))
            })
            .unwrap_or_default();
        Ok(Self {
            cpus: rt::cpu_count()?,
            os: format!(
                "{} {} {}{processor}",
                field(&names.sysname),
                field(&names.release),
                field(&names.machine)
            ),
        })
    }
}

impl std::fmt::Display for Machine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}, {} CPUs", self.os, self.cpus)
    }
}

#[derive(Clone)]
struct Body {
    model: Model,
    shape: Shape,
}

impl Body {
    fn name(&self) -> &'static str {
        match self.model {
            Model::RebotArm => "arm",
            Model::Rpo => "humanoid",
            Model::GolfBall => "golf-ball",
            Model::Golfer => "golfer",
            Model::Target => "target",
        }
    }

    fn capsule_count(&self) -> usize {
        self.shape.tree().links().len()
    }

    fn posture(&self, seed: usize) -> anyhow::Result<Vec<f32>> {
        let mut positions = self
            .shape
            .tree()
            .moving_joints()
            .iter()
            .enumerate()
            .map(|(joint, (name, motion))| {
                let (mut lower, mut upper) = motion.limits_as_f32();
                if f64::from(lower) < motion.lower {
                    lower = lower.next_up();
                }
                if f64::from(upper) > motion.upper {
                    upper = upper.next_down();
                }
                sample_joint(lower, upper, seed, joint)
                    .with_context(|| format!("joint {}", name.name))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        if self.model == Model::RebotArm {
            positions[7] = -positions[6];
        }
        Ok(positions)
    }
}

fn sample_joint(lower: f32, upper: f32, seed: usize, joint: usize) -> anyhow::Result<f32> {
    let lower = if lower == f32::NEG_INFINITY {
        -PI
    } else {
        lower
    };
    let upper = if upper == f32::INFINITY { PI } else { upper };
    anyhow::ensure!(
        lower.is_finite() && upper.is_finite() && lower <= upper,
        "unsupported sampling range [{lower}, {upper}]"
    );
    let fraction =
        ((seed * POSTURE_STRIDE + joint * JOINT_PHASE) % POSTURES) as f64 / (POSTURES - 1) as f64;
    Ok((f64::from(lower) * (1. - fraction) + f64::from(upper) * fraction) as f32)
}

struct Robot {
    id: u32,
    body: Body,
    postures: Vec<Arc<Message>>,
    joints: Mutex<Option<Arc<Message>>>,
    neighbours: Mutex<Neighbours>,
    seq: u32,
    bytes: Vec<u8>,
    published: AtomicU64,
}

impl Robot {
    fn new(id: u32, body: &Body, neighbour: &Body, count: usize) -> anyhow::Result<Self> {
        let mut neighbours = Neighbours::new(id);
        let mut ingest = fore::bounds::Workspace::default();
        for index in 0..count {
            let other = id + index as u32 + 1;
            let angle = 2. * PI * index as f32 / count as f32;
            let pose = Pose {
                x: NEIGHBOUR_DISTANCE_M * angle.cos(),
                y: NEIGHBOUR_DISTANCE_M * angle.sin(),
                yaw: angle - PI,
            };
            let sent_ns = FIXTURE_NOW_NS - NEIGHBOUR_AGE_NS;
            neighbours.ping(other, sent_ns);
            neighbours.pong(
                other,
                clock::Exchange {
                    ping_sent_ns: sent_ns,
                    ping_received_ns: sent_ns,
                    pong_sent_ns: sent_ns,
                    pong_received_ns: sent_ns,
                },
            );
            neighbours.state(Received {
                geometry: ingest.robot_state(&neighbour.shape, pose, &neighbour.posture(index)?)?,
                cell: 0,
                robot: other,
                seq: 1,
                sent_ns,
                received_ns: sent_ns,
            });
        }
        let postures = (0..POSTURES)
            .map(|seed| {
                Ok(Arc::new(Message {
                    robot: id,
                    seq: seed as u32,
                    sent_ns: FIXTURE_NOW_NS,
                    body: wire::Body::State(State {
                        ballistic: None,
                        box_event: None,
                        model: body.model,
                        cell: CELL,
                        pose: Pose {
                            x: 0.,
                            y: 0.,
                            yaw: 0.,
                        },
                        horizon_ms: HORIZON_MS,
                        joints: body.posture(seed)?,
                        plan: body.posture((seed + 1) % POSTURES)?,
                        model_id: body.shape.id(),
                    }),
                }))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(Self {
            id,
            body: body.clone(),
            postures,
            joints: Mutex::new(None),
            neighbours: Mutex::new(neighbours),
            seq: 0,
            bytes: Vec::new(),
            published: AtomicU64::new(0),
        })
    }

    fn advance(&mut self) -> anyhow::Result<()> {
        self.seq = self.seq.wrapping_add(1);
        *self
            .joints
            .get_mut()
            .map_err(|_| anyhow::anyhow!("joint fixture mutex is poisoned"))? =
            Some(self.postures[self.seq as usize % POSTURES].clone());
        Ok(())
    }

    fn fresh_joints(&self) -> anyhow::Result<Arc<Message>> {
        let joints = self
            .joints
            .lock()
            .map_err(|_| anyhow::anyhow!("could not lock joint fixture: mutex is poisoned"))?
            .clone()
            .context("no joint state")?;
        black_box(time::now_ns());
        anyhow::ensure!(
            !twin::joints_are_stale(joints.sent_ns, FIXTURE_NOW_NS),
            "stale fixture"
        );
        Ok(joints)
    }

    fn publish(&mut self) -> anyhow::Result<()> {
        let joints = self.fresh_joints()?;
        self.body
            .shape
            .published(&joints, CELL, self.seq)?
            .encode_into(&mut self.bytes)?;
        self.published.fetch_add(1, Ordering::Relaxed);
        black_box(&self.bytes);
        Ok(())
    }

    fn query(&self, workspace: &mut fore::bounds::Workspace) -> anyhow::Result<Answer> {
        let joints = self.fresh_joints()?;
        let state = self.body.shape.checked(&joints)?;
        let planned = workspace.planned(&self.body.shape, state.pose, &state.plan)?;
        let snapshot = {
            let mut neighbours = self
                .neighbours
                .lock()
                .map_err(|_| anyhow::anyhow!("could not lock neighbours: mutex is poisoned"))?;
            black_box(time::now_ns());
            neighbours.snapshot(FIXTURE_NOW_NS)
        };
        Ok(snapshot.robot_clearance(self.id, planned))
    }
}

fn validate_durations(op: Duration, trial: Duration) -> anyhow::Result<()> {
    anyhow::ensure!(!op.is_zero(), "--op-ms must be positive");
    anyhow::ensure!(
        trial >= PUBLISH_PERIOD && trial.as_nanos().is_multiple_of(QUERY_PERIOD.as_nanos()),
        "--trial-ms must be at least 20 and a multiple of 10"
    );
    Ok(())
}

struct Timing {
    mean_ns: f64,
    p99_ns: u64,
    max_ns: u64,
    count: usize,
    elapsed_ns: u64,
    setup: Vec<String>,
}

impl Timing {
    fn of(
        budget: Duration,
        setup: &[String],
        mut operation: impl FnMut(bool) -> anyhow::Result<()>,
    ) -> anyhow::Result<Self> {
        let budget_ns = budget.as_nanos() as u64;
        let started_ns = time::now_ns();
        let mut samples = Vec::with_capacity(MAX_SAMPLES);
        while samples.len() < MAX_SAMPLES
            && (samples.len() < MIN_SAMPLES || time::now_ns() - started_ns < budget_ns)
        {
            operation(false)?;
            let before_ns = time::now_ns();
            operation(true)?;
            samples.push(time::now_ns() - before_ns);
        }
        let elapsed_ns = time::now_ns() - started_ns;
        samples.sort_unstable();
        let count = samples.len();
        let Some(&max_ns) = samples.last() else {
            bail!("no time to run once");
        };
        Ok(Self {
            mean_ns: samples.iter().sum::<u64>() as f64 / count as f64,
            p99_ns: samples[percentile_index(count).context("insufficient samples")?],
            max_ns,
            count,
            elapsed_ns,
            setup: setup.to_vec(),
        })
    }

    fn row(&self, what: &str) -> String {
        let us = |ns: f64| ns / NANOSECONDS_PER_MICROSECOND;
        format!(
            "{what:<44} mean {:>8.2} us  p99 {:>8.2} us  max {:>9.2} us, \
             n={}, elapsed {:.1} ms ({})",
            us(self.mean_ns),
            us(self.p99_ns as f64),
            us(self.max_ns as f64),
            self.count,
            self.elapsed_ns as f64 / NANOSECONDS_PER_MILLISECOND,
            self.setup.join("; ")
        )
    }
}

fn percentile_index(count: usize) -> Option<usize> {
    (count >= MIN_SAMPLES).then(|| (count * PERCENTILE).div_ceil(100) - 1)
}

struct Operations {
    publish: Vec<Timing>,
    query: Vec<Timing>,
    setup: Vec<String>,
}

fn record_setup(setup: &mut Vec<String>, outcome: String) {
    if !setup.contains(&outcome) {
        setup.push(outcome);
    }
}

fn pin(cpu: usize) -> anyhow::Result<String> {
    match rt::pin_to_cpu(cpu) {
        Ok(()) => Ok(format!("affinity CPU {cpu}: granted")),
        Err(error) => {
            // No FIFO is attempted after an affinity failure on QNX.
            anyhow::ensure!(!cfg!(target_os = "qnx"), "affinity CPU {cpu}: {error}");
            Ok(format!("affinity CPU {cpu}: refused ({error})"))
        }
    }
}

fn priority(priority: Priority) -> String {
    match rt::set_fifo_priority(priority) {
        Ok(()) => format!("FIFO {priority}: granted"),
        Err(error) => format!("FIFO {priority}: refused ({error})"),
    }
}

fn time_operations(bodies: &[Body], op_time: Duration) -> anyhow::Result<Operations> {
    thread::scope(|scope| {
        scope
            .spawn(|| time_operations_here(bodies, op_time))
            .join()
            .map_err(|_| anyhow::anyhow!("the timing thread panicked"))?
    })
}

fn time_operations_here(bodies: &[Body], op_time: Duration) -> anyhow::Result<Operations> {
    let mut operations = Operations {
        publish: Vec::new(),
        query: Vec::new(),
        setup: vec![pin(1)?],
    };
    for body in bodies {
        let name = body.name();
        println!("\n{name}: {} capsules", body.capsule_count());
        let mut robot = Robot::new(1, body, body, 0)?;
        let publish_setup = vec![operations.setup[0].clone(), priority(Priority::PUBLISH)];
        record_setup(&mut operations.setup, publish_setup[1].clone());
        let publish = Timing::of(op_time, &publish_setup, |measure| {
            if measure {
                robot.publish()?;
            } else {
                robot.advance()?;
            }
            Ok(())
        })?;
        println!("{}", publish.row("publish (validate, encode)"));
        operations.publish.push(publish);
        let bytes = robot.bytes.clone();
        let query_setup = vec![operations.setup[0].clone(), priority(Priority::CONTROL)];
        record_setup(&mut operations.setup, query_setup[1].clone());
        let decode = Timing::of(op_time, &query_setup, |measure| {
            if measure {
                black_box(Message::decode(black_box(&bytes))?);
            }
            Ok(())
        })?;
        println!("{}", decode.row("decode one received state"));
        let models = fore::bounds::Models::new([body.shape.clone()]);
        let mut workspace = fore::bounds::Workspace::for_shape(&body.shape)?;
        let receive = Timing::of(op_time, &query_setup, |measure| {
            if measure {
                let message = Message::decode(black_box(&bytes))?;
                let wire::Body::State(state) = message.body else {
                    anyhow::bail!("sizing fixture is not a state");
                };
                black_box(workspace.robot_state(
                    models.get(&state.model_id).context("fixture model")?,
                    state.pose,
                    &state.joints,
                )?);
            }
            Ok(())
        })?;
        println!("{}", receive.row("receive (decode, reconstruct)"));
        for neighbour in bodies {
            for count in NEIGHBOUR_COUNTS {
                let mut robot = Robot::new(1, body, neighbour, count)?;
                robot.advance()?;
                anyhow::ensure!(
                    matches!(robot.query(&mut workspace)?, Answer::Measured { .. }),
                    "query fixture must have bounded neighbours"
                );
                let query = Timing::of(op_time, &query_setup, |measure| {
                    if measure {
                        black_box(robot.query(&mut workspace)?);
                    } else {
                        robot.advance()?;
                    }
                    Ok(())
                })?;
                let what = format!("query, neighbours: {count:>2} {}", neighbour.name());
                println!("{}", query.row(&what));
                if count == SCALING_NEIGHBOURS && neighbour.model == body.model {
                    operations.query.push(query);
                }
            }
        }
    }
    Ok(operations)
}

struct Fleet {
    per_thread: Vec<Option<Capacity>>,
    setup: Vec<String>,
    trial: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Capacity {
    kept: usize,
    bracketed: bool,
}

#[derive(Default)]
struct Trial {
    passed: bool,
    worst_ns: u64,
    missed: u64,
    setup: Vec<String>,
}

fn scale(bodies: &[Body], cpus: usize, trial: Duration) -> anyhow::Result<Vec<Fleet>> {
    let budget_ns = QUERY_PERIOD.as_nanos() as u64 * BUDGET_PERCENT / 100;
    bodies
        .iter()
        .map(|body| {
            let mut setup = Vec::new();
            let per_thread = THREAD_COUNTS
                .iter()
                .map(|&threads| {
                    if threads >= cpus {
                        return Ok(None);
                    }
                    let capacity = search_capacity(1, |robots| {
                        let result = run_trial(body, threads, robots, trial, budget_ns)?;
                        for outcome in result.setup {
                            record_setup(&mut setup, outcome);
                        }
                        println!(
                            "{}, k={threads}, {robots} per CPU: {}, worst {:.2} ms, missed {}",
                            body.name(),
                            result.passed,
                            result.worst_ns as f64 / NANOSECONDS_PER_MILLISECOND,
                            result.missed
                        );
                        Ok(result.passed)
                    })?;
                    Ok(Some(capacity))
                })
                .collect::<anyhow::Result<_>>()?;
            Ok(Fleet {
                per_thread,
                setup,
                trial,
            })
        })
        .collect()
}

fn search_capacity(
    guess: usize,
    mut run: impl FnMut(usize) -> anyhow::Result<bool>,
) -> anyhow::Result<Capacity> {
    let guess = guess.clamp(1, MAX_FLEET);
    let (mut kept, mut lost) = if run(guess)? {
        let mut kept = guess;
        loop {
            if kept == MAX_FLEET {
                return Ok(Capacity {
                    kept,
                    bracketed: false,
                });
            }
            let next = kept
                .checked_mul(2)
                .context("fleet overflow")?
                .min(MAX_FLEET);
            if !run(next)? {
                break (kept, next);
            }
            kept = next;
        }
    } else {
        let mut lost = guess;
        loop {
            if lost == 1 {
                break (0, 1);
            }
            let next = lost / 2;
            if run(next)? {
                break (next, lost);
            }
            lost = next;
        }
    };
    while lost - kept > (kept / RAMP_RESOLUTION).max(1) {
        let middle = kept + (lost - kept) / 2;
        if run(middle)? {
            kept = middle;
        } else {
            lost = middle;
        }
    }
    Ok(Capacity {
        kept,
        bracketed: true,
    })
}

struct CancelOnDrop<'a>(Option<&'a AtomicBool>);
impl Drop for CancelOnDrop<'_> {
    fn drop(&mut self) {
        if let Some(cancelled) = self.0 {
            cancelled.store(true, Ordering::Release);
        }
    }
}

fn run_trial(
    body: &Body,
    threads: usize,
    robots: usize,
    trial: Duration,
    budget_ns: u64,
) -> anyhow::Result<Trial> {
    validate_durations(Duration::from_millis(DEFAULT_OP_MS), trial)?;
    anyhow::ensure!((1..=MAX_FLEET).contains(&robots), "fleet out of bounds");
    anyhow::ensure!(threads > 0 && threads < rt::cpu_count()?, "reserve CPU 0");
    let cancelled = AtomicBool::new(false);
    let periods = (trial.as_nanos() / QUERY_PERIOD.as_nanos()) as usize;
    thread::scope(|scope| {
        let (ready_tx, ready_rx) = mpsc::channel();
        let mut starts = Vec::new();
        let workers = (1..=threads)
            .map(|cpu| {
                let (start_tx, start_rx) = mpsc::channel();
                starts.push(start_tx);
                let ready = ready_tx.clone();
                let cancelled = &cancelled;
                scope.spawn(move || -> anyhow::Result<Trial> {
                    // Dropping either channel on error releases the coordinator or waiting worker.
                    let mut guard = CancelOnDrop(Some(cancelled));
                    let mut workspace = fore::bounds::Workspace::for_shape(&body.shape)?;
                    let mut fleet = (0..robots)
                        .map(|id| {
                            anyhow::ensure!(!cancelled.load(Ordering::Acquire), "trial cancelled");
                            Robot::new(id as u32, body, body, SCALING_NEIGHBOURS)
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?;
                    let mut result = Trial {
                        passed: true,
                        setup: vec![pin(cpu)?],
                        ..Trial::default()
                    };
                    ready.send(()).context("ready gate closed")?;
                    drop(ready);
                    let first_ns = start_rx.recv().context("start gate closed")?;
                    let mut ticker =
                        Ticker::starting_at(first_ns, QUERY_PERIOD, Priority::CONTROL)?;
                    for period in 0..periods {
                        let tick = ticker.wait()?;
                        result.missed += tick.missed;
                        if tick.missed > 0 || cancelled.load(Ordering::Acquire) {
                            result.passed = false;
                            break;
                        }
                        let started_ns = time::now_ns();
                        for robot in &mut fleet {
                            if stop_work(cancelled, time::now_ns() - started_ns, budget_ns) {
                                break;
                            }
                            robot.advance()?;
                        }
                        if period % QUERIES_PER_PUBLISH == 0 {
                            record_setup(&mut result.setup, priority(Priority::PUBLISH));
                            for robot in &mut fleet {
                                if stop_work(cancelled, time::now_ns() - started_ns, budget_ns) {
                                    break;
                                }
                                robot.publish()?;
                            }
                        }
                        record_setup(&mut result.setup, priority(Priority::CONTROL));
                        for robot in &fleet {
                            if stop_work(cancelled, time::now_ns() - started_ns, budget_ns) {
                                break;
                            }
                            black_box(robot.query(&mut workspace)?);
                        }
                        let work_ns = time::now_ns() - started_ns;
                        result.worst_ns = result.worst_ns.max(work_ns);
                        if stop_work(cancelled, work_ns, budget_ns) {
                            result.passed = false;
                            break;
                        }
                    }
                    if result.passed {
                        guard.0 = None;
                    }
                    Ok(result)
                })
            })
            .collect::<Vec<_>>();
        drop(ready_tx);
        let ready_count = ready_rx.into_iter().count();
        if ready_count == threads {
            let first_ns = time::now_ns() + START_LEAD.as_nanos() as u64;
            for start in starts {
                let _ = start.send(first_ns);
            }
        } else {
            drop(starts);
        }
        let results = workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .map_err(|_| anyhow::anyhow!("a worker panicked"))?
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let mut all = Trial {
            passed: !cancelled.load(Ordering::Acquire),
            ..Trial::default()
        };
        for one in results {
            all.passed &= one.passed;
            all.worst_ns = all.worst_ns.max(one.worst_ns);
            all.missed += one.missed;
            for outcome in one.setup {
                record_setup(&mut all.setup, outcome);
            }
        }
        Ok(all)
    })
}

fn stop_work(cancelled: &AtomicBool, elapsed_ns: u64, budget_ns: u64) -> bool {
    if elapsed_ns > budget_ns {
        cancelled.store(true, Ordering::Release);
    }
    cancelled.load(Ordering::Acquire)
}

fn sizing_table(
    machine: &Machine,
    bodies: &[Body],
    ops: Option<&Operations>,
    fleets: Option<&[Fleet]>,
) -> String {
    let mut table = format!("### Compute sizing on {machine}\n\n");
    table.push_str(
        "| Robot | Capsules | Publish mean / p99 µs | Query mean / p99 µs | Mean core share | \
         Robots on 1 / 2 / 4 / 8 CPUs |\n| --- | --- | --- | --- | --- | --- |\n",
    );
    for (index, body) in bodies.iter().enumerate() {
        let timings = ops.map_or("– | – | –".to_owned(), |ops| {
            let p = &ops.publish[index];
            let q = &ops.query[index];
            format!(
                "{:.1} / {:.1} | {:.1} / {:.1} | {:.2}%",
                p.mean_ns / NANOSECONDS_PER_MICROSECOND,
                p.p99_ns as f64 / NANOSECONDS_PER_MICROSECOND,
                q.mean_ns / NANOSECONDS_PER_MICROSECOND,
                q.p99_ns as f64 / NANOSECONDS_PER_MICROSECOND,
                100. * (p.mean_ns / PUBLISH_PERIOD.as_secs_f64()
                    + q.mean_ns / QUERY_PERIOD.as_secs_f64())
                    / NANOSECONDS_PER_SECOND
            )
        });
        let capacities = fleets.map_or("–".to_owned(), |fleets| {
            fleets[index]
                .per_thread
                .iter()
                .zip(THREAD_COUNTS)
                .map(|(capacity, threads)| {
                    capacity.map_or("–".to_owned(), |c| {
                        format!(
                            "{}{}",
                            if c.bracketed { "" } else { ">=" },
                            c.kept * threads
                        )
                    })
                })
                .collect::<Vec<_>>()
                .join(" / ")
        });
        let _ = writeln!(
            table,
            "| {} | {} | {timings} | {capacities} |",
            body.name(),
            body.capsule_count()
        );
    }
    table.push_str(
        "\nCompute only: publish 50 Hz, query 100 Hz against 8 same-model neighbours. \
        Excludes UDP syscalls, IPC, bus decoding, neighbour ingestion, clock exchange traffic, \
        instrumentation and lock contention. Includes shape validation, freshness checks, \
        uncontended locks, Arc clones, reused encoding buffer, snapshot clock estimates \
        and clearance. \
        Neighbour geometry is fixed at 1.5 m; synthetic age is 30 ms plus clock drift allowance. \
        Own joints cycle through 64 postures; fixture updates are outside operation timings. \
        Core share is a mean compute estimate, not a schedulability guarantee.\n\n\
        CPU 0 is reserved from this example's FIFO work. Workers use CPUs 1..k, PUBLISH (50) \
        for publish and CONTROL (40) for query. Trials require no missed periods and at most \
        50% of each 10 ms period in work. Scaling includes fixture updates and priority changes. \
        Search assumes monotonic capacity; \
        brackets stop within 5% or one robot; results are noisy. \
        Fleet is capped at 256 robots per CPU; >= means capacity not bracketed. \
        – means not run or insufficient CPUs including the reserved CPU.\n",
    );
    if let Some(ops) = ops {
        let _ = writeln!(table, "\nOperation setup: {}.", ops.setup.join("; "));
        for (index, body) in bodies.iter().enumerate() {
            for (name, timing) in [
                ("publish", &ops.publish[index]),
                ("query", &ops.query[index]),
            ] {
                let _ = writeln!(
                    table,
                    "{} {name}: {} samples, {:.1} ms elapsed; {}.",
                    body.name(),
                    timing.count,
                    timing.elapsed_ns as f64 / NANOSECONDS_PER_MILLISECOND,
                    timing.setup.join("; ")
                );
            }
        }
    }
    if let Some(fleets) = fleets {
        for (body, fleet) in bodies.iter().zip(fleets) {
            let _ = writeln!(
                table,
                "\n{} trials: {:?}; setup across all trials: {}.",
                body.name(),
                fleet.trial,
                fleet.setup.join("; ")
            );
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_exercise_both_phases() {
        for ms in 0..20 {
            assert!(
                validate_durations(Duration::from_millis(1), Duration::from_millis(ms)).is_err()
            );
        }
        assert!(validate_durations(Duration::from_millis(1), PUBLISH_PERIOD).is_ok());
        assert!(validate_durations(Duration::ZERO, PUBLISH_PERIOD).is_err());
    }

    #[test]
    fn nearest_rank_requires_enough_observations() {
        assert_eq!(percentile_index(0), None);
        assert_eq!(percentile_index(MIN_SAMPLES - 1), None);
        assert_eq!(percentile_index(1000), Some(989));
        assert_eq!(percentile_index(1001), Some(990));
        assert_eq!(percentile_index(100_000), Some(98_999));
    }

    #[test]
    fn ramp_brackets_doubling_halving_and_small_capacities() {
        for (guess, limit) in [(1, 0), (16, 0), (1, 1), (16, 1), (1, 13), (64, 13)] {
            let capacity = search_capacity(guess, |n| Ok(n <= limit)).expect("injected outcome");
            assert_eq!(
                capacity,
                Capacity {
                    kept: limit,
                    bracketed: true
                }
            );
        }
        let capacity = search_capacity(1, |_| Ok(true)).expect("bounded search");
        assert_eq!(
            capacity,
            Capacity {
                kept: MAX_FLEET,
                bracketed: false
            }
        );
        assert!(search_capacity(1, |_| anyhow::bail!("trial failed")).is_err());
    }

    #[test]
    fn errors_cancel_peers_and_budget_checks_stop_between_robots() {
        let cancelled = AtomicBool::new(false);
        let fail = || -> anyhow::Result<()> {
            let _guard = CancelOnDrop(Some(&cancelled));
            anyhow::bail!("worker failed")
        };
        assert!(fail().is_err());
        assert!(stop_work(&cancelled, 0, 5));
        cancelled.store(false, Ordering::Release);
        assert!(!stop_work(&cancelled, 5, 5));
        assert!(stop_work(&cancelled, 6, 5));
        assert!(stop_work(&cancelled, 0, 5));
    }

    #[test]
    fn setup_retains_refusals_and_independent_successes() {
        let mut setup = Vec::new();
        for outcome in [
            "affinity granted",
            "FIFO refused",
            "FIFO granted",
            "FIFO refused",
        ] {
            record_setup(&mut setup, outcome.to_owned());
        }
        assert_eq!(setup, ["affinity granted", "FIFO refused", "FIFO granted"]);
        let ops = Operations {
            publish: Vec::new(),
            query: Vec::new(),
            setup,
        };
        let table = sizing_table(
            &Machine {
                cpus: 4,
                os: "test".into(),
            },
            &[],
            Some(&ops),
            None,
        );
        assert!(table.contains("affinity granted; FIFO refused; FIFO granted"));
    }

    #[test]
    fn corpus_spans_finite_limits_outside_pi_without_repeating() {
        let mut values = (0..POSTURES)
            .map(|seed| sample_joint(4., 5., seed, 0).expect("finite range"))
            .collect::<Vec<_>>();
        values.sort_by(f32::total_cmp);
        values.dedup();
        assert_eq!(values.len(), POSTURES);
        assert_eq!(values.first(), Some(&4.));
        assert_eq!(values.last(), Some(&5.));
        assert_eq!(
            sample_joint(f32::NEG_INFINITY, f32::INFINITY, 0, 0).expect("unbounded joint"),
            -PI
        );
    }
}
