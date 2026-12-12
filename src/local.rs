//! The query channel between a robot's controller and its twin daemon, two processes on one
//! machine.
//!
//! The controller asks one thing: how close does my planned motion come to any neighbour's
//! cone? It blocks until the daemon replies.
//!
//! On QNX a query is a native synchronous message to a channel found by name (`local/qnx.rs`).
//! The kernel copies the request and the reply straight between the two processes, and runs
//! the daemon's serving thread at the controller's priority until it has replied. On other
//! systems it is a Unix stream socket (`local/unix.rs`), with the same calls.

use std::convert::Infallible;
use std::ffi::CStr;
use std::ffi::CString;
use std::io;
use std::time::Duration;

use crate::os::OsError;
use crate::rt;

#[cfg(not(target_os = "qnx"))]
#[path = "local/unix.rs"]
mod platform;
#[cfg(target_os = "qnx")]
#[path = "local/qnx.rs"]
mod platform;

/// The start of the name `fored` serves queries under, unless told another.
pub const DEFAULT_NAME: &str = "fore-query";

/// The name a robot's twin daemon serves queries under, unless told another.
pub fn query_name(robot: u32) -> String {
    format!("{DEFAULT_NAME}-{robot}")
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    /// The gap the controller wants to keep, in metres. The server refuses one that is negative
    /// or not finite.
    pub margin_m: f32,
}

/// What the twin daemon knows about the controller's planned motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    /// Every neighbour heard has a clock estimate, so the gap is to cones of known size.
    Measured {
        /// The smallest gap between the robot's planned motion and any neighbour's cone, in
        /// metres. Negative when they overlap. A server whose answer has a gap that is not
        /// finite sends no answer, and the query fails with [`LocalError::BadReply`].
        gap_m: f32,
        /// The robot id of the neighbour that gap is to.
        neighbour: u32,
        /// How old that neighbour's state is, in nanoseconds.
        neighbour_age_ns: u64,
    },
    /// No neighbour has been heard: nothing is known to be in the way.
    NoNeighbours,
    /// Nothing is known to be clear: a neighbour's cone has no bound, or, where `neighbour` is
    /// the asking robot's own id, the daemon has no fresh joints or plan for it.
    Untrusted {
        /// The robot id of that neighbour, or the asking robot's own.
        neighbour: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reply {
    pub answer: Answer,
    /// The priority the server's thread ran at while it answered. On QNX, the highest priority
    /// among the thread that asked and any waiting behind it.
    pub server_priority: rt::Priority,
}

#[derive(Debug, thiserror::Error)]
pub enum LocalError {
    #[error(
        "the twin daemon is not answering on {name:?}: stop the robot, nothing is checking its \
         path"
    )]
    NotRunning { name: String, source: io::Error },
    #[error("the twin daemon did not answer in time: stop the robot, nothing is checking its path")]
    TimedOut,
    #[error(
        "{0:?} cannot name a channel: a name is not empty, has no '/' or NUL in it and is short \
         enough to end a path"
    )]
    BadName(String),
    #[error("another server is already answering on {0:?}")]
    NameTaken(String),
    #[error(
        "the twin daemon refused the query: it speaks another version of this protocol, or the \
         margin asked for is negative or not finite"
    )]
    Refused,
    #[error("the twin daemon's reply is not one this version of the protocol understands")]
    BadReply,
    #[error(transparent)]
    Os(#[from] OsError),
}

/// The twin daemon's end.
pub struct Server(platform::Server);

impl Server {
    /// Starts answering on `name`. Clients that connect before the first
    /// [`serve_one`](Self::serve_one) wait for it.
    pub fn bind(name: &str) -> Result<Self, LocalError> {
        platform::Server::bind(&checked(name)?).map(Self)
    }

    /// Blocks until one query has arrived and been replied to with what `answer` returns for
    /// it. A query the server refuses is replied to without calling `answer`.
    pub fn serve_one(
        &mut self,
        mut answer: impl FnMut(Request) -> Answer,
    ) -> Result<(), LocalError> {
        self.0
            .exchange(|request, length| reply_to(request, length, &mut answer))
    }

    /// Answers queries until the system fails a call.
    pub fn serve(
        &mut self,
        mut answer: impl FnMut(Request) -> Answer,
    ) -> Result<Infallible, LocalError> {
        loop {
            self.serve_one(&mut answer)?;
        }
    }
}

/// The controller's end.
pub struct Client(platform::Client);

impl Client {
    /// A client whose every query gives up when the server has not replied within `timeout`.
    ///
    /// # Errors
    /// [`LocalError::NotRunning`] when no server is answering on `name`.
    pub fn connect(name: &str, timeout: Duration) -> Result<Self, LocalError> {
        platform::Client::connect(&checked(name)?, timeout).map(Self)
    }

    /// Blocks until the server replies, for no longer than the client's timeout.
    ///
    /// # Errors
    /// [`LocalError::NotRunning`] when the server has gone, and [`LocalError::TimedOut`] when
    /// it is there but has not replied in time. A later query can still succeed.
    pub fn query(&mut self, request: Request) -> Result<Reply, LocalError> {
        self.0.exchange(RawRequest::from(request))?.try_into()
    }
}

fn checked(name: &str) -> Result<CString, LocalError> {
    let bad_name = || LocalError::BadName(name.to_owned());
    if name.is_empty() || name.contains('/') {
        return Err(bad_name());
    }
    CString::new(name).map_err(|_| bad_name())
}

fn lossy(name: &CStr) -> String {
    name.to_string_lossy().into_owned()
}

/// The first field of a query. QNX reads the first 16 bits of any message as its type and
/// keeps the types up to `_IO_MAX` (0x1FF) for its own I/O messages, so this is above them.
const QUERY_KIND: u16 = 0x4651;
const REPLY_KIND: u16 = 0x4652;
const VERSION: u16 = 1;

const STATUS_MEASURED: u32 = 0;
const STATUS_NO_NEIGHBOURS: u32 = 1;
const STATUS_UNTRUSTED: u32 = 2;
/// The status of a reply to a query whose answer the server could not send.
const STATUS_NO_ANSWER: u32 = u32::MAX - 1;
/// The status of a reply to a query the server could not read.
const STATUS_REFUSED: u32 = u32::MAX;

/// A query as the two processes exchange it: native byte order, no padding.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct RawRequest {
    kind: u16,
    version: u16,
    margin_m: f32,
}

/// A reply as the two processes exchange it: native byte order, no padding.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct RawReply {
    kind: u16,
    version: u16,
    status: u32,
    gap_m: f32,
    neighbour: u32,
    neighbour_age_ns: u64,
    server_priority: i32,
    reserved: u32,
}

const REQUEST_SIZE: usize = size_of::<RawRequest>();
const REPLY_SIZE: usize = size_of::<RawReply>();

// Each size is the sum of the fields' sizes: no padding, so every byte is initialised.
const _: () = assert!(REQUEST_SIZE == 8);
const _: () = assert!(REPLY_SIZE == 32);

impl From<Request> for RawRequest {
    fn from(request: Request) -> Self {
        Self {
            kind: QUERY_KIND,
            version: VERSION,
            margin_m: request.margin_m,
        }
    }
}

impl RawReply {
    const REFUSED: Self = Self {
        kind: REPLY_KIND,
        version: VERSION,
        status: STATUS_REFUSED,
        gap_m: 0.,
        neighbour: 0,
        neighbour_age_ns: 0,
        server_priority: 0,
        reserved: 0,
    };

    fn new(answer: Answer, server_priority: rt::Priority) -> Self {
        let (status, gap_m, neighbour, neighbour_age_ns) = match answer {
            Answer::Measured { gap_m, .. } if !gap_m.is_finite() => (STATUS_NO_ANSWER, 0., 0, 0),
            Answer::Measured {
                gap_m,
                neighbour,
                neighbour_age_ns,
            } => (STATUS_MEASURED, gap_m, neighbour, neighbour_age_ns),
            Answer::NoNeighbours => (STATUS_NO_NEIGHBOURS, 0., 0, 0),
            Answer::Untrusted { neighbour } => (STATUS_UNTRUSTED, 0., neighbour, 0),
        };
        Self {
            status,
            gap_m,
            neighbour,
            neighbour_age_ns,
            server_priority: server_priority.0,
            ..Self::REFUSED
        }
    }
}

/// The raw structs as bytes, for the systems that exchange them over a socket. QNX passes the
/// structs themselves.
#[cfg(any(test, not(target_os = "qnx")))]
mod bytes {
    use std::mem::offset_of;

    use super::REPLY_SIZE;
    use super::REQUEST_SIZE;
    use super::RawReply;
    use super::RawRequest;

    /// Copies `field` into `bytes` from the offset `at`.
    fn put<const N: usize>(bytes: &mut [u8], at: usize, field: [u8; N]) {
        bytes[at..at + N].copy_from_slice(&field);
    }

    /// The `N` bytes of `bytes` from the offset `at`.
    fn take<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
        std::array::from_fn(|index| bytes[at + index])
    }

    impl RawRequest {
        pub(in crate::local) fn to_bytes(self) -> [u8; REQUEST_SIZE] {
            let mut bytes = [0; REQUEST_SIZE];
            put(&mut bytes, offset_of!(Self, kind), self.kind.to_ne_bytes());
            put(
                &mut bytes,
                offset_of!(Self, version),
                self.version.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, margin_m),
                self.margin_m.to_ne_bytes(),
            );
            bytes
        }

        pub(in crate::local) fn from_bytes(bytes: [u8; REQUEST_SIZE]) -> Self {
            Self {
                kind: u16::from_ne_bytes(take(&bytes, offset_of!(Self, kind))),
                version: u16::from_ne_bytes(take(&bytes, offset_of!(Self, version))),
                margin_m: f32::from_ne_bytes(take(&bytes, offset_of!(Self, margin_m))),
            }
        }
    }

    impl RawReply {
        pub(in crate::local) fn to_bytes(self) -> [u8; REPLY_SIZE] {
            let mut bytes = [0; REPLY_SIZE];
            put(&mut bytes, offset_of!(Self, kind), self.kind.to_ne_bytes());
            put(
                &mut bytes,
                offset_of!(Self, version),
                self.version.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, status),
                self.status.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, gap_m),
                self.gap_m.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, neighbour),
                self.neighbour.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, neighbour_age_ns),
                self.neighbour_age_ns.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, server_priority),
                self.server_priority.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, reserved),
                self.reserved.to_ne_bytes(),
            );
            bytes
        }

        pub(in crate::local) fn from_bytes(bytes: [u8; REPLY_SIZE]) -> Self {
            Self {
                kind: u16::from_ne_bytes(take(&bytes, offset_of!(Self, kind))),
                version: u16::from_ne_bytes(take(&bytes, offset_of!(Self, version))),
                status: u32::from_ne_bytes(take(&bytes, offset_of!(Self, status))),
                gap_m: f32::from_ne_bytes(take(&bytes, offset_of!(Self, gap_m))),
                neighbour: u32::from_ne_bytes(take(&bytes, offset_of!(Self, neighbour))),
                neighbour_age_ns: u64::from_ne_bytes(take(
                    &bytes,
                    offset_of!(Self, neighbour_age_ns),
                )),
                server_priority: i32::from_ne_bytes(take(
                    &bytes,
                    offset_of!(Self, server_priority),
                )),
                reserved: u32::from_ne_bytes(take(&bytes, offset_of!(Self, reserved))),
            }
        }
    }
}

impl TryFrom<RawReply> for Reply {
    type Error = LocalError;

    fn try_from(raw: RawReply) -> Result<Self, LocalError> {
        if (raw.kind, raw.version) != (REPLY_KIND, VERSION) {
            return Err(LocalError::BadReply);
        }
        let answer = match raw.status {
            STATUS_REFUSED => return Err(LocalError::Refused),
            STATUS_MEASURED if raw.gap_m.is_finite() => Answer::Measured {
                gap_m: raw.gap_m,
                neighbour: raw.neighbour,
                neighbour_age_ns: raw.neighbour_age_ns,
            },
            STATUS_NO_NEIGHBOURS => Answer::NoNeighbours,
            STATUS_UNTRUSTED => Answer::Untrusted {
                neighbour: raw.neighbour,
            },
            _ => return Err(LocalError::BadReply),
        };
        Ok(Self {
            answer,
            server_priority: rt::Priority(raw.server_priority),
        })
    }
}

/// Whether a message of `length` bytes that starts with `kind` and `version` is a query in this
/// version of the protocol.
fn is_query(kind: u16, version: u16, length: usize) -> bool {
    (kind, version, length) == (QUERY_KIND, VERSION, REQUEST_SIZE)
}

/// The reply to send for a message of `length` bytes that begins as `request`, stamped with the
/// priority the calling thread has once the answer is ready.
fn reply_to(
    request: RawRequest,
    length: usize,
    answer: &mut impl FnMut(Request) -> Answer,
) -> RawReply {
    let margin_m = request.margin_m;
    // A margin is a distance: zero is the least one, so the comparison is exact.
    if !is_query(request.kind, request.version, length) || !margin_m.is_finite() || margin_m < 0. {
        return RawReply::REFUSED;
    }
    let answer = answer(Request { margin_m });
    RawReply::new(answer, rt::current_priority())
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn query_name_carries_the_robot_id() {
        assert_eq!(query_name(3), "fore-query-3");
    }

    const ANSWER: Answer = Answer::Measured {
        gap_m: 0.125,
        neighbour: 3,
        neighbour_age_ns: 4_000_000,
    };
    const REQUEST: Request = Request { margin_m: 0.25 };
    /// Longer than any query here takes unless the code is broken.
    const TIMEOUT: Duration = Duration::from_secs(10);
    /// For the query that is meant to time out.
    const SHORT_TIMEOUT: Duration = Duration::from_millis(20);

    /// A name no other test, and no other run of the tests, is using.
    fn unique_name(test: &str) -> String {
        format!("fore-test-{test}-{}", std::process::id())
    }

    fn reply_to_request(request: RawRequest, answer: Answer) -> RawReply {
        reply_to(request, REQUEST_SIZE, &mut |_| answer)
    }

    #[test]
    fn a_query_reaches_the_server_and_its_answer_comes_back() {
        let name = unique_name("round-trip");
        let mut server = Server::bind(&name).expect("the name is free");
        let serving = thread::spawn(move || {
            let mut asked = Vec::new();
            server
                .serve_one(|request| {
                    asked.push(request);
                    ANSWER
                })
                .expect("the client below sends one query");
            (asked, rt::current_priority())
        });
        let mut client = Client::connect(&name, TIMEOUT).expect("the server is bound");
        let reply = client.query(REQUEST).expect("the server answers one query");
        let (asked, server_priority) = serving.join().expect("the server thread ran to its end");
        assert_eq!(asked, [REQUEST]);
        assert_eq!(
            reply,
            Reply {
                answer: ANSWER,
                server_priority
            }
        );
    }

    #[test]
    fn a_second_client_is_served_after_the_first_leaves() {
        let name = unique_name("two-clients");
        let mut server = Server::bind(&name).expect("the name is free");
        let serving = thread::spawn(move || {
            (0..2).try_for_each(|_| {
                server.serve_one(|request| Answer::Measured {
                    gap_m: request.margin_m,
                    neighbour: 3,
                    neighbour_age_ns: 0,
                })
            })
        });
        let gaps: Vec<Answer> = [1., 2.]
            .into_iter()
            .map(|margin_m| {
                let mut client = Client::connect(&name, TIMEOUT).expect("the server is bound");
                let reply = client
                    .query(Request { margin_m })
                    .expect("the server answers each client");
                reply.answer
            })
            .collect();
        serving
            .join()
            .expect("the server thread ran to its end")
            .expect("both queries were served");
        let measured = |gap_m| Answer::Measured {
            gap_m,
            neighbour: 3,
            neighbour_age_ns: 0,
        };
        assert_eq!(gaps, [measured(1.), measured(2.)]);
    }

    #[test]
    fn a_client_that_asks_nothing_does_not_hold_up_another() {
        let name = unique_name("silent-client");
        let mut server = Server::bind(&name).expect("the name is free");
        let _silent = Client::connect(&name, TIMEOUT).expect("the server is bound");
        let serving = thread::spawn(move || server.serve_one(|_| ANSWER));
        let mut client = Client::connect(&name, TIMEOUT).expect("the server is bound");
        let reply = client
            .query(REQUEST)
            .expect("the server answers the client that asks");
        serving
            .join()
            .expect("the server thread ran to its end")
            .expect("one query was served");
        assert_eq!(reply.answer, ANSWER);
    }

    #[test]
    fn connecting_with_no_server_says_to_stop_the_robot() {
        let name = unique_name("no-server");
        let Err(error) = Client::connect(&name, TIMEOUT) else {
            panic!("nothing is bound to {name}");
        };
        assert!(matches!(error, LocalError::NotRunning { .. }), "{error:?}");
        assert_eq!(
            error.to_string(),
            format!(
                "the twin daemon is not answering on {name:?}: stop the robot, nothing is \
                 checking its path"
            )
        );
    }

    #[test]
    fn a_query_fails_once_the_server_has_gone() {
        let name = unique_name("server-gone");
        let mut server = Server::bind(&name).expect("the name is free");
        let serving = thread::spawn(move || server.serve_one(|_| ANSWER));
        let mut client = Client::connect(&name, TIMEOUT).expect("the server is bound");
        client.query(REQUEST).expect("the server answers one query");
        serving
            .join()
            .expect("the server thread ran to its end, dropping the server")
            .expect("one query was served");
        let result = client.query(REQUEST);
        assert!(
            matches!(result, Err(LocalError::NotRunning { .. })),
            "{result:?}"
        );
    }

    #[test]
    fn a_query_with_no_reply_in_time_fails_and_the_server_serves_the_next() {
        let name = unique_name("timeout");
        let mut server = Server::bind(&name).expect("the name is free");
        let mut client = Client::connect(&name, SHORT_TIMEOUT).expect("the server is bound");
        let unanswered = client.query(REQUEST);
        assert!(
            matches!(unanswered, Err(LocalError::TimedOut)),
            "{unanswered:?}"
        );
        let serving = thread::spawn(move || server.serve_one(|_| ANSWER));
        let mut client = Client::connect(&name, TIMEOUT).expect("the server is bound");
        let reply = client.query(REQUEST).expect("the server now answers");
        serving
            .join()
            .expect("the server thread ran to its end")
            .expect("one query was served");
        assert_eq!(reply.answer, ANSWER);
    }

    #[test]
    fn a_name_in_use_cannot_be_bound_again() {
        let name = unique_name("taken");
        let _server = Server::bind(&name).expect("the name is free");
        let second = Server::bind(&name).map(|_| ());
        assert!(
            matches!(&second, Err(LocalError::NameTaken(taken)) if *taken == name),
            "{second:?}"
        );
    }

    #[test]
    fn a_name_is_free_again_once_its_server_is_dropped() {
        let name = unique_name("rebind");
        drop(Server::bind(&name).expect("the name is free"));
        Server::bind(&name).expect("dropping the server freed the name");
    }

    #[test]
    fn names_that_cannot_be_one_path_component_are_refused() {
        let too_long = "n".repeat(4096);
        for bad in ["", "a/b", "a\0b", &too_long] {
            let connected = Client::connect(bad, TIMEOUT).map(|_| ());
            assert!(
                matches!(&connected, Err(LocalError::BadName(name)) if name == bad),
                "{connected:?}"
            );
            let bound = Server::bind(bad).map(|_| ());
            assert!(
                matches!(&bound, Err(LocalError::BadName(name)) if name == bad),
                "{bound:?}"
            );
        }
    }

    #[test]
    fn only_a_message_of_a_query_s_kind_version_and_length_is_a_query() {
        assert!(is_query(QUERY_KIND, VERSION, REQUEST_SIZE));
        assert!(!is_query(REPLY_KIND, VERSION, REQUEST_SIZE));
        assert!(!is_query(QUERY_KIND, VERSION + 1, REQUEST_SIZE));
        assert!(!is_query(QUERY_KIND, VERSION, REQUEST_SIZE - 1));
        assert!(!is_query(QUERY_KIND, VERSION, REQUEST_SIZE + 1));
        assert!(!is_query(QUERY_KIND, VERSION, 0));
    }

    #[test]
    fn a_message_that_is_not_a_query_is_refused_without_being_answered() {
        let query = RawRequest::from(REQUEST);
        let another_version = RawRequest {
            version: VERSION + 1,
            ..query
        };
        let margin = |margin_m| RawRequest { margin_m, ..query };
        for (request, length) in [
            (another_version, REQUEST_SIZE),
            (query, REQUEST_SIZE + 1),
            (margin(-0.25), REQUEST_SIZE),
            (margin(f32::NAN), REQUEST_SIZE),
            (margin(f32::INFINITY), REQUEST_SIZE),
        ] {
            let mut calls = 0;
            let reply = reply_to(request, length, &mut |_| {
                calls += 1;
                ANSWER
            });
            assert_eq!(calls, 0, "{request:?}, {length} bytes");
            assert!(
                matches!(Reply::try_from(reply), Err(LocalError::Refused)),
                "{request:?}, {length} bytes"
            );
        }
    }

    #[test]
    fn each_answer_comes_back_as_it_was_given() {
        for answer in [
            ANSWER,
            Answer::NoNeighbours,
            Answer::Untrusted { neighbour: 7 },
        ] {
            let reply = reply_to_request(RawRequest::from(REQUEST), answer);
            let reply = Reply::try_from(RawReply::from_bytes(reply.to_bytes()))
                .expect("the reply is in this version of the protocol");
            assert_eq!(reply.answer, answer);
        }
    }

    #[test]
    fn a_gap_that_is_not_finite_is_never_sent() {
        for gap_m in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            let reply = reply_to_request(
                RawRequest::from(REQUEST),
                Answer::Measured {
                    gap_m,
                    neighbour: 3,
                    neighbour_age_ns: 0,
                },
            );
            assert_eq!((reply.status, reply.gap_m), (STATUS_NO_ANSWER, 0.));
            assert!(matches!(Reply::try_from(reply), Err(LocalError::BadReply)));
        }
    }

    #[test]
    fn a_reply_this_version_cannot_read_is_an_error() {
        let good = reply_to_request(RawRequest::from(REQUEST), ANSWER);
        for unreadable in [
            RawReply {
                kind: QUERY_KIND,
                ..good
            },
            RawReply {
                version: VERSION + 1,
                ..good
            },
            RawReply { status: 3, ..good },
            RawReply {
                gap_m: f32::INFINITY,
                ..good
            },
        ] {
            assert!(
                matches!(Reply::try_from(unreadable), Err(LocalError::BadReply)),
                "{unreadable:?}"
            );
        }
    }

    #[test]
    fn a_request_survives_its_bytes() {
        let request = RawRequest::from(REQUEST);
        assert_eq!(RawRequest::from_bytes(request.to_bytes()), request);
    }
}
