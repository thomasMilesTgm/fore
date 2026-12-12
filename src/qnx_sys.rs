//! QNX 8.0 kernel calls and types that the `libc` crate (0.2.191) lacks or declares differently
//! from the SDP's headers. Everything else comes from `libc`.

use std::ffi::c_char;
use std::ffi::c_int;
use std::ffi::c_long;
use std::ffi::c_uint;
use std::ffi::c_void;

/// `rcvid_t` in `sys/neutrino.h`: 64 bits on QNX 8.0. `libc` has no such type and uses `c_int`.
pub(crate) type Rcvid = i64;

/// `SIGEV_PULSE` in `sys/siginfo.h`, which `libc` does not define.
pub(crate) const SIGEV_PULSE: c_int = 4;

/// `_IO_BASE` in `sys/iomsg.h`, which `libc` does not define: the first of the message types
/// QNX keeps for its own I/O messages.
pub(crate) const IO_BASE: u16 = 0x100;
/// `_IO_CONNECT` in `sys/iomsg.h`, which `libc` does not define: what opening a name can send.
pub(crate) const IO_CONNECT: u16 = IO_BASE;
/// `_IO_MAX` in `sys/iomsg.h`, which `libc` does not define: the last of QNX's own types.
pub(crate) const IO_MAX: u16 = 0x1FF;

/// `struct _pulse` in `sys/neutrino.h`, which `libc` does not define: what `MsgReceivePulse`
/// writes, and `MsgReceive` when it returns the receive id 0.
#[repr(C)]
#[derive(Clone, Copy)]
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

/// `name_attach_t` in `sys/dispatch.h`, which `libc` does not define.
#[repr(C)]
pub(crate) struct NameAttach {
    pub dpp: *mut c_void,
    pub chid: c_int,
    pub mntid: c_int,
    pub zero: [c_int; 2],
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

    // `sys/neutrino.h`. `libc` declares the receive id in each of these as `c_int`, which cuts
    // a 64-bit `rcvid_t` in half.
    pub(crate) fn MsgReceive(
        chid: c_int,
        msg: *mut c_void,
        bytes: usize,
        info: *mut libc::_msg_info64,
    ) -> Rcvid;
    pub(crate) fn MsgReply(rcvid: Rcvid, status: c_long, msg: *const c_void, bytes: usize)
    -> c_int;
    pub(crate) fn MsgError(rcvid: Rcvid, error: c_int) -> c_int;

    // `sys/dispatch.h`. `libc` declares none of the dispatch layer or the name service.
    pub(crate) fn dispatch_create_channel(chid: c_int, flags: c_uint) -> *mut c_void;
    pub(crate) fn dispatch_destroy(dpp: *mut c_void) -> c_int;
    pub(crate) fn name_attach(
        dpp: *mut c_void,
        path: *const c_char,
        flags: c_uint,
    ) -> *mut NameAttach;
    pub(crate) fn name_detach(attach: *mut NameAttach, flags: c_uint) -> c_int;
    pub(crate) fn name_open(name: *const c_char, flags: c_int) -> c_int;
    pub(crate) fn name_close(coid: c_int) -> c_int;
}
