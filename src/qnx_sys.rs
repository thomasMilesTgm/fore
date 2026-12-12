//! QNX 8.0 kernel calls and types that the `libc` crate (0.2.191) lacks or declares differently
//! from the SDP's headers. Everything else comes from `libc`.

use std::ffi::c_int;

/// `SIGEV_PULSE` in `sys/siginfo.h`, which `libc` does not define.
pub(crate) const SIGEV_PULSE: c_int = 4;

/// `struct _pulse` in `sys/neutrino.h`, which `libc` does not define: what `MsgReceivePulse`
/// writes.
#[repr(C)]
pub(crate) struct Pulse {
    pub kind: u16,
    pub subtype: u16,
    pub code: i8,
    pub zero: [u8; 3],
    /// `union sigval`: the width of a pointer.
    pub value: usize,
    pub scoid: i32,
}

/// `struct sigevent` in `sys/siginfo.h`, laid out for `SIGEV_PULSE`. `libc::sigevent` keeps
/// private the union that holds the pulse's code and priority (`__sigev_un2`).
#[repr(C)]
pub(crate) struct PulseEvent {
    pub notify: c_int,
    pub _pad_to_union: c_int,
    /// The connection the pulse is sent on. It shares a union with pointers, hence the padding.
    pub coid: c_int,
    pub _pad_union: c_int,
    /// `union sigval`: the width of a pointer.
    pub value: usize,
    pub code: i16,
    pub priority: i16,
    pub _pad_tail: u32,
}

const _: () = assert!(size_of::<PulseEvent>() == size_of::<libc::sigevent>());
const _: () = assert!(align_of::<PulseEvent>() == align_of::<libc::sigevent>());

/// `struct itimerspec` in `time.h`, which `libc` does not define for QNX. `it_value` is first,
/// the reverse of Linux.
#[repr(C)]
pub(crate) struct Itimerspec {
    pub it_value: libc::timespec,
    pub it_interval: libc::timespec,
}

unsafe extern "C" {
    // `time.h`. `libc` declares none of the timer calls for QNX.
    pub(crate) fn timer_create(
        clock: libc::clockid_t,
        event: *mut PulseEvent,
        id: *mut libc::timer_t,
    ) -> c_int;
    pub(crate) fn timer_settime(
        id: libc::timer_t,
        flags: c_int,
        value: *const Itimerspec,
        old: *mut Itimerspec,
    ) -> c_int;
    pub(crate) fn timer_delete(id: libc::timer_t) -> c_int;
}
