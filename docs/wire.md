# Wire format

What robots send each other. One message is one UDP datagram of at most 1400 bytes. All numbers are
little-endian; floats are IEEE 754 single precision.

Units: metres, radians, metres per second, nanoseconds. Positions are in the shared world frame, Z
up. The code is in [`src/wire.rs`](../src/wire.rs).

## Header (24 bytes, every message)

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 0 | 4 | magic | `FORE` |
| 4 | 1 | version | `1` |
| 5 | 1 | kind | `1` state, `2` ping, `3` pong |
| 6 | 2 | reserved | zero; readers ignore it |
| 8 | 4 | robot | sender's id |
| 12 | 4 | seq | counts up by one per message of the same kind |
| 16 | 8 | sent_ns | sender's monotonic clock when sent |

## State (kind 1)

A robot's twin: where it is, where it plans to be, where it could be.

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 24 | 1 | model | `0` reBot arm B601-DM, `1` roboto_origin humanoid |
| 25 | 1 | cell | the cell being published to |
| 26 | 1 | J | number of joints, at most 48 |
| 27 | 1 | C | number of capsules, at most 30 |
| 28 | 12 | pose | base `x`, `y`, `yaw` |
| 40 | 2 | horizon_ms | how far ahead the plan looks |
| 42 | 2 | reserved | zero; readers ignore it |
| 44 | 4 × J | joints | positions now, in the model's joint order |
| | 4 × J | plan | positions planned `horizon_ms` from now |
| | 32 × C | capsules | see below |

Joint order is fixed by the model: for the arm, `joint1` to `joint6`, `finger_left`,
`finger_right`; for the humanoid, the order its URDF lists them.

### Capsule (32 bytes)

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 0 | 12 | a | one end of the segment |
| 12 | 12 | b | the other end |
| 24 | 4 | radius | |
| 28 | 4 | speed | the fastest this part can move |

A capsule is every point within `radius` of the segment from `a` to `b`. It covers one part of the
robot at the moment the message was sent. A receiver holding a message that is `age` seconds old
must assume `radius + speed × age`. That growing shape is the cone.

## Ping (kind 2) and pong (kind 3)

For measuring delay and clock offset between two robots. A ping has no body. A pong has:

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 24 | 8 | ping_sent_ns | the ping's `sent_ns`, on the pinger's clock |
| 32 | 8 | ping_received_ns | when the ping arrived, on the answerer's clock |

## Rules

- Every float is finite, and a capsule's `radius` and `speed` are not negative. Senders do not send
  a state that breaks this, and readers drop one that does: a negative speed would shrink the cone
  with age.
- The largest state, 48 joints and 30 capsules, is 1388 bytes.
- Readers drop messages whose magic, version, kind or model they do not know, and states with more
  joints or capsules than the limits.
- Readers ignore bytes after the end of a message: a later revision of version 1 may append fields.
