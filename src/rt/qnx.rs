//! QNX: CPU affinity through the thread's run mask, and a kernel timer that delivers a pulse to
//! a channel every period.

use std::ffi::c_int;
use std::ffi::c_void;
use std::io;
use std::ptr::null;
use std::ptr::null_mut;

use crate::os::OsError;
use crate::qnx_sys;
use crate::qnx_sys::Itimerspec;
use crate::qnx_sys::Pulse;
use crate::qnx_sys::PulseEvent;
use crate::rt::Priority;
use crate::rt::RtError;
use crate::time;

/// The code of the pulses the timer sends: the first of the range QNX leaves to programs.
const TICK_PULSE: i8 = libc::_PULSE_CODE_MINAVAIL as i8;
/// `ConnectAttach` arguments for a channel in the calling process on this node. The node is
/// `ND_LOCAL_NODE` in `sys/netmgr.h`, which `libc` does not define.
const THIS_NODE: u32 = 0;
const THIS_PROCESS: libc::pid_t = 0;
/// A `TimerTimeout` of no time: the next receive returns at once when nothing is queued.
const NO_WAIT_NS: u64 = 0;

pub(super) fn pin_to_cpu(index: usize) -> Result<(), OsError> {
    // For this command the kernel takes the mask of allowed CPUs in the pointer argument itself.
    let mask = (1usize << index) as *mut c_void;
    // SAFETY: with `_NTO_TCTL_RUNMASK` the kernel reads `mask` as a number and never follows it.
    let status = unsafe { libc::ThreadCtl(libc::_NTO_TCTL_RUNMASK as c_int, mask) };
    OsError::check("ThreadCtl(_NTO_TCTL_RUNMASK)", status).map(|_| ())
}

/// A channel only this process can connect to.
struct Channel(c_int);

impl Channel {
    fn create() -> Result<Self, OsError> {
        // SAFETY: `ChannelCreate` takes no pointers.
        let chid = unsafe { libc::ChannelCreate(libc::_NTO_CHF_PRIVATE) };
        OsError::check("ChannelCreate", chid).map(Self)
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        // SAFETY: the id is a channel this value created and nothing else destroys.
        let _ = unsafe { libc::ChannelDestroy(self.0) };
    }
}

/// This process's connection to one of its own channels, for the kernel to send pulses on.
struct Connection(c_int);

impl Connection {
    fn attach(channel: &Channel) -> Result<Self, OsError> {
        // `_NTO_SIDE_CHANNEL` keeps the connection id out of the range of file descriptors.
        // SAFETY: `ConnectAttach` takes no pointers.
        let coid = unsafe {
            libc::ConnectAttach(
                THIS_NODE,
                THIS_PROCESS,
                channel.0,
                libc::_NTO_SIDE_CHANNEL,
                0,
            )
        };
        OsError::check("ConnectAttach", coid).map(Self)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: the id is a connection this value attached and nothing else detaches.
        let _ = unsafe { libc::ConnectDetach(self.0) };
    }
}

struct KernelTimer(libc::timer_t);

impl Drop for KernelTimer {
    fn drop(&mut self) {
        // SAFETY: the id is a timer this value created and nothing else deletes.
        let _ = unsafe { qnx_sys::timer_delete(self.0) };
    }
}

/// A kernel timer that sends a pulse to a channel at each deadline.
///
/// Fields drop in this order: the timer stops before its connection and channel go.
pub(super) struct Timer {
    next_ns: u64,
    period_ns: u64,
    _timer: KernelTimer,
    _connection: Connection,
    channel: Channel,
}

impl Timer {
    pub(super) fn start(
        first_ns: u64,
        period_ns: u64,
        priority: Priority,
    ) -> Result<Self, RtError> {
        let channel = Channel::create()?;
        let connection = Connection::attach(&channel)?;
        let mut event = PulseEvent {
            notify: qnx_sys::SIGEV_PULSE,
            _pad_to_union: 0,
            coid: connection.0,
            _pad_union: 0,
            value: 0,
            code: i16::from(TICK_PULSE),
            priority: i16::try_from(priority.0).map_err(|_| RtError::BadPriority(priority))?,
            _pad_tail: 0,
        };
        let mut id: libc::timer_t = 0;
        // SAFETY: `event` is a whole `sigevent` (its size is asserted beside its definition)
        // and `id` is valid to write to.
        let status = unsafe { qnx_sys::timer_create(libc::CLOCK_MONOTONIC, &mut event, &mut id) };
        OsError::check("timer_create", status)?;
        let timer = KernelTimer(id);
        let now_ns = time::now_ns();
        // Overdue deadlines are consumed by wait without blocking. Arm only the next future
        // boundary: zero would disarm the kernel timer, and a past start loses missed periods.
        let armed_ns = if first_ns <= now_ns {
            first_ns.saturating_add((1 + (now_ns - first_ns) / period_ns).saturating_mul(period_ns))
        } else {
            first_ns
        };
        let schedule = Itimerspec {
            it_value: time::timespec(armed_ns),
            it_interval: time::timespec(period_ns),
        };
        // SAFETY: `schedule` is a valid `itimerspec`, and a null pointer asks for no old value.
        let status = unsafe {
            qnx_sys::timer_settime(id, libc::TIMER_ABSTIME as c_int, &schedule, null_mut())
        };
        OsError::check("timer_settime", status)?;
        Ok(Self {
            next_ns: first_ns,
            period_ns,
            _timer: timer,
            _connection: connection,
            channel,
        })
    }

    /// Waits for the deadline and counts missed periods from elapsed clock time.
    pub(super) fn wait(&mut self) -> Result<u64, RtError> {
        while time::now_ns() < self.next_ns {
            self.receive_tick(Wait::ForOne)?;
        }
        while self.receive_tick(Wait::No)? {}
        super::pass_deadlines(&mut self.next_ns, self.period_ns, time::now_ns())
    }

    /// Takes one of the timer's pulses off the channel. Returns false when told not to wait
    /// and none is queued.
    fn receive_tick(&self, wait: Wait) -> Result<bool, OsError> {
        loop {
            if wait == Wait::No {
                // SAFETY: `NO_WAIT_NS` is valid to read, and the null pointers ask for the
                // default event, which unblocks the thread, and for no old timeout.
                let status = unsafe {
                    libc::TimerTimeout(
                        libc::CLOCK_MONOTONIC,
                        libc::_NTO_TIMEOUT_RECEIVE,
                        null(),
                        &NO_WAIT_NS,
                        null_mut(),
                    )
                };
                OsError::check("TimerTimeout", status)?;
            }
            let mut pulse = Pulse {
                kind: 0,
                subtype: 0,
                code: 0,
                zero: [0; 3],
                value: 0,
                scoid: 0,
            };
            // SAFETY: `pulse` is valid to write to for the size passed, and a null pointer asks
            // for no message info.
            let status = unsafe {
                libc::MsgReceivePulse(
                    self.channel.0,
                    (&raw mut pulse).cast(),
                    size_of::<Pulse>(),
                    null_mut(),
                )
            };
            if status != -1 {
                if pulse.code == TICK_PULSE {
                    return Ok(true);
                }
                continue;
            }
            let source = io::Error::last_os_error();
            match source.raw_os_error() {
                // A signal: the timeout, if one was set, went with the call, so set it again.
                Some(libc::EINTR) => {}
                Some(libc::ETIMEDOUT) if wait == Wait::No => return Ok(false),
                _ => {
                    return Err(OsError {
                        call: "MsgReceivePulse",
                        source,
                    });
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    ForOne,
    No,
}
