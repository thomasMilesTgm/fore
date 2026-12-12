//! Smoke test for the QNX-specific pieces fore depends on, called from Rust:
//! fixed-priority scheduling, CPU affinity, timer pulses, and native message passing with
//! priority inheritance. Run as root on a QNX 8.0 target:  qnx_rt [seconds-per-test]
//!
//! The periodic tests report how far each interval between wake-ups is from the period, which is
//! what a controller sees. QNX 8.0's clock tick is fixed at 1 ms, so a wake-up's lateness against
//! a deadline is mostly a constant phase within the tick: an artifact, not jitter.

#[cfg(not(target_os = "qnx"))]
fn main() {
    eprintln!("qnx_rt only runs on QNX");
}

#[cfg(target_os = "qnx")]
fn main() {
    qnx::run();
}

#[cfg(target_os = "qnx")]
mod qnx {
    use std::ffi::c_int;
    use std::ffi::c_void;
    use std::mem::zeroed;
    use std::ptr::null_mut;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Instant;

    const PERIOD_NS: i64 = 1_000_000;
    const RATE_HZ: usize = (1_000_000_000 / PERIOD_NS) as usize;
    const SIGEV_PULSE: c_int = 4;
    const PULSE_TICK: i16 = 1;
    const PULSE_STOP: i16 = 2;

    /// `struct sigevent` laid out for SIGEV_PULSE. The libc crate keeps these fields private.
    #[repr(C)]
    struct PulseEvent {
        notify: c_int,
        _pad1: c_int,
        coid: c_int,
        _pad2: c_int,
        value: usize,
        code: i16,
        priority: i16,
        _pad3: u32,
    }

    #[repr(C)]
    struct Itimerspec {
        it_value: libc::timespec,
        it_interval: libc::timespec,
    }

    unsafe extern "C" {
        fn timer_create(clock: libc::clockid_t, event: *mut PulseEvent, id: *mut c_int) -> c_int;
        fn timer_settime(
            id: c_int,
            flags: c_int,
            value: *const Itimerspec,
            old: *mut Itimerspec,
        ) -> c_int;
        fn timer_delete(id: c_int) -> c_int;
    }

    fn check(what: &str, rc: c_int) -> c_int {
        if rc == -1 {
            panic!("{what}: {}", std::io::Error::last_os_error());
        }
        rc
    }

    fn set_priority(policy: c_int, priority: c_int) {
        unsafe {
            let mut p: libc::sched_param = zeroed();
            p.sched_priority = priority;
            let rc = libc::pthread_setschedparam(libc::pthread_self(), policy, &p);
            assert_eq!(rc, 0, "pthread_setschedparam({priority}) failed: {rc}");
        }
    }

    /// The priority the thread is running at right now, including any it has inherited.
    fn current_priority() -> c_int {
        unsafe {
            let mut policy = 0;
            let mut p: libc::sched_param = zeroed();
            libc::pthread_getschedparam(libc::pthread_self(), &mut policy, &mut p);
            p.sched_curpriority
        }
    }

    fn pin_to(mask: usize) {
        unsafe {
            check(
                "ThreadCtl(RUNMASK)",
                libc::ThreadCtl(libc::_NTO_TCTL_RUNMASK as c_int, mask as *mut c_void),
            );
        }
    }

    fn now_ns() -> i64 {
        unsafe {
            let mut t: libc::timespec = zeroed();
            libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t);
            t.tv_sec as i64 * 1_000_000_000 + t.tv_nsec as i64
        }
    }

    fn report(name: &str, mut ns: Vec<i64>) {
        ns.sort_unstable();
        let n = ns.len();
        let mean = ns.iter().sum::<i64>() as f64 / n as f64;
        let us = |ns: i64| ns as f64 / 1000.;
        println!(
            "{name:<44} n={n:<6} mean={:>9.1}us p99={:>9.1}us max={:>10.1}us",
            mean / 1000.,
            us(ns[n * 99 / 100]),
            us(ns[n - 1]),
        );
    }

    /// Returns the absolute difference between each wake-up interval and the period.
    fn period_error(wakes: &[i64]) -> Vec<i64> {
        wakes
            .windows(2)
            .map(|w| (w[1] - w[0] - PERIOD_NS).abs())
            .collect()
    }

    /// Wakes every period on an absolute deadline and returns each wake-up time in monotonic
    /// nanoseconds.
    fn periodic(cycles: usize) -> Vec<i64> {
        let start = now_ns();
        (1..=cycles as i64)
            .map(|cycle| {
                let next = start + cycle * PERIOD_NS;
                let at = libc::timespec {
                    tv_sec: (next / 1_000_000_000) as _,
                    tv_nsec: (next % 1_000_000_000) as _,
                };
                unsafe {
                    libc::clock_nanosleep(
                        libc::CLOCK_MONOTONIC,
                        libc::TIMER_ABSTIME as c_int,
                        &at,
                        null_mut(),
                    );
                }
                now_ns()
            })
            .collect()
    }

    /// Busy threads at low priority on every core, standing in for heavy twin computation.
    fn with_load<T>(threads: usize, f: impl FnOnce() -> T) -> T {
        let stop = Arc::new(AtomicBool::new(false));
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                let stop = stop.clone();
                thread::spawn(move || {
                    set_priority(libc::SCHED_RR, 9);
                    let mut x = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        for i in 0..10_000u64 {
                            x = x.wrapping_mul(6364136223846793005).wrapping_add(i);
                        }
                        std::hint::black_box(x);
                    }
                })
            })
            .collect();
        let out = f();
        stop.store(true, Ordering::Relaxed);
        workers.into_iter().for_each(|w| w.join().unwrap());
        out
    }

    fn scheduling(cycles: usize, cores: usize) {
        let run = |policy, priority| {
            thread::spawn(move || {
                pin_to(1);
                set_priority(policy, priority);
                period_error(&periodic(cycles))
            })
            .join()
            .unwrap()
        };
        report("1kHz loop, priority 50, idle", run(libc::SCHED_FIFO, 50));
        let loaded = with_load(cores * 2, || run(libc::SCHED_FIFO, 50));
        report("1kHz loop, priority 50, all cores loaded", loaded);
        let same = with_load(cores * 2, || run(libc::SCHED_RR, 9));
        report("1kHz loop, same priority as the load", same);
    }

    fn timer_pulses(cycles: usize) {
        let errors = thread::spawn(move || unsafe {
            pin_to(1);
            set_priority(libc::SCHED_FIFO, 50);
            let chid = check("ChannelCreate", libc::ChannelCreate(0));
            let coid = check(
                "ConnectAttach",
                libc::ConnectAttach(0, 0, chid, libc::_NTO_SIDE_CHANNEL, 0),
            );
            let mut event = PulseEvent {
                notify: SIGEV_PULSE,
                _pad1: 0,
                coid,
                _pad2: 0,
                value: 0,
                code: PULSE_TICK,
                priority: 50,
                _pad3: 0,
            };
            let mut id = 0;
            check(
                "timer_create",
                timer_create(libc::CLOCK_MONOTONIC, &mut event, &mut id),
            );
            let tick = libc::timespec {
                tv_sec: 0,
                tv_nsec: PERIOD_NS as _,
            };
            let spec = Itimerspec {
                it_value: tick,
                it_interval: tick,
            };
            check("timer_settime", timer_settime(id, 0, &spec, null_mut()));
            let mut pulse = [0u8; 64];
            let wakes: Vec<i64> = (0..cycles)
                .map(|_| {
                    let rcvid =
                        libc::MsgReceive(chid, pulse.as_mut_ptr().cast(), pulse.len(), null_mut());
                    assert_eq!(rcvid, 0, "expected a pulse");
                    now_ns()
                })
                .collect();
            timer_delete(id);
            libc::ConnectDetach(coid);
            libc::ChannelDestroy(chid);
            period_error(&wakes)
        })
        .join()
        .unwrap();
        report("1kHz QNX timer pulses, priority 50", errors);
    }

    fn message_passing(sends: usize) {
        let (tx, rx) = mpsc::channel();
        let server = thread::spawn(move || unsafe {
            set_priority(libc::SCHED_FIFO, 10);
            let chid = check("ChannelCreate", libc::ChannelCreate(0));
            tx.send(chid).unwrap();
            let mut msg = [0u8; 64];
            loop {
                let rcvid = libc::MsgReceive(chid, msg.as_mut_ptr().cast(), msg.len(), null_mut());
                if rcvid == 0 {
                    if msg[4] as i16 == PULSE_STOP {
                        break;
                    }
                    continue;
                }
                // Reply with the priority this thread is running at while it serves the request.
                let serving_at = current_priority();
                libc::MsgReply(rcvid, 0, (&raw const serving_at).cast(), size_of::<c_int>());
            }
            libc::ChannelDestroy(chid);
        });
        let chid = rx.recv().unwrap();
        for client_priority in [15, 40] {
            let (served_at, times) = thread::spawn(move || unsafe {
                set_priority(libc::SCHED_FIFO, client_priority);
                let coid = check(
                    "ConnectAttach",
                    libc::ConnectAttach(0, 0, chid, libc::_NTO_SIDE_CHANNEL, 0),
                );
                let request = 0u64;
                let mut served_at: c_int = 0;
                let mut seen = std::collections::BTreeSet::new();
                let mut times = Vec::with_capacity(sends);
                for _ in 0..sends {
                    let t = Instant::now();
                    let rc = libc::MsgSend(
                        coid,
                        (&raw const request).cast(),
                        size_of::<u64>(),
                        (&raw mut served_at).cast(),
                        size_of::<c_int>(),
                    );
                    times.push(t.elapsed().as_nanos() as i64);
                    assert_eq!(rc, 0, "MsgSend: {}", std::io::Error::last_os_error());
                    seen.insert(served_at);
                }
                libc::ConnectDetach(coid);
                (seen, times)
            })
            .join()
            .unwrap();
            report(
                &format!("MsgSend round trip, client priority {client_priority}"),
                times,
            );
            println!(
                "    server (base priority 10) served these requests at priority {served_at:?}"
            );
        }
        unsafe {
            let coid = libc::ConnectAttach(0, 0, chid, libc::_NTO_SIDE_CHANNEL, 0);
            libc::MsgSendPulse(coid, 10, PULSE_STOP as c_int, 0);
            server.join().unwrap();
            libc::ConnectDetach(coid);
        }
    }

    pub fn run() {
        let seconds = match std::env::args().nth(1).map(|s| s.parse::<usize>()) {
            None => 3,
            Some(Ok(seconds)) if seconds > 0 => seconds,
            Some(_) => {
                eprintln!("usage: qnx_rt [seconds-per-test, at least 1]");
                std::process::exit(2);
            }
        };
        let cores = thread::available_parallelism().map_or(1, |n| n.get());
        println!("cores={cores}  each timing test: {seconds}s at {RATE_HZ}Hz");
        println!(
            "loop and timer pulse rows: |interval - period|, period {}us; MsgSend rows: round trip",
            PERIOD_NS / 1000,
        );
        scheduling(seconds * RATE_HZ, cores);
        timer_pulses(seconds * RATE_HZ);
        message_passing(20_000);
    }
}
