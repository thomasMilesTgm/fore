//! The monotonic clock, in nanoseconds.

/// Nanoseconds on this machine's monotonic clock.
///
/// It counts from an arbitrary start, so readings from two machines are unrelated.
pub fn now_ns() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid `timespec` for the call to write to.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    assert_eq!(
        status, 0,
        "POSIX requires CLOCK_MONOTONIC, so reading it cannot fail"
    );
    nanoseconds(now)
}

pub(crate) const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;

fn nanoseconds(time: libc::timespec) -> u64 {
    time.tv_sec as u64 * NANOSECONDS_PER_SECOND + time.tv_nsec as u64
}

pub(crate) fn timespec(ns: u64) -> libc::timespec {
    libc::timespec {
        tv_sec: (ns / NANOSECONDS_PER_SECOND) as libc::time_t,
        tv_nsec: (ns % NANOSECONDS_PER_SECOND) as libc::c_long,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_and_nanoseconds_add_up() {
        let time = libc::timespec {
            tv_sec: 2,
            tv_nsec: 5,
        };
        assert_eq!(nanoseconds(time), 2_000_000_005);
    }

    #[test]
    fn nanoseconds_split_into_seconds_and_the_rest() {
        let time = timespec(2_000_000_005);
        assert_eq!((time.tv_sec, time.tv_nsec), (2, 5));
    }
}
