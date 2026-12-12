//! QNX: native synchronous message passing on a channel registered with the name service.
//!
//! The server creates a channel, attaches the name to it (`name_attach`) and blocks in
//! `MsgReceive`. A client finds the channel by name (`name_open`) and blocks in `MsgSend` until
//! the server calls `MsgReply`. While the server holds a client's message its thread runs at
//! that client's priority.
//!
//! A client sets a kernel timeout (`TimerTimeout`) before each `MsgSend`. The server's channel
//! is created without `_NTO_CHF_UNBLOCK`, so when the timeout passes the kernel unblocks the
//! client at once, whatever the server is doing.

use std::ffi::CStr;
use std::ffi::c_int;
use std::io;
use std::mem::zeroed;
use std::ptr::NonNull;
use std::ptr::null;
use std::ptr::null_mut;
use std::time::Duration;

use super::LocalError;
use super::RawReply;
use super::RawRequest;
use super::lossy;
use crate::os::OsError;
use crate::qnx_sys;
use crate::qnx_sys::NameAttach;
use crate::qnx_sys::Pulse;
use crate::time;

/// A name on this machine only.
const LOCAL_NAME: u32 = 0;
const NO_DISPATCH_FLAGS: u32 = 0;

/// What `MsgReceive` can write: a pulse from the kernel, an I/O message from `name_open`, or a
/// query. Every message starts with its 16-bit type.
#[repr(C)]
union Received {
    kind: u16,
    pulse: Pulse,
    request: RawRequest,
}

pub(super) struct Server {
    attach: NonNull<NameAttach>,
    controller: Option<i32>,
    session: u64,
}

// SAFETY: the `name_attach_t` belongs to this value alone, and the kernel calls made with its
// channel id work from any thread of the process.
unsafe impl Send for Server {}

impl Server {
    pub(super) fn bind(name: &CStr) -> Result<Self, LocalError> {
        // `name_attach` would make a channel with `_NTO_CHF_UNBLOCK`, on which a client that
        // gives up waiting stays blocked until the server lets it go. This one asks only for a
        // pulse when a client has gone.
        // SAFETY: `ChannelCreate` takes no pointers.
        let chid = unsafe { libc::ChannelCreate(libc::_NTO_CHF_DISCONNECT) };
        let chid = OsError::check("ChannelCreate", chid)?;
        // SAFETY: `chid` is a channel of this process, which the dispatch handle now owns.
        let dispatch = unsafe { qnx_sys::dispatch_create_channel(chid, NO_DISPATCH_FLAGS) };
        if dispatch.is_null() {
            let error = OsError::last("dispatch_create_channel");
            // SAFETY: `chid` is the channel created above, which nothing else owns.
            let _ = unsafe { libc::ChannelDestroy(chid) };
            return Err(error.into());
        }
        // SAFETY: `dispatch` is a live dispatch handle and `name` is a NUL-terminated string.
        let attach = unsafe { qnx_sys::name_attach(dispatch, name.as_ptr(), LOCAL_NAME) };
        NonNull::new(attach)
            .map(|attach| Self {
                attach,
                controller: None,
                session: 0,
            })
            .ok_or_else(|| {
                let source = io::Error::last_os_error();
                // SAFETY: `dispatch` is live and used by nothing else. Destroying it destroys
                // its channel.
                let _ = unsafe { qnx_sys::dispatch_destroy(dispatch) };
                match source.raw_os_error() {
                    Some(libc::EEXIST) => LocalError::NameTaken(lossy(name)),
                    Some(libc::ENAMETOOLONG) => LocalError::BadName(lossy(name)),
                    _ => OsError {
                        call: "name_attach",
                        source,
                    }
                    .into(),
                }
            })
    }

    fn chid(&self) -> c_int {
        // SAFETY: `attach` points to the `name_attach_t` that `name_attach` returned, which
        // lives until `name_detach` in `drop`.
        unsafe { self.attach.as_ref() }.chid
    }

    /// Blocks until one request has arrived and `respond`'s reply to it has been sent.
    /// `respond` takes the received and source lengths in bytes.
    pub(super) fn exchange(
        &mut self,
        mut respond: impl FnMut(RawRequest, usize, usize, u64) -> RawReply,
    ) -> Result<(), LocalError> {
        loop {
            // SAFETY: every field of `Received` is integers and floats, for which zero is valid.
            let mut received: Received = unsafe { zeroed() };
            // SAFETY: `_msg_info64` is plain integers, for which zero is a valid value.
            let mut info: libc::_msg_info64 = unsafe { zeroed() };
            // SAFETY: `received` is valid to write to for the size passed, and `info` for a
            // whole `_msg_info64`.
            let rcvid = unsafe {
                qnx_sys::MsgReceive(
                    self.chid(),
                    (&raw mut received).cast(),
                    size_of::<Received>(),
                    &mut info,
                )
            };
            // SAFETY: the kernel wrote a whole `_pulse` for receive id 0; for any other id the
            // field is the zeroes above overwritten by whatever the client sent, and every bit
            // pattern is a valid value of each field.
            let (kind, pulse, request) =
                unsafe { (received.kind, received.pulse, received.request) };
            match rcvid {
                -1 => {
                    let error = OsError::last("MsgReceive");
                    // A signal interrupted the wait.
                    if error.source.raw_os_error() != Some(libc::EINTR) {
                        return Err(error.into());
                    }
                }
                // The kernel gives a pulse the receive id 0.
                0 => {
                    if i32::from(pulse.code) == libc::_PULSE_CODE_DISCONNECT
                        && self.controller == Some(pulse.scoid)
                    {
                        self.controller = None;
                    }
                    heed(pulse);
                }
                // A client's `name_open` may send this, and wait for a reply.
                _ if kind == qnx_sys::IO_CONNECT => {
                    // SAFETY: `rcvid` is a client blocked on this channel, as just received,
                    // and a reply of no bytes reads nothing.
                    let status = unsafe { qnx_sys::MsgReply(rcvid, libc::EOK.into(), null(), 0) };
                    client_answered("MsgReply", status)?;
                }
                // Any other I/O message, such as from a `read` on the name: not supported.
                _ if (qnx_sys::IO_BASE..=qnx_sys::IO_MAX).contains(&kind) => {
                    // SAFETY: `rcvid` is a client blocked on this channel, as just received.
                    let status = unsafe { qnx_sys::MsgError(rcvid, libc::ENOSYS) };
                    client_answered("MsgError", status)?;
                }
                _ => {
                    // An oversized source can have a valid prefix in the receive buffer.
                    // Both lengths must match before the shared handler answers.
                    if self.controller != Some(info.scoid) {
                        self.controller = Some(info.scoid);
                        self.session = super::next_generation();
                    }
                    let reply = respond(
                        request,
                        usize::try_from(info.msglen).unwrap_or(0),
                        usize::try_from(info.srcmsglen).unwrap_or(0),
                        self.session,
                    );
                    // SAFETY: `rcvid` is a client blocked on this channel, as just received,
                    // and `reply` is valid to read for the size passed.
                    let status = unsafe {
                        qnx_sys::MsgReply(
                            rcvid,
                            libc::EOK.into(),
                            (&raw const reply).cast(),
                            size_of::<RawReply>(),
                        )
                    };
                    return Ok(client_answered("MsgReply", status)?);
                }
            }
        }
    }
}

/// Does what the kernel's pulses on the channel ask for.
fn heed(pulse: Pulse) {
    // A client closed its last connection or died: free the server's side of it.
    if i32::from(pulse.code) == libc::_PULSE_CODE_DISCONNECT {
        // SAFETY: `ConnectDetach` takes no pointers.
        let _ = unsafe { libc::ConnectDetach(pulse.scoid) };
    }
}

/// The outcome of a `MsgReply` or `MsgError` that returned `status`. A client that died or
/// gave up while it waited is owed nothing: the kernel reports it as `ESRCH` or `EBADF`.
fn client_answered(call: &'static str, status: c_int) -> Result<(), OsError> {
    match OsError::check(call, status) {
        Err(error) if !matches!(error.source.raw_os_error(), Some(libc::ESRCH | libc::EBADF)) => {
            Err(error)
        }
        Ok(_) | Err(_) => Ok(()),
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // SAFETY: `attach` came from `name_attach` and is detached only here. Flags of zero
        // also destroy the dispatch handle and, with it, the channel.
        let _ = unsafe { qnx_sys::name_detach(self.attach.as_ptr(), 0) };
    }
}

pub(super) struct Client {
    coid: c_int,
    name: String,
    timeout_ns: u64,
    generation: u64,
}

impl Client {
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn connect(name: &CStr, timeout: Duration) -> Result<Self, LocalError> {
        // SAFETY: `name` is a NUL-terminated string.
        let coid = unsafe { qnx_sys::name_open(name.as_ptr(), 0) };
        if coid == -1 {
            let source = io::Error::last_os_error();
            return Err(match source.raw_os_error() {
                Some(libc::ENOENT) => LocalError::NotRunning {
                    name: lossy(name),
                    source,
                },
                Some(libc::ENAMETOOLONG) => LocalError::BadName(lossy(name)),
                _ => OsError {
                    call: "name_open",
                    source,
                }
                .into(),
            });
        }
        Ok(Self {
            coid,
            generation: super::next_generation(),
            name: lossy(name),
            timeout_ns: u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX),
        })
    }

    pub(super) fn exchange(&mut self, request: RawRequest) -> Result<RawReply, LocalError> {
        let deadline_ns = time::now_ns().saturating_add(self.timeout_ns);
        loop {
            let left_ns = deadline_ns.saturating_sub(time::now_ns());
            if left_ns == 0 {
                return Err(LocalError::TimedOut);
            }
            // The timeout covers the next kernel call only: the `MsgSend` below, both while
            // the server has yet to receive the query and while it has yet to reply.
            // SAFETY: `left_ns` is valid to read, and the null pointers ask for the default
            // event, which unblocks the thread, and for no old timeout.
            let status = unsafe {
                libc::TimerTimeout(
                    libc::CLOCK_MONOTONIC,
                    libc::_NTO_TIMEOUT_SEND | libc::_NTO_TIMEOUT_REPLY,
                    null(),
                    &left_ns,
                    null_mut(),
                )
            };
            OsError::check("TimerTimeout", status)?;
            // A server that replies with fewer bytes leaves the kind zero, which no reply has.
            let mut reply = RawReply {
                kind: 0,
                ..RawReply::REFUSED
            };
            // SAFETY: `request` is valid to read and `reply` to write for the sizes passed.
            let status = unsafe {
                libc::MsgSend(
                    self.coid,
                    (&raw const request).cast(),
                    size_of::<RawRequest>(),
                    (&raw mut reply).cast(),
                    size_of::<RawReply>(),
                )
            };
            if status != -1 {
                return Ok(reply);
            }
            let source = io::Error::last_os_error();
            match source.raw_os_error() {
                // A signal is no reason to stop the robot: ask again with the time left.
                Some(libc::EINTR) => {}
                Some(libc::ETIMEDOUT) => return Err(LocalError::TimedOut),
                _ => {
                    return Err(LocalError::NotRunning {
                        name: self.name.clone(),
                        source,
                    });
                }
            }
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: `coid` came from `name_open` and is closed only here.
        let _ = unsafe { qnx_sys::name_close(self.coid) };
    }
}
