//! `fore-bridge`: hears every robot, checks the claim, and feeds the viewer over a WebSocket.
//!
//! It runs on the host, against the robots on the QNX nodes or, with `--simulate`, against
//! robots simulated inside it.

use std::collections::BTreeMap;
use std::fs;
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::net::SocketAddrV4;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;

use crate::bridge::DelayCommand;
use crate::bridge::Event;
use crate::bridge::Input;
use crate::bridge::Inputs;
use crate::bridge::frame::Frame;
use crate::bridge::frame::Status;
use crate::bridge::live;
use crate::bridge::live::Commander;
use crate::bridge::scene::Scene;
use crate::bridge::server::Server;
use crate::bridge::world::FRAME_RATE_HZ;
use crate::bridge::world::World;
use crate::net;
use crate::time::now_ns;

static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn stop_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

const USAGE: &str = "\
usage: fore-bridge [options]

  --simulate             simulate the demo's five robots instead of listening to the network
  --fault ID             with --simulate: robot ID runs 8 times too fast, breaking its speed cap
  --seed N               with --simulate: the seed of the made-up network delays (default 1)
  --interface ADDR       the host address on the robots' network (default 172.31.1.1)
  --robot ID@ADDR[:PORT] where robot ID takes set-delay messages; repeatable. By default it
                         is the address the robot's states come from
  --port N               the viewer's WebSocket port, on 127.0.0.1 (default 8124)
  --layout NAME          demo-defined scene variant
  --arm-urdf PATH        default models/rebot_arm/urdf/ReBot_Arm_DM.urdf
  --humanoid-urdf PATH   default models/rpo/urdf/rpo.urdf
  --record FILE          record served frames as gzip JSON lines
  --record-hz N          recording rate, 1 to 20 Hz (default 20)
  --replay FILE          loop a recording without models or robots
  --quiet                no status line each second
  --help                 this text";

const DEFAULT_INTERFACE: Ipv4Addr = Ipv4Addr::new(172, 31, 1, 1);
const DEFAULT_PORT: u16 = 8124;
const DEFAULT_SEED: u64 = 1;
const DEFAULT_ARM_URDF: &str = "models/rebot_arm/urdf/ReBot_Arm_DM.urdf";
const DEFAULT_HUMANOID_URDF: &str = "models/rpo/urdf/rpo.urdf";

use crate::time::NANOSECONDS_PER_SECOND;
const FRAME_PERIOD_NS: u64 = NANOSECONDS_PER_SECOND / FRAME_RATE_HZ as u64;
const REPLAY_INPUT_CAPACITY: usize = 64;
const REPLAY_POLL_INTERVAL: Duration = Duration::from_millis(5);
const LOG_PERIOD_NS: u64 = NANOSECONDS_PER_SECOND;

pub struct Options {
    pub simulate: bool,
    pub layout: Option<String>,
    pub fault: Option<u32>,
    pub seed: u64,
    pub interface: Ipv4Addr,
    pub robots: BTreeMap<u32, SocketAddrV4>,
    pub port: u16,
    pub arm_urdf: PathBuf,
    pub humanoid_urdf: PathBuf,
    pub quiet: bool,
    pub record: Option<PathBuf>,
    pub replay: Option<PathBuf>,
    pub record_hz: u32,
}

impl Options {
    /// `None` where the arguments ask for the usage text.
    fn parse(mut arguments: impl Iterator<Item = String>) -> anyhow::Result<Option<Self>> {
        let mut options = Self {
            simulate: false,
            layout: None,
            fault: None,
            seed: DEFAULT_SEED,
            interface: DEFAULT_INTERFACE,
            robots: BTreeMap::new(),
            port: DEFAULT_PORT,
            arm_urdf: DEFAULT_ARM_URDF.into(),
            humanoid_urdf: DEFAULT_HUMANOID_URDF.into(),
            quiet: false,
            record: None,
            replay: None,
            record_hz: FRAME_RATE_HZ,
        };
        while let Some(flag) = arguments.next() {
            let mut value = || {
                arguments
                    .next()
                    .with_context(|| format!("{flag} needs a value"))
            };
            match flag.as_str() {
                "--record" => options.record = Some(value()?.into()),
                "--replay" => options.replay = Some(value()?.into()),
                "--record-hz" => options.record_hz = parsed(&flag, &value()?)?,
                "--layout" => options.layout = Some(value()?),
                "--simulate" => options.simulate = true,
                "--quiet" => options.quiet = true,
                "--help" | "-h" => return Ok(None),
                "--fault" => options.fault = Some(parsed(&flag, &value()?)?),
                "--seed" => options.seed = parsed(&flag, &value()?)?,
                "--interface" => options.interface = parsed(&flag, &value()?)?,
                "--port" => options.port = parsed(&flag, &value()?)?,
                "--arm-urdf" => options.arm_urdf = value()?.into(),
                "--humanoid-urdf" => options.humanoid_urdf = value()?.into(),
                "--robot" => {
                    let value = value()?;
                    let (id, address) = value
                        .split_once('@')
                        .with_context(|| format!("--robot {value}: expected ID@ADDR[:PORT]"))?;
                    let address = match address.contains(':') {
                        true => parsed(&flag, address)?,
                        false => SocketAddrV4::new(parsed(&flag, address)?, net::STATE_PORT),
                    };
                    options.robots.insert(parsed(&flag, id)?, address);
                }
                other => bail!("unknown option {other}\n\n{USAGE}"),
            }
        }
        if options.fault.is_some() && !options.simulate {
            bail!("--fault only works with --simulate: the bridge cannot make a real robot speed");
        }
        if !(1..=FRAME_RATE_HZ).contains(&options.record_hz) {
            bail!("--record-hz must be 1 to 20");
        }
        if options.replay.is_some() && (options.record.is_some() || options.simulate) {
            bail!("--replay cannot be combined with --record or --simulate");
        }
        Ok(Some(options))
    }
}

fn parsed<T>(flag: &str, value: &str) -> anyhow::Result<T>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    value
        .parse()
        .with_context(|| format!("{flag} {value}: not a valid value"))
}

/// Where the bridge's events come from.
enum Source {
    Live {
        commander: Commander,
        /// Where each robot takes set-delay messages.
        addresses: BTreeMap<u32, SocketAddrV4>,
        /// The robots whose address was given, which hearing them does not change.
        given: Vec<u32>,
    },
    Simulated(Box<dyn Simulation>),
}

pub fn main(demo: Option<&dyn Demo>) -> ExitCode {
    match run(demo) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fore-bridge: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(demo: Option<&dyn Demo>) -> anyhow::Result<()> {
    let Some(options) = Options::parse(std::env::args().skip(1))? else {
        println!("{USAGE}");
        return Ok(());
    };
    // SAFETY: the handler only stores an atomic flag and has the C signal signature.
    unsafe {
        libc::signal(libc::SIGINT, stop_signal as *const () as libc::sighandler_t);
        libc::signal(
            libc::SIGTERM,
            stop_signal as *const () as libc::sighandler_t,
        );
    }
    if let Some(path) = &options.replay {
        return replay(path, options.port);
    }
    let demo = demo.context(
        "use a demo's bridge binary for live input or simulation; fore-bridge supports --replay",
    )?;
    let scene = demo.scene(&options)?;
    const INPUT_CAPACITY: usize = 4096;
    let (sender, inputs) = mpsc::sync_channel(INPUT_CAPACITY);
    let dropped = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let to_main = Inputs {
        sender,
        dropped: dropped.clone(),
    };

    let mut source = match options.simulate {
        true => Source::Simulated(demo.simulation(scene.clone(), &options)?),
        false => {
            let cells = scene.cells.iter().map(|cell| cell.id).collect::<Vec<_>>();
            live::listen(options.interface, &cells, &to_main).with_context(|| {
                format!(
                    "could not listen on {} (is the VM network up? SETUP.md, step 3; \
                     or try --simulate)",
                    options.interface
                )
            })?;
            eprintln!(
                "fore-bridge: listening on {} for cells {cells:?}, ground truth and views",
                options.interface
            );
            Source::Live {
                commander: Commander::new(options.interface)?,
                given: options.robots.keys().copied().collect(),
                addresses: options.robots,
            }
        }
    };

    let start_ns = now_ns();
    let clock = || now_ns() - start_ns;
    let mut world = World::new(scene, 0, options.record.is_some());
    let mut hello = world.hello(options.simulate, options.fault)?;
    hello.hello.fixtures = demo.fixtures()?;
    let hello = serde_json::to_string(&hello).context("could not write the hello message")?;
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, options.port));
    let mut recorder = options
        .record
        .as_ref()
        .map(|path| {
            crate::bridge::recording::Recorder::new(
                fs::File::create(path)?,
                &hello,
                options.record_hz,
            )
        })
        .transpose()?;
    let server = Server::start(address, hello, to_main)?;
    eprintln!(
        "fore-bridge: viewers connect to ws://localhost:{}",
        options.port
    );

    let (mut next_frame_ns, mut next_log_ns) = (0, LOG_PERIOD_NS);
    while !STOP.load(Ordering::Relaxed) {
        let now = clock();
        let mut wake_ns = next_frame_ns.min(next_log_ns);
        if let Source::Simulated(simulation) = &mut source {
            simulation.advance(now, &mut |event, at_ns| world.apply(event, at_ns))?;
            wake_ns = wake_ns.min(simulation.next_tick_ns());
        }
        if now >= next_frame_ns {
            let mut frame = world.frame(now);
            frame.metrics.dropped = dropped.load(Ordering::Relaxed);
            let value = serde_json::to_value(&frame)?;
            let text = if recorder.is_some() {
                crate::bridge::recording::rounded(value).to_string()
            } else {
                value.to_string()
            };
            if let Some(recorder) = &mut recorder
                && recorder.due(now)
            {
                let mut recorded = frame.clone();
                world.recording_envelope(now, &mut recorded);
                let value = serde_json::to_value(recorded)?;
                recorder.frame(now, &crate::bridge::recording::rounded(value).to_string())?;
            }
            let viewers = server.broadcast(text);
            // On the period's own beat, so that frames do not drift against what they show.
            next_frame_ns += FRAME_PERIOD_NS * ((now - next_frame_ns) / FRAME_PERIOD_NS + 1);
            if now >= next_log_ns {
                if !options.quiet {
                    eprintln!("fore-bridge: {}", status_line(&frame, &world, viewers));
                }
                next_log_ns += LOG_PERIOD_NS * ((now - next_log_ns) / LOG_PERIOD_NS + 1);
            }
            continue;
        }
        match inputs.recv_timeout(Duration::from_nanos(wake_ns.saturating_sub(now))) {
            Ok(Input::Arrival { event, at_ns, from }) => {
                if let Source::Live {
                    addresses, given, ..
                } = &mut source
                    && let Some(from) = from
                    && let Event::Published { robot, .. } = event
                    && !given.contains(&robot)
                {
                    // A twin daemon sends its states from the port it takes control messages on.
                    addresses.insert(robot, from);
                }
                world.apply(event, at_ns.saturating_sub(start_ns));
            }
            Ok(Input::Command { command, reply }) => {
                if let Err(error) = set_delay(&mut source, &world, command) {
                    let _ = reply
                        .try_send(serde_json::json!({"error": format!("{error:#}")}).to_string());
                }
            }
            Ok(Input::SourceFailed(error)) => return Err(error.into()),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => bail!("every input thread has stopped"),
        }
    }
    if let Some(recorder) = recorder {
        recorder.finish()?;
    }
    Ok(())
}

fn replay(path: &PathBuf, port: u16) -> anyhow::Result<()> {
    let recording = crate::bridge::recording::Recording::read(fs::File::open(path)?)?;
    let mut hello: serde_json::Value = serde_json::from_str(&recording.hello)?;
    hello["hello"]["recorded"] = true.into();
    let (sender, inputs) = mpsc::sync_channel(REPLAY_INPUT_CAPACITY);
    let server = Server::start(
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        hello.to_string(),
        Inputs {
            sender,
            dropped: Default::default(),
        },
    )?;
    let start = std::time::Instant::now();
    let mut previous = None;
    while !STOP.load(Ordering::Relaxed) {
        let elapsed = start.elapsed().as_secs_f64();
        let index = recording.frame_at(elapsed);
        let position = (index, (elapsed / recording.duration()) as u64);
        if previous != Some(position) {
            server.broadcast(recording.frames[index].1.clone());
            previous = Some(position);
        }
        if let Ok(Input::Command { reply, .. }) = inputs.recv_timeout(REPLAY_POLL_INTERVAL) {
            let _ = reply.try_send(r#"{"error":"recorded run"}"#.to_owned());
        }
    }
    Ok(())
}

fn set_delay(source: &mut Source, world: &World, command: DelayCommand) -> anyhow::Result<()> {
    let DelayCommand { robot, hold_ms } = command;
    if world.scene().robot_index(robot).is_none() {
        bail!("the viewer asked to delay robot {robot}, which is not in the scene");
    }
    match source {
        Source::Simulated(simulation) => {
            simulation.set_delay(robot, hold_ms);
        }
        Source::Live {
            commander,
            addresses,
            ..
        } => {
            let to = addresses.get(&robot).with_context(|| {
                format!(
                    "robot {robot} has published nothing yet, so its address is not known \
                     (or give it with --robot {robot}@ADDR)"
                )
            })?;
            commander.set_delay(command, *to)?;
        }
    }
    Ok(())
}

fn status_line(frame: &Frame, world: &World, viewers: usize) -> String {
    let metrics = &frame.metrics;
    let live = frame
        .truth
        .iter()
        .filter(|robot| robot.status == Status::Live)
        .count();
    format!(
        "{:.0} s  {} msg/s  {live}/{} robots live  {} views  {viewers} viewers  \
         checked {}  cap certificate failed {}  unchecked {}  worst margin {}  invalid {} \
         belief certificate failed {} uncertain {} certified {}  dropped {} cap passed {} uncertain {} \
         unknown_model {}",
        frame.t,
        metrics.messages_per_s,
        world.scene().robots.len(),
        frame.views.len(),
        metrics.checked,
        metrics.violations,
        metrics.unchecked,
        metrics
            .worst_margin_mm
            .map_or_else(|| "none".to_owned(), |margin| format!("{margin} mm")),
        metrics.invalid,
        metrics.belief_violations,
        metrics.belief_uncertain,
        metrics.belief_passed,
        metrics.dropped,
        metrics.cap_passed,
        metrics.cap_uncertain,
        world.unknown_model(),
    )
}

/// Demo-owned geometry, fixtures and deterministic input source.
pub trait Demo {
    fn scene(&self, options: &Options) -> anyhow::Result<Scene>;
    fn simulation(&self, scene: Scene, options: &Options) -> anyhow::Result<Box<dyn Simulation>>;
    fn fixtures(&self) -> anyhow::Result<Vec<crate::bridge::frame::Fixture>> {
        Ok(Vec::new())
    }
}

pub trait Simulation {
    fn advance(&mut self, now: u64, emit: &mut dyn FnMut(Event, u64)) -> anyhow::Result<()>;
    fn next_tick_ns(&self) -> u64;
    fn set_delay(&mut self, robot: u32, hold_ms: u32) -> bool;
}
