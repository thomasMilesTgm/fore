//! Smoke test for the QNX-specific pieces fore depends on, called from Rust:
//! fixed-priority scheduling, CPU affinity, timer pulses, and native message passing with
//! priority inheritance. Run as root on a QNX 8.0 target:  qnx_rt [seconds-per-test]
//!
//! The periodic tests report how far each interval between wake-ups is from the period, which is
//! what a controller sees. Deadline lateness can include a constant phase within the normal
//! timer tick. These VMs select the default nominal 1 ms tick; see docs/design.md for sources.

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
    use std::collections::BTreeSet;
    use std::ffi::c_int;
    use std::ffi::c_long;
    use std::ffi::c_void;
    use std::io;
    use std::mem::zeroed;
    use std::ptr::null_mut;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Instant;

    const NS_PER_SEC: i64 = 1_000_000_000;
    const PERIOD_NS: i64 = 1_000_000;
    const RATE_HZ: usize = (NS_PER_SEC / PERIOD_NS) as usize;
    const LOOP_PRIORITY: c_int = 50;
    const LOAD_PRIORITY: c_int = 9;
    const SERVER_PRIORITY: c_int = 10;
    const LOOP_CPU: u32 = 0;
    const SIGEV_PULSE: c_int = 4;
    const PULSE_TICK: i8 = 1;
    const PULSE_STOP: i8 = 2;

    /// `rcvid_t` in `sys/neutrino.h`.
    type Rcvid = i64;

    /// `struct sigevent` laid out for `SIGEV_PULSE`. `libc::sigevent` keeps private the union
    /// that holds the pulse code and priority (`__sigev_un2`).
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

    const _: () = assert!(size_of::<PulseEvent>() == size_of::<libc::sigevent>());

    // QNX puts `it_value` first, the reverse of Linux.
    #[repr(C)]
    struct Itimerspec {
        it_value: libc::timespec,
        it_interval: libc::timespec,
    }

    /// `struct _pulse` in `sys/neutrino.h`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Pulse {
        kind: u16,
        subtype: u16,
        code: i8,
        zero: [u8; 3],
        value: usize,
        scoid: i32,
    }

    #[repr(C)]
    union Received {
        pulse: Pulse,
        request: u64,
    }

    enum Incoming {
        Pulse(i8),
        Request(Rcvid),
    }

    unsafe extern "C" {
        fn timer_create(
            clock: libc::clockid_t,
            event: *mut PulseEvent,
            id: *mut libc::timer_t,
        ) -> c_int;
        fn timer_settime(
            id: libc::timer_t,
            flags: c_int,
            value: *const Itimerspec,
            old: *mut Itimerspec,
        ) -> c_int;
        fn timer_delete(id: libc::timer_t) -> c_int;
        // libc 0.2.191 declares the receive id and the pulse value in these as `c_int`.
        fn MsgReceive(
            chid: c_int,
            msg: *mut c_void,
            bytes: usize,
            info: *mut libc::_msg_info64,
        ) -> Rcvid;
        fn MsgReply(rcvid: Rcvid, status: c_long, msg: *const c_void, bytes: usize) -> c_int;
        fn MsgSendPulse(coid: c_int, priority: c_int, code: c_int, value: c_long) -> c_int;
    }

    /// Panics with the OS error if a call that sets `errno` returned -1.
    fn check(what: &str, rc: c_int) -> c_int {
        if rc == -1 {
            panic!("{what}: {}", io::Error::last_os_error());
        }
        rc
    }

    /// Panics with the OS error if a call that returns an error number did not return 0.
    fn check_errno(what: &str, errno: c_int) {
        if errno != 0 {
            panic!("{what}: {}", io::Error::from_raw_os_error(errno));
        }
    }

    fn set_priority(policy: c_int, priority: c_int) {
        let mut p: libc::sched_param = unsafe { zeroed() };
        p.sched_priority = priority;
        let rc = unsafe { libc::pthread_setschedparam(libc::pthread_self(), policy, &p) };
        check_errno("pthread_setschedparam", rc);
    }

    /// The priority the thread is running at right now, including any it has inherited.
    fn current_priority() -> c_int {
        let mut policy = 0;
        let mut p: libc::sched_param = unsafe { zeroed() };
        let rc = unsafe { libc::pthread_getschedparam(libc::pthread_self(), &mut policy, &mut p) };
        check_errno("pthread_getschedparam", rc);
        p.sched_curpriority
    }

    fn pin_to(cpu: u32) {
        // The kernel takes the mask of allowed CPUs in the pointer argument itself.
        let mask = (1usize << cpu) as *mut c_void;
        let rc = unsafe { libc::ThreadCtl(libc::_NTO_TCTL_RUNMASK as c_int, mask) };
        check("ThreadCtl(RUNMASK)", rc);
    }

    fn now_ns() -> i64 {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let rc = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
        check("clock_gettime", rc);
        t.tv_sec * NS_PER_SEC + t.tv_nsec
    }

    fn attach(chid: c_int) -> c_int {
        let coid = unsafe { libc::ConnectAttach(0, 0, chid, libc::_NTO_SIDE_CHANNEL, 0) };
        check("ConnectAttach", coid)
    }

    /// Blocks until a request or a pulse arrives on the channel.
    fn receive(chid: c_int) -> Incoming {
        let mut received = Received { request: 0 };
        let rcvid = unsafe {
            MsgReceive(
                chid,
                (&raw mut received).cast(),
                size_of::<Received>(),
                null_mut(),
            )
        };
        match rcvid {
            -1 => panic!("MsgReceive: {}", io::Error::last_os_error()),
            // The kernel gives a pulse the receive id 0 and fills the buffer with a `_pulse`.
            0 => Incoming::Pulse(unsafe { received.pulse.code }),
            _ => Incoming::Request(rcvid),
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
                    tv_sec: next / NS_PER_SEC,
                    tv_nsec: (next % NS_PER_SEC) as _,
                };
                let rc = unsafe {
                    libc::clock_nanosleep(
                        libc::CLOCK_MONOTONIC,
                        libc::TIMER_ABSTIME as c_int,
                        &at,
                        null_mut(),
                    )
                };
                check_errno("clock_nanosleep", rc);
                now_ns()
            })
            .collect()
    }

    /// Runs `f` while `threads` busy threads run at `LOAD_PRIORITY`.
    fn with_load<T>(threads: usize, f: impl FnOnce() -> T) -> T {
        let stop = Arc::new(AtomicBool::new(false));
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                let stop = stop.clone();
                thread::spawn(move || {
                    set_priority(libc::SCHED_RR, LOAD_PRIORITY);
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
        workers
            .into_iter()
            .for_each(|w| w.join().expect("a load thread panicked"));
        out
    }

    fn scheduling(cycles: usize, cores: usize) {
        let run = |policy, priority| {
            thread::spawn(move || {
                pin_to(LOOP_CPU);
                set_priority(policy, priority);
                period_error(&periodic(cycles))
            })
            .join()
            .expect("the periodic loop thread panicked")
        };
        let at_loop_priority = format!("{RATE_HZ}Hz loop, priority {LOOP_PRIORITY}");
        report(
            &format!("{at_loop_priority}, idle"),
            run(libc::SCHED_FIFO, LOOP_PRIORITY),
        );
        let loaded = with_load(cores * 2, || run(libc::SCHED_FIFO, LOOP_PRIORITY));
        report(&format!("{at_loop_priority}, all cores loaded"), loaded);
        let same = with_load(cores * 2, || run(libc::SCHED_RR, LOAD_PRIORITY));
        report(
            &format!("{RATE_HZ}Hz loop, same priority as the load ({LOAD_PRIORITY})"),
            same,
        );
    }

    fn timer_pulses(cycles: usize) {
        let errors = thread::spawn(move || {
            pin_to(LOOP_CPU);
            set_priority(libc::SCHED_FIFO, LOOP_PRIORITY);
            let chid = check("ChannelCreate", unsafe { libc::ChannelCreate(0) });
            let coid = attach(chid);
            let mut event = PulseEvent {
                notify: SIGEV_PULSE,
                _pad1: 0,
                coid,
                _pad2: 0,
                value: 0,
                code: i16::from(PULSE_TICK),
                priority: LOOP_PRIORITY as i16,
                _pad3: 0,
            };
            let mut id = 0;
            let rc = unsafe { timer_create(libc::CLOCK_MONOTONIC, &mut event, &mut id) };
            check("timer_create", rc);
            let tick = libc::timespec {
                tv_sec: 0,
                tv_nsec: PERIOD_NS as _,
            };
            let spec = Itimerspec {
                it_value: tick,
                it_interval: tick,
            };
            let rc = unsafe { timer_settime(id, 0, &spec, null_mut()) };
            check("timer_settime", rc);
            let wakes: Vec<i64> = (0..cycles)
                .map(|_| match receive(chid) {
                    Incoming::Pulse(PULSE_TICK) => now_ns(),
                    Incoming::Pulse(code) => panic!("expected a tick pulse, got code {code}"),
                    Incoming::Request(rcvid) => panic!("expected a tick pulse, got {rcvid}"),
                })
                .collect();
            check("timer_delete", unsafe { timer_delete(id) });
            check("ConnectDetach", unsafe { libc::ConnectDetach(coid) });
            check("ChannelDestroy", unsafe { libc::ChannelDestroy(chid) });
            period_error(&wakes)
        })
        .join()
        .expect("the timer pulse thread panicked");
        report(
            &format!("{RATE_HZ}Hz QNX timer pulses, priority {LOOP_PRIORITY}"),
            errors,
        );
    }

    fn message_passing(sends: usize) {
        let (tx, rx) = mpsc::channel();
        let server = thread::spawn(move || {
            set_priority(libc::SCHED_FIFO, SERVER_PRIORITY);
            let chid = check("ChannelCreate", unsafe { libc::ChannelCreate(0) });
            tx.send(chid).expect("the main thread waits for the id");
            loop {
                match receive(chid) {
                    Incoming::Pulse(PULSE_STOP) => break,
                    Incoming::Pulse(_) => {}
                    Incoming::Request(rcvid) => {
                        // Reply with the priority this thread runs at while it serves the request.
                        let serving_at = current_priority();
                        let reply = (&raw const serving_at).cast();
                        let rc = unsafe { MsgReply(rcvid, 0, reply, size_of::<c_int>()) };
                        check("MsgReply", rc);
                    }
                }
            }
            check("ChannelDestroy", unsafe { libc::ChannelDestroy(chid) });
        });
        let chid = rx.recv().expect("the server sends its channel id");
        for client_priority in [15, 40] {
            let (served_at, times) = thread::spawn(move || {
                set_priority(libc::SCHED_FIFO, client_priority);
                let coid = attach(chid);
                let request = 0u64;
                let measured: (BTreeSet<c_int>, Vec<i64>) = (0..sends)
                    .map(|_| {
                        let mut priority: c_int = 0;
                        let t = Instant::now();
                        let rc = unsafe {
                            libc::MsgSend(
                                coid,
                                (&raw const request).cast(),
                                size_of::<u64>(),
                                (&raw mut priority).cast(),
                                size_of::<c_int>(),
                            )
                        };
                        let elapsed = t.elapsed().as_nanos() as i64;
                        assert_eq!(rc, 0, "MsgSend: {}", io::Error::last_os_error());
                        (priority, elapsed)
                    })
                    .unzip();
                check("ConnectDetach", unsafe { libc::ConnectDetach(coid) });
                measured
            })
            .join()
            .expect("the message client thread panicked");
            report(
                &format!("MsgSend round trip, client priority {client_priority}"),
                times,
            );
            println!(
                "    server (base priority {SERVER_PRIORITY}) served these requests at priority \
                 {served_at:?}"
            );
        }
        let coid = attach(chid);
        let rc = unsafe { MsgSendPulse(coid, SERVER_PRIORITY, c_int::from(PULSE_STOP), 0) };
        check("MsgSendPulse", rc);
        server.join().expect("the message server thread panicked");
        check("ConnectDetach", unsafe { libc::ConnectDetach(coid) });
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
        // A failed kernel call ends the run: a panic on one thread alone would leave the threads
        // that exchange messages with it blocked.
        let report_panic = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            report_panic(info);
            std::process::exit(101);
        }));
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
