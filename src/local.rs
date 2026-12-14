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
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::os::OsError;
use crate::rt;

#[cfg(not(target_os = "qnx"))]
#[path = "local/unix.rs"]
mod platform;
#[cfg(target_os = "qnx")]
#[path = "local/qnx.rs"]
mod platform;

/// Controller IPC deadline, shared by the host acceptance proofs.
pub const QUERY_TIMEOUT: Duration = Duration::from_millis(5);

/// The start of the name `fored` serves queries under, unless told another.
pub const DEFAULT_NAME: &str = "fore-query";

/// The name a robot's twin daemon serves queries under, unless told another.
pub fn query_name(robot: u32) -> String {
    format!("{DEFAULT_NAME}-{robot}")
}

/// At most 64 continuous segments; two neighbours use the shared 128-query budget.
pub const MAX_PROJECTED_POSES: usize = 65;

/// A waypoint on the controller's absolute timeline: sampled_ns + offset_ns.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Waypoint {
    pub offset_ns: u64,
    pub pose: [f32; 3],
    pub joints: [f32; crate::wire::MAX_JOINTS],
    reserved: u32,
}

impl Waypoint {
    pub const ZERO: Self = Self {
        offset_ns: 0,
        pose: [0.; 3],
        joints: [0.; crate::wire::MAX_JOINTS],
        reserved: 0,
    };

    pub fn new(
        offset_ns: u64,
        pose: crate::wire::Pose,
        joints: &[f32],
    ) -> Result<Self, LocalError> {
        if joints.len() > crate::wire::MAX_JOINTS {
            return Err(LocalError::Refused);
        }
        let mut result = Self {
            offset_ns,
            pose: [pose.x, pose.y, pose.yaw],
            ..Self::ZERO
        };
        result.joints[..joints.len()].copy_from_slice(joints);
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    /// Zero checks all neighbours; otherwise robot id plus one (advisory query only).
    pub watch: u64,
    /// Zero selects ordinary clearance. Otherwise includes an initial hold segment.
    pub waypoint_count: u32,
    pub waypoints: [Waypoint; MAX_PROJECTED_POSES],
    pub model_id: crate::wire::ModelId,
    pub sample_seq: u32,
    pub sampled_ns: u64,
    pub pose: [f32; 3],
    pub joint_count: u32,
    pub joints: [f32; crate::wire::MAX_JOINTS],
    pub plan: [f32; crate::wire::MAX_JOINTS],
}

impl Request {
    /// Install one candidate. Query other candidates separately so each has its own deadline.
    pub fn project(mut self, waypoints: &[Waypoint]) -> Result<Self, LocalError> {
        if !(2..=MAX_PROJECTED_POSES).contains(&waypoints.len()) || self.watch != 0 {
            return Err(LocalError::Refused);
        }
        self.waypoint_count = waypoints.len() as u32;
        self.waypoints[..waypoints.len()].copy_from_slice(waypoints);
        Ok(self)
    }

    /// Reconstruct the controller's path outside the neighbour lock. The controller must hold
    /// its sampled pose through waypoint 1 and execute the remaining absolute timeline only
    /// after a timely, ready, clear reply. Late replies never shift the trajectory forward.
    pub fn projected_clearance(
        &self,
        own_robot: u32,
        shape: &crate::bounds::Shape,
        snapshot: &crate::twin::Snapshot,
        work: &mut crate::twin::ProjectedWork,
    ) -> Answer {
        self.projected_clearance_in_environment(own_robot, shape, snapshot, None, work)
    }

    /// Trusted daemon configuration, never a controller-selected contact exemption.
    pub fn projected_clearance_in_environment(
        &self,
        own_robot: u32,
        shape: &crate::bounds::Shape,
        snapshot: &crate::twin::Snapshot,
        ground_z: Option<f64>,
        work: &mut crate::twin::ProjectedWork,
    ) -> Answer {
        let start = std::time::Instant::now();
        *work = crate::twin::ProjectedWork::default();
        let refused = Answer::Untrusted {
            neighbour: own_robot,
        };
        let count = self.joint_count as usize;
        let n = self.waypoint_count as usize;
        if count > crate::wire::MAX_JOINTS
            || !(2..=MAX_PROJECTED_POSES).contains(&n)
            || self.watch != 0
            || self.model_id != shape.id()
            || crate::twin::joints_are_stale(self.sampled_ns, snapshot.at_ns)
        {
            return refused;
        }
        let poses = &self.waypoints[..n];
        let Some(elapsed) = snapshot.at_ns.checked_sub(self.sampled_ns) else {
            return refused;
        };
        if poses[0].offset_ns != 0
            || poses[1].offset_ns <= elapsed
            || poses[n - 1].offset_ns > crate::twin::PROJECTED_HORIZON_NS
            || poses.windows(2).any(|p| p[0].offset_ns >= p[1].offset_ns)
            || poses[..2]
                .iter()
                .any(|p| p.pose != self.pose || p.joints[..count] != self.joints[..count])
        {
            return refused;
        }
        let mut geometry = Vec::with_capacity(n);
        for pose in poses {
            if start.elapsed() >= crate::twin::PROJECTED_DEADLINE {
                work.exhausted = true;
                work.elapsed = start.elapsed();
                return refused;
            }
            let Ok(state) = shape.positioned(
                crate::wire::Pose {
                    x: pose.pose[0],
                    y: pose.pose[1],
                    yaw: pose.pose[2],
                },
                &pose.joints[..count],
            ) else {
                return refused;
            };
            geometry.push(state);
        }
        let timed: Vec<_> = poses
            .iter()
            .zip(&geometry)
            .enumerate()
            .map(|(i, (pose, geometry))| crate::twin::TimedPose {
                offset_ns: if i == 0 { 0 } else { pose.offset_ns - elapsed },
                geometry,
            })
            .collect();
        let answer = match ground_z {
            Some(z) => {
                snapshot.projected_clearance_above_ground_since(own_robot, &timed, z, work, start)
            }
            None => snapshot.projected_clearance_since(own_robot, &timed, work, start),
        };
        work.elapsed = start.elapsed();
        if work.elapsed >= crate::twin::PROJECTED_DEADLINE {
            work.exhausted = true;
            refused
        } else {
            answer
        }
    }

    pub fn new(seq: u32, sampled_ns: u64, state: &crate::wire::State) -> Result<Self, LocalError> {
        let count = state.joints.len();
        if count > crate::wire::MAX_JOINTS || state.plan.len() != count {
            return Err(LocalError::Refused);
        }
        let mut request = Self {
            watch: 0,
            waypoint_count: 0,
            waypoints: [Waypoint::ZERO; MAX_PROJECTED_POSES],
            model_id: state.model_id,
            sample_seq: seq,
            sampled_ns,
            pose: [state.pose.x, state.pose.y, state.pose.yaw],
            joint_count: count as u32,
            joints: [0.; crate::wire::MAX_JOINTS],
            plan: [0.; crate::wire::MAX_JOINTS],
        };
        request.joints[..count].copy_from_slice(&state.joints);
        request.plan[..count].copy_from_slice(&state.plan);
        Ok(request)
    }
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
        /// Minimum positive plan-minus-current gap over every close neighbour; zero disables retreat.
        retreat_gain_m: f32,
        /// Last sampled base pose, present only for advisory watched-robot queries.
        watched_pose: Option<crate::wire::Pose>,
    },
    /// No neighbour has been heard: nothing is known to be in the way.
    NoNeighbours,
    /// Nothing is known to be clear: a neighbour's cone has no bound, or, where `neighbour` is
    /// the asking robot's own id, the query has stale or invalid joints or plan.
    Untrusted {
        /// The robot id of that neighbour, or the asking robot's own.
        neighbour: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reply {
    pub sample_seq: u32,
    pub sampled_ns: u64,
    pub answer: Answer,
    pub ready: bool,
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
         sample has invalid joint counts"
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
        self.0.exchange(|request, length, source_length, _session| {
            reply_to(request, length, source_length, &mut answer)
        })
    }

    pub fn serve_ready_one(
        &mut self,
        mut answer: impl FnMut(Request, u64) -> (Answer, bool),
    ) -> Result<(), LocalError> {
        self.0.exchange(|request, length, source_length, session| {
            let mut ready = false;
            let mut reply = reply_to(request, length, source_length, &mut |request| {
                let result = answer(request, session);
                ready = result.1;
                result.0
            });
            reply.ready = u32::from(ready);
            reply
        })
    }

    pub fn serve_ready(
        &mut self,
        mut answer: impl FnMut(Request, u64) -> (Answer, bool),
    ) -> Result<Infallible, LocalError> {
        loop {
            self.serve_ready_one(&mut answer)?;
        }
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

fn next_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Client {
    /// Changes whenever the transport opens a connection, including an internal reconnect.
    pub fn generation(&self) -> u64 {
        self.0.generation()
    }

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
        let reply: Reply = self.0.exchange(RawRequest::from(request))?.try_into()?;
        if (reply.sample_seq, reply.sampled_ns) != (request.sample_seq, request.sampled_ns) {
            return Err(LocalError::BadReply);
        }
        Ok(reply)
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
const VERSION: u16 = 9;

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
    sample_seq: u32,
    sampled_ns: u64,
    model_id: crate::wire::ModelId,
    pose: [f32; 3],
    joint_count: u32,
    joints: [f32; crate::wire::MAX_JOINTS],
    plan: [f32; crate::wire::MAX_JOINTS],
    watch: u64,
    waypoint_count: u32,
    reserved: u32,
    waypoints: [Waypoint; MAX_PROJECTED_POSES],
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
    ready: u32,
    sampled_ns: u64,
    sample_seq: u32,
    retreat_gain_m: f32,
    watched_pose: [f32; 3],
    has_watched_pose: u32,
}

const REQUEST_SIZE: usize = size_of::<RawRequest>();
const REPLY_SIZE: usize = size_of::<RawReply>();

// Each size is the sum of the fields' sizes: no padding, so every byte is initialised.
const REQUEST_FIXED_BYTES: usize = 80 + MAX_PROJECTED_POSES * 216;
const _: () = assert!(size_of::<Waypoint>() == 216);
const JOINT_PAIR_BYTES: usize = 2 * size_of::<f32>();
const REPLY_BYTES: usize = 64;
const _: () =
    assert!(REQUEST_SIZE == REQUEST_FIXED_BYTES + JOINT_PAIR_BYTES * crate::wire::MAX_JOINTS);
const _: () = assert!(REPLY_SIZE == REPLY_BYTES);

impl From<Request> for RawRequest {
    fn from(request: Request) -> Self {
        Self {
            watch: request.watch,
            waypoint_count: request.waypoint_count,
            reserved: 0,
            waypoints: request.waypoints,
            kind: QUERY_KIND,
            version: VERSION,
            sample_seq: request.sample_seq,
            sampled_ns: request.sampled_ns,
            model_id: request.model_id,
            pose: request.pose,
            joint_count: request.joint_count,
            joints: request.joints,
            plan: request.plan,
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
        ready: 0,
        sampled_ns: 0,
        sample_seq: 0,
        retreat_gain_m: 0.,
        watched_pose: [0.; 3],
        has_watched_pose: 0,
    };

    fn new(answer: Answer, server_priority: rt::Priority) -> Self {
        let (status, gap_m, neighbour, neighbour_age_ns) = match answer {
            Answer::Measured { gap_m, .. } if !gap_m.is_finite() => (STATUS_NO_ANSWER, 0., 0, 0),
            Answer::Measured {
                gap_m,
                neighbour,
                neighbour_age_ns,
                ..
            } => (STATUS_MEASURED, gap_m, neighbour, neighbour_age_ns),
            Answer::NoNeighbours => (STATUS_NO_NEIGHBOURS, 0., 0, 0),
            Answer::Untrusted { neighbour } => (STATUS_UNTRUSTED, 0., neighbour, 0),
        };
        let retreat_gain_m = match answer {
            Answer::Measured { retreat_gain_m, .. } => retreat_gain_m,
            _ => 0.,
        };
        let watched_pose = match answer {
            Answer::Measured { watched_pose, .. } => watched_pose,
            _ => None,
        };
        Self {
            watched_pose: watched_pose.map_or([0.; 3], |pose| [pose.x, pose.y, pose.yaw]),
            has_watched_pose: u32::from(watched_pose.is_some()),
            status,
            retreat_gain_m,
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
            put(
                &mut bytes,
                offset_of!(Self, waypoint_count),
                self.waypoint_count.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, reserved),
                self.reserved.to_ne_bytes(),
            );
            for (i, waypoint) in self.waypoints.iter().enumerate() {
                let at = offset_of!(Self, waypoints) + i * 216;
                put(&mut bytes, at, waypoint.offset_ns.to_ne_bytes());
                for (j, value) in waypoint.pose.iter().chain(&waypoint.joints).enumerate() {
                    put(&mut bytes, at + 8 + j * 4, value.to_ne_bytes());
                }
                put(&mut bytes, at + 212, waypoint.reserved.to_ne_bytes());
            }
            put(
                &mut bytes,
                offset_of!(Self, watch),
                self.watch.to_ne_bytes(),
            );
            put(&mut bytes, offset_of!(Self, kind), self.kind.to_ne_bytes());
            put(
                &mut bytes,
                offset_of!(Self, version),
                self.version.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, sample_seq),
                self.sample_seq.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, sampled_ns),
                self.sampled_ns.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, joint_count),
                self.joint_count.to_ne_bytes(),
            );
            put(&mut bytes, offset_of!(Self, model_id), self.model_id);
            self.pose.iter().enumerate().for_each(|(index, value)| {
                put(
                    &mut bytes,
                    offset_of!(Self, pose) + index * size_of::<f32>(),
                    value.to_ne_bytes(),
                );
            });
            self.joints.iter().enumerate().for_each(|(index, value)| {
                put(
                    &mut bytes,
                    offset_of!(Self, joints) + index * size_of::<f32>(),
                    value.to_ne_bytes(),
                );
            });
            self.plan.iter().enumerate().for_each(|(index, value)| {
                put(
                    &mut bytes,
                    offset_of!(Self, plan) + index * size_of::<f32>(),
                    value.to_ne_bytes(),
                );
            });
            bytes
        }
        pub(in crate::local) fn from_bytes(bytes: [u8; REQUEST_SIZE]) -> Self {
            Self {
                waypoint_count: u32::from_ne_bytes(take(&bytes, offset_of!(Self, waypoint_count))),
                reserved: u32::from_ne_bytes(take(&bytes, offset_of!(Self, reserved))),
                waypoints: std::array::from_fn(|i| {
                    let at = offset_of!(Self, waypoints) + i * 216;
                    super::Waypoint {
                        offset_ns: u64::from_ne_bytes(take(&bytes, at)),
                        pose: std::array::from_fn(|j| {
                            f32::from_ne_bytes(take(&bytes, at + 8 + j * 4))
                        }),
                        joints: std::array::from_fn(|j| {
                            f32::from_ne_bytes(take(&bytes, at + 20 + j * 4))
                        }),
                        reserved: u32::from_ne_bytes(take(&bytes, at + 212)),
                    }
                }),
                watch: u64::from_ne_bytes(take(&bytes, offset_of!(Self, watch))),
                kind: u16::from_ne_bytes(take(&bytes, offset_of!(Self, kind))),
                version: u16::from_ne_bytes(take(&bytes, offset_of!(Self, version))),
                sample_seq: u32::from_ne_bytes(take(&bytes, offset_of!(Self, sample_seq))),
                sampled_ns: u64::from_ne_bytes(take(&bytes, offset_of!(Self, sampled_ns))),
                model_id: take(&bytes, offset_of!(Self, model_id)),
                joint_count: u32::from_ne_bytes(take(&bytes, offset_of!(Self, joint_count))),
                pose: std::array::from_fn(|index| {
                    f32::from_ne_bytes(take(
                        &bytes,
                        offset_of!(Self, pose) + index * size_of::<f32>(),
                    ))
                }),
                joints: std::array::from_fn(|index| {
                    f32::from_ne_bytes(take(
                        &bytes,
                        offset_of!(Self, joints) + index * size_of::<f32>(),
                    ))
                }),
                plan: std::array::from_fn(|index| {
                    f32::from_ne_bytes(take(
                        &bytes,
                        offset_of!(Self, plan) + index * size_of::<f32>(),
                    ))
                }),
            }
        }
    }

    impl RawReply {
        pub(in crate::local) fn to_bytes(self) -> [u8; REPLY_SIZE] {
            let mut bytes = [0; REPLY_SIZE];
            for (index, coordinate) in self.watched_pose.iter().enumerate() {
                put(
                    &mut bytes,
                    offset_of!(Self, watched_pose) + index * size_of::<f32>(),
                    coordinate.to_ne_bytes(),
                );
            }
            put(
                &mut bytes,
                offset_of!(Self, has_watched_pose),
                self.has_watched_pose.to_ne_bytes(),
            );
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
                offset_of!(Self, retreat_gain_m),
                self.retreat_gain_m.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, ready),
                self.ready.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, sample_seq),
                self.sample_seq.to_ne_bytes(),
            );
            put(
                &mut bytes,
                offset_of!(Self, sampled_ns),
                self.sampled_ns.to_ne_bytes(),
            );
            bytes
        }

        pub(in crate::local) fn from_bytes(bytes: [u8; REPLY_SIZE]) -> Self {
            Self {
                watched_pose: std::array::from_fn(|index| {
                    f32::from_ne_bytes(take(
                        &bytes,
                        offset_of!(Self, watched_pose) + index * size_of::<f32>(),
                    ))
                }),
                has_watched_pose: u32::from_ne_bytes(take(
                    &bytes,
                    offset_of!(Self, has_watched_pose),
                )),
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
                ready: u32::from_ne_bytes(take(&bytes, offset_of!(Self, ready))),
                sample_seq: u32::from_ne_bytes(take(&bytes, offset_of!(Self, sample_seq))),
                sampled_ns: u64::from_ne_bytes(take(&bytes, offset_of!(Self, sampled_ns))),
                retreat_gain_m: f32::from_ne_bytes(take(&bytes, offset_of!(Self, retreat_gain_m))),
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
        if !raw.retreat_gain_m.is_finite()
            || raw.retreat_gain_m < 0.
            || raw.has_watched_pose > 1
            || (raw.has_watched_pose == 1
                && !raw.watched_pose.iter().all(|value| value.is_finite()))
        {
            return Err(LocalError::BadReply);
        }
        let answer = match raw.status {
            STATUS_REFUSED => return Err(LocalError::Refused),
            STATUS_MEASURED if raw.gap_m.is_finite() => Answer::Measured {
                gap_m: raw.gap_m,
                retreat_gain_m: raw.retreat_gain_m,
                neighbour: raw.neighbour,
                neighbour_age_ns: raw.neighbour_age_ns,
                watched_pose: (raw.has_watched_pose == 1).then_some(crate::wire::Pose {
                    x: raw.watched_pose[0],
                    y: raw.watched_pose[1],
                    yaw: raw.watched_pose[2],
                }),
            },
            STATUS_NO_NEIGHBOURS => Answer::NoNeighbours,
            STATUS_UNTRUSTED => Answer::Untrusted {
                neighbour: raw.neighbour,
            },
            _ => return Err(LocalError::BadReply),
        };
        Ok(Self {
            sample_seq: raw.sample_seq,
            sampled_ns: raw.sampled_ns,
            answer,
            ready: raw.ready == 1,
            server_priority: rt::Priority(raw.server_priority),
        })
    }
}

/// Whether a message of `length` bytes that starts with `kind` and `version` is a query in this
/// version of the protocol.
fn is_query(kind: u16, version: u16, length: usize, source_length: usize) -> bool {
    (kind, version, length, source_length) == (QUERY_KIND, VERSION, REQUEST_SIZE, REQUEST_SIZE)
}

/// The reply to send for a message of `length` bytes that begins as `request`, stamped with the
/// priority the calling thread has once the answer is ready.
fn reply_to(
    request: RawRequest,
    length: usize,
    source_length: usize,
    answer: &mut impl FnMut(Request) -> Answer,
) -> RawReply {
    if !is_query(request.kind, request.version, length, source_length)
        || request.joint_count as usize > crate::wire::MAX_JOINTS
        || request.waypoint_count as usize > MAX_PROJECTED_POSES
        || request.waypoint_count == 1
        || (request.waypoint_count != 0 && request.watch != 0)
        || request.reserved != 0
        || request.waypoints.iter().any(|p| p.reserved != 0)
    {
        return RawReply::REFUSED;
    }
    let answer = answer(Request {
        watch: request.watch,
        waypoint_count: request.waypoint_count,
        waypoints: request.waypoints,
        sample_seq: request.sample_seq,
        sampled_ns: request.sampled_ns,
        model_id: request.model_id,
        pose: request.pose,
        joint_count: request.joint_count,
        joints: request.joints,
        plan: request.plan,
    });
    RawReply {
        sample_seq: request.sample_seq,
        sampled_ns: request.sampled_ns,
        ..RawReply::new(answer, rt::current_priority())
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn projected_waypoints_have_exact_bytes_and_invalid_headers_are_refused() {
        let mut request = Request {
            watch: 0,
            ..REQUEST
        };
        request.waypoint_count = 2;
        request.waypoints[1] = Waypoint::new(
            1_500_000_000,
            crate::wire::Pose {
                x: 4.,
                y: 5.,
                yaw: 6.,
            },
            &[0.75, -0.5],
        )
        .expect("bounded waypoint");
        let raw = RawRequest::from(request);
        let encoded = raw.to_bytes();
        assert_eq!(encoded.len(), 14_504);
        let mut expected = vec![0u8; 14_504 - 456];
        expected[..4].copy_from_slice(&2u32.to_ne_bytes());
        let at = 8 + 216;
        expected[at..at + 8].copy_from_slice(&1_500_000_000u64.to_ne_bytes());
        for (i, value) in [4f32, 5., 6., 0.75, -0.5].iter().enumerate() {
            expected[at + 8 + i * 4..at + 12 + i * 4].copy_from_slice(&value.to_ne_bytes());
        }
        assert_eq!(&encoded[456..], expected);
        assert_eq!(RawRequest::from_bytes(encoded), raw);
        for bad in [
            RawRequest { version: 8, ..raw },
            RawRequest {
                waypoint_count: 1,
                ..raw
            },
            RawRequest {
                waypoint_count: 66,
                ..raw
            },
            RawRequest { watch: 22, ..raw },
            RawRequest { reserved: 1, ..raw },
        ] {
            let reply = reply_to(bad, REQUEST_SIZE, REQUEST_SIZE, &mut |_| {
                panic!("invalid header reached geometry")
            });
            assert!(matches!(Reply::try_from(reply), Err(LocalError::Refused)));
        }
        let mut bad = raw;
        bad.waypoints[64].reserved = 1;
        assert!(matches!(
            Reply::try_from(reply_to(bad, REQUEST_SIZE, REQUEST_SIZE, &mut |_| panic!(
                "reserved byte accepted"
            ))),
            Err(LocalError::Refused)
        ));
    }

    #[test]
    fn version_nine_reply_exact_bytes_and_invalid_gain() {
        let answer = Answer::Measured {
            gap_m: 0.024,
            retreat_gain_m: 0.081,
            neighbour: 10,
            neighbour_age_ns: 22_000_000,
            watched_pose: None,
        };
        let raw = RawReply::new(answer, rt::Priority(12));
        let mut expected = [0u8; 64];
        expected[0..2].copy_from_slice(&0x4652u16.to_ne_bytes());
        expected[2..4].copy_from_slice(&9u16.to_ne_bytes());
        expected[8..12].copy_from_slice(&0.024f32.to_ne_bytes());
        expected[12..16].copy_from_slice(&10u32.to_ne_bytes());
        expected[16..24].copy_from_slice(&22_000_000u64.to_ne_bytes());
        expected[24..28].copy_from_slice(&12i32.to_ne_bytes());
        expected[44..48].copy_from_slice(&0.081f32.to_ne_bytes());
        assert_eq!(raw.to_bytes(), expected);
        assert_eq!(
            Reply::try_from(RawReply::from_bytes(expected))
                .expect("valid version-nine reply")
                .answer,
            answer
        );
        for gain in [f32::NAN, f32::INFINITY, -0.01] {
            assert!(
                Reply::try_from(RawReply {
                    retreat_gain_m: gain,
                    ..raw
                })
                .is_err()
            );
        }
        let request = RawRequest::from(REQUEST).to_bytes();
        let mut expected_request = Vec::new();
        expected_request.extend(0x4651u16.to_ne_bytes());
        expected_request.extend(9u16.to_ne_bytes());
        expected_request.extend(42u32.to_ne_bytes());
        expected_request.extend(123u64.to_ne_bytes());
        expected_request.extend([7u8; 32]);
        for value in [1f32, 2., 3.] {
            expected_request.extend(value.to_ne_bytes());
        }
        expected_request.extend(2u32.to_ne_bytes());
        for value in [0.25f32, 0.5] {
            for _ in 0..48 {
                expected_request.extend(value.to_ne_bytes());
            }
        }
        expected_request.extend(11u64.to_ne_bytes());
        expected_request.resize(REQUEST_SIZE, 0);
        assert_eq!(request.as_slice(), expected_request);
        assert!(Reply::try_from(RawReply { version: 7, ..raw }).is_err());
    }

    #[test]
    fn reply_identifies_each_checked_sample() {
        for (seq, sampled_ns, x) in [(42, 123, 1.), (43, 456, 2.)] {
            let request = Request {
                sample_seq: seq,
                sampled_ns,
                pose: [x, 0., 0.],
                ..REQUEST
            };
            let raw = RawRequest::from_bytes(RawRequest::from(request).to_bytes());
            let answer = reply_to(raw, REQUEST_SIZE, REQUEST_SIZE, &mut |checked| {
                assert_eq!(checked, request);
                Answer::Measured {
                    gap_m: checked.pose[0],
                    neighbour: 3,
                    neighbour_age_ns: 0,
                    retreat_gain_m: 0.,
                    watched_pose: None,
                }
            });
            let reply = Reply::try_from(RawReply::from_bytes(answer.to_bytes())).expect("reply");
            assert_eq!((reply.sample_seq, reply.sampled_ns), (seq, sampled_ns));
            assert_eq!(
                reply.answer,
                Answer::Measured {
                    gap_m: x,
                    neighbour: 3,
                    neighbour_age_ns: 0,
                    retreat_gain_m: 0.,
                    watched_pose: None,
                }
            );
        }
    }

    #[test]
    fn readiness_survives_local_reply_encoding() {
        for ready in [false, true] {
            let mut raw = RawReply::new(Answer::NoNeighbours, rt::Priority(10));
            raw.ready = u32::from(ready);
            let reply = Reply::try_from(RawReply::from_bytes(raw.to_bytes())).expect("reply");
            assert_eq!(reply.ready, ready);
            assert_eq!(reply.answer, Answer::NoNeighbours);
        }
    }

    #[test]
    fn query_name_carries_the_robot_id() {
        assert_eq!(query_name(3), "fore-query-3");
    }

    const ANSWER: Answer = Answer::Measured {
        gap_m: 0.125,
        neighbour: 3,
        neighbour_age_ns: 4_000_000,
        retreat_gain_m: 0.,
        watched_pose: None,
    };
    const REQUEST: Request = Request {
        watch: 11,
        waypoint_count: 0,
        waypoints: [Waypoint::ZERO; MAX_PROJECTED_POSES],
        model_id: [7; 32],
        sample_seq: 42,
        sampled_ns: 123,
        pose: [1., 2., 3.],
        joint_count: 2,
        joints: [0.25; crate::wire::MAX_JOINTS],
        plan: [0.5; crate::wire::MAX_JOINTS],
    };
    /// Longer than any query here takes unless the code is broken.
    const TIMEOUT: Duration = Duration::from_secs(10);
    /// For the query that is meant to time out.
    const SHORT_TIMEOUT: Duration = Duration::from_millis(20);

    /// A name no other test, and no other run of the tests, is using.
    fn unique_name(test: &str) -> String {
        format!("fore-test-{test}-{}", std::process::id())
    }

    fn reply_to_request(request: RawRequest, answer: Answer) -> RawReply {
        reply_to(request, REQUEST_SIZE, REQUEST_SIZE, &mut |_| answer)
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
                sample_seq: REQUEST.sample_seq,
                sampled_ns: REQUEST.sampled_ns,
                answer: ANSWER,
                ready: false,
                server_priority
            }
        );
    }

    #[test]
    fn client_rejects_a_reply_for_another_sample() {
        let name = unique_name("wrong-sample");
        let mut server = Server::bind(&name).expect("the name is free");
        let serving = thread::spawn(move || {
            for (seq, sampled_ns) in [
                (REQUEST.sample_seq + 1, REQUEST.sampled_ns),
                (REQUEST.sample_seq, REQUEST.sampled_ns + 1),
            ] {
                server
                    .0
                    .exchange(|_, _, _, _| RawReply {
                        sample_seq: seq,
                        sampled_ns,
                        ..RawReply::new(ANSWER, rt::Priority(0))
                    })
                    .expect("client sends a query");
            }
        });
        let mut client = Client::connect(&name, TIMEOUT).expect("server bound");
        for _ in 0..2 {
            assert!(matches!(client.query(REQUEST), Err(LocalError::BadReply)));
        }
        serving.join().expect("server finished");
    }

    #[test]
    fn a_second_client_is_served_after_the_first_leaves() {
        let name = unique_name("two-clients");
        let mut server = Server::bind(&name).expect("the name is free");
        let serving = thread::spawn(move || {
            (0..2).try_for_each(|_| {
                server.serve_one(|request| Answer::Measured {
                    gap_m: request.pose[0],
                    neighbour: 3,
                    neighbour_age_ns: 0,
                    retreat_gain_m: 0.,
                    watched_pose: None,
                })
            })
        });
        let gaps: Vec<Answer> = [1., 2.]
            .into_iter()
            .map(|x| {
                let mut client = Client::connect(&name, TIMEOUT).expect("the server is bound");
                let reply = client
                    .query(Request {
                        pose: [x, 0., 0.],
                        ..REQUEST
                    })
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
            retreat_gain_m: 0.,
            watched_pose: None,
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
        assert!(is_query(QUERY_KIND, VERSION, REQUEST_SIZE, REQUEST_SIZE));
        assert!(!is_query(REPLY_KIND, VERSION, REQUEST_SIZE, REQUEST_SIZE));
        assert!(!is_query(
            QUERY_KIND,
            VERSION + 1,
            REQUEST_SIZE,
            REQUEST_SIZE
        ));
        assert!(!is_query(
            QUERY_KIND,
            VERSION,
            REQUEST_SIZE - 1,
            REQUEST_SIZE
        ));
        assert!(!is_query(
            QUERY_KIND,
            VERSION,
            REQUEST_SIZE + 1,
            REQUEST_SIZE
        ));
        assert!(!is_query(QUERY_KIND, VERSION, 0, REQUEST_SIZE));
    }

    #[test]
    fn a_message_that_is_not_a_query_is_refused_without_being_answered() {
        let query = RawRequest::from(REQUEST);
        let another_version = RawRequest {
            version: VERSION + 1,
            ..query
        };

        for (request, length) in [
            (another_version, REQUEST_SIZE),
            (query, REQUEST_SIZE + 1),
            (
                RawRequest {
                    joint_count: crate::wire::MAX_JOINTS as u32 + 1,
                    ..query
                },
                REQUEST_SIZE,
            ),
        ] {
            let mut calls = 0;
            let reply = reply_to(request, length, length, &mut |_| {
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
    fn source_and_received_lengths_must_both_match() {
        for received in [0, REQUEST_SIZE - 1, REQUEST_SIZE, REQUEST_SIZE + 1] {
            for source in [0, REQUEST_SIZE - 1, REQUEST_SIZE, REQUEST_SIZE + 1] {
                let valid = received == REQUEST_SIZE && source == REQUEST_SIZE;
                let mut calls = 0;
                let reply = reply_to(RawRequest::from(REQUEST), received, source, &mut |_| {
                    calls += 1;
                    ANSWER
                });
                assert_eq!(calls, usize::from(valid));
                if valid {
                    assert_eq!(Reply::try_from(reply).expect("exact frame").answer, ANSWER);
                } else {
                    assert!(matches!(Reply::try_from(reply), Err(LocalError::Refused)));
                }
            }
        }
    }

    #[test]
    fn each_answer_comes_back_as_it_was_given() {
        for answer in [
            ANSWER,
            Answer::Measured {
                gap_m: 0.5,
                neighbour: 10,
                neighbour_age_ns: 20_000_000,
                retreat_gain_m: 0.,
                watched_pose: Some(crate::wire::Pose {
                    x: -2.2,
                    y: -1.8,
                    yaw: 1.5,
                }),
            },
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
                    retreat_gain_m: 0.,
                    watched_pose: None,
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
                has_watched_pose: 2,
                ..good
            },
            RawReply {
                has_watched_pose: 1,
                watched_pose: [f32::NAN, 0., 0.],
                ..good
            },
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
