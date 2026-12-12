# Design

How the pieces of `fore` fit together. [`wire.md`](wire.md) has the byte layout of the messages
robots exchange; this file has everything else two pieces need to agree on.

## Processes

| Program | Runs on | Job |
| --- | --- | --- |
| `fore-robot` | each QNX node | Simulates motion, publishes joints, queries clearance. |
| `fored` | each QNX node | Publishes joints, reconstructs bounds, answers queries. |
| `fore-bridge` | Linux host | Checks the claim and feeds the viewer. |
| `viewer/` | browser | Shows ground truth and what any one robot believes. |

One node is one robot: the node plays the companion computer in the robot's cabinet.

## Crate layout

One crate, `fore`. Library modules, each with its own unit tests:

| Module | Holds |
| --- | --- |
| `cells` | Reach-derived cell regions and hysteretic membership. |
| `wire` | Messages between robots and their encoding. |
| `time` | The monotonic clock in nanoseconds. |
| `kinematics` | A robot's joints read from its URDF, and forward kinematics. |
| `cone` | Pose capsules, speed bounds, age growth and gaps. |
| `clock` | An upper bound on the age of a neighbor's message, from ping and pong. |
| `net` | The UDP socket setup the programs share. |
| `os` | The error type for a failed system call. |
| `bounds` | Model identity, registry, pose bounds, clearance and containment. |
| `twin` | Cached neighbour bounds, their ages and controller answers. |
| `motion` | Motion scripts, rate limiter and controller speed rule. |
| `cli` | The command-line options `fored` and `fore-robot` share. |
| `rt` | Fixed-priority loops: QNX timer pulses, or portable sleeps. |
| `local` | Controller queries: QNX messages, or Unix sockets. |
| `bridge` | Scene, claim checks, viewer frames and sources; behind the bridge feature. |

Binaries are in `src/bin/`. `fored` and `fore-robot` build for QNX and for Linux. `fore-bridge` is
host only and sits behind the `bridge` cargo feature, so its dependencies never reach the QNX build.

Everything specific to QNX is behind `cfg(target_os = "qnx")` in `rt` and `local`, with the kernel
declarations the `libc` crate lacks or gets wrong in the private `qnx_sys`. The rest is
portable, so the logic is tested on the host with `cargo test`.

Errors: `thiserror` enums in the library, `anyhow` in the binaries.

## Network

All robot traffic is UDP on the nodes' shared network.

| What | Address | Sent by | Message | Rate |
| --- | --- | --- | --- | --- |
| States for cell *n* | `239.70.82.(1+n):7400` multicast | `fored` | state | 50 Hz |
| Ping and pong | unicast to a robot's ping port | `fored` | ping, pong | 1 Hz per neighbor |
| Injected delay | unicast to a robot's ping port | `fore-bridge` | set-delay | on change |
| Joint states | `127.0.0.1:7401` | `fore-robot` | state with joints and model id | 100 Hz |
| Ground truth | `239.70.82.250:7402` multicast | `fore-robot` | joint state | 100 Hz |
| Views | `239.70.82.251:7403` multicast | `fored` | view | 50 Hz |

Every message is in [`wire.md`](wire.md). Cell A is 0 and cell B is 1.

A `fored` alone on its node uses one socket on `:7400` for everything, and that is its ping port.
Where several share a node, each still hears the cell's states on `:7400`, but a datagram sent to
one robot would reach only one of them, so each takes pings, pongs and set-delay on a port of its
own (`--port`). A `fored` sends everything from its ping port, states included, so a neighbor
learns where to ping from the states it hears; `--peer` names robots to ping before they are
heard. The joint-state socket is bound to `127.0.0.1` only. A robot hears its own states and drops
them by id.

Joint states stand in for the robot's bus. The same message goes to the ground-truth group, which is
demo instrumentation: the viewer and the claim check read it, and no robot does. Views are
instrumentation too: each lists the neighbor states the robot holds and the age it takes each to be.
Each view is one datagram: at most 16 entries, 412 bytes including the header, below the
1,400-byte limit. Five robots send 250 view datagrams/s at 50 Hz (150 more than at 20 Hz).

`fore-robot` and `fored` share the node's clock, so `fored` publishes a state with the `sent_ns` of
the joint state it was computed from. Age then counts from when the joints were sampled.

Every robot publishes to and subscribes to the cells selected by the reach rule below. A fixed
arm has zero base speed, but its full reach can still touch more than one cell.

### Model identity and receiver requirements

Wire version 2 publishes joint positions, base pose and a 32-byte model id, with the robot id,
cell, sequence and original joint sample time. Plans and their horizons remain for the controller
bus; neighbours ignore them. Positions are f32 in URDF joint document order, excluding fixed
joints. Base pose is x, y and yaw; the model supplies base height.

| Datagram, including the 24-byte FORE header | Version 1 | Version 2 |
| --- | --- | --- |
| Arm STATE: 8 joints, 10 internal capsules | 428 bytes | 140 bytes |
| Humanoid STATE: 23 joints, 24 internal capsules | 996 bytes | 260 bytes |
| Maximum STATE | 1388 bytes | 460 bytes |
| Maximum VIEW: 16 references | 412 bytes | 412 bytes |

These sizes exclude transport headers. The STATE layout is 24 bytes of header, 52 bytes of fixed
fields and 8 bytes per joint (current and planned positions). The exact offsets are in wire.md.
Version 1 is refused with `unsupported wire version 1`; no old decoder remains.
VIEW carries neither joints nor capsules. It references the held STATE's robot and sequence with
its age. The bridge resolves these references against its cache of reconstructed bounds, keeping
views small. Missing references are unchecked. Browser frames and recordings retain their existing
capsule schema.

Golf speed bounds use `Robot::speed_bounds_with` with `Limits::joint_rate` for each independent
joint, mapped by joint name into golf state order. Revolute rates are the minimum of the URDF
velocity and fore's turning cap; prismatic rates use the URDF velocity. The controller uses the
same rule for every joint in both `step` and `plan`. Base rates remain unchanged.

The model id is SHA-256 over this byte sequence, in order:

1. The literal ASCII bytes `fore-golf-model-v2` followed by a zero byte.
2. The 32-byte legacy model digest defined below.
3. The ASCII revision `9798e36b8a101e2a6dfa9b11adf74aa9f1098850` of golf_simulation.
4. Every mesh element in URDF document order, including repeated references and unused visuals:
   filename UTF-8 byte length as little-endian u64, filename bytes, file length as little-endian
   u64, and the 32-byte SHA-256 digest of the exact file bytes.

The legacy digest is SHA-256 over:

1. The literal ASCII bytes `fore-model-v1` followed by a zero byte.
2. The URDF byte length as little-endian u64, then the exact UTF-8 URDF bytes, including whitespace.
3. Base height as little-endian IEEE 754 f32, then the geometry table entry count as little-endian
  u64.
4. Each entry in table order: link-name UTF-8 byte length as little-endian u64, the name bytes,
   radius and extent as little-endian f32, then a one-byte tip-present flag (0 or 1).
   A present tip adds x, y, z as little-endian f32.
5. Base linear speed, base turn rate and joint turn rate caps, in that order, as little-endian f64.

The table is `cone::Sizes::of(model)` and the caps are `cone::Limits::of(model)`. The URDF includes
joint order, origins, axes, limits and velocities. The legacy digest retains the bridge's tables
and caps while the outer digest covers every mesh and the golf_simulation implementation. The hash
encoding domain must change if the bounds semantics change. Identical
kinematics extracted into a different URDF still has a different id. The one-byte model family tag
is only a label and never establishes identity.

Every daemon loads both demo models at startup into a registry keyed by this hash. `--urdf` supplies
its own model; `--arm-urdf` and `--humanoid-urdf` supply the other models. Defaults are the fetched
files under `models/` on the host, with the same relative paths under `/data/models/` on QNX.
The bridge loads the same files through its existing two URDF options. `scripts/demo` deploys both
URDFs and exactly the meshes golf loads: collision elements, or visuals for a link with no
collisions. An adjacent `.mesh-digests` file records each omitted visual's filename, byte length
and SHA-256 hex digest, separated by tabs. The deployment script computes these from the source
files. Identity uses actual files when present and accepts manifest entries only for missing,
unused visuals. Missing collision or fallback visual files always fail startup. These manifests
are trusted deployment inputs, like the URDFs themselves. Receivers need matching geometry,
identity inputs and bounds semantics.

An unknown id increments `unknown_model` and discards incompatible geometry and clock bounds.
The daemon retains or creates an untrusted neighbour, including its heard-cell membership.
Controller queries answer `Untrusted`, so the robot holds position. A later known state recovers
only after a usable clock bound arrives. Only legitimate departure removes this marker.
The bridge discards incompatible truth and published history and counts those checks as unchecked.
An admitted state that cannot be reconstructed retains membership but clears geometry, delayed
states, pending pings and clock trust. This includes invalid joints and inconsistent mimic inputs.
Restart invalidation runs before reconstruction. Recovery needs both a good state and a new clock
bound. Self, duplicate and late packets are rejected before reconstruction; malformed datagrams
never reach admission and do not invalidate a previously held state.

One ingest worker receives from both network sockets. It processes STATE and LEAVE in receive
order, completing admission, preparation and commit before receiving the next packet. Admission
rejects self packets and duplicates before reconstruction; duplicates still add heard-cell
membership. Admission records a new neighbour and its heard cell immediately as an untrusted
marker. The worker constructs a golf `RobotState` once per accepted state, outside all locks
used by the query server, controller and publisher. A self_cell owns its model reference and
borrowed state without leaking the model. Wire metres/radians become golf millimetres/degrees;
joint names map document order to golf's independent-joint order. Base yaw and every rotational
joint, including continuous joints, must have magnitude at most 8 radians. Publishing, receipt and
local query samples and plans share this check. An f32 converts exactly to f64; at this bound the
f64 radians/degrees round trip introduces less than 4e-15 radians of error. Its point displacement
is less than 4e-15 times the downstream reach per rotation. Golf's 1e-12 spatial-size allowance per
link and its joint angular allowances cover this error. The controller wraps initial yaw beyond
one turn with sin/atan2; its walking script stays between zero and pi. Its joint scripts are
bounded; external controllers must wrap unlimited joint positions into the accepted interval. Redundant mimic inputs must
agree with their URDF relationship. No revision or
revalidation is needed. The worker also retires cells the publisher has left. Original sample
and receive times are preserved.

The table has 80 lightweight records for clocks and membership, and 16 preallocated publisher
queues of 128 states. Ping-only records take no queue. Startup touches every queue slot before
any sockets open. Departure returns its cleared queue to the pool. Saturation keeps old bounds
and their growing ages; an unlisted publisher makes queries untrusted.

Held states and snapshots share immutable golf states through Arc references. The ingest workspace
retains each state until no table or snapshot refers to it, so the ingest worker frees retired
states. Receipt allocates state storage; query snapshots, planned-state updates, clearance and
snapshot release do not allocate or free it. The query's own golf state is allocated before serving
requests and updated in place. Geometry runs without the table lock. Models have at most 64 links.
`tests/allocation.rs` covers both demo models, query failures and snapshot retirement.

The bridge still reconstructs capsules with fore's existing kinematics and tables. Its claim check
and viewer shapes remain unchanged for Part B; it uses the same model identity as the daemons.

Once per second the status line includes held sequences, sample and receive times, delayed-state
queue lengths, the latest ping/pong exchange, selected clock lead and receive-to-commit delay.
Ingest duration (admission, reconstruction and commit) and query mutex waits have fixed
16-bucket counters. The first 15 `*_bins_us`
counts have inclusive upper bounds 1, 2, 4, ... 16384 microseconds. The last counts all overflow.
These bounded diagnostics distinguish old samples from conservative clock estimates.

### Compute-only host sizing of the protocol change

Measured on 12 December 2026 with `cargo run --release --example sizing -- ops`, on Linux,
Ryzen 9 7950X, CPU 1 affinity granted. FIFO priorities were refused. Each query uses eight
same-model neighbours. Times are mean / p99 in microseconds. This version comparison predates
the bounded buffers added during review.

| Robot | Version 1 publish | Version 2 publish | Version 1 query | Version 2 query |
| --- | --- | --- | --- | --- |
| Arm | 1.2 / 1.8 | 0.5 / 0.7 | 30.5 / 34.2 | 31.3 / 37.0 |
| Humanoid | 2.9 / 4.1 | 1.0 / 1.4 | 177.0 / 181.4 | 179.1 / 257.9 |

The query still computes the own planned bounds and gaps against cached neighbour bounds; it
performs no neighbour forward kinematics or model lookup. Mean query times changed by about 2.6%
and 1.2%; host scheduling particularly affected the humanoid tail. These are compute measurements,
not a real-time guarantee. Receive-side reconstruction and lock contention are outside these query
timings.
`examples/sizing.rs` also reports decode plus reconstruction with reusable buffers. Publishing
validates model identity, finite coordinates, joint count and limits, mimic consistency and the
8-radian angular bound, but encodes no capsules. It does not impose a coordinate magnitude limit
or construct a golf state. Reconstruction and query computation can still reject arithmetic
overflow.

With the bounded buffers, a repeat on the same host measured the following. Each receive timing
includes wire decoding and reconstruction, with 100,000 samples per model. Queries still use eight
same-model neighbours. These are compute-only costs, excluding concurrent traffic and IPC.

| Robot | Receive mean / p99 µs | Query mean / p99 µs |
| --- | --- | --- |
| Arm | 0.51 / 0.78 | 31.93 / 38.10 |
| Humanoid | 1.12 / 1.64 | 180.81 / 194.65 |

### Golf controller sizing and host validation

Measured on 13 December 2026, before at `yynovyomkqmr` and after Part A, using
`cargo run --release --example sizing -- ops` on Linux, Ryzen 9 7950X, CPU 1 affinity granted.
FIFO priorities were refused. Each query uses eight same-model neighbours. Times are mean / p99
in microseconds; samples span 400 ms per query case.

| Robot | Before query | Golf query | Golf receive |
| --- | --- | --- | --- |
| Arm | 30.79 / 33.95 | 46.60 / 50.05 | 1.08 / 1.47 |
| Humanoid | 176.38 / 180.74 | 263.10 / 273.99 | 2.48 / 3.38 |

Before/after query sample counts were 12,976/8,578 for the arm and 2,268/1,521 for the humanoid.
Receive includes decoding and one golf state construction, with 100,000 samples per model.
Own poses cycle through 64 postures. Golf fixtures round limit endpoints inward and obey the
arm's mimic relationship. Queries update their own preallocated state and reuse neighbours;
no neighbour reconstruction or model lookup occurs during queries. These host measurements
include uncontended snapshot locks and exclude network/IPC. They are not timing guarantees.

With controller rate bounds, a 60-second host run on 13 December 2026 moved all five robots.
The same workload on `main` used capsule bounds. Both used release binaries, loopback multicast,
the robot placements below, reach seeds 0 through 3 and the walking script at full rate scale.
Movement is measured from changes in the unrounded 100 Hz ground-truth joints and base pose,
weighted by sample time. No truth packets were missed. Sample spans were 59.47 to 59.48 seconds
with golf and 59.98 to 59.99 seconds on main. Spans exclude time outside the truth samples.

| Robot | Main time moving | Golf time moving | Main Measured / Untrusted | Golf Measured / Untrusted |
| --- | --- | --- | --- | --- |
| 1 | 87.012% | 86.699% | 59 / 0 | 59 / 0 |
| 2 | 73.158% | 75.840% | 59 / 0 | 59 / 0 |
| 3 | 70.007% | 72.137% | 59 / 0 | 59 / 0 |
| 4 | 61.626% | 62.653% | 59 / 0 | 59 / 0 |
| 10 | 99.967% | 99.966% | 59 / 0 | 59 / 0 |

Answer counts are the once-per-second controller status samples, not every query.
The golf bridge checked 1,326,128 samples; main checked 1,337,560. Both reported zero violations,
invalid states, dropped inputs and unknown models. Golf had two unchecked samples; main had none
and three uncertain belief checks. The 30-second simulated bridge check counted 663,628 samples
with zero violations, unchecked samples or unknown models. The bridge still checks its capsule
claim; these runs do not independently certify golf's mesh containment.

A fresh `sizing ops` run on the same Linux Ryzen 9 7950X host measured queries against eight
same-model neighbours, in microseconds, mean / p99. CPU 1 affinity was granted; FIFO was refused.

| Robot | Main query | Golf query | Golf receive |
| --- | --- | --- | --- |
| Arm | 21.03 / 25.40 | 48.81 / 53.73 | 1.60 / 1.98 |
| Humanoid | 121.07 / 134.09 | 272.18 / 296.69 | 3.29 / 3.42 |

Main/golf query sample counts were 18,981/8,189 for the arm and 3,303/1,470 for the humanoid.
Receive used 100,000 samples per model. These are compute measurements, not timing guarantees.

Deployment validation extracted two URDFs, 21 selected meshes and two digest manifests. Both
models loaded from that package with exactly the source model ids. No QNX nodes were contacted.
The allocator test reports zero calls for both models' planned updates, queries, failures,
snapshot copies and release, including snapshots kept across held-state replacement.

### Robot ids

| Id | Robot | Model | Cell | Base (x, y, yaw) |
| --- | --- | --- | --- | --- |
| 1 | arm-a1 | reBot arm | A | −1.7, 0, 0 |
| 2 | arm-a2 | reBot arm | A | −0.9, 0, π |
| 3 | arm-b1 | reBot arm | B | 0.9, 0, 0 |
| 4 | arm-b2 | reBot arm | B | 1.7, 0, π |
| 10 | humanoid-1 | roboto_origin humanoid | A, then B | walks y = −0.8 between x = −2.5 and 2.5 |

Each program takes these on its command line; nothing is discovered centrally.

## Hand-over between cells

A robot never heard is in the fog: neither the claim nor the controller covers it. Silence from
an already heard robot keeps its growing cone indefinitely. Only an explicit LEAVE, or the
receiver itself leaving the cell, removes that cell from the neighbour's heard-cell set.
When the last cell goes, the daemon discards the neighbour, its clock and delayed states.
A newly heard neighbour is pinged immediately and is untrusted until its clock is bounded.

`cells` holds the demo's shared floor regions. Each rectangle encloses the original outline and
both fixed arms' full reach from their deployed bases. Reach sums the lengths of the URDF chain,
maximum prismatic travel, and link capsule extent, including rounding allowance. This 3D bound
also bounds horizontal reach in every joint pose. The checked-in kinematic URDFs are extracts
from the two upstream models; the deployed geometry must agree with them. Mobile visitors do
not redefine a cell's region: their own full body reach expands their membership threshold.
This configuration supports fixed residents and mobile visitors, not arbitrary roaming fleets.

Let R be a cell region, r the visitor's full body reach from its base, and v its base speed cap.
Every publish tick selects membership from the pose of the state being published:

- Join when distance(base, R) ≤ r + v × (JOIN_LEAD + SAMPLE_RESERVE).
- Keep membership until that distance exceeds the join threshold plus HYSTERESIS.
- JOIN_LEAD is 1 s, SAMPLE_RESERVE is 120 ms, and HYSTERESIS is 0.25 m.
- Join the listening group before publishing. Send identical-sequence states to every member
  cell, changing only the cell field. On departure send five LEAVEs, one per publish tick.
  Cancel remaining repeats if the robot rejoins. Failed sends count as lost datagrams.

Explicit `--listen-cell` subscriptions remain joined even after publishing membership ends.
A fixed resident also keeps its configured home cell. These additional subscriptions are
conservative; the demo needs no explicit extra listeners.

Distance to a closed region changes by no more than the distance the base moves. The body's
pose-independent reach already covers joint motion and yaw. With sample age plus time until
the next membership update bounded by 120 ms, the reserve ensures membership is active whenever
any body point could reach R within JOIN_LEAD. After departure the hysteresis gives additional
separation. On return the same join rule applies. Tests drive the real walk in both directions,
update at publish frequency, and check coverage at every control step against both computed
regions. They also check one join and departure per traverse and overlap in the middle.

This argument depends on all of the following, in addition to the cone and clock assumptions:

- Robot geometry, base locations, world coordinates, speed caps and cell tables agree across
  all daemons. Fixed residents cannot move their bases outside the configured regions.
- The actual body obeys the reach bound and base speed cap, including during faults and stops.
- Decisions require a sample at most 100 ms old at decision time and effective membership
  updates at most 20 ms apart; an older sample keeps current membership.
  Missing that next update still invalidates the coverage premise; Linux provides no scheduling
  guarantee, and keeping membership cannot discover a cell never joined.
- At least one state reaches each relevant listener within JOIN_LEAD after each sender-listener
  overlap becomes active in a shared cell, including a listener joining an existing publisher
  and either participant rejoining later.
  This includes scheduling, send failures, network transit, packet loss, and receive backlog.
  An injected hold still registers a neighbour immediately as untrusted. Unbounded packet loss
  cannot satisfy this discovery guarantee; multicast membership alone is not a delivery proof.
- Startup uses an explicit fleet barrier. Every daemon receives repeated
  `--expect id@model@x,y,yaw` options describing the initial fleet, including itself. Each daemon
  computes initial shared cells from those bases and models with the publisher's reach rule.
  `scripts/demo` fills these from the layout and starts all daemons before controllers. Each
  controller publishes its current pose and prospective motion plan while holding still until its
  daemon has a committed usable state and a usable clock bound for every expected other robot in a
  cell it listens to. An unheard controller cannot be replaced by a measured answer about just one
  neighbour. Once established, ordinary clearance and explicit departures apply. The local query
  protocol is version 5; the reply includes readiness and the checked sample's sequence and time.
  The controller needs both readiness and clearance for its prospective plan to move. Ten seconds
  without readiness reports startup failure on the status line and keeps holding; it never treats
  timeout as discovery. The transport exposes a connection generation; each new generation re-arms
  the controller barrier, including Unix reconnects after timeouts. The daemon revalidates the
  configured expected fleet for every controller session. A legitimate departure is respected
  within a ready session; a new session holds until every configured expected robot is usable
  again. If an expected robot has departed permanently, update the layout and restart the daemon.
  The layout must describe all robots initially sharing cells; unlisted robots cannot be
  discovered by configuration alone.
- LEAVE and state sequences are ordered within a run. A delayed LEAVE older than the last state
  on that cell is ignored. Runs must not overlap, sequence wrap must not occur during a run,
  and old packets must drain before robot IDs are reused after restart. There is no session ID.
- Senders are trusted: a forged current-sequence LEAVE can remove the last heard cell and make
  the controller ignore that robot.
- LEAVE is sent only beyond the departure threshold. All copies lost retains an unnecessarily
  large cone, which is conservative. A newly joined state must be delivered before a returning
  visitor reaches a cell; otherwise it can still be in the fog there.
- Fixed residents also apply the reach rule, with zero base speed. The conservative regions
  overlap: arms 2 and 3 must publish to both cells, while arms 1 and 4 use their own. Keeping
  every arm in its home cell would violate the stated membership invariant. Mobile-mobile
  encounters outside any shared member cell require broader region coverage.

The bridge tracks observed memberships from state and LEAVE, while its neighbour views remain
actual daemon reports. It cannot infer which daemon received a particular LEAVE; the next view
shows the resulting removal. `truth.cell` is the nearest cell centre to the base, including in the
corridor; `truth.members` lists publishing cells observed by the bridge. The viewer lights these
cells and briefly marks joins and departures in the selected robot's neighbour table.
The simulation uses the same region and membership rule, and delivers states, ordered per-cell
LEAVEs and ping/pong exchanges through `twin::Neighbours`, including its injected hold.

## Robot clearance and cones

`fored` loads geometry with `Robot::load_urdf` and computes per-link speed bounds with
`Robot::speed_bounds(BaseSpeed)`. Joint rates come from the URDF; base translation and turn rates
come from the model's existing limits. These URDF rates can exceed the controller caps and produce
larger growth than the bridge's capsules.

The controller query updates its planned golf state and calls `RobotState::clearance` against each
cached held state. Own growth is zero. Neighbour growth is its per-link speed bound times
`clock::seconds_up(age_ns)`, with nonzero multiplication rounded upward in f64. The certified
millimetre gap is converted downward to f32 metres. Age and clock arithmetic are unchanged.
A nonpositive bound does not prove collision. An invalid or missing state, unknown model or
unbounded age remains untrusted.

### Bridge and viewer capsules

The bridge computes one capsule for every link, the root included: 10 for the arm, 24 for the
humanoid.

- The segment starts at the link's origin, which is where its joint is. It ends at the middle of the
  link's child joints, or for a link with none at the tip its size table gives. Forward kinematics
  on the current joint positions places it.
- The radius is the farthest the link's mesh is from that segment, from the size table, plus 1 µm
  for rounding. Reconstruction uses the sample-time radius; the age bound applies growth later.
- The speed is a bound on how fast any point of the link's mesh moves, in every pose within the
  joint limits: the base's speed, plus the base's turn rate and each turning joint's rate times the
  farthest the point can be from that axis, plus each sliding joint's speed. A turning joint's rate
  is the controller's cap for the model or the URDF limit, whichever is lower.

| Model | Joint rate cap | Walking speed | Turn rate | Fastest link |
| --- | --- | --- | --- | --- |
| reBot arm | 1 rad/s | none | none | fingers, 3.92 m/s |
| humanoid | 3 rad/s | 0.5 m/s | 1 rad/s | feet, 10.0 m/s (hands 8.3 m/s) |

A receiver holding a state that is `age` old grows each capsule to `radius + speed × age`. That is
the cone. The claim the demo checks is that the robot is always inside it.

The claim rests on three assumptions: the controller keeps to the caps above, joint positions stay
within their URDF limits, and the base moves only in x, y and yaw. The bridge's capsule rounding
allowance applies within 16 m of the world's origin. Golf queries carry their own numerical bounds.

The size tables are measured from the robots' meshes by `examples/link_radii.rs`. They also give
each model's base height above the floor: 0 for the arm, 0.754 m for the humanoid's pelvis.

## Age

`age` is an upper bound on how old a neighbor's state is, on the receiver's clock. It is never
below the true age.

- Every second each pair of robots exchanges a ping and a pong. The receiver keeps one exchange
  per neighbor: the time its ping was sent, and the neighbor's `lead`, which is the time the
  neighbor received the ping less the time it was sent. The neighbor's clock was at most `lead`
  ahead of the receiver's when the ping left.
- Since then the two clocks may have drifted apart by `MAX_DRIFT_PPM` (200 parts per million) of
  the time passed, so the bound grows with the time since the ping:

  `age = (now − sent_ns + lead + drift × |now − ping sent|) / (1 − drift)`, rounded up.

  Dividing by `1 − drift` covers a state sent before the ping.
- The kept exchange is the one with the smallest `lead`, after adding each one's drift since its
  ping. A shorter round trip does not make an exchange better.
- A new exchange also shows the least the neighbor's clock can be ahead: the time the pong was
  sent less the time it was received. A kept exchange that allows less than that is dropped.

The bound holds while all of these do:

- Over any interval, the times the two clocks count differ by at most `MAX_DRIFT_PPM` of either.
- A ping's send time is read before it is sent and its receive time after it is received.
- A state's `sent_ns` is no later than when its joint data was sampled.
- A pong is matched to a ping this robot sent, and the ping's send time comes from this robot's
  own record, not from the pong.
- With no exchange yet, or a state stamped later than the kept exchange allows, the neighbor's
  cone is unbounded, never age zero. The second case also discards the kept exchange.
- A neighbor whose `seq` is more than 50 below the last heard has restarted: its estimate and its
  held states are discarded. One up to 50 below is a late datagram and is dropped.
- A robot id's clock never jumps forward across a restart. A clock that did would make the kept
  exchange's `lead` too small; restart detection discards it only on the `seq` falling back.
- Every time a robot reads its own clock for the table of neighbors is taken no earlier than the
  latest it has used, so a reading that comes late through a lock never makes an age smaller.
- Messages are not authenticated: any host on the network can forge a neighbor's states or
  pongs or LEAVEs. A forged current-sequence LEAVE can remove the last heard cell and make the
  controller ignore that robot. The hand-over argument assumes trusted senders on the demo's
  closed network.

## Publishing on QNX

`fored`'s publish loop is the part that has to be on time.

- A QNX timer delivers a pulse to a channel every 20 ms; the publish thread waits on the channel,
  kept on one CPU. Nothing keeps other threads off that CPU.
- The timer's pulses carry priority 50 (`SCHED_FIFO`), and the thread that receives one runs at
  it. A tick the loop was not waiting for is counted as missed, never delivered late.
- The robot's control loop runs at priority 40. Everything else runs at 10, the priority a QNX
  thread starts with.
- The controller's queries arrive on a second channel by native message passing. The serving
  thread waits at priority 5 and, while it serves a query, runs at the priority of the thread
  that asked. Shared locks and resources can still delay it behind lower-priority work.
- QNX's clock tick is fixed at 1 ms, so periods are whole milliseconds.

On Linux the same code runs with a sleep loop and a Unix socket, for development and tests. It makes
no timing promise there, and a ticker's priority is ignored.

## Queries

`fore-robot` asks `fored` one thing: is my planned motion clear of every neighbor's cone?

- Request: the model id, sample sequence, sample time, base pose, joint count, joints and plan.
  The model id is the same hash as on the wire and must match the daemon's own robot model.
  Both joint arrays have 48 fixed slots. IPC version 5 uses a 448-byte native request.
  The daemon checks this sample directly; arrival on the separate publishing bus is irrelevant.
- Reply: an answer, readiness, the checked sample sequence and time, and the serving priority.
  The native reply is 48 bytes. A controller rejects a reply for another sample.
- The answer is `Measured` (the smallest certified lower gap bound between the planned robot
  and any grown held neighbour, which neighbour it is, and that neighbour's age), `NoNeighbours`
  (nothing
  heard) or `Untrusted` (a neighbor's age has no bound; it says which neighbor). A measured gap
  is always finite.

The daemon trusts its own controller for the robot's physical state, sample time and plan.
The controller is already the source of the state the daemon publishes. A hostile controller is
out of scope. The sequence/time echo correlates a reply with its sample; it does not authenticate
it. The daemon validates the sample's form: joint counts, finite values, joint limits, coordinate
range, and a time neither in the future nor older than the 100 ms age bound. It refuses samples
that fail these checks. Unused joint-array slots are ignored.

The two processes find each other by name, through QNX's name service.

Every query has a timeout, set when the controller connects. The kernel ends the wait when it
passes, whether `fored` has yet to receive the query or is still computing the answer: the
channel is created without `_NTO_CHF_UNBLOCK`, so `fored` cannot hold the controller. If `fored`
has gone, or has not answered in time, the controller stops the robot: nothing is checking its
path.

The plan a robot reports is where its joints would be 200 ms from now at full speed. Its base
is where it is now: the humanoid's walking over those 200 ms, up to 0.1 m and 0.2 rad, is not
in the planned pose. The controller scales
its rate caps by the answer: full speed with a gap of 0.15 m or more, none at 0.05 m or less, in
proportion between; none while untrusted, or when `fored` does not answer within 5 ms. The motion
script's own clock keeps running, so a robot held back catches up when its script next leads it
somewhere clear. The rule scales motion away from a neighbor too, so two robots inside each
other's margin both hold until one of their cones shrinks. One control step covers at most
20 ms, however late the loop wakes, so a stalled robot never jumps.

`fored` computes the gap on the thread that serves the query, outside any lock, at the caller's
priority. The gap is as of the instant `fored` takes its copy of the neighbors' states and ages;
the controller uses it until its next query. `Untrusted` also covers a neighbor whose first state
is still being held, one whose cone reaches everywhere, more than 16 neighbors, a plan that
cannot be turned into capsules, and a query sample older than 100 ms or stamped in the future.
Those last cases name the robot's own id. The publishing bus still rejects future joint states.

## Latency control

For the demo, `fore-bridge` can tell a `fored` to hold every state it receives for a set time before
using it. The held state is older when used, so the cone is bigger. It is a control message to the
robot's ping port, and the viewer labels it as injected delay. The hold is at most 2 s.

## Bridge to viewer

`fore-bridge` serves a WebSocket on `ws://localhost:8124`. It accepts pages served from this
machine only. On connecting, a client is sent one hello, then one frame 20 times a second.

```json
{ "hello": {
    "models": { "rebot_arm": { "joints": ["joint1", "…"], "links": ["base_link", "…"] } },
    "robots": [ { "id": 1, "name": "arm-a1", "model": "rebot_arm", "cell": 0 } ],
    "cells": [ { "id": 0, "name": "CELL A", "x": -1.3, "y": 0, "w": 3.189, "d": 2.389 } ],
    "rate_hz": 20, "max_delay_ms": 200, "simulated": false, "fault": null } }
```

- `models[].joints` is the model's joint order; `links` is the order of a robot's capsules.
- `cells` are outlines on the floor: centre, size along X (`w`) and along Y (`d`).
- `simulated` is true under `--simulate`; `fault` is the robot `--fault` named, or null.

```json
{
  "t": 12.34,
  "truth": [
    { "id": 1, "name": "arm-a1", "model": "rebot_arm", "cell": 0, "members": [0], "status": "live",
      "pose": { "x": -1.7, "y": 0, "z": 0, "yaw": 0 }, "joints": { "joint1": 0.1 } }
  ],
  "twins": [
    { "id": 1, "seq": 420,
      "capsules": [ { "a": [0, 0, 0], "b": [0, 0, 0.14], "radius": 0.07, "speed": 0 } ] }
  ],
  "views": [
    { "viewer": 1, "neighbors": [
      { "id": 2, "seq": 417, "bounded": true, "age_ms": 3.1, "delay_ms": 0.4, "injected_ms": 0,
        "gap_mm": 212.5,
        "capsules": [ { "a": [0, 0, 0], "b": [0, 0, 0.14], "radius": 0.08 } ] } ] }
  ],
  "metrics": { "checked": 18230, "violations": 0, "centre_line_violations": 0, "unchecked": 0,
               "worst_margin_mm": 1.7, "messages_per_s": 850, "invalid": 0, "dropped": 0,
               "belief_passed": 17000, "belief_violations": 0, "belief_uncertain": 1230 },
  "violations": [
    { "viewer": 1, "robot": 2, "link": "link3", "count": 32, "worst_mm": 9.8, "last_t": 12.3 }
  ]
}
```

- `t` is seconds since the bridge started.
- `truth` is what the robots are really doing. `cell` is the cell the robot is in now. `status`
  is `stale` once no ground truth has arrived for 0.5 s; a robot never heard is absent.
  `pose.z` is the model's base height, so meshes and capsules share one floor. `joints` are in
  the model's joint order.
- `twins` is what each robot last published, left out once that is 0.5 s old.
- `views` is what each robot holds of its neighbors, from its latest view if that is under 1 s
  old. `age_ms` includes the daemon’s sample-to-view age bound (including any injected hold),
  plus elapsed bridge time since that view arrived, with 200 ppm drift allowance. It does not
  add view network transit or browser rendering time. At 50 Hz the normal wait for a newer view
  is up to about 20 ms, plus scheduling and network variation. Daemon and simulated views are
  produced every 20 ms. WebSocket frames remain 20 Hz. `capsules`
  are those of the held state (`seq`) as the bridge heard them, grown to that age, with no
  radius above 4 m; empty where the bridge never heard that state. `bounded` is false and
  `age_ms` null where the robot has no bound on the age or the age exceeds 10 s. `delay_ms` is null
  before the first
  ping. `gap_mm` is the smallest gap between the viewer's own latest capsules and that cone,
  negative where they overlap, null where unknown. A neighbor a robot has not heard is absent:
  it is in the fog.
- `metrics`: `checked` counts cap link checks; `violations` counts failed mesh containment
  certificates and `centre_line_violations` failed centre-line checks. `unchecked` counts
  missing held states or truth predating them. `worst_margin_mm` is the smallest moving-link
  cap margin (or any negative margin), null before checking. `belief_passed`,
  `belief_violations` and `belief_uncertain` are separate, as described below.
  `invalid` counts unusable datagrams. `dropped` counts inputs refused by the bounded bridge
  queue; these are gaps in observation, never checks that passed.
- `violations` lists the latest 12 distinct (viewer, robot, link) failures, newest first.
- Units are metres, radians and milliseconds, in the world frame, Z up. Every number is finite.

The viewer sends `{ "delay": { "robot": 1, "ms": 80 } }` to set a robot's injected delay. The
bridge rounds it, holds it within 0 to 200 ms, and sends a set-delay message to the address that
robot's states come from (or the one given with `--robot`). A message it cannot read is answered
with `{ "error": "…" }`.

## Recording and replay

`--record FILE` writes gzip JSON lines: the WebSocket hello, then retained WebSocket frames.
There is no separate recording schema. `--record-hz N` retains at most N frames per second on
fixed beats (1–20, default 20), without slowing viewing or claim checks. The first frame is
retained; late frames advance to the next beat without duplicates. Ctrl-C or SIGTERM finishes
the gzip trailer before copying the file.

While recording, the bridge rounds display floats before broadcasting and writing: metres,
radians and speeds to three decimals; fields ending in `_ms` or `_mm` to one decimal; `t` and
`last_t` in seconds to four decimals (0.1 ms). Rounding is nearest, half away from zero. Integer
counts and IDs and the hello are unchanged. Rounding never enters the claim checker. Recorded
counters are its original results; rounded pictures are not fresh containment certificates.

`--replay FILE` needs no models or robot network. It sends the stored hello with the additive
`recorded: true` flag, then exact stored frames using their timestamp differences. It loops with
the last frame held for the last sample interval (50 ms for one frame). Commands are refused
with `{"error":"recorded run"}`. The viewer disables the delay slider.

The page's `?replay=recordings/demo.jsonl.gz` fetches and decompresses the same file without a
bridge, with pause, seek and 0.5×/1×/2× speed. Both readers require increasing timestamps and
limit decoded files to 256 MiB. The committed demo should stay below about 5 MB gzip.
The committed demo has 20 ms daemon views and recording frames retained at 10 Hz
with `--record-hz 10`.
An optional sidecar replaces `.jsonl.gz` with `.captions.json` beside the recording. It is an
array of `{ "t": 0, "text": "…" }` entries with increasing times in seconds from the first frame.
Captions follow playback time, including pause, speed, seek and loop. Each lasts at most 12 s,
fading in its last second, or ends when the next starts. Missing sidecars do not stop playback.
The first-visit guide is dismissible and remembered locally; its button opens it again.
Without meshes, robots are solid published capsules in world coordinates: the latest published
twins. The claim results still come from the recorded bridge checks.

## The claim check

The bridge makes two checks when ground truth arrives. Both cover only a published state
named in another robot's latest view. A state held for less than the 20 ms between views can
escape checking altogether. The checks cover sampled poses, not continuous motion between
samples. Missing states and truth sampled before a held state are counted as unchecked.
A restart more than 50 sequence numbers behind clears that robot's state history. Smaller
backward steps are dropped as late datagrams. As with fored, this assumes late packets cannot
masquerade as a new run and that a restart is visible by that sequence rule.

The primary cap check uses the truth sample time minus the held sample time on the robot's clock.
Let this elapsed time be E, and let d be 200 ppm. It assumes the robot clock's rate relative to
true elapsed time is within 1 ± d, not merely that two robots' clocks agree. True elapsed time is
then between E / (1 + d) and E / (1 − d). The lower bound is rounded down and the upper bound up,
including nanoseconds, seconds and radius growth. A cap PASS requires containment in the cone
for the lower bound. A VIOLATION requires a failed containment certificate even in the cone for
the upper bound. A link between those bounds is counted as `cap_uncertain`, never a pass.
`cap_passed + cap_uncertain + violations = checked`. Centre-line violations use the upper bound.

Neither packet's transit time enters this check. A slower truth packet cannot enlarge its cone,
and a slower view packet cannot shrink it. A pass certifies containment at this sampled pose
under the clock-rate, speed-cap, geometry and size-table assumptions. It does not certify that
a neighbour used sufficient age. A violation means the capsule containment certificate failed;
the table radius includes empty space, so this alone does not prove a mesh escaped.

The belief check grows the held capsules by the age in the view plus elapsed bridge time,
with the same 200 ppm allowance on that elapsed time. The difference from the age at truth
sampling includes truth transit minus view transit. Slower truth makes the cone too large,
which can hide a failure; slower view makes it too small, which can invent one. We assume
the magnitude of that transit difference is at most TRANSIT_ALLOWANCE, 2 ms on the demo
network. This is ten times the measured 0.2 ms one-way transit; it is an assumption, not a
measured guarantee for every packet. Without a transit bound the belief check cannot prove
the neighbor's claim.

For each link, the belief check multiplies its model speed by 2 ms. A margin less than
minus that distance is a belief violation. A margin at least that distance is a conditional
pass. Everything between is uncertain, including a link slightly inside the displayed cone.
This symmetric band prevents extra truth transit from turning a near-edge result into a
pass. Outside the transit assumption either classification can be wrong. Belief failures
can also come from broken caps or geometry; only with those assumptions established do they
show an understated age. An age over 10 s is treated as unbounded, with no belief test.
The cap check still runs for a held state with an unbounded belief age.

Both bridge checks place the two ends of each true link segment using fore's retained kinematics
and size tables. Distance to a convex capsule is convex along the segment, so the endpoints
suffice. Subtracting the table radius certifies the whole enclosing capsule, hence every mesh
point. The check uses double precision geometry and the reconstructed capsules' existing rounding
allowance. It adds no spatial tolerance to turn an outside result into a pass.

`checked`, `cap_passed`, `cap_uncertain`, `violations`, `centre_line_violations`,
`worst_margin_mm` and the failure table
refer to cap checks. They count link checks, not incidents. Worst margins use the upper elapsed-time
bound. `belief_passed`,
`belief_violations` and `belief_uncertain` count the separate belief results. These are
observations of this sampled run, not a proof that the claim always holds.
