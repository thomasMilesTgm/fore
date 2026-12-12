//! Linux: the same calls as on QNX, over POSIX, for development and tests. No timing promise.

use std::ffi::c_int;
use std::mem::zeroed;
use std::ptr::null_mut;

use crate::os::OsError;
use crate::rt::Priority;
use crate::rt::RtError;
use crate::time;

/// The thread that makes the call.
const CALLING_THREAD: libc::pid_t = 0;

pub(super) fn pin_to_cpu(index: usize) -> Result<(), OsError> {
    // SAFETY: `cpu_set_t` is a bit mask, for which zero is the valid empty set.
    let mut cpus: libc::cpu_set_t = unsafe { zeroed() };
    // SAFETY: `cpus` is a valid set. `rt::pin_to_cpu` has checked `index` against the CPU
    // count, and `CPU_SET` panics on an index past the set's end: it never writes there.
    unsafe { libc::CPU_SET(index, &mut cpus) };
    // SAFETY: `cpus` is a valid set of the size passed.
    let status =
        unsafe { libc::sched_setaffinity(CALLING_THREAD, size_of::<libc::cpu_set_t>(), &cpus) };
    OsError::check("sched_setaffinity", status).map(|_| ())
}

/// A sleep until each deadline in turn.
pub(super) struct Timer {
    next_ns: u64,
    period_ns: u64,
}

impl Timer {
    pub(super) fn start(first_ns: u64, period_ns: u64, _: Priority) -> Result<Self, RtError> {
        Ok(Self {
            next_ns: first_ns,
            period_ns,
        })
    }

    /// Sleeps until the next deadline and returns how many deadlines after it had also passed.
    pub(super) fn wait(&mut self) -> Result<u64, OsError> {
        let deadline = time::timespec(self.next_ns);
        loop {
            // SAFETY: `deadline` is a valid `timespec`, and an absolute sleep writes no
            // remaining time.
            let errno = unsafe {
                libc::clock_nanosleep(
                    libc::CLOCK_MONOTONIC,
                    libc::TIMER_ABSTIME as c_int,
                    &deadline,
                    null_mut(),
                )
            };
            // A signal cut the sleep short: the deadline is absolute, so sleep to it again.
            if errno != libc::EINTR {
                OsError::check_errno("clock_nanosleep", errno)?;
                return Ok(self.pass_deadlines(time::now_ns()));
            }
        }
    }

    /// Moves to the first deadline after `woke_ns` and returns how many it passed over beyond
    /// the one the thread slept to.
    fn pass_deadlines(&mut self, woke_ns: u64) -> u64 {
        let missed = woke_ns.saturating_sub(self.next_ns) / self.period_ns;
        self.next_ns += (missed + 1) * self.period_ns;
        missed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD_NS: u64 = 20_000_000;
    const FIRST_NS: u64 = 1_000_000_000;

    fn timer() -> Timer {
        Timer {
            next_ns: FIRST_NS,
            period_ns: PERIOD_NS,
        }
    }

    #[test]
    fn a_wake_up_within_one_period_of_its_deadline_misses_none() {
        let mut timer = timer();
        assert_eq!(timer.pass_deadlines(FIRST_NS), 0);
        assert_eq!(timer.pass_deadlines(FIRST_NS + 2 * PERIOD_NS - 1), 0);
        assert_eq!(timer.next_ns, FIRST_NS + 2 * PERIOD_NS);
    }

    #[test]
    fn a_wake_up_before_its_deadline_misses_none() {
        let mut timer = timer();
        assert_eq!(timer.pass_deadlines(FIRST_NS - 1), 0);
        assert_eq!(timer.next_ns, FIRST_NS + PERIOD_NS);
    }

    #[test]
    fn each_whole_period_late_is_one_missed() {
        let mut timer = timer();
        assert_eq!(timer.pass_deadlines(FIRST_NS + PERIOD_NS), 1);
        assert_eq!(timer.pass_deadlines(FIRST_NS + 5 * PERIOD_NS + 1), 3);
    }

    #[test]
    fn a_late_first_wait_counts_what_it_missed_and_leaves_none_queued() {
        const LATE_BY_NS: u64 = 9 * PERIOD_NS + PERIOD_NS / 2;
        let mut timer = timer();
        assert_eq!(timer.pass_deadlines(FIRST_NS + LATE_BY_NS), 9);
        assert_eq!(timer.next_ns, FIRST_NS + 10 * PERIOD_NS);
        assert_eq!(timer.pass_deadlines(FIRST_NS + 10 * PERIOD_NS), 0);
    }
}
