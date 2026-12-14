//! Proof on the target of the three pieces `fored` and `fore-robot` stand on:
//!
//!   qnx_ipc server [stall_ms]           answer queries, waiting at a low priority; with
//!                                       stall_ms, take that long over each answer
//!   qnx_ipc client <priority> [count]   time queries sent at this priority, and fail unless the
//!                                       server answered every one at this priority
//!   qnx_ipc late <timeout_ms>           send one query to a server that stalls for longer, and
//!                                       fail unless it times out, on time
//!   qnx_ipc tick <period_ms> <seconds> [stall=<ms>] [delay=<ms>] [pulse=<priority>]
//!                                       time a ticker at the publish priority. stall: compute
//!                                       for that long after the first tick. delay: sleep for
//!                                       that long before the first wait. Either way the ticks
//!                                       that go by are counted as missed. pulse: the priority
//!                                       of the timer's pulses, if not the publish priority
//!   qnx_ipc listen <interface> <count>  print datagrams sent to cell 0's group
//!   qnx_ipc send <interface> <count>    send datagrams to cell 0's group
//!
//! Run `server` and `client` as two processes on one QNX node, as root, and run one client at
//! a time: the server's thread then answers at the client's priority.
//! `<interface>` is a local address, or 0.0.0.0 for the system's default.

use std::collections::BTreeSet;
use std::hint;
use std::net::Ipv4Addr;
use std::thread;
use std::time::Duration;
use std::time::Instant;

use anyhow::Context;
use anyhow::bail;
use anyhow::ensure;
use fore::local::Answer;
use fore::local::Client;
use fore::local::LocalError;
use fore::local::Request;
use fore::local::Server;
use fore::net;
use fore::rt;
use fore::rt::Priority;
use fore::rt::Ticker;

const NAME: &str = "fore-qnx-ipc";
const DEFAULT_QUERIES: usize = 20_000;
const FIXED_ANSWER: Answer = Answer::Measured {
    gap_m: 0.5,
    neighbour: 2,
    neighbour_age_ns: 3_000_000,
    retreat_gain_m: 0.,
    watched_pose: None,
};
const QUERY_TIMEOUT: Duration = Duration::from_secs(1);
/// Allowed delay after a timeout in `late`, including timer rounding and scheduling delay.
const TIMEOUT_SLACK: Duration = Duration::from_millis(5);
const TICK_CPU: usize = 0;
const CELL: u8 = 0;
const SEND_PERIOD: Duration = Duration::from_millis(100);
const LISTEN_TIMEOUT: Duration = Duration::from_secs(10);
const MILLISECONDS_PER_SECOND: u64 = 1000;
const NANOSECONDS_PER_MICROSECOND: f64 = 1000.;
const PERCENTILE: usize = 99;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["server"] => server(Duration::ZERO),
        ["server", stall_ms] => {
            server(Duration::from_millis(stall_ms.parse().context("stall_ms")?))
        }
        ["client", priority] => client(priority.parse().context("priority")?, DEFAULT_QUERIES),
        ["client", priority, count] => client(
            priority.parse().context("priority")?,
            count.parse().context("count")?,
        ),
        ["late", timeout_ms] => late(Duration::from_millis(
            timeout_ms.parse().context("timeout_ms")?,
        )),
        ["tick", period_ms, seconds, ref options @ ..] => tick(
            period_ms.parse().context("period_ms")?,
            seconds.parse().context("seconds")?,
            TickOptions::parse(options)?,
        ),
        ["listen", interface, count] => listen(
            interface.parse().context("interface")?,
            count.parse().context("count")?,
        ),
        ["send", interface, count] => send(
            interface.parse().context("interface")?,
            count.parse().context("count")?,
        ),
        _ => bail!(
            "usage: qnx_ipc server [stall_ms] | client <priority> [count] | late <timeout_ms> | \
             tick <period_ms> <seconds> [stall=<ms>] [delay=<ms>] [pulse=<priority>] | \
             listen <interface> <count> | send <interface> <count>"
        ),
    }
}

/// Makes the calling thread `SCHED_FIFO` at `priority`. Off QNX a refusal is reported and the
/// thread carries on as it is, as Linux refuses without `CAP_SYS_NICE`: the calls still work
/// there, with no timing promise.
fn set_priority(priority: Priority) -> anyhow::Result<()> {
    match rt::set_fifo_priority(priority) {
        Err(error) if cfg!(target_os = "qnx") => {
            Err(error).context(format!("setting priority {priority}"))
        }
        Err(error) => {
            eprintln!(
                "staying at priority {}: {:#}",
                rt::current_priority(),
                anyhow::Error::from(error)
            );
            Ok(())
        }
        Ok(()) => Ok(()),
    }
}

fn server(stall: Duration) -> anyhow::Result<()> {
    set_priority(Priority::QUERY_SERVER)?;
    let mut server = Server::bind(NAME)?;
    println!(
        "serving {NAME:?}, waiting at priority {}, taking {stall:?} over each answer",
        rt::current_priority()
    );
    match server.serve(|_| {
        thread::sleep(stall);
        FIXED_ANSWER
    })? {}
}

fn client(priority: i32, queries: usize) -> anyhow::Result<()> {
    set_priority(Priority(priority))?;
    let own = rt::current_priority();
    let mut client = Client::connect(NAME, QUERY_TIMEOUT)?;
    let request = Request {
        watch: 0,
        waypoint_count: 0,
        waypoints: [fore::local::Waypoint::ZERO; fore::local::MAX_PROJECTED_POSES],
        model_id: [0; 32],
        sample_seq: 0,
        sampled_ns: 0,
        pose: [0.; 3],
        joint_count: 0,
        joints: [0.; fore::wire::MAX_JOINTS],
        plan: [0.; fore::wire::MAX_JOINTS],
    };
    let (round_trips_ns, served_at): (Vec<u64>, BTreeSet<Priority>) = (0..queries)
        .map(|index| {
            let sent = Instant::now();
            let reply = client
                .query(request)
                .with_context(|| format!("query {index} of {queries}"))?;
            let round_trip_ns = sent.elapsed().as_nanos() as u64;
            if reply.answer != FIXED_ANSWER {
                bail!("the server sent {:?}, not {FIXED_ANSWER:?}", reply.answer);
            }
            Ok((round_trip_ns, reply.server_priority))
        })
        .collect::<anyhow::Result<Vec<_>>>()?
        .into_iter()
        .unzip();
    report(
        &format!("query round trip, client priority {own}"),
        round_trips_ns,
    );
    let served_at: Vec<String> = served_at.iter().map(Priority::to_string).collect();
    println!(
        "    the server answered these at priority {}",
        served_at.join(", ")
    );
    ensure!(
        !cfg!(target_os = "qnx") || served_at == [own.to_string()],
        "the server's thread did not run at the client's priority, {own}, for every query: is \
         another client running?"
    );
    Ok(())
}

fn late(timeout: Duration) -> anyhow::Result<()> {
    let mut client = Client::connect(NAME, timeout)?;
    let sent = Instant::now();
    let result = client.query(Request {
        watch: 0,
        waypoint_count: 0,
        waypoints: [fore::local::Waypoint::ZERO; fore::local::MAX_PROJECTED_POSES],
        model_id: [0; 32],
        sample_seq: 0,
        sampled_ns: 0,
        pose: [0.; 3],
        joint_count: 0,
        joints: [0.; fore::wire::MAX_JOINTS],
        plan: [0.; fore::wire::MAX_JOINTS],
    });
    let took = sent.elapsed();
    println!("a query with a timeout of {timeout:?} returned after {took:?}: {result:?}");
    ensure!(
        matches!(result, Err(LocalError::TimedOut)),
        "the query did not time out: is the server stalling for longer than {timeout:?}?"
    );
    ensure!(
        took <= timeout + TIMEOUT_SLACK,
        "the client was held for {:?} past its timeout",
        took - timeout
    );
    Ok(())
}

#[derive(Default)]
struct TickOptions {
    stall: Duration,
    delay: Duration,
    pulse: Option<Priority>,
}

impl TickOptions {
    fn parse(options: &[&str]) -> anyhow::Result<Self> {
        options.iter().try_fold(Self::default(), |parsed, option| {
            let milliseconds =
                |ms: &str| anyhow::Ok(Duration::from_millis(ms.parse().context("ms")?));
            Ok(match option.split_once('=') {
                Some(("stall", ms)) => Self {
                    stall: milliseconds(ms).context("stall")?,
                    ..parsed
                },
                Some(("delay", ms)) => Self {
                    delay: milliseconds(ms).context("delay")?,
                    ..parsed
                },
                Some(("pulse", priority)) => Self {
                    pulse: Some(Priority(priority.parse().context("pulse")?)),
                    ..parsed
                },
                _ => bail!("{option:?} is not stall=<ms>, delay=<ms> or pulse=<priority>"),
            })
        })
    }
}

fn tick(period_ms: u64, seconds: u64, options: TickOptions) -> anyhow::Result<()> {
    let period = Duration::from_millis(period_ms);
    set_priority(Priority::PUBLISH)?;
    rt::pin_to_cpu(TICK_CPU)?;
    let started_at = rt::current_priority();
    let mut ticker = Ticker::new(period, options.pulse.unwrap_or(Priority::PUBLISH))?;
    thread::sleep(options.delay);
    let ticks = (0..seconds * MILLISECONDS_PER_SECOND / period_ms)
        .map(|index| {
            if index == 1 {
                let until = Instant::now() + options.stall;
                while Instant::now() < until {
                    hint::spin_loop();
                }
            }
            ticker.wait()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let period_ns = period.as_nanos() as u64;
    let intervals_ns: Vec<u64> = ticks
        .windows(2)
        .map(|pair| pair[1].woke_ns - pair[0].woke_ns)
        .collect();
    let errors_ns = ticks
        .windows(2)
        .zip(&intervals_ns)
        .map(|(pair, interval_ns)| interval_ns.abs_diff((1 + pair[1].missed) * period_ns))
        .collect();
    report(
        &format!(
            "{period_ms} ms ticker, thread priority {started_at} before the first tick and {} \
             after the last, |interval - periods due|",
            rt::current_priority()
        ),
        errors_ns,
    );
    let missed: Vec<String> = ticks
        .iter()
        .enumerate()
        .filter(|(_, tick)| tick.missed > 0)
        .map(|(index, tick)| format!("{} at tick {index}", tick.missed))
        .collect();
    println!(
        "    periods missed: {} ({})",
        ticks.iter().map(|tick| tick.missed).sum::<u64>(),
        missed.join(", ")
    );
    if let Some(shortest_ns) = intervals_ns.iter().min() {
        println!(
            "    shortest interval between ticks: {:.1}us",
            *shortest_ns as f64 / NANOSECONDS_PER_MICROSECOND
        );
    }
    Ok(())
}

fn listen(interface: Ipv4Addr, count: usize) -> anyhow::Result<()> {
    let group = net::cell_group(CELL)?;
    let socket = net::listener(net::STATE_PORT, &[group], interface)?;
    socket.set_read_timeout(Some(LISTEN_TIMEOUT))?;
    println!("joined {group}:{} on {interface}", net::STATE_PORT);
    (0..count).try_for_each(|_| {
        let mut datagram = [0; fore::wire::MAX_DATAGRAM];
        let (length, from) = socket
            .recv_from(&mut datagram)
            .context("waiting for a datagram")?;
        println!(
            "got {:?} from {from}",
            String::from_utf8_lossy(&datagram[..length])
        );
        Ok(())
    })
}

fn send(interface: Ipv4Addr, count: usize) -> anyhow::Result<()> {
    let to = (net::cell_group(CELL)?, net::STATE_PORT);
    let socket = net::sender(interface)?;
    let mut ticker = Ticker::new(SEND_PERIOD, rt::current_priority())?;
    (0..count).try_for_each(|sequence| {
        ticker.wait()?;
        socket.send_to(format!("fore {sequence}").as_bytes(), to)?;
        Ok::<_, anyhow::Error>(())
    })?;
    println!("sent {count} datagrams to {}:{}", to.0, to.1);
    Ok(())
}

/// Prints the count, mean, 99th percentile and largest of `samples_ns`, in microseconds.
fn report(what: &str, mut samples_ns: Vec<u64>) {
    samples_ns.sort_unstable();
    let (Some(&largest), count) = (samples_ns.last(), samples_ns.len()) else {
        println!("{what}: no samples");
        return;
    };
    let microseconds = |ns: f64| ns / NANOSECONDS_PER_MICROSECOND;
    println!(
        "{what}: n={count} mean={:.1}us p99={:.1}us max={:.1}us",
        microseconds(samples_ns.iter().sum::<u64>() as f64 / count as f64),
        microseconds(samples_ns[(count * PERCENTILE).div_ceil(100) - 1] as f64),
        microseconds(largest as f64),
    );
}
