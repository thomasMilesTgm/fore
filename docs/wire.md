# Wire format

What robots send each other. One message is one UDP datagram of at most 1400 bytes. All numbers are
little-endian; floats are IEEE 754 single precision.

Units: metres, radians, metres per second, nanoseconds. Positions are in the shared world frame, Z
up. The code is in [`src/wire.rs`](../src/wire.rs).

## Header (24 bytes, every message)

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 0 | 4 | magic | `FORE` |
| 4 | 1 | version | `2`; version 1 is refused |
| 5 | 1 | kind | `1` state, `2` ping, `3` pong, `4` view, `5` set-delay, `6` leave |
| 6 | 2 | reserved | zero; readers ignore it |
| 8 | 4 | robot | sender's id |
| 12 | 4 | seq | counts up by one per message of the same kind |
| 16 | 8 | sent_ns | joint sample time for STATE; send time otherwise, on sender's monotonic clock |

## State (kind 1)

A robot's twin: where it is, where it plans to be, where it could be.

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 24 | 1 | model | `0` reBot arm B601-DM, `1` roboto_origin humanoid |
| 25 | 1 | cell | the cell being published to |
| 26 | 1 | J | number of joints, at most 48 |
| 27 | 1 | reserved | zero |
| 28 | 32 | model_id | SHA-256 of the model; see design.md |
| 60 | 12 | pose | base `x`, `y`, `yaw` |
| 72 | 2 | horizon_ms | how far ahead the plan looks |
| 74 | 2 | reserved | zero; readers ignore it |
| 76 | 4 × J | joints | positions now, in the model's joint order |
| | 4 × J | plan | positions planned `horizon_ms` from now |

Joint order is fixed by the model: for the arm, `joint1` to `joint6`, `finger_left`,
`finger_right`; for the humanoid, the order its URDF lists them. The arm's redundant right-finger
value must match its URDF mimic. The receiver maps names to golf's independent-joint order.

The model id covers exact URDF bytes, every referenced mesh file's bytes, existing base height,
geometry tables and speed caps, and golf_simulation revision
`9798e36b8a101e2a6dfa9b11adf74aa9f1098850`. The
[identity encoding](design.md#model-identity-and-receiver-requirements) specifies the SHA-256
sequence and deployment manifests for unused visual meshes.

No capsules travel on the wire. Receivers resolve `model_id` against their loaded models and
compute bounds once per received state. The model tag names the demo family; it never substitutes
for the hash. An unknown hash is counted as `unknown_model` and retained as an untrusted neighbour,
including its heard cells. Only a newer known state and a usable clock bound restore trust.
Pongs alone cannot recover it; legitimate departure removes the marker.

The plan and horizon remain for the local controller bus. Neither the neighbour cone nor the
bridge claim check uses the plan. `sent_ns` is the joint sample time, preserved across publishing.

## Ping (kind 2) and pong (kind 3)

For measuring delay and clock offset between two robots. A ping has no body. A pong has:

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 24 | 8 | ping_sent_ns | the ping's `sent_ns`, on the pinger's clock |
| 32 | 8 | ping_received_ns | when the ping arrived, on the answerer's clock |

## View (kind 4)

What one robot holds about its neighbors right now. It is demo instrumentation: no robot reads it.
The header's `sent_ns` is when the view was computed. Views carry neither joints nor capsules:
they reference STATE by robot and sequence. The bridge caches reconstructed bounds for those
references. A missing referenced state stays unchecked. This keeps the 412-byte maximum view
and the browser's capsule frames unchanged.

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 24 | 1 | N | number of entries, at most 16 |
| 25 | 3 | reserved | zero; readers ignore it |
| 28 | 24 × N | entries | see below |

### View entry (24 bytes)

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 0 | 4 | robot | the neighbor's id |
| 4 | 4 | seq | the `seq` of the neighbor's state being held |
| 8 | 8 | age_ns | the age the sender takes that state to be; all ones means no bound |
| 16 | 4 | delay_ns | latest ping round trip, saturating at all ones less one; all ones means not measured |
| 20 | 4 | injected_ns | how long the sender holds a received state before using it, saturating |

An entry with no age bound is a neighbor whose cone covers everything.

## Set-delay (kind 5)

Tells the receiving robot to hold every state it receives for a time before using it. It is the
demo's latency control. `fore-bridge` sends it with robot `0`, which no robot has, a `seq` that
counts its set-delay messages, and `sent_ns` on the host's clock. The receiver reads none of the
three.

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 24 | 4 | hold_ms | how long to hold each state, in milliseconds; a robot takes more than 2000 as 2000 |

## Rules

- Every pose, joint and planned position is finite. A receiver also checks joint count and limits.
- A state is 76 + 8 × J bytes: arm 140, humanoid 260, maximum 460 at 48 joints.
  Version 1 published states were 428 and 996 bytes respectively, including 10 and 24 capsules.
  Sizes exclude UDP/IP/Ethernet headers.
- Readers refuse unknown magic, version, kind or model tag, excessive joints and excessive views.
- Version 1 fails with `unsupported wire version 1`. There is no compatibility decoder.
- Readers ignore bytes after the end of a version 2 message.

## Leave (kind 6)

The sender has left the named cell beyond its join distance plus hysteresis.

| Offset | Size | Field | Notes |
| --- | --- | --- | --- |
| 24 | 1 | cell | the cell being left |
| 25 | 3 | reserved | zero; readers ignore it |

LEAVE and state share a sequence counter. Copies sent to several cells share a sequence.
Repeated LEAVEs retain their original sequence and stamp. A receiver ignores a LEAVE older
than the last state heard on that cell. Leaving the last heard cell discards the neighbour,
including its clock and delayed states. Silence alone never discards a neighbour.
