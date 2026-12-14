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
| 24 | 1 | model | `0` reBot arm, `1` RPO, `2` golf ball, `3` golfer with club, `4` target with fall joint |
| 25 | 1 | cell | the cell being published to |
| 26 | 1 | J | number of joints, at most 48 |
| 27 | 1 | flags | bit 0: trailing box event; zero for ordinary states |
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

### Optional box event (32 bytes)

With STATE flag bit 0 set, append this after the plan, at offset `76 + 8 × J`.
Without the flag, the existing packet is byte-for-byte unchanged. Old version-2 readers
ignore the extension; they cannot participate in jobs. All jobs peers need the new reader.
A flagged extension that is truncated or invalid is refused.

| Relative offset | Size | Field |
| --- | --- | --- |
| 0 | 4 | ASCII `BOX1` |
| 4 | 8 | cargo sequence, nonzero, unsigned; no wrap or restart during a run |
| 12 | 4 | owner: holder or last robot that put it down (1, 2, 3, 4 or 10) |
| 16 | 1 | phase: 0 pick spot, 1 transfer spot, 2 tray, 3 held by arm, 4 held by humanoid, 5 falling |
| 17 | 1 | source/home cell, 0 or 1 |
| 18 | 2 | reserved, zero |
| 20 | 12 | finite world position x, y, z, metres |

The holder or last depositor publishes the event in its STATE. A newer cargo sequence
supersedes an older one; repeated and out-of-order copies do not undo a hand-off. Cargo
sequence is independent of per-robot STATE sequence and clock timestamps. Position updates
also advance cargo sequence. A restarted jobs run must restart the whole fleet.
Phase 2 retains its numeric encoding and is named `Tray` in Rust and viewer JSON.
The jobs parcel is a 0.16 m cube. Its reported position is its centre: at rest on
0.75 m trays or the 1.10 m platform, and at the scripted FK contact while held.
Each controller observes owner events on its existing cell STATE multicast;
there is no coordinator, truth-channel input or new cargo wire message.

The box is demo cargo and is **not included in robot geometry, claim checks or cones**.
States carrying cargo are 172 bytes for an arm and 292 for the humanoid (maximum 492).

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


## Local controller IPC version 9

This native-endian same-host protocol is separate from UDP STATE. The request
is 14,504 bytes and the reply 64 bytes. Both start with a u16 kind (0x4651
request, 0x4652 reply) and u16 version **9**. Older peers are rejected.
The first 456 request bytes retain their offsets (current joints, plan and `watch`
at byte 448). The v9 suffix is:

| Request offset | Bytes | Field |
| --- | --- | --- |
| 456 | 4 | waypoint count, u32; zero selects ordinary clearance |
| 460 | 4 | reserved zero |
| 464 | 14,040 | 65 waypoint slots of 216 bytes each |

Each waypoint is an offset in nanoseconds (u64), base x/y/yaw (three f32),
48 joint positions (f32), and four reserved zero bytes. Offsets are relative
to `sampled_ns`, **not reply arrival**. Counts 1 and above 65 are refused, as
are nonzero reserved fields and projected requests with nonzero `watch`. Unused
slots are zero from the constructor; unused joint values do not participate.
A projected path starts at offset zero, increases strictly, and ends by 1.5 s.
The first two poses must equal the sampled pose and joints: this initial hold
covers dispatch and computation. The server subtracts elapsed time from later
offsets; if the hold has expired, it refuses the request. The controller must
also reject replies arriving after that hold and follow the original absolute
timetable. No automatic shift or retry can grant motion.

Each request carries one candidate. Geometry reconstruction and continuous
projection share the 4 ms work deadline and 128-query budget; ordinary readiness
and expected-peer checks apply before projection. Controllers retain the 5 ms
transport deadline and actuator limiter and split candidates across control
steps when necessary. Projection returns zero retreat gain.

| Reply offset | Bytes | Field |
| --- | --- | --- |
| 0 | 2 | kind 0x4652 |
| 2 | 2 | version 9 |
| 4 | 4 | status |
| 8 | 4 | planned gap, f32 |
| 12 | 4 | nearest neighbour, u32 |
| 16 | 8 | neighbour age, u64 ns |
| 24 | 4 | server priority, i32 |
| 28 | 4 | ready, u32 |
| 32 | 8 | sampled_ns, u64 |
| 40 | 4 | sample_seq, u32 |
| 44 | 4 | retreat_gain_m, f32 (formerly reserved) |
| 48 | 12 | watched pose x, y, yaw, f32 |
| 60 | 4 | has_watched_pose, u32 |

Gain is zero unless every neighbour within 0.15 m at either current or planned
pose has strictly positive plan-minus-current clearance against the same aged
cone; otherwise it is the minimum of those gains. Non-finite or negative gains
are rejected. Watched advisory answers cannot grant retreat. There is no UDP
wire change. Exact-byte local tests cover version, gain offset and rejection.

## Ballistic STATE version 3

Existing arm/walker messages are still encoded as version 2, byte for byte, and remain accepted.
Only ball STATE uses header version 3 and model tag 2. Old readers refuse version 3; they cannot
safely join a golf fleet. Version 3 is not a silent reinterpretation of an old robot's packet.
The common header, model hash and pose fields keep their offsets. For a ball, J=0, flags=0,
pose x/y equal the sample position x/y, yaw=0, no box event. Append these 32 bytes at offset 76:

| Offset | Bytes | Field |
| --- | --- | --- |
| 76 | 12 | p0 x/y/z, finite f32 metres |
| 88 | 12 | v0 x/y/z, finite f32 metres/second |
| 100 | 4 | free_until, finite nonnegative f32 seconds from sample time |
| 104 | 1 | contact, exactly 0 or 1 |
| 105 | 3 | reserved, must be zero |

A ball STATE is exactly 108 bytes before any ignored trailing data. The original `sent_ns` is
the position **and velocity** sample time. Norm error bounds and gravity are hash-bound model
constants, not independently changeable packet fields. Velocity norm plus sigma_v must not
exceed the 40 m/s global cap. Ball packets without the extension, v2 ball packets, v3 articulated
STATEs, invalid flags, inconsistent x/y, joints, box events, and truncated extensions are refused.
STATE's existing sequence/restart/late-packet rules also order contact and fresh flight samples.
`free_until` and the contact fallback contract are specified in design.md.

#### Passive-contact ball semantics

The passive extension (now identified by `fore-ballistic-v3-drag`) extends the existing v3 ball payload
without changing its byte layout. Nonnegative `free_until` retains flight-then-
unknown-contact fallback. Negative values (including negative zero, whose sign
bit must survive serialization) certify passive-only contacts after its absolute
value; use `Sample::with_passive_contacts_after`. The contact flag always selects
the existing fallback, regardless of duration sign. Zero velocity with contact
set is the resting observation, not a promise against future external strikes.
Old model digests cannot certify these new semantics. See the passive-contact
proof and physical assumptions in `docs/design.md`.

The current ball identity additionally binds deterministic quadratic drag and the
bounded integrator step. This changes the nominal trajectory, not the STATE
layout. Receiver-only self-contact exclusion is a local conditional clearance
proof and is never serialized into STATE or bridge beliefs.


The golf controller uses the existing local IPC **v9** waypoint bytes unchanged.
The `fore` daemon selects the trusted ground-only scene contract locally; no
client field can activate receiver-only exclusion. Short permission portions
expire on their original sampled timeline, including the dispatch hold. The bridge's optional `trajectory_cone` replaces `advisory_arc` on any viewer's
held airborne ballistic neighbour. Its format is
`{"samples": [[age_s, x, y, z, radius], ...], "end": "ground"}`.
All spatial values are world-frame metres, rounded to three decimals. Ages are
seconds since the held STATE sample, including receiver age, also rounded to
three decimals. Samples begin at current age, advance by 25 ms, and include a
refined nominal ground-contact endpoint (centre at ball radius). At most 401
samples are sent; `end: "limit"` denotes the 10 s display cap instead of contact.
The conditional `Sample::sphere(t,t)` supplies both centre and radius, including
drag integration error and residual acceleration. This extends only the display's
contact-free assumption, never the sender's promise or a permission reply.
No passive-contact segment is drawn: the actual passive bound can start before
nominal ground contact (including at sample time), so a small disc at nominal
contact would misrepresent it. The current-time receiver cone remains separate.
Resting, unbounded, missing and already-landed predictions omit the field. Older
recordings without it remain valid and simply have no flight tube.
