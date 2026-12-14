//! The messages robots send each other, and their encoding.
//!
//! One message is one UDP datagram, little-endian, at most [`MAX_DATAGRAM`] bytes. It is plain
//! bytes on purpose: any peer that can open a UDP socket can take part, whatever it runs.
//! `docs/wire.md` has the byte layout.
//!
//! Units: metres, radians, metres per second, nanoseconds. Positions are in the shared world
//! frame, Z up.

pub const MAGIC: [u8; 4] = *b"FORE";
pub const VERSION: u8 = 2;
/// The largest datagram sent, chosen to fit one Ethernet frame without fragmenting.
pub const MAX_DATAGRAM: usize = 1400;
pub const MAX_JOINTS: usize = 48;
pub const MAX_VIEW_ENTRIES: usize = 16;
/// A [`ViewEntry::age_ns`] with no bound: the neighbor's cone covers everything.
pub const AGE_UNBOUNDED: u64 = u64::MAX;
/// A [`ViewEntry::delay_ns`] before the first ping has been answered.
pub const DELAY_UNKNOWN: u32 = u32::MAX;

const HEADER_LEN: usize = 24;
const STATE_FIXED_LEN: usize = 52;
const PONG_LEN: usize = 16;
const VIEW_FIXED_LEN: usize = 4;
const VIEW_ENTRY_LEN: usize = 24;
const SET_DELAY_LEN: usize = 4;

const _: () = assert!(HEADER_LEN + STATE_FIXED_LEN + 8 * MAX_JOINTS <= MAX_DATAGRAM);
const _: () =
    assert!(HEADER_LEN + VIEW_FIXED_LEN + VIEW_ENTRY_LEN * MAX_VIEW_ENTRIES <= MAX_DATAGRAM);

const KIND_STATE: u8 = 1;
const KIND_PING: u8 = 2;
const KIND_PONG: u8 = 3;
const KIND_VIEW: u8 = 4;
const KIND_SET_DELAY: u8 = 5;
const KIND_LEAVE: u8 = 6;
const LEAVE_LEN: usize = 4;

/// What kind of robot sent a message, which fixes the order of its joints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Model {
    /// reBot arm B601-DM: joint1 to joint6, then finger_left, finger_right.
    RebotArm = 0,
    /// roboto_origin humanoid: the joints in the order its URDF lists them.
    Rpo = 1,
    GolfBall = 2,
    Golfer = 3,
    Target = 4,
}

impl Model {
    fn from_byte(byte: u8) -> Result<Self, WireError> {
        [
            Self::RebotArm,
            Self::Rpo,
            Self::GolfBall,
            Self::Golfer,
            Self::Target,
        ]
        .into_iter()
        .find(|model| *model as u8 == byte)
        .ok_or(WireError::UnknownModel(byte))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Position along the line of cells, in metres.
    pub x: f32,
    /// Position across it, in metres.
    pub y: f32,
    /// Heading about Z, in radians.
    pub yaw: f32,
}

pub type ModelId = [u8; 32];

/// Demo cargo only: excluded from collision geometry, claims and cones.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "bridge", derive(serde::Serialize))]
pub struct BoxEvent {
    /// Monotonic cargo event number, independent of a robot's STATE sequence.
    pub seq: u64,
    /// Holder, or robot that last put the box down. Only this robot publishes the event.
    pub owner: u32,
    pub phase: BoxPhase,
    /// Source/home cell; retained during a carry to identify the destination.
    pub cell: u8,
    pub position: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "bridge", derive(serde::Serialize))]
#[repr(u8)]
pub enum BoxPhase {
    Pick = 0,
    Transfer = 1,
    Tray = 2,
    HeldArm = 3,
    HeldHuman = 4,
    Falling = 5,
}

impl BoxPhase {
    fn from_byte(value: u8) -> Result<Self, WireError> {
        match value {
            0 => Ok(Self::Pick),
            1 => Ok(Self::Transfer),
            2 => Ok(Self::Tray),
            3 => Ok(Self::HeldArm),
            4 => Ok(Self::HeldHuman),
            5 => Ok(Self::Falling),
            _ => Err(WireError::BadValue),
        }
    }
}

impl BoxEvent {
    pub fn check(&self) -> Result<(), WireError> {
        if self.seq == 0
            || ![1, 2, 3, 4, 10].contains(&self.owner)
            || self.cell > 1
            || !self.position.iter().all(|v| v.is_finite())
        {
            return Err(WireError::BadValue);
        }
        Ok(())
    }

    /// Older reports and repeated copies cannot undo a hand-off.
    pub fn newer_than(&self, previous: Option<&Self>) -> bool {
        previous.is_none_or(|old| self.seq > old.seq)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub ballistic: Option<crate::ballistic::Sample>,
    pub box_event: Option<BoxEvent>,
    pub model: Model,
    pub model_id: ModelId,
    pub cell: u8,
    pub pose: Pose,
    /// How far ahead `plan` looks, in milliseconds.
    pub horizon_ms: u16,
    /// Joint positions now, in the model's joint order.
    pub joints: Vec<f32>,
    /// Joint positions it plans to reach `horizon_ms` from now. Same length as `joints`.
    pub plan: Vec<f32>,
}

impl State {
    pub(crate) fn check(&self) -> Result<(), WireError> {
        if (self.model == Model::GolfBall) != self.ballistic.is_some() {
            return Err(WireError::BadValue);
        }
        if let Some(ball) = self.ballistic {
            ball.check().ok_or(WireError::BadValue)?;
            if !self.joints.is_empty()
                || self.box_event.is_some()
                || self.pose.x != ball.position[0]
                || self.pose.y != ball.position[1]
                || self.pose.yaw != 0.
            {
                return Err(WireError::BadValue);
            }
        }
        if let Some(event) = self.box_event {
            event.check()?;
        }
        if self.joints.len() > MAX_JOINTS {
            return Err(WireError::BadCount);
        }
        if self.plan.len() != self.joints.len() {
            return Err(WireError::PlanLength);
        }
        let pose = [self.pose.x, self.pose.y, self.pose.yaw];
        let finite = pose
            .iter()
            .chain(&self.joints)
            .chain(&self.plan)
            .all(|v| v.is_finite());
        if finite {
            Ok(())
        } else {
            Err(WireError::BadValue)
        }
    }
}

/// One neighbor state a robot holds, and how old the robot takes it to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewEntry {
    /// The neighbor's id.
    pub robot: u32,
    /// The `seq` of the neighbor's state being held.
    pub seq: u32,
    /// The age the holder takes that state to be when the view was computed, or
    /// [`AGE_UNBOUNDED`].
    pub age_ns: u64,
    /// The latest ping round trip to the neighbor, saturating one below [`DELAY_UNKNOWN`], or
    /// [`DELAY_UNKNOWN`].
    pub delay_ns: u32,
    /// How long the holder keeps a received state before using it, saturating.
    pub injected_ns: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Leave {
        cell: u8,
    },
    State(State),
    /// Asks the receiver to answer with a [`Body::Pong`], to measure delay and clock offset.
    Ping,
    Pong {
        /// The `sent_ns` of the ping being answered, on the pinger's clock.
        ping_sent_ns: u64,
        /// When the ping arrived, on the answering robot's clock.
        ping_received_ns: u64,
    },
    /// What the sender holds about its neighbors. The message's `sent_ns` is when it was computed.
    View(Vec<ViewEntry>),
    /// Tells the receiver to hold every state it receives for `hold_ms` before using it.
    SetDelay {
        hold_ms: u32,
    },
}

/// One datagram.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub robot: u32,
    /// Counts messages of a kind. State and LEAVE share a counter; per-cell copies share a seq.
    pub seq: u32,
    /// When it was sent, in nanoseconds on the sender's monotonic clock.
    pub sent_ns: u64,
    pub body: Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("message is cut short")]
    Truncated,
    #[error("not a fore message")]
    BadMagic,
    #[error("unsupported wire version {0}")]
    UnsupportedVersion(u8),
    #[error("unknown message kind {0}")]
    UnknownKind(u8),
    #[error("unknown robot model {0}")]
    UnknownModel(u8),
    #[error("more than {MAX_JOINTS} joints")]
    BadCount,
    #[error("more than {MAX_VIEW_ENTRIES} view entries")]
    TooManyEntries,
    #[error("plan and joints differ in length")]
    PlanLength,
    #[error("a value is not finite")]
    BadValue,
}

impl Message {
    /// The bytes to send.
    ///
    /// # Errors
    ///
    /// As [`Message::encode_into`].
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut out = Vec::new();
        self.encode_into(&mut out)?;
        Ok(out)
    }

    /// Replaces the contents of `out` with the bytes to send. `out` keeps its capacity, so a
    /// buffer used again for messages of the same size allocates nothing.
    ///
    /// # Errors
    ///
    /// [`WireError::BadCount`], [`WireError::PlanLength`] or [`WireError::BadValue`] where a state
    /// breaks the rule that error names, and [`WireError::TooManyEntries`] for a view.
    pub fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), WireError> {
        out.clear();
        let (kind, body_len) = match &self.body {
            Body::State(state) => {
                state.check()?;
                let floats = 8 * state.joints.len();
                (
                    KIND_STATE,
                    STATE_FIXED_LEN
                        + floats
                        + if state.box_event.is_some() { 32 } else { 0 }
                        + if state.ballistic.is_some() { 32 } else { 0 },
                )
            }
            Body::Leave { .. } => (KIND_LEAVE, LEAVE_LEN),
            Body::Ping => (KIND_PING, 0),
            Body::Pong { .. } => (KIND_PONG, PONG_LEN),
            Body::View(entries) => {
                if entries.len() > MAX_VIEW_ENTRIES {
                    return Err(WireError::TooManyEntries);
                }
                (KIND_VIEW, VIEW_FIXED_LEN + VIEW_ENTRY_LEN * entries.len())
            }
            Body::SetDelay { .. } => (KIND_SET_DELAY, SET_DELAY_LEN),
        };
        out.reserve(HEADER_LEN + body_len);
        out.extend_from_slice(&MAGIC);
        let version = if matches!(&self.body, Body::State(s) if s.ballistic.is_some()) {
            3
        } else {
            VERSION
        };
        out.extend_from_slice(&[version, kind, 0, 0]);
        out.extend_from_slice(&self.robot.to_le_bytes());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.sent_ns.to_le_bytes());
        match &self.body {
            Body::State(state) => {
                let count = |len: usize| u8::try_from(len).map_err(|_| WireError::BadCount);
                out.extend_from_slice(&[
                    state.model as u8,
                    state.cell,
                    count(state.joints.len())?,
                    u8::from(state.box_event.is_some()),
                ]);
                out.extend_from_slice(&state.model_id);
                let pose = [state.pose.x, state.pose.y, state.pose.yaw];
                out.extend(pose.iter().flat_map(|v| v.to_le_bytes()));
                out.extend_from_slice(&state.horizon_ms.to_le_bytes());
                out.extend_from_slice(&[0, 0]);
                out.extend(
                    state
                        .joints
                        .iter()
                        .chain(&state.plan)
                        .flat_map(|v| v.to_le_bytes()),
                );
                if let Some(ball) = state.ballistic {
                    out.extend(
                        ball.position
                            .iter()
                            .chain(&ball.velocity)
                            .flat_map(|v| v.to_le_bytes()),
                    );
                    out.extend_from_slice(&ball.free_until.to_le_bytes());
                    out.extend_from_slice(&[u8::from(ball.contact), 0, 0, 0]);
                }
                if let Some(event) = state.box_event {
                    out.extend_from_slice(b"BOX1");
                    out.extend_from_slice(&event.seq.to_le_bytes());
                    out.extend_from_slice(&event.owner.to_le_bytes());
                    out.extend_from_slice(&[event.phase as u8, event.cell, 0, 0]);
                    out.extend(event.position.iter().flat_map(|v| v.to_le_bytes()));
                }
            }
            Body::Leave { cell } => out.extend_from_slice(&[*cell, 0, 0, 0]),
            Body::Ping => {}
            Body::Pong {
                ping_sent_ns,
                ping_received_ns,
            } => {
                out.extend_from_slice(&ping_sent_ns.to_le_bytes());
                out.extend_from_slice(&ping_received_ns.to_le_bytes());
            }
            Body::View(entries) => {
                let count = u8::try_from(entries.len()).map_err(|_| WireError::TooManyEntries)?;
                out.extend_from_slice(&[count, 0, 0, 0]);
                entries.iter().for_each(|entry| {
                    out.extend_from_slice(&entry.robot.to_le_bytes());
                    out.extend_from_slice(&entry.seq.to_le_bytes());
                    out.extend_from_slice(&entry.age_ns.to_le_bytes());
                    out.extend_from_slice(&entry.delay_ns.to_le_bytes());
                    out.extend_from_slice(&entry.injected_ns.to_le_bytes());
                });
            }
            Body::SetDelay { hold_ms } => out.extend_from_slice(&hold_ms.to_le_bytes()),
        }
        Ok(())
    }

    /// The message in a received datagram. Bytes after the end of the message are ignored.
    ///
    /// # Errors
    ///
    /// A [`WireError`] saying what is wrong with the bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        let mut r = Reader(bytes);
        if r.take::<4>()? != MAGIC {
            return Err(WireError::BadMagic);
        }
        let version = r.u8()?;
        if version != VERSION && version != 3 {
            return Err(WireError::UnsupportedVersion(version));
        }
        let kind = r.u8()?;
        if version == 3 && kind != KIND_STATE {
            return Err(WireError::BadValue);
        }
        r.take::<2>()?;
        let robot = u32::from_le_bytes(r.take()?);
        let seq = u32::from_le_bytes(r.take()?);
        let sent_ns = u64::from_le_bytes(r.take()?);
        let body = match kind {
            KIND_STATE => {
                let model = Model::from_byte(r.u8()?)?;
                let cell = r.u8()?;
                let joints = usize::from(r.u8()?);
                let state_flags = r.u8()?;
                let has_box = state_flags & 1 != 0;
                if model == Model::GolfBall && state_flags != 0 {
                    return Err(WireError::BadValue);
                }
                let model_id = r.take::<32>()?;
                if joints > MAX_JOINTS {
                    return Err(WireError::BadCount);
                }
                let pose = Pose {
                    x: r.f32()?,
                    y: r.f32()?,
                    yaw: r.f32()?,
                };
                let horizon_ms = u16::from_le_bytes(r.take()?);
                r.take::<2>()?;
                let joints = r.f32s(joints)?;
                let plan = r.f32s(joints.len())?;
                if (model == Model::GolfBall) != (version == 3) {
                    return Err(WireError::BadValue);
                }
                let ballistic = if version == 3 {
                    let position = [r.f32()?, r.f32()?, r.f32()?];
                    let velocity = [r.f32()?, r.f32()?, r.f32()?];
                    let free_until = r.f32()?;
                    let flags = r.take::<4>()?;
                    if flags[0] > 1 || flags[1..] != [0; 3] {
                        return Err(WireError::BadValue);
                    }
                    Some(crate::ballistic::Sample {
                        position,
                        velocity,
                        free_until,
                        contact: flags[0] == 1,
                    })
                } else {
                    None
                };
                let box_event = if has_box {
                    if r.take::<4>()? != *b"BOX1" {
                        return Err(WireError::BadValue);
                    }
                    let seq = u64::from_le_bytes(r.take()?);
                    let owner = u32::from_le_bytes(r.take()?);
                    let phase = BoxPhase::from_byte(r.u8()?)?;
                    let cell = r.u8()?;
                    r.take::<2>()?;
                    Some(BoxEvent {
                        seq,
                        owner,
                        phase,
                        cell,
                        position: [r.f32()?, r.f32()?, r.f32()?],
                    })
                } else {
                    None
                };
                let state = State {
                    ballistic,
                    box_event,
                    model,
                    cell,
                    pose,
                    horizon_ms,
                    joints,
                    plan,
                    model_id,
                };
                state.check()?;
                Body::State(state)
            }
            KIND_LEAVE => {
                let cell = r.u8()?;
                r.take::<3>()?;
                Body::Leave { cell }
            }
            KIND_PING => Body::Ping,
            KIND_PONG => Body::Pong {
                ping_sent_ns: u64::from_le_bytes(r.take()?),
                ping_received_ns: u64::from_le_bytes(r.take()?),
            },
            KIND_VIEW => {
                let count = usize::from(r.u8()?);
                if count > MAX_VIEW_ENTRIES {
                    return Err(WireError::TooManyEntries);
                }
                r.take::<3>()?;
                let entries = (0..count)
                    .map(|_| {
                        Ok(ViewEntry {
                            robot: u32::from_le_bytes(r.take()?),
                            seq: u32::from_le_bytes(r.take()?),
                            age_ns: u64::from_le_bytes(r.take()?),
                            delay_ns: u32::from_le_bytes(r.take()?),
                            injected_ns: u32::from_le_bytes(r.take()?),
                        })
                    })
                    .collect::<Result<Vec<_>, WireError>>()?;
                Body::View(entries)
            }
            KIND_SET_DELAY => Body::SetDelay {
                hold_ms: u32::from_le_bytes(r.take()?),
            },
            other => return Err(WireError::UnknownKind(other)),
        };
        Ok(Self {
            robot,
            seq,
            sent_ns,
            body,
        })
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        let (head, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or(WireError::Truncated)?;
        self.0 = rest;
        Ok(*head)
    }

    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take::<1>()?[0])
    }

    fn f32(&mut self) -> Result<f32, WireError> {
        Ok(f32::from_le_bytes(self.take()?))
    }

    fn f32s(&mut self, count: usize) -> Result<Vec<f32>, WireError> {
        (0..count).map(|_| self.f32()).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use super::*;

    #[test]
    fn leave_bytes_and_truncation() {
        let message = Message {
            robot: 1,
            seq: 2,
            sent_ns: 3,
            body: Body::Leave { cell: 4 },
        };
        let bytes = [
            70, 79, 82, 69, 2, 6, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0,
        ];
        assert_eq!(message.encode().expect("LEAVE encodes"), bytes);
        assert_eq!(Message::decode(&bytes), Ok(message));
        (0..bytes.len()).for_each(|end| {
            assert_eq!(Message::decode(&bytes[..end]), Err(WireError::Truncated));
        });
    }

    fn arm_state() -> State {
        State {
            ballistic: None,
            box_event: None,
            model: Model::RebotArm,
            cell: 1,
            pose: Pose {
                x: -0.9,
                y: 0.,
                yaw: PI,
            },
            horizon_ms: 100,
            joints: vec![0.1, -1.0, -1.5, 0.2, 0.3, 0.4, 0.02, -0.02],
            plan: vec![0.2, -1.1, -1.4, 0.2, 0.3, 0.5, 0.02, -0.02],
            model_id: [7; 32],
        }
    }

    fn message(state: State) -> Message {
        Message {
            robot: 7,
            seq: 42,
            sent_ns: 1_234_567_890_123,
            body: Body::State(state),
        }
    }

    #[rustfmt::skip]
    const PONG_BYTES: [u8; 40] = [
        b'F', b'O', b'R', b'E', 2, 3, 0, 0,
        0x04, 0x03, 0x02, 0x01,
        0x08, 0x07, 0x06, 0x05,
        0x18, 0x17, 0x16, 0x15, 0x14, 0x13, 0x12, 0x11,
        0x28, 0x27, 0x26, 0x25, 0x24, 0x23, 0x22, 0x21,
        0x38, 0x37, 0x36, 0x35, 0x34, 0x33, 0x32, 0x31,
    ];

    #[rustfmt::skip]
    const STATE_BYTES: [u8; 84] = [
        b'F', b'O', b'R', b'E', 2, 1, 0, 0,
        1, 0, 0, 0,
        2, 0, 0, 0,
        3, 0, 0, 0, 0, 0, 0, 0,
        // model, cell, joints, reserved; SHA-256 model id
        1, 2, 1, 0,
        7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,
        7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,7,
        // pose 1.0, 2.0, 0.5
        0, 0, 0x80, 0x3f,  0, 0, 0, 0x40,  0, 0, 0, 0x3f,
        // horizon 100 ms, reserved
        100, 0, 0, 0,
        // joint -1.0, plan 0.25
        0, 0, 0x80, 0xbf,  0, 0, 0x80, 0x3e,
    ];

    #[rustfmt::skip]
    const VIEW_BYTES: [u8; 76] = [
        b'F', b'O', b'R', b'E', 2, 4, 0, 0,
        1, 0, 0, 0,
        2, 0, 0, 0,
        3, 0, 0, 0, 0, 0, 0, 0,
        // count, reserved
        2, 0, 0, 0,
        // robot 2, seq 0x0102_0304, age, delay, injected
        2, 0, 0, 0,
        0x04, 0x03, 0x02, 0x01,
        0x18, 0x17, 0x16, 0x15, 0x14, 0x13, 0x12, 0x11,
        0x24, 0x23, 0x22, 0x21,
        0x34, 0x33, 0x32, 0x31,
        // robot 10, seq 7, no age bound, delay unknown, nothing injected
        10, 0, 0, 0,
        7, 0, 0, 0,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0xff, 0xff, 0xff,
        0, 0, 0, 0,
    ];

    #[rustfmt::skip]
    const SET_DELAY_BYTES: [u8; 28] = [
        b'F', b'O', b'R', b'E', 2, 5, 0, 0,
        0, 0, 0, 0,
        2, 0, 0, 0,
        3, 0, 0, 0, 0, 0, 0, 0,
        // hold 80 ms
        80, 0, 0, 0,
    ];

    fn view(entries: Vec<ViewEntry>) -> Message {
        Message {
            robot: 1,
            seq: 2,
            sent_ns: 3,
            body: Body::View(entries),
        }
    }

    #[test]
    fn a_view_has_the_documented_bytes() {
        let sent = view(vec![
            ViewEntry {
                robot: 2,
                seq: 0x0102_0304,
                age_ns: 0x1112_1314_1516_1718,
                delay_ns: 0x2122_2324,
                injected_ns: 0x3132_3334,
            },
            ViewEntry {
                robot: 10,
                seq: 7,
                age_ns: AGE_UNBOUNDED,
                delay_ns: DELAY_UNKNOWN,
                injected_ns: 0,
            },
        ]);
        assert_eq!(sent.encode().expect("a view of two encodes"), VIEW_BYTES);
        assert_eq!(Message::decode(&VIEW_BYTES), Ok(sent));
    }

    #[test]
    fn an_empty_view_round_trips() {
        let sent = view(Vec::new());
        let bytes = sent.encode().expect("an empty view encodes");
        assert_eq!(bytes.len(), 28);
        assert_eq!(Message::decode(&bytes), Ok(sent));
    }

    #[test]
    fn a_view_holds_at_most_sixteen_entries() {
        let entry = ViewEntry {
            robot: 2,
            seq: 1,
            age_ns: 5,
            delay_ns: 6,
            injected_ns: 7,
        };
        let full = view(vec![entry; MAX_VIEW_ENTRIES]);
        let bytes = full.encode().expect("a full view encodes");
        assert_eq!(bytes.len(), 24 + 4 + 16 * 24);
        assert_eq!(Message::decode(&bytes), Ok(full));

        let over = view(vec![entry; MAX_VIEW_ENTRIES + 1]);
        assert_eq!(over.encode(), Err(WireError::TooManyEntries));
        let mut claims_more = VIEW_BYTES;
        claims_more[24] = 17;
        assert_eq!(
            Message::decode(&claims_more),
            Err(WireError::TooManyEntries)
        );
    }

    #[test]
    fn a_view_cut_short_is_reported() {
        (0..VIEW_BYTES.len()).for_each(|len| {
            assert_eq!(
                Message::decode(&VIEW_BYTES[..len]),
                Err(WireError::Truncated),
                "at {len}"
            );
        });
    }

    #[test]
    fn a_set_delay_has_the_documented_bytes() {
        let sent = Message {
            robot: 0,
            seq: 2,
            sent_ns: 3,
            body: Body::SetDelay { hold_ms: 80 },
        };
        assert_eq!(
            sent.encode().expect("a set-delay always encodes"),
            SET_DELAY_BYTES
        );
        assert_eq!(Message::decode(&SET_DELAY_BYTES), Ok(sent));
        (0..SET_DELAY_BYTES.len()).for_each(|len| {
            assert_eq!(
                Message::decode(&SET_DELAY_BYTES[..len]),
                Err(WireError::Truncated),
                "at {len}"
            );
        });
    }

    #[test]
    fn encoding_into_a_used_buffer_replaces_what_it_held() {
        let mut buffer = message(arm_state())
            .encode()
            .expect("a valid state encodes");
        let pong = Message::decode(&PONG_BYTES).expect("the documented pong decodes");
        pong.encode_into(&mut buffer)
            .expect("a pong always encodes");
        assert_eq!(buffer, PONG_BYTES);
    }

    #[test]
    fn a_pong_has_the_documented_bytes() {
        let pong = Message {
            robot: 0x0102_0304,
            seq: 0x0506_0708,
            sent_ns: 0x1112_1314_1516_1718,
            body: Body::Pong {
                ping_sent_ns: 0x2122_2324_2526_2728,
                ping_received_ns: 0x3132_3334_3536_3738,
            },
        };
        assert_eq!(pong.encode().expect("a pong always encodes"), PONG_BYTES);
        assert_eq!(Message::decode(&PONG_BYTES), Ok(pong));
    }

    #[test]
    fn a_state_has_the_documented_bytes() {
        let state = Message {
            robot: 1,
            seq: 2,
            sent_ns: 3,
            body: Body::State(State {
                ballistic: None,
                box_event: None,
                model: Model::Rpo,
                cell: 2,
                pose: Pose {
                    x: 1.,
                    y: 2.,
                    yaw: 0.5,
                },
                horizon_ms: 100,
                joints: vec![-1.],
                plan: vec![0.25],
                model_id: [7; 32],
            }),
        };
        assert_eq!(state.encode().expect("a valid state encodes"), STATE_BYTES);
        assert_eq!(Message::decode(&STATE_BYTES), Ok(state));
    }

    #[test]
    fn box_extension_has_exact_bytes_and_rejects_partial_or_invalid_events() {
        let mut state = arm_state();
        let event = BoxEvent {
            seq: 0x0807060504030201,
            owner: 10,
            phase: BoxPhase::HeldHuman,
            cell: 1,
            position: [1., -2., 0.5],
        };
        state.box_event = Some(event);
        let msg = message(state);
        let bytes = msg.encode().expect("box event encodes");
        assert_eq!(bytes[27], 1);
        assert_eq!(
            &bytes[140..],
            &[
                66, 79, 88, 49, 1, 2, 3, 4, 5, 6, 7, 8, 10, 0, 0, 0, 4, 1, 0, 0, 0, 0, 128, 63, 0,
                0, 0, 192, 0, 0, 0, 63,
            ]
        );
        assert_eq!(Message::decode(&bytes), Ok(msg));
        for end in 140..bytes.len() {
            assert_eq!(Message::decode(&bytes[..end]), Err(WireError::Truncated));
        }
        for (offset, value) in [(140, 0), (156, 6), (157, 2), (152, 11)] {
            let mut bad = bytes.clone();
            bad[offset] = value;
            assert_eq!(Message::decode(&bad), Err(WireError::BadValue));
        }
        let mut bad = bytes.clone();
        bad[160..164].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(Message::decode(&bad), Err(WireError::BadValue));
        assert!(!event.newer_than(Some(&event)));
        assert!(
            BoxEvent {
                seq: event.seq + 1,
                ..event
            }
            .newer_than(Some(&event))
        );
        assert!(
            !BoxEvent {
                seq: event.seq - 1,
                ..event
            }
            .newer_than(Some(&event))
        );
    }

    #[test]
    fn an_arm_state_round_trips() {
        let sent = message(arm_state());
        let bytes = sent.encode().expect("a valid state encodes");
        assert_eq!(bytes.len(), 140);
        assert_eq!(Message::decode(&bytes), Ok(sent));
    }

    #[test]
    fn humanoid_size_and_old_version_refusal() {
        let mut state = arm_state();
        state.model = Model::Rpo;
        state.joints = vec![0.; 23];
        state.plan = state.joints.clone();
        let message = message(state);
        let mut bytes = message.encode().expect("valid humanoid state");
        assert_eq!(bytes.len(), 260);
        assert_eq!(Message::decode(&bytes), Ok(message));
        bytes[4] = 1;
        let error = Message::decode(&bytes).expect_err("version 1 is refused");
        assert_eq!(error, WireError::UnsupportedVersion(1));
        assert_eq!(error.to_string(), "unsupported wire version 1");
    }

    #[test]
    fn a_ping_round_trips() {
        let ping = Message {
            robot: 1,
            seq: 2,
            sent_ns: 3,
            body: Body::Ping,
        };
        let bytes = ping.encode().expect("a ping always encodes");
        assert_eq!(bytes.len(), 24);
        assert_eq!(Message::decode(&bytes), Ok(ping));
    }

    #[test]
    fn every_truncation_is_reported() {
        let bytes = message(arm_state())
            .encode()
            .expect("a valid state encodes");
        (0..bytes.len()).for_each(|len| {
            assert_eq!(
                Message::decode(&bytes[..len]),
                Err(WireError::Truncated),
                "at {len}"
            );
        });
    }

    #[test]
    fn trailing_bytes_are_ignored() {
        let mut bytes = PONG_BYTES.to_vec();
        bytes.extend_from_slice(&[9; 12]);
        assert_eq!(Message::decode(&bytes), Message::decode(&PONG_BYTES));
    }

    #[test]
    fn bad_headers_are_rejected() {
        let with = |at: usize, value: u8| {
            let mut bytes = STATE_BYTES;
            bytes[at] = value;
            Message::decode(&bytes)
        };
        assert_eq!(with(0, b'X'), Err(WireError::BadMagic));
        assert_eq!(with(4, 1), Err(WireError::UnsupportedVersion(1)));
        assert_eq!(with(5, 99), Err(WireError::UnknownKind(99)));
        assert_eq!(with(24, 9), Err(WireError::UnknownModel(9)));
        assert_eq!(with(26, 49), Err(WireError::BadCount));
    }

    #[test]
    fn received_values_that_break_a_cone_are_rejected() {
        let with = |at: usize, value: f32| {
            let mut bytes = STATE_BYTES;
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            Message::decode(&bytes)
        };
        assert_eq!(with(60, f32::NAN), Err(WireError::BadValue));
        assert_eq!(with(76, f32::INFINITY), Err(WireError::BadValue));
        assert_eq!(with(80, f32::NAN), Err(WireError::BadValue));
    }

    #[test]
    fn states_that_break_a_rule_are_not_sent() {
        let mut short_plan = arm_state();
        short_plan.plan.pop();
        assert_eq!(message(short_plan).encode(), Err(WireError::PlanLength));

        let mut many_joints = arm_state();
        many_joints.joints = vec![0.; MAX_JOINTS + 1];
        many_joints.plan = many_joints.joints.clone();
        assert_eq!(message(many_joints).encode(), Err(WireError::BadCount));
    }

    #[test]
    fn the_largest_state_fits_one_datagram() {
        let mut largest = arm_state();
        largest.joints = vec![0.; MAX_JOINTS];
        largest.plan = largest.joints.clone();
        let bytes = message(largest.clone())
            .encode()
            .expect("a state at the limits encodes");
        assert_eq!(bytes.len(), 460);
        assert_eq!(Message::decode(&bytes), Ok(message(largest)));
    }
}
