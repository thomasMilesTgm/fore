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
    pub(super) fn wait(&mut self) -> Result<u64, RtError> {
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
                return super::pass_deadlines(&mut self.next_ns, self.period_ns, time::now_ns());
            }
        }
    }
}
