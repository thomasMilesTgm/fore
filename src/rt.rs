//! Fixed-priority periodic work.
//!
//! The priorities `fore`'s threads run at:
//!
//! - [`Priority::PUBLISH`], 50: the loop that publishes the robot's state, kept on one CPU.
//! - [`Priority::CONTROL`], 40: the robot's control loop.
//! - [`Priority::QUERY_SERVER`], 5: the thread that answers the controller's queries, while it
//!   waits for one. While it serves a query the QNX kernel runs it at the priority of the thread
//!   that asked.
//! - 10, the priority a QNX thread starts with: everything else.
//!
//! On QNX the threads are `SCHED_FIFO` and a [`Ticker`] is a kernel timer that delivers pulses
//! to a channel (`rt/qnx.rs`). On Linux the same calls work but promise no timing (`rt/linux.rs`).

use std::ffi::c_int;
use std::fmt;
use std::mem::zeroed;
use std::time::Duration;

use crate::os::OsError;
use crate::time;

#[cfg(target_os = "linux")]
#[path = "rt/linux.rs"]
mod platform;
#[cfg(target_os = "qnx")]
#[path = "rt/qnx.rs"]
mod platform;

/// A fixed scheduling priority. On QNX a larger number runs first, and 255 is the highest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Priority(pub i32);

impl Priority {
    pub const PUBLISH: Self = Self(50);
    pub const CONTROL: Self = Self(40);
    /// What the query server's thread waits at. It serves each query at the caller's priority.
    pub const QUERY_SERVER: Self = Self(5);
}

impl fmt::Display for Priority {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RtError {
    #[error("a timer start deadline must be nonzero")]
    ZeroDeadline,
    #[error("the next timer deadline exceeds the clock range")]
    DeadlineOverflow,
    #[error(
        "a period of {0:?} cannot be kept: QNX's clock tick is fixed at 1 ms, so a period is a \
         whole number of milliseconds, and at least one"
    )]
    BadPeriod(Duration),
    #[error("a timer's pulse cannot carry priority {0}: it is outside 16 bits")]
    BadPriority(Priority),
    #[error("there is no CPU {index}: this machine has CPUs 0 to {}", count - 1)]
    NoSuchCpu { index: usize, count: usize },
    #[error(transparent)]
    Os(#[from] OsError),
}

/// Makes the calling thread `SCHED_FIFO` at `priority`.
///
/// # Errors
/// The system's refusal: Linux allows it only with `CAP_SYS_NICE`, and QNX allows priorities
/// above 63 only to root.
pub fn set_fifo_priority(priority: Priority) -> Result<(), RtError> {
    // SAFETY: `sched_param` is plain integers, for which zero is a valid value.
    let mut param: libc::sched_param = unsafe { zeroed() };
    param.sched_priority = priority.0;
    // SAFETY: `param` is a valid `sched_param`, and `pthread_self` is always a live thread.
    let errno =
        unsafe { libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &param) };
    Ok(OsError::check_errno("pthread_setschedparam", errno)?)
}

/// The priority the calling thread runs at right now. On QNX that includes a priority it has
/// inherited from the sender of the message it is serving.
pub fn current_priority() -> Priority {
    let mut policy: c_int = 0;
    // SAFETY: `sched_param` is plain integers, for which zero is a valid value.
    let mut param: libc::sched_param = unsafe { zeroed() };
    // SAFETY: both pointers are to valid values the call may write to, and `pthread_self` is
    // always a live thread.
    let errno =
        unsafe { libc::pthread_getschedparam(libc::pthread_self(), &mut policy, &mut param) };
    assert_eq!(
        errno, 0,
        "pthread_getschedparam fails only for a thread that has ended, and the caller is running"
    );
    #[cfg(target_os = "qnx")]
    let priority = param.sched_curpriority;
    #[cfg(not(target_os = "qnx"))]
    let priority = param.sched_priority;
    Priority(priority)
}

pub fn cpu_count() -> Result<usize, RtError> {
    // SAFETY: `sysconf` takes no pointers.
    let count = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    if count == -1 {
        return Err(OsError::last("sysconf(_SC_NPROCESSORS_ONLN)").into());
    }
    Ok(count as usize)
}

/// Keeps the calling thread on the CPU with this index, counting from zero.
pub fn pin_to_cpu(index: usize) -> Result<(), RtError> {
    let count = cpu_count()?;
    if index >= count {
        return Err(RtError::NoSuchCpu { index, count });
    }
    Ok(platform::pin_to_cpu(index)?)
}

/// One wake-up of a [`Ticker`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick {
    /// When the thread woke, on [`time::now_ns`]'s clock.
    pub woke_ns: u64,
    /// How many ticks before this one came due and were never waited for: zero when the loop is
    /// keeping up.
    pub missed: u64,
}

/// Wakes a thread once per period. The periods are counted from the timer's start, not from
/// each wake-up, so a late wake-up does not delay the ones after it.
pub struct Ticker(platform::Timer);

impl Ticker {
    /// Starts ticking, with the first tick one `period` from now.
    ///
    /// On QNX each tick is a pulse at `priority`, and the thread that receives a pulse runs at
    /// the pulse's priority from then on. Other systems ignore `priority`.
    ///
    /// # Errors
    /// [`RtError::BadPeriod`] unless `period` is a whole number of milliseconds, at least one.
    pub fn new(period: Duration, priority: Priority) -> Result<Self, RtError> {
        let period_ns = whole_milliseconds_ns(period)?;
        let first_ns = time::now_ns()
            .checked_add(period_ns)
            .ok_or(RtError::BadPeriod(period))?;
        Self::starting_at(first_ns, period, priority)
    }

    /// Starts with an absolute first deadline on `time::now_ns`'s clock.
    pub fn starting_at(
        first_ns: u64,
        period: Duration,
        priority: Priority,
    ) -> Result<Self, RtError> {
        if first_ns == 0 {
            return Err(RtError::ZeroDeadline);
        }
        let period_ns = whole_milliseconds_ns(period)?;
        platform::Timer::start(first_ns, period_ns, priority).map(Self)
    }

    /// Blocks until the next tick is due, or returns at once if it already is.
    ///
    /// When more than one tick is due they are all taken: the latest is returned, and the ones
    /// before it are counted in [`Tick::missed`].
    pub fn wait(&mut self) -> Result<Tick, RtError> {
        let missed = self.0.wait()?;
        Ok(Tick {
            woke_ns: time::now_ns(),
            missed,
        })
    }
}

fn pass_deadlines(next_ns: &mut u64, period_ns: u64, woke_ns: u64) -> Result<u64, RtError> {
    if woke_ns < *next_ns {
        return Ok(0);
    }
    let missed = (woke_ns - *next_ns) / period_ns;
    *next_ns = missed
        .checked_add(1)
        .and_then(|periods| periods.checked_mul(period_ns))
        .and_then(|elapsed| next_ns.checked_add(elapsed))
        .ok_or(RtError::DeadlineOverflow)?;
    Ok(missed)
}

const NANOSECONDS_PER_MILLISECOND: u128 = 1_000_000;

fn whole_milliseconds_ns(period: Duration) -> Result<u64, RtError> {
    let ns = period.as_nanos();
    if ns == 0 || !ns.is_multiple_of(NANOSECONDS_PER_MILLISECOND) {
        return Err(RtError::BadPeriod(period));
    }
    u64::try_from(ns).map_err(|_| RtError::BadPeriod(period))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD_NS: u64 = 20_000_000;

    #[test]
    fn deadlines_cover_future_exact_past_and_overflow() {
        for (woke, expected_next, missed) in [
            (99, 100, 0),
            (100, 120, 0),
            (119, 120, 0),
            (120, 140, 1),
            (249, 260, 7),
        ] {
            let mut next = 100;
            assert_eq!(pass_deadlines(&mut next, 20, woke).expect("fits"), missed);
            assert_eq!(next, expected_next);
        }
        for (start, period, woke) in [(u64::MAX, 1, u64::MAX), (1, 2, u64::MAX), (0, 1, u64::MAX)] {
            let mut next = start;
            assert!(matches!(
                pass_deadlines(&mut next, period, woke),
                Err(RtError::DeadlineOverflow)
            ));
            assert_eq!(next, start);
        }
    }

    #[test]
    fn zero_start_deadline_is_rejected() {
        assert!(matches!(
            Ticker::starting_at(0, Duration::from_millis(20), Priority(10)),
            Err(RtError::ZeroDeadline)
        ));
    }

    #[test]
    fn a_period_is_a_whole_number_of_milliseconds() {
        assert_eq!(
            whole_milliseconds_ns(Duration::from_millis(20)).expect("20 ms is whole"),
            PERIOD_NS
        );
        assert_eq!(
            whole_milliseconds_ns(Duration::from_secs(2)).expect("2 s is whole"),
            2_000_000_000
        );
        for refused in [
            Duration::ZERO,
            Duration::from_micros(500),
            Duration::from_micros(1500),
            Duration::from_nanos(20_000_001),
            Duration::MAX,
        ] {
            let result = whole_milliseconds_ns(refused);
            assert!(
                matches!(result, Err(RtError::BadPeriod(period)) if period == refused),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn pinning_to_a_cpu_the_machine_lacks_is_refused() {
        let count = cpu_count().expect("the system reports its CPUs");
        assert!(matches!(
            pin_to_cpu(count),
            Err(RtError::NoSuchCpu { index, count: of }) if index == count && of == count
        ));
    }

    /// The one test that waits on real time: a few short periods, to show the timer runs.
    #[test]
    fn a_ticker_wakes_in_order() {
        const TICKS: usize = 5;
        let mut ticker = Ticker::new(Duration::from_millis(2), current_priority())
            .expect("2 ms is a whole period");
        let wakes: Vec<u64> = (0..TICKS)
            .map(|_| ticker.wait().expect("the timer keeps running").woke_ns)
            .collect();
        assert!(wakes.is_sorted(), "{wakes:?}");
    }
}
