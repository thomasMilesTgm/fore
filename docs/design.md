# Design

How the pieces of `fore` fit together. [`wire.md`](wire.md) has the byte layout of the messages
robots exchange; this file has everything else two pieces need to agree on.
Dated runs, methods and sizing results are in [measurements.md](measurements.md).

## Processes

| Program | Runs on | Job |
| --- | --- | --- |
| the demo controller | each QNX node | Simulates motion, publishes joints, queries clearance. |
| `fored` | each QNX node | Publishes joints, reconstructs bounds, answers queries. |
| `fore-bridge` | Linux host | Checks the claim and feeds the viewer. |
| `viewer/` | browser | Shows ground truth and what any one robot believes. |

One node is one robot: the node plays the companion computer in the robot's cabinet.

## Crate layout

The root `fore` library has the modules below. Demo and launcher crates are described in
[adding a demo](#crate-layout-and-adding-a-demo).

| Module | Holds |
| --- | --- |
| `cells` | Reach-derived cell regions and hysteretic membership. |
| `wire` | Messages between robots and their encoding. |
| `time` | The monotonic clock in nanoseconds. |
| `joints` | URDF joint names, wire order and controller limits. |
| `model` | Controller caps, identity tables and conservative discovery reach. |
| `clock` | An upper bound on the age of a neighbor's message, from ping and pong. |
| `net` | The UDP socket setup the programs share. |
| `os` | The error type for a failed system call. |
| `bounds` | Model identity, registry, pose bounds, clearance and containment. |
| `twin` | Cached neighbour bounds, their ages and controller answers. |
| `control` | Generic clearance scaling and retreat time bounds. |
| `controller` | Connection/reconnect, sample publication and control ticker API. |
| `config` | Model, mounting, cell and ground-contract startup data. |
| `cli` | The command-line options `fored` and the demo controller share. |
| `rt` | Fixed-priority loops: QNX timer pulses, or portable sleeps. |
| `local` | Controller queries: QNX messages, or Unix sockets. |
| `bridge` | Scene, claim checks, viewer frames and sources; behind the bridge feature. |

`src/bin/fored.rs` and demo controllers build for QNX and Linux. Demo bridges and the root
replay binary are host tools behind the `bridge` feature.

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
| Joint states | `127.0.0.1:7401` | the demo controller | state with joints and model id | 100 Hz |
| Ground truth | `239.70.82.250:7402` multicast | the demo controller | joint state | 100 Hz |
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

the demo controller and `fored` share the node's clock, so `fored` publishes a state with the `sent_ns` of
the joint state it was computed from. Age then counts from when the joints were sampled.

Fixed robots (base speed cap zero) publish and listen only in their home cell. Mobile robots
publish and subscribe to every cell selected by the reach rule below. Overlapping discovery
regions do not make a fixed arm a resident of the other cell.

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

The table is `model::Sizes::of(model)` and the caps are `model::Limits::of(model)`. The URDF includes
joint order, origins, axes, limits and velocities. The legacy digest retains the discovery tables
and controller caps while the outer digest covers every mesh and the golf_simulation implementation. The hash
encoding domain must change if the bounds semantics change. Identical
kinematics extracted into a different URDF still has a different id. The one-byte model family tag
is only a label and never establishes identity.

Every daemon loads both demo models at startup into a registry keyed by this hash. `--urdf` supplies
its own model; `--arm-urdf` and `--humanoid-urdf` supply the other models. Defaults are the fetched
files under `models/` on the host, with the same relative paths under `/data/models/` on QNX.
The bridge loads the same files through its existing two URDF options. `fore-launch` deploys both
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
The bridge discards incompatible truth and published history and increments `unknown_model`.
That event returns immediately; later checks with missing states count as unchecked.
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
queues of 128 states. Ping-only records take no queue. The 2,048 reserved queue slots occupy
65,536 bytes on x86_64 (32 bytes per held state), excluding separately allocated golf geometry
and queue metadata. Startup touches every queue slot before
any sockets open. Departure returns its cleared queue to the pool. Saturation keeps old bounds
and their growing ages; an unlisted publisher makes queries untrusted.

Held states and snapshots share immutable golf states through Arc references. The ingest workspace
retains each state until no table or snapshot refers to it, so the ingest worker frees retired
states. Receipt allocates state storage; query snapshots, planned-state updates, ordinary clearance
and snapshot release do not allocate or free it. Candidate retreat certification allocates
bounded temporary geometry and uses a fixed subdivision stack; it is outside that allocation-free path. The query's own golf state is allocated before serving
requests and updated in place. Geometry runs without the table lock. Models have at most 64 links.
`tests/allocation.rs` covers both demo models, query failures and snapshot retirement.

Publishing validates model identity, finite coordinates, joint count and limits, mimic consistency
and the 8-radian angular bound. It imposes no coordinate magnitude limit and constructs no golf
state. Reconstruction and queries can reject arithmetic overflow.

The bridge reconstructs and caches golf states using the same models as the daemons. Golf's
`displacement_bounds` supplies the certified per-link claim bounds. Its `enclosures()` supplies
the world-space viewer capsules; links without geometry have no enclosure. Claim link indices
and hello link names use golf's link order. Joint names retain wire order.

Once per second the status line includes held sequences, sample and receive times, delayed-state
queue lengths, the latest ping/pong exchange, selected clock lead and receive-to-commit delay.
Ingest duration (admission, reconstruction and commit) and query mutex waits have fixed
16-bucket counters. The first 15 `*_bins_us`
counts have inclusive upper bounds 1, 2, 4, ... 16384 microseconds. The last counts all overflow.
These bounded diagnostics distinguish old samples from conservative clock estimates.

### Robot ids

| Id | Robot | Model | Cell | Base (x, y, yaw) |
| --- | --- | --- | --- | --- |
| 1 | arm-a1 | reBot arm | A | −3.05, 0, 0 |
| 2 | arm-a2 | reBot arm | A | −1.35, 0, π |
| 3 | arm-b1 | reBot arm | B | 1.35, 0, 0 |
| 4 | arm-b2 | reBot arm | B | 3.05, 0, π |
| 10 | humanoid-1 | roboto_origin humanoid | A and B | starts at 0, 0, 0; figure eight through both gaps |

The `five` layout has 1.7 m between each pair of arm bases, centred at x = ±2.2 m.
Cell A's arms use `--yield-to 10 --yield-gap 0.2`; cell B uses the same controller with
`--yield-gap 1.4`. The humanoid alone uses `--restart-gap 0.15`. Each program takes these on its
command line; nothing is decided centrally.
The `arms` layout retains its original bases (−1.7 and −0.9 m), reach script and no yielding;
Tutorial Part 2's commands are unchanged.

## Hand-over between cells

A robot never heard is in the fog: neither the claim nor the controller covers it. Silence from
an already heard robot keeps its growing cone indefinitely. Only an explicit LEAVE, or the
receiver itself leaving the cell, removes that cell from the neighbour's heard-cell set.
When the last cell goes, the daemon discards the neighbour, its clock and delayed states.
A newly heard neighbour is pinged immediately and is untrusted until its clock is bounded.

`cells` holds the demo's shared floor regions. Each rectangle encloses the original outline and
both fixed arms' full reach from their deployed bases. The five-robot regions are 6.4 × 3.5 m,
centred at (−2.2, 0) and (2.2, 0). The extra crossing and upper-return coverage keeps neighbours
heard for the entire figure eight, avoiding rediscovery holds during a pass. The viewer draws
these same regions from the bridge hello; there is no separate hard-coded box layout. Reach sums the lengths of the URDF chain,
maximum prismatic travel, and link capsule extent, including rounding allowance. This 3D bound
also bounds horizontal reach in every joint pose. The checked-in kinematic URDFs are extracts
from the two upstream models; the deployed geometry must agree with them. Mobile visitors do
not redefine a cell's region: their own full body reach expands their membership threshold.
This configuration supports fixed residents and mobile visitors, not arbitrary roaming fleets.

Let R be a cell region, r the visitor's full body reach from its base, and v its base speed cap.
Every publish tick selects membership from the pose of the state being published. A fixed
robot selects only its home cell (nearest region centre; the daemon uses its configured home).
For a mobile robot:

- Join when distance(base, R) ≤ r + v × (JOIN_LEAD + SAMPLE_RESERVE).
- Keep membership until that distance exceeds the join threshold plus HYSTERESIS.
- JOIN_LEAD is 1 s, SAMPLE_RESERVE is 120 ms, and HYSTERESIS is 0.25 m.
- Join the listening group before publishing. Send identical-sequence states to every member
  cell, changing only the cell field. On departure send five LEAVEs, one per publish tick.
  Cancel remaining repeats if the robot rejoins. Failed sends count as lost datagrams.

Explicit `--listen-cell` subscriptions remain joined even after publishing membership ends.
These additional subscriptions are conservative, but would defeat cross-cell fog for fixed
arms; the demo uses no explicit extra listeners.

Distance to a closed region changes by no more than the distance the base moves. The body's
pose-independent reach already covers joint motion and yaw. With sample age plus time until
the next membership update bounded by 120 ms, the reserve ensures membership is active whenever
any body point could reach R within JOIN_LEAD. After departure the hysteresis gives additional
separation. On return the same join rule applies. Tests drive the real walk in both directions,
update at publish frequency, and check coverage at every control step against both computed
regions. With the widened demo regions they check one join per cell, no departure during the
traverse, and overlapping membership. The humanoid therefore reaches every arm through that
arm's own cell before contact is possible.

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
  `fore-launch` fills these from the layout and starts all daemons before controllers. Each
  controller publishes its current pose and prospective motion plan while holding still until its
  daemon has a committed usable state and a usable clock bound for every expected other robot in a
  cell it listens to. An unheard controller cannot be replaced by a measured answer about just one
  neighbour. Once established, ordinary clearance and explicit departures apply. The local query
  protocol is version 9 (14,504-byte request, 64-byte reply); the reply includes readiness and the
  checked sample's sequence and time.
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
- Fixed robots in different cells must have strictly disjoint pose-independent reaches.
  The demo checks all four cross-cell arm pairs against `cells::demo` and the simulation's
  actual base layout. The closest pair, arms 2 and 3, has base separation 2.700000 m and
  reach-envelope clearance 0.310872 m (each reach is about 1.194564 m). These bounds include
  every joint pose, so arms cannot touch across cells even when their discovery rectangles
  overlap. Daemon startup rejects an expected fleet with nonpositive cross-cell fixed reach
  clearance; the bridge simulation rejects such layouts too. This requires a complete fleet
  configuration, not merely the robots expected to be heard locally. Each arm always sees the
  other cell's two arms in fog; the three-lap proof asserts their absence from every arm view.
  Mobile-mobile encounters outside any shared member cell require broader region coverage.

The bridge tracks observed memberships from state and LEAVE, while its neighbour views remain
actual daemon reports. It cannot infer which daemon received a particular LEAVE; the next view
shows the resulting removal. `truth.cell` is the nearest cell centre to the base, including in the
corridor; `truth.members` lists publishing cells observed by the bridge. The viewer lights these
cells and briefly marks joins and departures in the selected robot's neighbour table.
The simulation uses the same region and membership rule, and delivers states, ordered per-cell
LEAVEs and ping/pong exchanges through `twin::Neighbours`, including its injected hold.

## Robot clearance and cones

`golf_simulation` does the robot geometry, clearance and claim check. `fored` loads geometry
with `Robot::load_urdf` and computes per-link speed bounds with `Robot::speed_bounds_with`.
Joint rates are fore's enforced controller caps, mapped by name to golf's independent joints.
Base translation and turn rates come from the model limits.

The controller query updates its planned golf state and calls `RobotState::clearance` against each
cached held state. Own growth is zero. Neighbour growth is its per-link speed bound times
`clock::seconds_up(age_ns)`, with nonzero multiplication rounded upward in f64. The certified
millimetre gap is converted downward to f32 metres. Age and clock arithmetic are unchanged.
A nonpositive bound does not prove collision. A missing state, unknown model, reconstruction
failure after admission or unbounded age makes the neighbour untrusted. Invalid local samples or
plans make the controller query untrusted. Malformed, self, duplicate and late network packets do
not replace the held geometry.

### Bridge and viewer enclosures

The bridge sends `RobotState::enclosures()`: the world-space capsules used by golf clearance.
It keeps the existing `a`, `b`, `radius`, `speed` JSON shape in metres. Enclosures are in golf
link order, omitting links without geometry. The array is a drawing, not a link-index lookup.
A held state's cones use the same per-link speeds and upward-rounded growth as fored.
Display envelopes select the held cones at the largest sampled age during each frame interval.
They extrapolate each outgoing view to its replacement time and sample the current view at the
interval end, with drift allowance. Views arrive every 20 ms; this is not a continuous maximum.
Neither display envelopes nor recording cadence enter the claim checks.
The viewer caps displayed radii at 4 m; that display cap never enters a claim or clearance check.

The claim assumes the controller respects its speed caps, joints stay within their URDF limits,
and the base moves only in x, y and yaw. Golf carries geometry and displacement rounding bounds.
The bridge no longer has its own forward kinematics, link capsule builder or speed-bound formula.
Fore retains joint metadata for wire order and control, and the legacy size tables for model
identity and cell discovery. The table-based discovery bound is separate from golf clearance.
Base height is 0 for the arm and 0.754 m for the humanoid's pelvis.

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
- Fore requires positive whole-millisecond periods to match the VMs' default normal-timer
  granularity; it does not request high-resolution timers.

QNX 8.0 is tickless but retains a nominal tick for normal timers and round-robin scheduling.
The default is 1 kHz (1 ms); boot-time `procnto -C frequency[,priority]` changes it, subject to
hardware rounding. [ClockPeriod()] gets the actual period; its `new` argument must be NULL,
so it cannot change the period at runtime. See [procnto -C].
[High-resolution timers] use hardware granularity with `TIMER_TOLERANCE` below the tick size
and require `PROCMGR_AID_HIGH_RESOLUTION_TIMER`. Whole milliseconds are Fore's policy, not a
QNX API restriction or a wake-up latency guarantee.

The inspected `vms/node{1,2}/output/build/ifs.build` files boot
`procnto-smp-instr -mr -d 0777 -u 0777`, without `-C`, selecting the default.
`scripts/vm create` uses `mkqnximage --type=qemu --arch=x86_64` without a clock override.
This describes the image configuration, not a runtime measurement.

[procnto -C]: https://www.qnx.com/developers/docs/8.0/com.qnx.doc.neutrino.utilities/topic/p/procnto.html
[ClockPeriod()]: https://www.qnx.com/developers/docs/8.0/com.qnx.doc.neutrino.lib_ref/topic/c/clockperiod.html
[High-resolution timers]: https://www.qnx.com/developers/docs/8.0/com.qnx.doc.neutrino.prog/topic/timing_tolerance.html

On Linux the same code runs with a sleep loop and a Unix socket, for development and tests. It makes
no timing promise there, and a ticker's priority is ignored.

## Queries

the demo controller asks `fored` one thing: is my planned motion clear of every neighbor's cone?

- Request: the model id, sample sequence, sample time, base pose, joint count, joints and plan.
  The model id is the same hash as on the wire and must match the daemon's own robot model.
  Both joint arrays have 48 fixed slots. IPC version 9 adds bounded projected waypoints
  after the original 456 request bytes.
  The final native u64 `watch` is zero for the authoritative all-neighbour query, or robot id
  plus one for an advisory query restricted to that neighbour. All preceding offsets are
  unchanged, including the QNX message kind at offset zero. Unknown versions are refused.
  The advisory reply includes the watched robot's last sampled base pose when available.
  `NoNeighbours` means the watched robot has not been heard; `Untrusted` means its gap cannot be bounded. It never authorizes motion.
  Yield-enabled controllers make a separate advisory query after the all-neighbour query;
  the ordinary all-neighbour answer carries no advisory pose.
  The daemon checks this sample directly; arrival on the separate publishing bus is irrelevant.
- Reply: an answer, readiness, the checked sample sequence and time, and the serving priority.
  The native reply is 64 bytes. Its appended 16 bytes contain x, y, yaw and a presence flag;
  Non-finite coordinates and unknown flags are refused. A controller rejects a reply for
  another sample.
- The answer is `Measured` (the smallest certified lower gap bound between the planned robot
  and any grown held neighbour, which neighbour it is, and that neighbour's age), `NoNeighbours`
  (nothing
  heard) or `Untrusted` (a neighbor's age has no bound; it says which neighbor). A measured gap
  is always finite.

The daemon trusts its own controller for the robot's physical state, sample time and plan.
The controller is already the source of the state the daemon publishes. A hostile controller is
out of scope. The sequence/time echo correlates a reply with its sample; it does not authenticate
it. The daemon validates the sample's form: joint counts, finite values, joint limits, the 8-radian angular bound, and a time neither in the future nor older than the 100 ms age bound. It refuses samples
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
cannot be reconstructed as a golf state, and a query sample older than 100 ms or stamped in the future.
Those last cases name the robot's own id. The publishing bus still rejects future joint states.

### Figure-eight motion and arm yielding

`figure8` follows the corners (−2.2, −1.8), (−2.2, 2.5), (−0.3, 2.5), (0, 0),
(2.2, −1.8), (2.2, 2.5), (0.3, 2.5), (0, 0), then repeats. Each vertical leg passes
between one cell's arms. Upper return corners avoid the outward-tucked inner arms.
It turns in place before translating, drives live x **and y**, and derives gait phase from
travel and turning. The final f32 pose limiter checks Euclidean translation and yaw against
`Limits::of(Rpo)` exactly (0.5 m/s and 1 rad/s); stopped time does not advance the route.
The original straight `walk` remains available. Plans still use the current base pose, as above.
The optional walker-only restart gap latches a zero speed until the planned clearance reaches
that gap (0.15 m in `five`, the ordinary full-speed threshold). It can only reduce the normal
speed permission. Arms reject this option, so two mutually held arms retain their original
proportional recovery rule.

Yield-enabled arms perform a front-facing pick/place cycle: joints 1–3 are 0, −2.8, −2.8 rad,
while the wrist and fingers follow the reach cycle. Without yielding, `reach` is unchanged.
An advisory query uses a fixed work pose against robot 10's aged cone, so changing the target
cannot itself make the measured yield distance jump. The fixed pose is advisory only.
The watched pose first gates the approach: its x must be within 0.4 m of the cell centre
(0.85 m inward from the arm base), and its y must be below the arm's y. This prevents the
inner arm from reacting to the central crossing or the upper return leg. The gap must then
enter the configured yield distance; 2.5 seconds of proximity lets the arm finish work before
tucking. During that interval, the gap may grow by up to 0.4 m before the timer resets, avoiding
resets caused by gait and publication-age fluctuations. Missing poses or untrusted answers
reset the approach timer. Both cells run the same policy, with only their yield gaps differing.
The larger B gap starts the timer while the visitor approaches its lower corner; the A gap
waits until it is close enough to visibly stop. The tuck turns joint1 to ±2.8 rad, choosing
the sign from the facing direction so both arms swing away from the incoming visitor. Its other
turning joints are −2.8, −2.8, 0.3, 0, 0 rad; fingers are ±0.04 m. All are within joint limits.
The arm holds the tuck target for at least two seconds and resumes only when the watched base
has passed its y coordinate and the work-pose gap exceeds the trigger by 0.4 m (or the watched
robot has explicitly departed). Unknown gaps do not release a tuck. Missing advisory replies never authorize motion.

Changing targets discards the old motion permission for one tick. The new tuck or resume plan
must receive its own all-neighbour clearance answer before moving. Every joint, including a
retreating joint, remains subject to the ordinary rate limiter and `speed_scale`. There is no
escape override, central coordinator, change to caps, or change to cone construction.
A too-late trigger can deadlock; the configuration is verified by the host acceptance run below,
not claimed safe under arbitrary delays or altered geometry.

### Reproducing the host acceptance check

With fetched models, run:

```bash
cargo run --features bridge --example gap_probe
cargo run -p fore-figure8 --features bridge --example figure8_proof
cargo run -p fore-launch -- five viewer --simulate
```

`gap_probe` scans the humanoid's full gait through the gap against the actual tucked geometry
at 20, 40 and 60 ms ages. The original 0.8 m spacing cannot accommodate the busy reach cycle;
1.7 m also leaves room for both arms' tuck transitions. The final outward tuck itself fits at
0.8 m, but the busy arm-to-arm bound there is −0.158 m at 20 ms. At 1.7 m it is +0.089 m;
the humanoid's minimum tucked-gap bound is +0.623 m even at 60 ms. The probe reports both the busy arm-to-arm gap and
the humanoid's tucked-gap clearance, rather than treating spacing alone as a fit certificate.

`figure8_proof` uses the bridge's five real `Motion` controllers, per-robot twin snapshots and
seeded delayed network, with 10 ms control ticks and 20 ms publications. Wired transit is
0.2–0.6 ms; the humanoid's wireless transit is 4–12 ms, with clock lead/drift and publication
age included. The bridge simulation releases motion after a fixed 100 ms while states and
clock bounds arrive; it does not use the production startup barrier. All clocks
are passed in; there are no sleeps. It checks three full laps, reports each arm's tuck start,
completion and resume relative to the humanoid crossing y=0, and fails on an unmet target,
any continuous speed-zero hold over 10 s, or a claim/belief violation. A cell pass includes the
approach, gap and upper return while |x| ≥ 0.9 m; deadlock checks cover the entire route.
The report includes total and longest continuous stops, tuck counts per arm per lap, and
per-pass deadlock, claim and belief violation counts (plus whole-run totals). After a one-second
discovery window, every expected observer/neighbour pair must have a view no older than 100 ms
and actual claim checks: each arm hears its own cell partner and the humanoid, and the humanoid
hears all four arms (12 directed pairs). Acceptance requires at least 100 view entries and
1,000 per-link claim checks per pair. Missing observations fail acceptance, including when
all views or just one pair are withheld. Cap and belief uncertainties are reported separately
from certified passes; zero violations does not certify uncertain checks. A must have a
continuous stop of 1.5–4 seconds on every pass. B must remain at scale ≥0.99, with both arms
fully tucked 1–4 seconds before crossing y=0. Every arm must tuck exactly once per lap and
resume 2–6 seconds after passage. This is host evidence, not QNX timing evidence.

The bridge's demo now uses this controller path too. Generic wave scripts remain for isolated
claim-check tests; `--fault` deliberately advances the selected demo robot several capped steps
per tick, so it can violate the published rate assumptions.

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
    "cells": [ { "id": 0, "name": "CELL A", "x": -2.2, "y": 0, "w": 6.4, "d": 3.5 } ],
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
      { "id": 2, "seq": 417, "bounded": true, "age_ms": 3.1, "envelope_age_ms": 22.0, "envelope_seq": 416,
        "delay_ms": 0.4, "injected_ms": 0, "gap_mm": 212.5,
        "capsules": [ { "a": [0, 0, 0], "b": [0, 0, 0.14], "radius": 0.08 } ] } ] }
  ],
  "metrics": { "checked": 18230, "violations": 0, "unchecked": 0,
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
  produced every 20 ms. WebSocket frames remain 20 Hz.
  `age_ms` is the instantaneous age; `seq` identifies the currently held state.
  `envelope_seq` identifies the held state at the peak, whose geometry supplies `capsules`.
  `envelope_age_ms` is the largest age over the frame interval. The bridge includes the outgoing
  view immediately before replacement and the current view at the interval end, with drift.
  Live intervals start at the previous broadcast; recording intervals start at the previous
  retained frame, independently of live broadcasts. The first interval starts at bridge startup.
  `capsules` are the held state's cones grown to the interval's largest age, at the held pose
  associated with that peak. Equal peaks select the latest held pose. These are the largest
  cones the twin held, not a swept volume of every pose during the interval.
  Radii remain capped at 4 m for display; these capped pictures are not containment certificates.
  Empty capsules mean the current state or the state at the peak is unavailable.
  `bounded` is false and `envelope_age_ms` null if any interval age is unbounded or exceeds 10 s.
  `age_ms` is null only if the instantaneous age is unbounded or exceeds 10 s.
  Neighbours absent from the latest view are omitted; views expire after 1 s.
  Cone colours and peak-labelled panel ages use the envelope. Legacy frames lacking
  `envelope_age_ms` use `age_ms`, labelled instantaneous.
  `delay_ms` is null before the first ping. `gap_mm` remains the instantaneous golf lower
  separation bound between the viewer's latest state and its currently held neighbour cone,
  nonpositive when separation cannot be certified, null where unknown.
- `neighbors[].trajectory_cone` is optional display-only conditional flight for
  every viewer holding an airborne ballistic neighbour, not only target 22.
  `samples` are `[age_s,x,y,z,radius]`, rounded to 0.001, every 25 ms from the
  held state's current age through nominal ground contact. The last step is
  shortened to contact; `end` is `ground`, or `limit` at the 401-sample / 10 s cap.
  The bridge uses the same contact-free `Sample::sphere(t,t)` as projected
  clearance: drag-bounded centre and radius r + σp + σv·t + a_res·t²/2 plus
  integration error. This is conditional advice, not a certified extension of
  the published contact-free interval. It stops at contact: the passive bound
  may already apply before nominal landing, so a small landing disc would be
  misleading. Existing recordings can omit the field.
  The viewer lofts one translucent mesh per received prediction, reuses it on
  animation frames, and disables its raycast. Colour uses sample age plus
  prediction time on the existing age scale; the instantaneous cone stays
  separate. Each robot sees its own held prediction. Golf ground truth displays
  the target's labelled prediction, with no golfer fallback in the deaf take.

- `metrics`: `checked` counts cap link checks; `violations` counts failed mesh containment
  displacement certificates. There is no centre-line counter in new frames. `unchecked` counts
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

`--record FILE` writes gzip JSON lines: the WebSocket hello, then frames with envelopes covering
each recording interval.
Live and recorded frames share one schema. New hellos include
`claim_check: "golf_displacement"`, including `viewer/recordings/demo.jsonl.gz`. Its absence
identifies legacy capsule checks. Both readers retain support for the shared legacy test fixture
and ignore the historical `centre_line_violations` counter. Playback preserves the recorded
results; it does not recompute them with golf. `--record-hz N` retains at most N frames per second on
fixed beats (1–20, default 20), without slowing viewing or claim checks. The first frame is
retained; late frames advance to the next beat without duplicates. Ctrl-C or SIGTERM finishes
the gzip trailer before copying the file.

While recording, the bridge rounds display floats before broadcasting and writing: metres,
radians and speeds to three decimals; fields ending in `_ms` or `_mm` to one decimal; `t` and
`last_t` in seconds to four decimals (0.1 ms). Rounding is nearest, half away from zero. Integer
counts and IDs and the hello are unchanged. `worst_margin_mm` retains full floating-point
precision in both frames and recordings. Rounding never enters the claim checker. Recorded
counters are its original results; rounded pictures are not fresh containment certificates.

`--replay FILE` needs no models or robot network. It sends the stored hello with the additive
`recorded: true` flag, then exact stored frames using their timestamp differences. It loops with
the last frame held for the last sample interval (50 ms for one frame). Commands are refused
with `{"error":"recorded run"}`. The viewer disables the delay slider.

The page's `?replay=recordings/demo.jsonl.gz` fetches and decompresses the same file without a
bridge, with pause, seek and 0.5×/1×/2× speed. Both readers require increasing timestamps and
limit decoded files to 256 MiB. The committed demo should stay below about 6 MB gzip.
The default jobs demo has 3,130 frames at 20 Hz, spanning 156.437 seconds from the first
frame: 3,555,450 bytes gzip and 65,269,607 bytes decoded, with 3,131 lines including hello.
The retained figure-eight recording (`?recording=figure8`) has 3,109 frames over 155.4 seconds:
5,404,297 bytes gzip and 63,897,977 bytes decoded, with 3,110 lines including hello.
An optional sidecar replaces `.jsonl.gz` with `.captions.json` beside the recording. It is an
array of `{ "t": 0, "text": "…" }` entries with increasing times in seconds from the first frame.
Captions follow playback time, including pause, speed, seek and loop. Each lasts at most 12 s,
fading in its last second, or ends when the next starts. Missing sidecars do not stop playback.
The first-visit guide is dismissible and remembered locally; its button opens it again.
The viewer starts with published capsules in world coordinates. It fetches the URDF and every
visual and collision mesh from local `models/` or the pinned upstream sources. Pages excludes robot
assets. The WASM download uses an explicit gzip asset with byte progress and browser decompression.

`Robot.from_urdf` runs once per model on the main thread. Import is synchronous and briefly blocks
animation; steady-state pose updates remain synchronous with the frame's interpolated enclosures,
avoiding a worker round trip or a one-frame mismatch. The returned independent joint order is mapped
by name, converting revolute radians to degrees and prismatic metres to millimetres. Golf computes
mimic joints. Base translation is converted to millimetres and base yaw follows the short arc.
Missing joints, invalid values and golf limit errors retain capsules and show the failure reason.

Each instance owns a golf pose plus visual and collision Cinema models, loaded once. Golf exports
one part per link in the kinematic hierarchy. Cinema exposes its constituent bodies as occurrences
under the named link group. Setup resolves all of those paths; each receives that link's world
matrix through `Model.setPlacements`. Reusable packed buffers avoid geometry conversion during
playback. Unchanged inputs reuse the previous placements. The entire Cinema stage uses Z-up
millimetres; the floor, capsules and cones use a single metres-to-millimetres interop group.

Cinema owns geometry, picking, link outlines, camera and rendering. Its native Assembly panel lives
beside Fore's robot selector, outside the stage. Collision mode lists the collision models; visual
modes list the visual models. The 0–9 robot selection shortcuts do not invoke Cinema camera keys.
On phones the stage and controls occupy separate rows and the assembly tree follows the results.

The Geometry selector and V key offer Visual, Visual + claim overlay, Collision and Capsules.
The overlay contains translucent collision geometry, published golf enclosures and neighbour cones,
labelled “what the claim is checked against”. A failed import, assembly load or pose leaves that
robot's capsules available in every mode. Display geometry never enters the claim checker.
Caption, replay and live WebSocket paths share the same rendering code.

The Rust `viewer_placements` example emits full world matrices using the twin's pinned
`golf_simulation`. The Node comparison uses the shipped web WASM on five recorded frames.
[Viewer measurements](viewer-meshes.md) gives the result and browser measurements.
Both vendor packages come from the one DesignOnce revision in `scripts/build-viewer-vendor`.
The build downloads that revision's archive and writes only under `target/` and generated viewer
vendor paths. An optional local source checkout at the same revision is copied before building.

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
including nanoseconds, seconds and speed-times-age growth. A cap PASS requires containment in the cone
for the lower bound. A VIOLATION requires a failed containment certificate even in the cone for
the upper bound. A link between those bounds is counted as `cap_uncertain`, never a pass.
`cap_passed + cap_uncertain + violations = checked`.

Neither packet's transit time enters this check. A slower truth packet cannot enlarge its cone,
and a slower view packet cannot shrink it. A pass certifies containment at this sampled pose
under the clock-rate, speed-cap and golf geometry assumptions. It does not certify that
a neighbour used sufficient age. A violation means the displacement certificate failed. A conservative upper displacement
bound exceeding the growth budget does not by itself prove that geometry escaped.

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
pass. Everything between is uncertain, including a link slightly inside the instantaneous held cone.
This symmetric band prevents extra truth transit from turning a near-edge result into a
pass. Outside the transit assumption either classification can be wrong. Belief failures
can also come from broken caps or geometry; only with those assumptions established do they
show an understated age. An age over 10 s is treated as unbounded, with no belief test.
The cap check still runs for a held state with an unbounded belief age.

Both checks call golf's `displacement_bounds` between the believed held state and truth. For
link i the margin is `speed[i] × age − displacement_bound[i]`, converted from millimetres to
metres. The belief check uses `clock::seconds_up(age_ns)` and the same upward-rounded f64
multiplication as fored. A nonnegative margin certifies inclusion in the held geometry grown by
that budget. Equal source base poses and joint inputs along a link's ancestry prove zero
displacement. Mimic ancestors additionally require all source joint inputs to match. Rounded
placement equality alone is insufficient: small movements can disappear in placement arithmetic.
No spatial tolerance is added to pass a failure.

`checked`, `cap_passed`, `cap_uncertain`, `violations`,
`worst_margin_mm` and the failure table
refer to cap checks. They count link checks, not incidents. Worst margins use the upper elapsed-time
bound and retain full floating-point precision in metrics. Other displayed lengths are rounded.
A moving-capable link with identical inputs at zero elapsed time has an exact zero cap margin.
A stationary link is excluded from the worst margin unless its margin is negative. `belief_passed`,
`belief_violations` and `belief_uncertain` count the separate belief results. These are
observations of this sampled run, not a proof that the claim always holds.

## Jobs parcel demo

Run `cargo run -p fore-launch -- jobs start` on the QNX fleet and `cargo run -p fore-launch -- jobs viewer` on
its host, or `cargo run -p fore-launch -- jobs viewer --simulate` without QNX. `five` remains
unchanged for Tutorial Part 2, as does the two-arm `arms` layout.

Each cell has two fixed arms on a 1.10 m platform. The parcel is a 0.16 m cube.
Arm 1 picks at the front platform edge, places at the shared transfer spot, and
withdraws. Arm 2 contacts the parcel there and knocks it into a 0.75 m collection
tray beside the platform. The humanoid collects it and places it at the other
cell's arm-1 pick spot, then withdraws. Transfer is by placing, never hand to hand.
The platform has a narrow extension at its own height for the pick spot; no
separate lower hand-over ledge is needed. The collection tray is 0.35 m below it.
The fall is kinematic: the parcel first slides clear of the platform edge, then
follows a quadratic descent over the rest of an 0.8 s path. Arm 2's clearance
permission gates the path's progress. There is no dynamics or balancing simulation.

`jobs::base`, `pick`, `transfer`, `tray` and `stance` define the shared layout in
metres. Arm bases are (-2.7, 0), (-1.7, 0), (1.7, 0), (2.7, 0); second arms face
backwards. Each pair is 1 m apart. The courier uses an aisle at y = -1.6 and
turns in place in the aisle before approaching each spot from the front, facing
+Y. Turning and approach are separate job stages so the forearm does not sweep
through the pick ledge. Aisle travel turns toward the next leg and reuses the existing walking leg gait while retaining the carrying
arm pose. Gait joints settle at arrival before a hand-off. Its base height stays
at 0.754 m.
`cells::jobs` conservatively retains both subscriptions over the entire aisle and
both tray stances, so the proof requires all twelve directed pairs continuously.
Fixed arms still hear only their home-cell partner and the humanoid. Fixed reach
bounds remain disjoint across cells, checked when constructing the fleet.

### Contact verification and mounting

`src/environment.rs` builds the platforms, pick ledges, collection tables and parcel
as golf B-rep parts, using the job spot functions, parcel size and mounting height.
It uses the existing Cargo.toml DesignOnce revision, `9798e36b8a101e2a6dfa9b11adf74aa9f1098850`.
Each platform has a 400 mm square gripper recess around a 120 mm square transfer
support. The 60 mm wide pick cantilever keeps the parcel centre 15 mm behind its
front edge while clearing the humanoid forearm. The collection tray is a 40 mm
thick tabletop on a 100 mm square pedestal, leaving room for the feet. These
features replace the old solid viewer boxes. The jobs-only PARK pose is upright:
the former folded pose crossed the platform.

`cargo test -p fore-jobs --release --features bridge --test jobs_environment -- --nocapture`
queries the loaded robot collision CAD against these parts with `golf::clearance`.
It verifies every scripted arm waypoint, including REACH and READY, against its
own platform, ledge and tray,
with a **20 mm** minimum; the measured minimum is **29.343565 mm**, between the
right gripper finger and platform at transfer. The bolted base/platform interface
is checked separately as contact within 0.1 mm. Its supplied STL is an open
surface, so golf's placed bounds establish no penetration below the platform top
beyond that tolerance; a volume Boolean is unavailable for that mounting mesh.
A negative test verifies that the former PARK pose fails even after a clear pose
has established the broad-phase rejection distance.

Both humanoid stances and **every 10 ms control step of all three cycles** are
checked against every fixture. This includes turns, walking gait, approaches,
lifting, placement and retreat. The required margin is **5 mm**; the measured
minimum is **9.344515 mm**, at the left distal arm and pick ledge. The full route
check also runs as a host test in `demos/jobs/examples/jobs_proof.rs`. CAD bounds reject far
pairs; near pairs and reported minima use golf clearance queries in world space.
No manually placed viewer bounds serve as contact evidence.

The gripper/hand CAD meets the golf parcel at all ten contact waypoints (five per
cell); measured surface gaps round to **0.000000000 m**, below the allowed 5 mm.
All six resting parcel placements contact their support within **0.1 mm**, with
horizontal opposing faces. The maximum measured resting gap is 0.000045 mm and
intersection depth is 0.000034 mm, both below that tolerance.
This is kinematic contact verification, not a grasp-force or stability simulation.

`cargo run -p fore-jobs --example jobs_reach` remains a supplementary check of the job's FK
attachment point and joint limits. Its tolerance is 0.001 m. The arm
contact is `end_link`'s gripper origin; the humanoid contact is the distal tip
(0.138, -0.005, 0.025) in `left_elbow_yaw_link`, from the model's hand segment.
Both cells verify arm-1 pick, arm-1 transfer, arm-2 contact, humanoid tray pickup
and humanoid platform placement. Parcel-centre heights are 0.83 m and 1.18 m.
The humanoid never crouches.

`model::JOBS_PLATFORM_HEIGHT` is the single fixed mounting height. `JOBS_ARM`
participates in the model hash; floor-mounted and elevated arm models cannot be
confused. Golf placements, reconstructed capsules, viewer poses and claim checks
all use the loaded shape's height. Horizontal discovery reach and every speed
cap remain unchanged. Wire Pose is still planar. The FK implementation is also
compared with golf placements for both loaded models in the model tests.

### Distributed controllers and cargo

`jobs::Job` contains each robot's own state machine. Arm 1 reaches toward its pick
spot even without cargo; arm 2 parks until a transfer event. The humanoid acts on
a tray event. State changes require actual arrival, never a nominal waypoint
time. All target joints and planar movement pass through `Motion`'s existing
rate limiter. Prediction uses the same limiter. Every changed plan goes through
the all-neighbour twin query before movement. Untrusted or unanswered queries
hold motion. The production startup barrier remains enabled.

Arm 1 waits in a separate anticipatory REACH pose: its gripper origin is 52 mm
beyond the pick centre toward the aisle and 140 mm above it. This puts the arm
in the incoming carrier's way. A watched-humanoid advisory starts a 2 s timer
inside 1.40 m of the arm base (the nominal 1.25 m plus the 0.15 m slow-zone reserve). The humanoid's own clearance stops it short of
the placement stance before the arm turns to
READY, a sideways retreat that clears the spot; the humanoid's existing 0.15 m
restart hysteresis releases its stop. Neither advisory proximity nor its timer
authorizes movement: each changed target still needs the ordinary all-neighbour
clearance answer, including the retreat itself.

After hearing the humanoid's placement event, arm 1 requests PICK immediately,
even if the watch still says near. Its approach remains clearance-gated while
the humanoid steps away; a measurable arm hold is not guaranteed. It publishes
HeldArm only on actual arrival at contact, after the humanoid has stepped clear.
The watch resets only after observing the carrier outside 1.50 m. Missing advice
preserves the yield decision; arm 2 retains the upright PARK pose. No shared
scheduler, imposed humanoid dwell or speed-cap change is used. The clearance-gain
rule below permits retreat under the margin.

Only the holder or last depositor publishes the optional sequenced cargo event
in its STATE. A receiver accepts a newer event only from its stated owner. Each
hand-off advances the sequence; moving cargo advances it too. A previous owner
stops publishing as soon as it hears the newer event. The production controller
listens to the existing cell STATE multicast (home cell for arms, both for the
humanoid); it never consumes bridge truth. The host simulator delivers these
same events with its normal wired/wireless delays. Held cargo is attached to
the holder's actual FK contact after each limited step. Restart the whole fleet
together: cargo sequence persistence across individual restarts is not provided.

The [wire extension](wire.md#optional-box-event-32-bytes) keeps old non-cargo
packets byte-for-byte unchanged. Phase 2 is now named `Tray`; its numeric value
is unchanged. The bridge retains the newest valid owner cargo event from accepted
ground truth and includes it in viewer frames. Published twins alone cannot move
the displayed parcel. The hello carries golf tessellations of six fixtures and an
origin-centred parcel: `points` in metres and indexed `triangles`. Cinema's Three.js
interop draws these meshes without reconstructing boxes or duplicating dimensions.
The parcel group follows interpolated recorded cargo truth. The same CAD meshes
remain visible when robot assemblies fall back to capsules because WASM is absent.
Older `five` and `arms` layouts omit fixtures and cargo.

**The parcel, platforms and trays are not robot claim geometry or cones.** Cargo
motion does not change a robot's bounds, rate caps or clearance permission.
Environment clearances are verified **offline by the host tests above, not at
runtime**. The bridge constructs/tessellates CAD for display; neither controllers
nor the claim checker query the environment. The claim remains robot-to-robot.
Arm and humanoid environment acceptance checks every 10 ms control step across
all seeds, requiring 20 mm and 5 mm respectively. This does not certify continuous
time between samples or payload dynamics. Only each bolted base's contact with
its own platform is excluded; all other links are checked against all fixtures.

Arm carries, knocks, retreats and approaches use intermediate joint targets along
the PARK departure corridor. The breakpoints are each joint's saturation time
under the existing rate caps. Returning follows those breakpoints in reverse,
which avoids the different path produced by simply targeting PARK from the end.
REACH/READY turns preserve the lifted posture and vary only the base joint.
A blocked reach may select that sideways yield before it reaches its endpoint.
Intermediate targets advance within 0.1 mrad (under 0.1 mm at the arm's reach),
preventing a vanishing retreat gain from stalling just short of a midpoint. This
selects the next plan without snapping joints; final pick/place arrival is exact.
Every intermediate plan still passes the limiter and all-neighbour clearance gate.

The environment proof uses golf's BVH distance between placed surface meshes.
Robot collision links are STL triangles and the fixtures have planar CAD faces.
The pinned golf analytic refinement can escape a trimmed face: diagnostics found
an apparent zero distance where its mesh distance was 77.111 mm. Using golf's
mesh query avoids that false witness without exempting any robot surface.

### Jobs host acceptance

`cargo run -p fore-jobs --release --features bridge --example jobs_proof` advances deterministic
10 ms ticks with the real job controllers, Motion limiters and twin answers; no
sleeps. It requires three complete ordered cycles, all twelve phase transitions
per cycle, zero claim/belief violations and zero invalid/unchecked samples.
After one second of discovery every expected directed pair must remain present
with a view no older than 100 ms. Each pair must accumulate at least 100 views
and 1,000 link checks. A negative test removes all views or one pair and verifies
that acceptance fails. No robot may remain clearance-stopped longer than 15 s.
Intentional idle job waiting is not a clearance stop. Every cycle must finish
within 75 s. All six incoming hand-overs must finish, including the final A1
pick after the third placement. Picking before H steps back to y ≤ −1.30 m
fails acceptance. Every hand-over must include a continuous 1.5–4 s humanoid
clearance stop before placement, caused by the receiving arm. The default run
checks 20 seeds, three cycles each, with randomized 0–20 ms state delivery
(sampled ages around 10–30 ms,
covering the QNX 8–30 ms regime at the host's 10 ms control resolution) and
1% of frames delayed an additional 60 ms. Clock estimates and actual held-state
ages still flow through the real neighbour table; delayed stale packets are
handled by the normal sequence checks. `figure8_proof` uses the same stress
profile over five seeds and three laps each, plus the original normal-profile
run with its choreography timing assertions. Stress runs retain all safety,
coverage and liveness assertions; timing windows designed for the normal
network are reported rather than required under late frames. A positional argument changes the
number of seeds for either proof. Both print a per-seed summary.

The proof reports every hand-off's cycle-relative time, each robot's total and
longest speed-zero interval, the responsible neighbour (0 means startup), and
all four arm–humanoid minimum geometry gaps sampled every 10 ms. It checks the
box position at every tick, including the scripted descent, refusing any step
of 0.04 m or more. A missing or out-of-order hand-off fails acceptance; a run
that does not complete in 600 simulated seconds also fails. These are sampled
host-run results, not an assertion that every network schedule is deadlock-free.

Historical pre-fix seed 1 run (14 December 2026), retained for comparison.
This narrow timing profile passed while QNX later deadlocked; the multi-seed
results below supersede it. With 20.208–31.000 ms bounded view
ages: **PASS**, 3,188,416 link checks through the final A1 pick, zero claim/belief
violations, zero invalid or unchecked samples. Every directed pair contributes
9,059 views; checks against an arm contribute 181,160 link checks per pair and
checks against H contribute 434,784. No pair disappears after discovery.
Maximum parcel displacement is 0.023849 m per tick, including the descent.

| Cycle | Duration (s) | Longest clearance stop (s) | Minimum arm–humanoid gap (m) | Claim / belief violations |
|---|---:|---:|---:|---:|
| 1 | 62.16 | 3.36 | 0.150916 | 0 / 0 |
| 2 | 59.05 | 2.56 | 0.177767 | 0 / 0 |
| 3 | 58.77 | 2.40 | 0.177876 | 0 / 0 |

Every incoming delivery has its own report; the initial parcel already on A1's
spot is not counted as a humanoid delivery. A1's completed pick falls just after
the cycle boundary. Arm held time below counts only speed-zero answers naming H
between placement and pick; it excludes motion time and the earlier approach hold.

| Cycle | Receiving arm / H blocker | H longest continuous stop (s) | Arm held after placement (s) | Placement to pick (s) |
|---|---|---:|---:|---:|
| 1 | B1 (3) | 3.36 | 0.27 | 1.22 |
| 1 | A1 (1) | 2.36 | 0.27 | 1.21 |
| 2 | B1 (3) | 2.56 | 0.27 | 1.18 |
| 2 | A1 (1) | 2.36 | 0.25 | 1.21 |
| 3 | B1 (3) | 2.34 | 0.27 | 1.21 |
| 3 | A1 (1) | 2.40 | 0.29 | 1.20 |

Times below are seconds from each cycle's start. The initial parcel is already
on A1's pick spot; a cycle ends when H places it back there.

| Actual event | Cycle 1 | Cycle 2 | Cycle 3 |
|---|---:|---:|---:|
| A1 picks | 2.49 | 1.21 | 1.21 |
| A1 places at A2 spot | 6.12 | 4.84 | 4.84 |
| A2 contacts / knocks | 8.27 | 6.98 | 6.99 |
| Parcel lands in A tray | 9.07 | 7.78 | 7.79 |
| H picks from A tray | 15.43 | 13.01 | 13.01 |
| H places at B1 spot | 30.86 | 27.54 | 27.23 |
| B1 picks | 32.08 | 28.72 | 28.44 |
| B1 places at B2 spot | 35.71 | 32.35 | 32.07 |
| B2 contacts / knocks | 37.86 | 34.50 | 34.21 |
| Parcel lands in B tray | 38.66 | 35.30 | 35.01 |
| H picks from B tray | 43.89 | 40.54 | 40.37 |
| H places at A1 spot | 62.16 | 59.05 | 58.77 |

Speed-zero times below are total / longest continuous seconds. Startup accounts
for 0.10 s per robot in cycle 1. Other stops are A1 or B1 held by H, or H held by
the receiving arm. The remaining arms are permitted to move or waiting on their job.

| Robot | Cycle 1 | Cycle 2 | Cycle 3 |
|---|---:|---:|---:|
| A1 (1) | 1.66 / 0.10 | 2.38 / 1.05 | 1.83 / 0.07 |
| A2 (2) | 0.10 / 0.10 | 0.00 / 0.00 | 0.00 / 0.00 |
| B1 (3) | 3.31 / 1.83 | 1.93 / 0.07 | 1.77 / 0.05 |
| B2 (4) | 0.10 / 0.10 | 0.00 / 0.00 | 0.00 / 0.00 |
| H (10) | 5.82 / 3.36 | 4.92 / 2.56 | 4.74 / 2.40 |

| Geometry pair minimum (m) | Cycle 1 | Cycle 2 | Cycle 3 |
|---|---:|---:|---:|
| A1–H | 0.181245 | 0.185091 | 0.185538 |
| A2–H | 0.395284 | 0.395284 | 0.395284 |
| B1–H | 0.150916 | 0.177767 | 0.177876 |
| B2–H | 0.395284 | 0.395284 | 0.395284 |

Regression checks: the unchanged figure-eight proof completes three laps in
67.84, 65.74 and 66.08 s, with 3,513,664 claim checks, zero claim/belief violations,
zero invalid/unchecked samples and complete coverage. Host tests include the
three-cycle environment route test and the negative coverage tests.

The local Rust 1.99.1 / wasm32 build was attempted twice. The host's `9798e36`
revision builds golf_js but predates its `Robot` export. The existing viewer script's
`1edfa308` revision fails in `golf_bind/src/robot.rs`: `Vec<Vec<u8>>` is not in the
JavaScript argument type table and `unsendable` is an unknown class option. No
DesignOnce source or dependency pin was changed. The original viewer bindings
are retained. The browser check uses capsule robots with the **actual golf
fixture and parcel tessellations**, verifies platform recess triangles and heights,
and checks that missing/blocked WASM leaves the environment and cargo visible.
Screenshots show the parcel on its pick support, on the collection table, and
carried across the aisle. No JavaScript exceptions occur in this fallback check.


### Clearance-gain escape from mutual holds

The QNX jobs failure was a liveness failure: H's plan had 49.5 mm clearance,
while B1's retreat also fell below the 50 mm margin. Both controllers returned
zero forever even though the retreat increased clearance. Early advisory yield
makes the usual interaction smoother, but cannot guarantee timely retreat when
frames arrive late.

IPC version 8 uses reply bytes 44–47 for `retreat_gain_m` (f32). Endpoint gain
is only a candidate: permission requires a continuous corridor certificate against
every neighbour in the same snapshot. Unbounded ages, invalid geometry, missing
startup peers, failed queries and exhausted certification budgets refuse retreat.
Advisory watched queries always return zero gain.

The supported controller retreat changes **one joint**, with the base and other
joints fixed. The geometry helper also supports a pure straight translation (used
by the mutual-hold fixtures). Multiple changing joints and combined translation
and joint motion are refused. This covers the jobs arm's sideways yield without
pretending that interpolation of a general 200 ms plan is the limiter's trajectory.
When a reply enables retreat, `Motion` retains the queried corridor endpoint and
applies its ordinary rate limiter only toward that endpoint, holding the base
fixed. Later script/target changes cannot redirect that permission. Each rounded
single-joint limiter step remains within the certified corridor.

For each neighbour let `g0` be the current conservative gap and `g1` the endpoint
gap, both against its cone grown to **snapshot age + 40 ms plus clock drift**. Every neighbour
with either endpoint within SLOW_DOWN_M must have `g1 > g0`. The minimum such
gain sets the retreat speed, capped at one; no close neighbour means no retreat.
Every neighbour, including those distant at both endpoints, must also pass the
continuous check. Its threshold is `min(g0, SLOW_DOWN_M)`.

Parameterize the corridor by `u` from zero to one. Golf's model lever-arm speed
bounds, evaluated with the corridor's joint delta as rate, give a displacement
bound `L` metres per unit `u` for every point on every link enclosure. On an
interval `[a,b]`, query the midpoint gap and require
`gap((a+b)/2) - L*(b-a)/2 >= threshold`. Distance to a fixed cone is 1-Lipschitz
under bounded point displacement; taking the minimum over link pairs preserves
that bound. Thus every point in an accepted interval meets the threshold, not
only the sampled poses. Failed intervals are bisected, including the interval
starting at zero. `RETREAT_MAX_QUERIES` caps the entire request at 128 midpoint
queries shared across all neighbours; `RETREAT_MAX_DEPTH` caps subdivision depth
at 32 (a fixed stack of 33 intervals). Exhausting either limit immediately returns
zero retreat gain; the ordinary planned-clearance answer still applies. There is
no retry inside a query. Non-finite inputs/results, non-positive current gaps,
and zero-length corridors also refuse certification. A later controller sample
may retry against a fresh snapshot. Midpoints use f64 geometry; thresholds are the
existing downward-rounded f32 clearance values, displacement bounds round up,
and the final subtraction rounds down. No positive clearance tolerance is added.

The controller expires retreat permission if the next sample is more than
MAX_STEP_NS (20 ms) after the query's sample. A permitted step itself lasts at
most 20 ms, so snapshot age plus this future bound covers both the wait to execution and the
whole executed interval, including late wakes. The future span is rounded up
by `(1 + 200 ppm)/(1 - 200 ppm)`, including offset drift and clock-rate uncertainty. The simulation executes its
certified step immediately and uses the same conservative cone growth.

This certifies **no reduction below the current conservative gap** for a close
cone, with a strict gain at the corridor endpoint; it does not claim strictly
increasing clearance at every instant. Distant cones cannot enter the slow zone.
Each of two simultaneously retreating robots independently preserves its gap
floor against the other's aged, speed-cap-grown enclosure, which covers that
neighbour's simultaneous movement. An overlapping cone is now refused: preserving a negative lower bound does not
establish separation, and the extra retreat permission is optional. Refusal does
not establish that the physical robots collide, nor guarantee eventual recovery
from arbitrary overlapping states. The jobs proof checks recovery with continuing
fresh samples; a permanently overlapping or stale cone can correctly keep motion
stopped. The ordinary planned-clearance policy is unchanged and is not a swept
collision certificate. Independent cap/containment and environment checks remain.

The selected demo bridge loads that demo’s geometry; the launcher picks its binary from the
manifest. Figure8 defaults to `five`; jobs always loads elevated-arm models. Replay needs no
layout or geometry. This prevents a bridge silently discarding elevated-arm states as unknown.


### Historical early-yield acceptance (14 December 2026)

These results precede the clearance-route and visible-negotiation review fixes below.

The clearance-gain controller passes 20 jobs seeds, each through three complete
cycles and all six receiving-arm picks. All 12 directed observation pairs have
full coverage in every run; claim and belief violations, invalid samples and
unchecked samples are all zero. Longest hold includes startup and every robot,
including the final pick after cycle three. Every cycle is below 75 seconds;
no robot is clearance-stopped for more than 15 seconds.

State delivery is uniform over 0–20 ms, with independently selected 1% late
frames delayed another 60 ms. The 10 ms controller and 20 ms VIEW cadence
quantize the ages: this covers the QNX age regime at host tick resolution,
with reported VIEW ages starting around 20.2 ms and late views reaching 88.3 ms.
The regression separately fixes the mutual-hold gaps at 49.5 mm for H and
24 mm for the arm's retreat (current gap −57 mm), and checks that permitted
retreat steps open H's restart clearance. Thus early yield does not hide the
original under-margin failure from the tests.

| Jobs seed | Cycles | Longest hold (s) | Deadlocks | Claim / belief violations | Coverage |
|---|---:|---:|---:|---:|---:|
| 1 | 3 | 0.10 | 0 | 0 / 0 | 12/12 |
| 2 | 3 | 0.10 | 0 | 0 / 0 | 12/12 |
| 3 | 3 | 0.11 | 0 | 0 / 0 | 12/12 |
| 4 | 3 | 0.15 | 0 | 0 / 0 | 12/12 |
| 5 | 3 | 0.10 | 0 | 0 / 0 | 12/12 |
| 6 | 3 | 0.14 | 0 | 0 / 0 | 12/12 |
| 7 | 3 | 0.10 | 0 | 0 / 0 | 12/12 |
| 8 | 3 | 0.13 | 0 | 0 / 0 | 12/12 |
| 9 | 3 | 0.11 | 0 | 0 / 0 | 12/12 |
| 10 | 3 | 0.15 | 0 | 0 / 0 | 12/12 |
| 11 | 3 | 0.12 | 0 | 0 / 0 | 12/12 |
| 12 | 3 | 0.11 | 0 | 0 / 0 | 12/12 |
| 13 | 3 | 0.11 | 0 | 0 / 0 | 12/12 |
| 14 | 3 | 0.11 | 0 | 0 / 0 | 12/12 |
| 15 | 3 | 0.11 | 0 | 0 / 0 | 12/12 |
| 16 | 3 | 0.13 | 0 | 0 / 0 | 12/12 |
| 17 | 3 | 0.13 | 0 | 0 / 0 | 12/12 |
| 18 | 3 | 0.11 | 0 | 0 / 0 | 12/12 |
| 19 | 3 | 0.14 | 0 | 0 / 0 | 12/12 |
| 20 | 3 | 0.10 | 0 | 0 / 0 | 12/12 |

Figure-eight stress uses the same transport profile. Each seed completes three
laps, with full coverage and no invalid or unchecked samples. The normal-profile
baseline also passes its original choreography assertions (longest hold 1.73 s).

| Figure-eight seed | Laps | Longest hold (s) | Deadlocks | Claim / belief violations | Coverage |
|---|---:|---:|---:|---:|---:|
| 1 | 3 | 2.26 | 0 | 0 / 0 | 12/12 |
| 2 | 3 | 2.16 | 0 | 0 / 0 | 12/12 |
| 3 | 3 | 1.86 | 0 | 0 / 0 | 12/12 |
| 4 | 3 | 2.14 | 0 | 0 / 0 | 12/12 |
| 5 | 3 | 1.72 | 0 | 0 / 0 | 12/12 |

Verification passed:

- `cargo fmt --check`.
- `cargo clippy --all-targets -- -D warnings` and the same with `--features bridge`.
- `cargo test` and `cargo test --features bridge`.
- `cargo test --release --all-targets` and the same with `--features bridge`,
  including the three-cycle environment test, exact IPC bytes, allocator-free
  dual-pose queries, mutual hold, multiple-neighbour refusal and restart hysteresis.
- Jobs seeds 1–20, three cycles each, and figure-eight seeds 1–5, three laps each.
- `npm test --prefix viewer` (19 passed) and `python3 scripts/test-viewer-server.py`.

Reproduce the full suites with
`cargo run -p fore-jobs --release --features bridge --example jobs_proof -- 20` and
`cargo run -p fore-figure8 --release --features bridge --example figure8_proof -- 5`.
For independent jobs batches, an optional second argument is the first seed:
`jobs_proof 5 6` runs seeds 6–10. `figure8_proof` accepts the same optional
first-seed argument; the batch starting at seed 1 also runs the normal profile. The recorded jobs suite used batches 1–5,
6–10, 11–15 and 16–20. Environment clearance is checked at every 10 ms step
for every jobs seed; minimum humanoid/environment clearance was 9.344515 mm,
above the 5 mm requirement. Maximum parcel step was 23.849 mm per control tick.
These are host results; QNX execution was not repeated in this workspace.

The `jobs` demo requires restarting all five robots together. A lone holder restart can lose
the only published parcel state, and a lone A1 restart can reseed it. Parcel ownership is not
persisted; restart recovery would require a durable ownership protocol. Coordinated restart
is the supported demo operation.

### Historical endpoint-rule acceptance (14 December 2026)

All 20 delayed-network seeds complete three cycles and six receiving-arm picks.
Every hand-over has a continuous humanoid clearance stop between 1.5 and 4 s.
Every seed has zero deadlocks, zero claim/belief violations, zero invalid or
unchecked samples and all 12 directed observation pairs covered. The longest
speed-zero interval is 3.75 s; the minimum arm/fixture separation is 29.343565 mm
against the 20 mm requirement. Humanoid/fixture clearance is at least 9.344515 mm
against 5 mm. Both checks run at every 10 ms controller step, in all 20 seeds.

| Seed | Cycles | H stop min (s) | H stop max (s) | Longest zero (s) | Arm/fixture min (mm) |
|---:|---:|---:|---:|---:|---:|
| 1 | 3 | 2.08 | 2.16 | 2.16 | 29.343565 |
| 2 | 3 | 2.14 | 3.75 | 3.75 | 29.343565 |
| 3 | 3 | 2.12 | 2.22 | 2.22 | 29.343565 |
| 4 | 3 | 2.12 | 2.22 | 2.22 | 29.343565 |
| 5 | 3 | 2.12 | 2.20 | 2.20 | 29.343565 |
| 6 | 3 | 2.12 | 2.22 | 2.22 | 29.343565 |
| 7 | 3 | 2.14 | 2.28 | 2.28 | 29.343565 |
| 8 | 3 | 2.12 | 2.24 | 2.24 | 29.343565 |
| 9 | 3 | 2.04 | 2.20 | 2.20 | 29.343565 |
| 10 | 3 | 2.11 | 2.28 | 2.28 | 29.343565 |
| 11 | 3 | 2.08 | 2.24 | 2.24 | 29.343565 |
| 12 | 3 | 2.14 | 2.20 | 2.20 | 29.343565 |
| 13 | 3 | 2.12 | 2.26 | 2.26 | 29.343565 |
| 14 | 3 | 2.14 | 2.22 | 2.22 | 29.343565 |
| 15 | 3 | 2.10 | 2.75 | 2.75 | 29.343565 |
| 16 | 3 | 2.14 | 2.24 | 2.24 | 29.343565 |
| 17 | 3 | 2.14 | 2.20 | 2.20 | 29.343565 |
| 18 | 3 | 2.14 | 2.20 | 2.20 | 29.343565 |
| 19 | 3 | 2.12 | 2.18 | 2.18 | 29.343565 |
| 20 | 3 | 2.14 | 2.24 | 2.24 | 29.343565 |

Cycle times range from 67.86 to 71.84 s; the maximum parcel step is
23.841 mm per tick. The figure-eight normal-profile run and all five stress
seeds pass unchanged: stress longest holds are 2.26, 2.16, 1.86, 2.14 and 1.72 s,
with three laps, zero violations/deadlocks and full coverage in each run.

`jobs_proof` has `test = true`, so ordinary `cargo test --features bridge` runs
both the three-cycle environment acceptance and missing-coverage rejection tests.
The test profile uses optimization with debug assertions retained, because the
full CAD simulation is prohibitively slow without optimization. Directed route
checks and regressions cover preempting a blocked reach and continuing past a
retreat midpoint without snapping joints or relaxing final contact arrival.

Viewer picking tests cover both installed assemblies and capsule fallback using
real Three.js raycasts. The browser test checks CAD fixtures, carried cargo,
blocked-WASM fallback and the unchanged five layout. Native robot WASM is absent
in this checkout, so the browser run uses capsule fallback; the assembly branch
is covered at the unit-test renderer boundary. Carry and reload waits use
observable scene state instead of fixed 12 s and 6 s delays.

Final verification passed: `cargo fmt --check`; clippy for both feature sets with
`--all-targets -- -D warnings`; ordinary `cargo test` and
`cargo test --features bridge`; all 20 jobs seeds; the normal figure-eight run
and five stress seeds; all 21 viewer unit tests; the jobs browser regression;
and `python3 scripts/test-viewer-server.py`. No QNX/VM run was performed.

### Continuous retreat review (14 December 2026)

The endpoint-only permission above has been replaced by the corridor certificate.
Regressions exercise the actual `Motion` limiter with the review's 5 mm spheres:
a 20 mm initial spacing and a target beyond the other sphere give a 10 mm
endpoint gain, but the first 2 mm approach is now refused. Two controllers can
retreat simultaneously without decreasing their separation. The original QNX
49.5 mm / −57 mm mutual-hold fixture still resolves. Additional tests bind the
permission to its corridor and expiry, reject conflicting neighbours/unbounded
ages, and retain hand-over stop, pick-position and observation-coverage boundaries.

The yield advisory includes a 0.15 m slow-zone reserve around its nominal 1.25 m
trigger. Otherwise a safely stopped courier can remain just outside the advisory
threshold forever, without the arm ever requesting a retreat. A regression uses
that stopped position and retains the full two-second advisory dwell.

The proof records receiving-arm clearance holds after placement but does not
require a 0.10 s hold: some valid hand-overs have none. It still requires the
humanoid's continuous 1.5–4 s stop before placement and checks the actual arm pick
occurs only after H steps to y <= −1.30 m. The README now states these checks
without claiming the removed arm-hold requirement.

The final 20-seed proof completes three cycles and six hand-overs per seed,
with zero deadlocks, claim/belief violations, invalid or unchecked samples and
12/12 directed pairs covered. Minimum arm/fixture clearance is 29.343565 mm;
minimum humanoid/fixture clearance is 9.344515 mm. All hand-over stops meet
1.5–4 s; the longest zero-speed interval across the suite is 2.26 s.

| Seed | H stop min–max (s) | Arm hold min–max after placement (s) | Deadlocks |
|---:|---:|---:|---:|
| 1 | 1.82–1.90 | 0.00–0.01 | 0 |
| 2 | 1.82–1.94 | 0.00–0.01 | 0 |
| 3 | 1.78–2.26 | 0.00–0.01 | 0 |
| 4 | 1.68–1.86 | 0.00–0.01 | 0 |
| 5 | 1.64–1.88 | 0.00–0.01 | 0 |
| 6 | 1.80–1.90 | 0.00–0.01 | 0 |
| 7 | 1.84–1.88 | 0.00–0.01 | 0 |
| 8 | 1.80–1.94 | 0.00–0.01 | 0 |
| 9 | 1.80–1.98 | 0.00–0.01 | 0 |
| 10 | 1.74–1.86 | 0.00–0.01 | 0 |
| 11 | 1.74–1.94 | 0.00–0.01 | 0 |
| 12 | 1.78–1.92 | 0.00–0.01 | 0 |
| 13 | 1.80–1.84 | 0.00–0.03 | 0 |
| 14 | 1.82–1.86 | 0.00–0.01 | 0 |
| 15 | 1.78–1.86 | 0.00–0.01 | 0 |
| 16 | 1.75–1.84 | 0.00–0.01 | 0 |
| 17 | 1.78–1.86 | 0.00–0.01 | 0 |
| 18 | 1.76–1.92 | 0.00–0.01 | 0 |
| 19 | 1.80–1.98 | 0.00–0.01 | 0 |
| 20 | 1.78–1.94 | 0.00–0.01 | 0 |

The normal figure-eight profile and stress seeds 1–5 complete three laps with
zero deadlocks or claim/belief violations and full coverage. Stress longest
holds are 2.05, 2.00, 1.70, 1.96, 1.96 s respectively.

Final verification: fmt; clippy with `--all-targets -- -D warnings`, with and
without `bridge`; tests with and without `bridge`; all 20 jobs seeds; the normal
figure-eight profile and five stress seeds; 22 viewer unit tests; the viewer
server tests; and the jobs browser regression (capsule fallback, no browser
exceptions). That host verification did not include a QNX run. The subsequent
[hosted jobs recording](measurements.md#hosted-jobs-recording-14-december-2026)
now captures the current code with updated event times and captions.

### Deadline-bounded retreat certification (14 December 2026)

The old search was finite, but its 4,096-midpoint **per-neighbour** limit was not
sized for the controller's 5 ms IPC deadline. A near-tangent start can consume
that entire allowance: endpoint gain does not imply a useful clearance slope
near the current pose. This is a reproducible deadline overrun, rather than
proof of an infinite loop. The QNX report does not contain the complete query
input or a stack trace, so the host fixtures below reproduce the failure class,
not a claimed byte-for-byte reconstruction of that QNX request.

Two exact inputs captured from the original jobs seed 1 are now regressions in
`bounds::golf_tests`. Both use the pinned URDF models and jobs arm mount:

- Arm/arm: current base `(-1.7, 0, pi)`, joints
  `[-0.1693284, -2.0409372, -0.7837739, -0.9230772, -0.4774527, 1.6541651, 0.04, -0.04]`;
  endpoint changes joint index 1 to `-1.8409374`. Neighbour base `(-2.7, 0, 0)`,
  joints `[-0.23873724, -0.23873724, -0.23873724, 0.1118841, -0.1395662, -0.23873724, 0.04, -0.04]`.
  Cone age including future allowance is `0.060790084` s; gaps are
  `-0.051078375` and `-0.027822796` m, with displacement bound
  `0.1932629901152079` m per unit corridor parameter. At `u=0.001`, clearance
  has improved by only `0.0000002192` m. The original 4,096 queries took about
  26 ms in the release build.
- B1/humanoid at the first hand-over: arm base `(1.7, 0, 0)`, joints
  `[-1.6099274, -2.3790982, -2.128954, 0.1118841, -0.1395662, -1.7622308, 0.04, -0.04]`;
  endpoint changes joint index 0 to `-1.4099276`. Humanoid base
  `(1.85, -1.2303562, pi/2)`, joints
  `[0, 0, -0.12285813, 0.46818337, 0, 0, 0, 0, 0.12285813, 0, 0, 0, 0, -1.6279109, 0.1488712, 0.3876595, 0.6630362, 1.0589983, 0, 0, 0, 0, 0]`.
  Cone age including future allowance is `0.07566847` s; gaps are
  `-0.42266566` and `-0.3865287` m. The original 4,096 queries took 55.8 ms.

Both overlapping fixtures now refuse before any midpoint query. The arm/arm
fixture with a younger 40 ms cone has positive initial clearance but still
exhausts the new 128-query limit and refuses. Synthetic flat bounds exercise
query exhaustion independently of depth exhaustion; additional cases cover
coincident geometry, a zero-length corridor, zero/negative thresholds, NaN,
infinity and a non-shrinking clearance. No geometric tolerance was relaxed.

The measured original arm/humanoid cost was about 13.6 us per midpoint including
pose construction. Budget sizing allows 25 us per midpoint: 128 costs 3.2 ms,
leaving 1.8 ms of the 5 ms deadline for fixed work and IPC. This is a host-based
engineering budget, not a measured QNX worst-case execution-time guarantee.
The depth limit of 32 also stops repeated subdivision at an unresolved start
endpoint. Work cannot reset between neighbours, and the subdivision stack holds
at most 33 intervals. Exhaustion leaves retreat gain zero and returns promptly;
it neither retries nor relaxes the clearance floor.

Refusing overlapping cones is conservative: a negative lower bound cannot prove
separation. It can also remove a previous escape, so bounded work alone was not
a sufficient liveness fix. With the previous courier stopping gap, seed 3's
hand-over stop grew to 4.7 s. The jobs courier now reserves another 100 mm on its
incoming placement approach (`Stage::Place`, before y = -1.10 m): stop at 150 mm,
restart at 250 mm, retaining the ordinary 100 mm speed ramp. Once past that
approach it uses the ordinary 50/150 mm policy for placement and withdrawal.
The arm's two-second advisory dwell, targets, speed limits, all-neighbour checks
and certified retreat requirements remain in force. The extra stand-off only
reduces permission; it never grants motion refused by the ordinary clearance
policy. It leaves room for the arm to move when fresh cones separate after a
refusal, without adding a fixed-time bypass or assuming a neighbour has stopped.

`local::QUERY_TIMEOUT` is now shared by fore-robot and host deadline accounting.
The simulator measures every motion query and advisory query separately with a
monotonic wall clock, including its pose preparation and snapshot work, and
records request count, worst duration, missed deadlines, maximum midpoint count,
maximum depth, exhausted budgets and overlap refusals. Both proofs fail if even
one query exceeds 5 ms, independently of their safety and liveness assertions.
A regression inserts a query one nanosecond beyond that deadline and verifies
failure. Host measurements exclude IPC transport and QNX scheduling; the QNX
client still enforces its real end-to-end 5 ms timeout.

Final release validation used `cargo build --release --features bridge --example
jobs_proof --example figure8_proof`, then jobs batches `5 1`, `5 6`, `5 11`,
`5 16` pinned with `taskset -c` to CPUs 8, 10, 12, 14 respectively, and
`figure8_proof 5` on CPU 16. Browser tests and builds were finished before these
runs. Earlier runs concurrent with browser testing correctly failed the deadline
check, including an 11.131 ms figure-eight query; those runs are not passes.

All 20 final jobs seeds complete three cycles and six hand-overs, with zero
deadlocks, claim/belief violations, invalid/unchecked samples or missed deadlines,
and 12/12 directed pairs covered. Every query uses at most 128 midpoints and
depth 32. Minimum arm/fixture and humanoid/fixture clearances are 29.343565 mm
and 9.344515 mm respectively. The longest hand-over stop is 2.40 s, within the
unchanged 1.5–4 s window.

| Jobs seed | H stop min–max (s) | Worst query (ms) | Requests |
|---:|---:|---:|---:|
| 1 | 2.06–2.16 | 1.924 | 317,025 |
| 2 | 2.04–2.16 | 1.911 | 317,115 |
| 3 | 1.96–2.40 | 2.252 | 317,400 |
| 4 | 2.04–2.16 | 1.916 | 317,160 |
| 5 | 1.98–2.14 | 1.921 | 316,965 |
| 6 | 2.08–2.18 | 1.925 | 317,415 |
| 7 | 2.10–2.18 | 1.914 | 317,055 |
| 8 | 2.08–2.12 | 1.914 | 317,355 |
| 9 | 1.96–2.16 | 1.925 | 316,935 |
| 10 | 2.04–2.18 | 1.920 | 317,355 |
| 11 | 2.10–2.18 | 1.947 | 317,970 |
| 12 | 2.08–2.18 | 1.920 | 317,025 |
| 13 | 2.05–2.20 | 1.957 | 317,430 |
| 14 | 2.02–2.20 | 1.925 | 317,475 |
| 15 | 2.03–2.20 | 1.921 | 316,905 |
| 16 | 2.04–2.14 | 1.907 | 316,905 |
| 17 | 2.08–2.28 | 1.904 | 317,205 |
| 18 | 2.06–2.10 | 1.946 | 316,470 |
| 19 | 2.10–2.18 | 1.922 | 316,980 |
| 20 | 2.08–2.10 | 1.906 | 317,100 |

The normal figure-eight run and stress seeds 1–5 each complete three laps, with
zero deadlocks, claim/belief violations, invalid/unchecked samples or deadline
misses, full coverage, and the same maximum midpoint count and depth.

| Figure-eight profile / seed | Longest hold (s) | Worst query (ms) | Requests |
|---|---:|---:|---:|
| Normal / 1 | 1.81 | 1.886 | 199,670 |
| Stress / 1 | 2.41 | 1.878 | 200,940 |
| Stress / 2 | 2.39 | 1.889 | 200,080 |
| Stress / 3 | 2.30 | 2.040 | 199,970 |
| Stress / 4 | 2.42 | 1.883 | 200,370 |
| Stress / 5 | 2.31 | 1.900 | 199,830 |

Across both suites: 7,544,105 timed requests, 2,220 exhausted-budget refusals and 33,529 overlap refusals. Worst measured queries were 2.252025 ms for jobs and 2.040328 ms for figure-eight.

Verification also passed `cargo fmt --check`, clippy `--all-targets -- -D warnings`
with and without `bridge`, `cargo test` with and without `bridge` (including the
three-cycle jobs acceptance test), all 22 viewer unit tests, the two viewer-server
tests and the jobs browser regression with capsule fallback and no browser
exceptions. Existing ignored tests remain ignored. That host verification did not
include a QNX run; the subsequent [hosted jobs recording](measurements.md#hosted-jobs-recording-14-december-2026)
captures the deadline-bounded code on two QNX nodes.

## Ballistic cones (round 1)

The claim remains **"a robot is always inside the space its neighbors think it could be in"**.
Arms and walkers retain their existing speed-cap geometry and identities. `Model::GolfBall`
selects a second motion model. `ballistic::shape()` builds a golf_simulation robot from the
embedded sphere URDF: diameter 42.67 mm, no joints, world position supplied in three dimensions.
There is no golfer, swing, dodge policy or golf scene in this round.

For a sample `(p0,v0)`, the current model solves `p'=v`,
`v'=g-k ||v|| v` with a known quadratic drag coefficient. Truth may additionally
have residual acceleration of norm at most `a_max`. The centre is computed by
bounded numerical integration, with its error added to the radius. The original
vacuum model is superseded; see the drag proof below.

The model constants are deterministic simulation assumptions: position error
5 mm, velocity error 0.05 m/s, residual acceleration 0.2 m/s², gravity
`(0,0,-9.80665)` m/s², radius 21.335 mm and fallback speed 40 m/s.
The current identity is SHA-256 over `fore-ballistic-v3-drag\0`, the legacy
geometry digest, pinned simulation revision, then the little-endian f64 values
radius, sigma_p, sigma_v, a_max, gravity x/y/z, fallback speed, drag coefficient
and integration step. Only the embedded sphere geometry and exact sizes/limits
may use this model. Its wire model tag remains 2 and STATE version remains 3;
the changed digest rejects old model semantics.

### Age uncertainty and contacts

An upper age bound is insufficient to place a moving sphere at one exact age: it might already
have passed the true ball. `Sample::sphere(lo,hi)` encloses all ages in the interval. During
free flight it uses the nominal centre at the midpoint and adds
`(||v0|| + ||g||*hi)*(hi-lo)/2` to the error radius at `hi`. This bounds nominal centre travel
by integrating its speed. Ordinary receiver clearance and the bridge belief check use `[0,age]`.
Projection uses `[future_lo, age + future_hi]`, with clock drift included. Thus the bound follows
flight without mistaking an age upper bound for an exact age. Numeric operations include outward
rounding allowances; non-finite bounds refuse the query.

An impulse/contact violates the bounded-acceleration premise. Every ball sample therefore also
publishes `free_until`, a guaranteed contact-free duration measured from that sample, and a
`contact` flag. Zero duration or a contact sample selects fallback. If **any** age in the queried
interval exceeds that duration, use a sphere at the old sampled position of radius
`r_body + sigma_p + 40 m/s * hi`. The simulator must enforce this global centre speed cap,
including after impulses, and cannot teleport the ball. At a bounce/hit publish a new sample
with `contact=true`, then a newer free-flight estimate when valid. Ordinary STATE sequences
reject delayed/duplicate packets; no separate contact sequence is needed.

Crucially, publishing a contact flag alone cannot repair an old, already delivered flight promise:
the contact packet can be lost. Round 2 must certify `free_until` no later than the earliest
possible contact (or publish zero when it cannot). Receivers expire the promise independently of
packet delivery and retain the fallback indefinitely during silence. An unexpected earlier
contact is a model violation, explicitly detected by the bridge when truth reports it. This
contract is a simulation assumption, not a guarantee that arbitrary real-world impacts can be
predicted. No finite narrow ballistic tube can contain an arbitrary unannounced impulse.

The bridge reconstructs the ball's three-dimensional state through the same `positioned_state`
path as ingestion. Its cap check compares the true centre to the held model's sphere at elapsed
sample time, with a clock-rate uncertainty band; its belief check uses the receiver's interval
sphere. Speed-cap checks are unchanged. Tests inject extra lateral acceleration and verify that
the World records a cap violation, rather than treating a failed check as missing geometry.

### Forward-projected controller API

Round 2 can use the in-process API `Snapshot::projected_clearance(own_robot, poses, work)`.
Prepare `TimedPose { offset_ns, geometry: &OwnedState }` entries with `Shape::positioned`:
first offset zero, strictly increasing times, last at most 1.5 s, at least two and at most
129 poses. The authoritative snapshot must come from the neighbour table at the start of the
plan; readiness/expected-peer checks still apply. `Sample::state(&ball_shape, cell)` creates
ball STATEs; use `Shape::positioned_state` or the ordinary ingest worker to reconstruct them.
`fored` now registers the embedded ball alongside the arm and humanoid.

The controller must execute linear interpolation of the supplied base x/y/yaw and joints
between consecutive poses. Golf's `speed_bounds_with`, with each corridor delta as a rate,
bounds all enclosure-point travel over the whole segment, including simultaneous base and joint
motion. At each segment's start, compute clearance to the neighbour's cone covering that whole
future age interval, then subtract the entire own-point travel bound. A positive lower gap
certifies separation everywhere in the segment by the distance function's Lipschitz property.
This conservative whole-segment certificate avoids an unjustified dense-sampling heuristic.
Smaller segments can improve the answer; the query never silently resamples or retries.
For speed-cap neighbours the existing golf gap computation simply uses the larger future age.
Ball neighbours use the flight interval sphere. Every held neighbour participates.

`ProjectedWork` reports query count, exhaustion and wall time. The request shares a limit of
128 geometry queries across **all** segments and neighbours. Invalid paths, model mismatches,
missing geometry, unbounded clocks, unlisted publishers, non-finite arithmetic and exhausted
work return `Answer::Untrusted`; no positive permission survives partial work. A 4 ms wall-time
guard is checked before geometry work and before returning the answer, reserving 1 ms of the
existing 5 ms host deadline. An individual geometry operation is not preemptible; the external
controller must still enforce its deadline. `Measured.gap_m > 0` means the certified tube is
separated; a nonpositive result does not assert a physical collision. `NoNeighbours` is still
only absence of heard neighbours, not discovery readiness.

The two-process IPC now exposes projection in version 9. `Request::project` installs
one candidate with 2–65 `local::Waypoint` entries; `Client::query` uses the same native
QNX message path or host Unix socket as ordinary clearance. The daemon applies its
ordinary expected-peer readiness checks, reconstructs geometry outside the neighbour
lock, and calls the same projection implementation. Geometry reconstruction shares
the 4 ms deadline with the bounded queries. See `docs/wire.md` for exact fields.
The path uses absolute `sampled_ns + offset_ns` timestamps. Its first segment is a
hold at the sampled pose; the daemon trims only elapsed hold time when anchoring to
its snapshot. Expired holds fail closed. The controller must reject a late reply
and enforce its own gait and joint limits; a projected answer never bypasses them.

A ball publisher can use `fored --model golf-ball` with the usual id, cell, fleet and socket
options and a `--config` containing the intrinsic ball model. The golf controller publishes `Sample::state` on the bus with
position and velocity sampled together. It cannot reuse an arm/walker motion script.

Projection certifies clearance, not actuator feasibility: each controller still enforces its
own model's rate caps. Waypoint offsets refer to `Snapshot::at_ns`, not to reply receipt.
Include an initial hold covering computation/dispatch latency, follow the certified absolute
timetable and reject an answer received too late; shifting the whole plan later needs a new
query. The in-process API timing excludes waypoint reconstruction and IPC transport; the
v9 IPC timing test includes both.

## Fore scene: original contact horizon prerequisite

The scene is not implemented yet. Local projection is available through v9 IPC, but
using the round-1 contact model unchanged presents a certification problem that must
be resolved before claiming a successful dodge.

A concrete probe uses a ball at `(0,0,0.05)` m with velocity `(13,0,7)` m/s:
14.765 m/s at 28.301 degrees. A stationary target at x=16.5 m meets the nominal
trajectory at 1.269 s, z=1.036 m; nominal ground contact is at about 1.435 s.
The probe expires the guaranteed flight interval at 1.2 s, before the possible
encounter, and checks 1.5 s trajectories for staying and stepping left/right at
0.5 m/s. It includes a 25 ms initial hold. All three are refused by the unchanged
projection implementation. This probe is a regression for conservative refusal,
not the requested 20-seed scene acceptance proof.

At horizon expiry the round-1 fallback sphere has radius
`0.021335 + 0.005 + 40*1.5 = 60.026335 m`, centred on the sampled ball position.
The target can travel at most 0.75 m over that horizon. No such sidestep at the
requested 12–18 m separation escapes that sphere. This is not a geometry budget
failure and cannot be fixed by increasing sample density. A contact flag arriving
later does not repair a previously issued flight promise or certify this horizon.
Ground contact creates the same issue when it enters the moving horizon.

The passive-contact extension below now supplies a separately hash-bound reachable
set and proof. It retains the 40 m/s fallback for unknown contacts. The current
parameter sweep still refuses every tested escape; see `docs/measurements.md`.
Do not extend `free_until` past possible contact just to obtain a clear result,
reduce `a_max`, or treat refusal as permission to move.

### Passive post-contact extension and precision repair

The passive extension originally bound `fore-ballistic-v2-passive\0`; the current
drag identity supersedes it. Existing nonnegative
`free_until` samples keep their old meaning, including unknown-contact expiry and
contact-flag fallback. `Sample::with_passive_contacts_after(c)` encodes a stronger
contract as negative `free_until` (including IEEE negative zero): contact-free
through `c = abs(free_until)`, then only world-frame non-energy-increasing impacts.
The wire layout stays v3; the changed model digest prevents an old receiver from
accepting the new semantics. Receivers must not normalize the duration's sign.

This contract is stronger than a contacting robot obeying its own cone. A wall
moving toward a stationary ball at speed `u` can launch it at `2u` in an elastic
impact, even if the wall obeys its speed cap. Powered bodies, unknown external
contacts, and the club strike therefore require the existing fallback **before**
they can happen, until a fresh post-strike sample is received. Here passivity means nonincreasing **centre speed**, not merely conservation of
total translational-plus-rotational energy. The simulated ball is treated as a
point mass for this contract: spin cannot transfer stored rotational energy into
translation at impact. Ground restitution must be at most one, with no active
energy injection. A resting
observation uses `Sample::resting`: zero velocity and contact/fallback set. It is
reported by `is_resting()` and does not promise that a future strike cannot occur.

Let `s = ||v0|| + sigma_v` and `G = ||g|| + a_max`. Integration between contacts,
combined with nonincreasing speed at every passive impulse, proves
`||v(t)|| <= V(t) = s + G*t`, including arbitrarily many passive impacts. A speed
bound **at impact alone** cannot bound later travel under gravity: acceleration
continues after contact. We integrate `V` over that travel instead.

At the earliest possible contact time `c`, the original ballistic sphere contains
the true body. For any later time `t`, its centre travels at most
`D(c,t) = s*(t-c) + G*(t-c)*(t+c)/2`. Thus that sphere grown by `D` encloses all
later trajectories. This includes the union over every possible first-contact
time: motion before that first contact also obeys `V`, and every subsequent impact
preserves it. It needs no sampling of contact time or bound on contact count.
For an age interval crossing `c`, first enclose ballistic ages `[min(lo,c),c]`,
then grow by `D(c,hi)`. For intervals wholly after `c`, the centre is fixed and
the radius is monotone. The ordinary free-flight formula remains before `c`.
The 64-operation floating-point guard includes input position, velocity travel,
gravity travel and the grown radius, not merely the final cancelled coordinates.
Nonfinite arithmetic refuses certification.

The bridge uses the same post-contact sphere for containment and additionally
checks observed velocity against `V(hi)`. This catches a large energy-adding
impulse immediately, even before a displacement becomes visible. This is a
necessary contract check, not a measurement of every individual impact: a small
energy gain within accumulated acceleration slack may not be distinguishable
from allowed acceleration using two samples. Clock bands that cross the contact
boundary remain uncertain on the lower cap bound, never an asserted pass.
Twenty deterministic bounce seeds exercise contact containment at exact and
uncertain ages; a separate test injects an energy-adding contact.

Projected clearance now constructs the bounded ball at its predicted centre and
calls Golf's certified `RobotState::clearance`, growing its nominal collision
sphere by the reachability uncertainty. This retains Golf's accumulated placement
and kinematic error allowance, including large intermediate translations that
cancel in final coordinates. The copied `tests/review_precision.rs` regression
uses fixed translations `+1e16,+0.1,-1e16`; it now refuses separation. No allowance
based only on final coordinates can fix that case. The former duplicate local
segment-distance and rounding calculation has been removed. The shared named
`PROJECTED_HORIZON_NS` documents the 1.5 s controller/IPC work limit.


### Drag, receiver-only contact exclusion, and the retreat limit

The December 14 follow-up accepts changes 1 and 3, rejects change 2 as stated,
and does not extend the retreat permission to overlapping projected cones.
These were core model changes and feasibility measurements at that stage. The
subsequent short-portion scene and acceptance proof are described below.

**Receiver-only first-contact induction.** Suppose the receiver follows its
queried continuous plan, and consider the first time that ball touches it.
Before that time, excluding receiver contact changes no possible ball dynamics.
Ground and all other bodies still constrain the contact-free duration. If every
receiver pose is separated from this conditional reachable envelope, a first
contact would both belong to and be outside that envelope, a contradiction.
This also works after a ground contact when the post-contact envelope covers
all allowed dynamics except contact with the receiver. It does not establish
unconditional containment for observers, the bridge, or a different plan.

`Snapshot::projected_clearance_above_ground` implements this scoped query for
a known ground-only environment. Its caller must establish complete membership
and that the horizontal plane is the only unlisted obstacle. It is not enabled
by default in the daemon: an IPC client cannot assert the environment contract.
The helper checks the contact-free ball against ground interval enclosures and
all OTHER robots' cap-grown geometry, with 32 bounded subdivisions. Other ball
models prevent extension. It excludes only the named receiver, only inside this
query, and never modifies the original snapshot, wire state, ordinary query or
bridge claim check. Unknown/contact samples retain fallback. The original
published contact-free promise must cover the entire age up to the start of
the plan: checking future poses cannot exclude an earlier receiver contact.
Shared geometry work stays at 128 queries and the 4 ms guard includes contact
analysis. Failure, unknown geometry/ages, missing membership or exhaustion is
fail-closed. Negative answers carry zero retreat gain. A positive answer is a
conditional separation proof for that whole plan, not a replacement belief.

**Moving impacts: rejected one-time allowance.** One elastic impact against a
body moving no faster than `u` increases centre speed by at most `2u`. Two
impacts can increase it by `4u`. For example, start at +10 m/s, reflect from a
wall moving at -0.5 m/s to -11 m/s, then from a wall moving at +0.5 m/s to
+12 m/s. Put the walls close enough for both impacts within 2 ms. The proposed
bound is only `10 + (9.80665+0.2)*0.002 + 1 = 11.020014 m/s`.
Both walls respect their cap; no spin transfer is needed. Arbitrarily many
impacts defeat a single `2u_max` allowance. A sound replacement needs a certified
contact count `N(t)` and `2 sum(u_i)`, or fallback at the first possible moving
contact. Taking a maximum over link caps alone supplies neither contact count
nor total injected energy. The implementation retains the stronger passive
contract (nonincreasing world-frame centre speed at every impact), and retains
fallback for powered/unknown impacts, including the club strike until a fresh
post-strike sample. No moving-body broadening was silently adopted. Spin to
translation remains excluded from the passive contract.

**Known drag and bounded integration.** The acceleration model uses
`k = rho Cd A / (2m) = 1.225 * 0.25 * 1.43e-3 / (2 * 0.0459)`, approximately
0.00477056 per metre. At 14 m/s its drag acceleration is about 0.935 m/s².
The equation is the [NASA drag equation](https://www.nasa.gov/aeronautics/aeronautics-stem/bga/drag-equation/).
Mass, Cd and area are the supplied scene assumptions; density 1.225 kg/m³ is
our still-air model assumption. The residual 0.2 m/s² is the requested simulated
bound on coefficient error, wind and spin together, not a published measurement
or universal real-ball bound. [NASA's sphere discussion](https://www1.grc.nasa.gov/beginners-guide-to-aeronautics/drag-of-a-sphere/)
explains that Cd varies with Reynolds number; a real ball requires calibration.
For example, at 14 m/s a 0.2 m/s² coefficient-error budget alone allows about
21% error, leaving no remaining wind/spin budget at that extreme.

The map `v -> ||v||v` is monotone. For true and nominal velocities, drag therefore
contributes a nonpositive term to the derivative of their squared difference.
Consequently `||dv(t)|| <= sigma_v + a_max*t`, and integrating again gives
`||dp(t)|| <= sigma_p + sigma_v*t + a_max*t²/2`. This retains the familiar
uncertainty radius about the DRAG trajectory; it does not treat drag as residual.
Nominal speed is at most `||v0||+||g||t`, since drag dissipates energy. This also
justifies the existing age-interval travel allowance and passive speed envelope.

The production integrator uses explicit midpoint steps no larger than 10 ms,
with at most 4096 steps; larger/unrepresentable requests fail closed. Over a
requested integration let `S=||v0||+||g||t+1`, `L=2kS`, `F=||g||+kS²`, and
`H=6k`. Exact global and local solution velocities, and every numeric midpoint/node, must lie inside
this speed ball, or integration refuses. The drag Jacobian norm is bounded by
L and its derivative is Lipschitz with bound H, including through zero velocity.
The velocity local error is bounded by
`K h³`, where `K=7HF²/24 + L²F/6`; the position local error is at most
`LFh³/6`. This follows by Taylor remainder for the exact solution and the
midpoint evaluation, not by comparison with a finer grid.

Accumulate upper errors by
`ep_next = ep + h(1+Lh/2)ev + LFh³/6 + rounding` and
`ev_next = (1+Lh+L²h²/2)ev + Kh³ + rounding`.
Each step adds a 128-epsilon scale allowance covering the bounded arithmetic,
input-coordinate cancellation and bound computation; error sums round outward.
The final sphere adds ep separately from estimator/residual uncertainty. No
integration error consumes a_max. The bridge's lower cap bound removes twice
the initial numeric centre error before applying the nominal travel bound,
because changing step counts need not give continuous numerical centres.
The ordinary upper cap and belief checks use the full error-enlarged sphere.

Independent fine-step RK4 tests exercise random bounded residuals and estimator
errors, exact and uncertain ages, numerical error containment, 20 bounce seeds,
and 20 bridge truth seeds. Truth uses the same drag law with 0.1 m/s² lateral
residual; injecting 1 m/s² is detected by the bridge cap check. This does not
claim to detect every instantaneous exceedance hidden within estimator slack.
There is still no full golf scene simulator; the old vacuum-only physics fixture
was replaced with this explicit drag truth fixture rather than mislabelling its
missing drag as a valid 0.2 m/s² residual.

**Projected retreats: positive floors remain mandatory.** For a FIXED snapshot,
taking a minimum over future time preserves a common Lipschitz displacement
bound. Thus a continuous corridor proof can transfer to projected cones when
its starting clearance floor is positive, it uses the same time-indexed cones,
and it covers the entire executed path and timing. A strict increase in a
negative minimum (for example -0.20 m to -0.10 m) proves no separation. The
existing retreat rule explicitly refuses nonpositive starting gaps; it cannot
bootstrap this dodge from an overlapping projected envelope. Recomputing from
fresh samples also does not prove that every realisation's next envelope is a
subset of the previous one. Fresh packets can fail to arrive or change the
estimate within its allowed errors. No negative-gap motion permission was added.

The probe separately shows positive certificates for successive 40 ms portions
of an ideal, already specified sidestep, refreshed every 20 ms. That is the
smallest demonstrated policy change: require positive clearance for the actual
execution/dispatch interval, and use the long-horizon comparison only to choose
a direction. It requires its own control/expiry and viability argument; it is
not the requested long-horizon retreat proof and is not wired into the controller.
A stronger long-horizon solution could instead use a certified ground-specific
post-bounce reachable set or a verified finite contact count. Neither can be
replaced by the invalid single moving-impact increment.


## Fore golf scene

`fore` places golfer 20, ball 21 and target 22 in a 40 × 8 m cell 0. `fore-deaf` deliberately
omits ball 21 from target 22's daemon view. The bridge checks every listening
pair; an unheard pair is absent, not a violation or a fabricated successful check.
The proof explicitly requires all six directed pairs for the dodge and the five
listening pairs for the control take.

The golfer is a variant of the pinned RPO model. Golf imports its shaft (radius
6 mm, length 763.626 mm), grip (radius 14 mm, length 200 mm) and 120 × 60 × 40 mm
head as collision solids on a fixed hand link. A two-second address pause lets
the viewer load before the swing. The variant's mesh digests, XML,
geometry sizes and caps participate in its identity. The club contributes to
published geometry, discovery reach and link-speed cones. The swing moves the
left shoulder pitch from 0.2 to 0.6 rad over 0.5 s, then toward −0.6 rad at
1.2 rad/s. Its contact test uses Golf collision geometry plus a club-head-only
check; a nearby shaft or body cannot launch the ball. On the distributed plant,
the golfer holds its starting posture until both other plants have published
and its daemon reports fleet readiness. It then runs the intentional strike
script; this is not a collision-avoiding golfer.

The initial powered launch is prescribed by this kinematic demonstration, not
computed from a calibrated club/ball restitution model.

The tee is `(0,0,0.05)` m, target base `(16.5,0,π)`, launch velocity
`(13.55023,0,7.09627)` m/s (15.296 m/s at 27.64°). The nominal drag encounter
is about 1.269 s after launch. The bridge plant strikes after the address and downswing; a deaf target
contacts near the nominal encounter. Ground restitution is 0.45 vertically and 0.8 horizontally.
Target contact deflects the ball backward/down with 0.2 of each speed component.
Every modeled impact after the initial powered strike is non-energy-adding;
spin-to-translation remains excluded. The residual lateral acceleration in the
seeded truth is at most 0.04 m/s² and identical between takes for each seed, inside the unchanged 0.2 m/s² residual budget.
The 28.665 mm tee support is included as a fixed part of the golfer assembly,
so its geometry and conservative motion cone are listed too. The ground plane
is the only unlisted obstacle.

**Advisory chooses; clearance gates.** From the first received in-flight sample,
the target evaluates the conditional free-flight arc at its encounter plane and
chooses the side away from it, with a deterministic tie-break. It recomputes the
choice from the latest received sample every control step. This is advisory in
exactly the arms' watched-robot sense: it selects a desired motion, never grants
motion, never narrows a published belief and never changes the bridge checker.
The optional faint arc in target 22's viewer uses the sample that this target
actually holds. It is explicitly conditional advice, not a safe corridor.

The ordinary all-neighbour IPC gate accepts a timed sidestep portion instead of
a timeless endpoint. Each 40 ms portion contains a 5 ms dispatch hold followed
by at most 0.5 m/s lateral translation, with fixed joint posture and heading.
Replanning every 20 ms gives nominal progress of 7.5 mm per refresh, or
0.375 m/s including dispatch holds. Both neighbours must be ready. The request
uses v9 waypoints; its first two poses are identical. Every continuous segment
is checked at the neighbours' future age bounds, sharing the existing 128-query
budget and 4 ms server guard. A ready, finite, strictly positive lower gap,
returned before the 5 ms dispatch cutoff, permits only that absolute timeline.
Missing state, unknown age, nonpositive gap, budget exhaustion, a late reply or
an IPC error holds position. A late wake past 40 ms does not jump to the missed
endpoint. Reconnection invalidates the stored certificate. Tests cover those
acceptance and expiry rules; the proof uses the actual local client/server
transport, not a mocked reply.

The `fore` daemon enables receiver-only contact exclusion under the trusted
scene environment contract. It is never selected by an IPC request bit. All
other bodies and ground remain in the calculation, and the original promise
must still cover history up to the query. The current IMU publisher deliberately
promises passive contacts from time zero after each free-flight sample: it does
not infer a contact-free interval from unstamped plant observations. Thus an
aged sample usually retains its ordinary passive envelope even in the scoped
query. This stricter case passes the full proof. No full-horizon clearance or
negative-gap retreat is used to authorise a portion.

No viability argument is needed for the cap-and-age safety claim. If the next
portion is refused, the controller holds; it need not prove that a later escape
will exist. Both a rate-limited sidestep and a hold respect the advertised caps,
so the containment claim remains conditional only on the model contracts and
age bounds. This does **not** assert that holding prevents a moving ball from
hitting a stationary robot. Dodge success is a separate liveness observation,
shown over the proof's seeds and randomized delays, not guaranteed in general.
In particular the full rolling horizon still crosses possible ground contact
and can refuse motion even when a short portion is clear.

A hit is confirmed on Golf's placed collision meshes, including the case where
the ball lies inside a closed link. An overlapping clearance enclosure alone
does not trigger it. A hit drives the target's explicit fall joint at 1.5 rad/s about its feet until
π/2, about 1.047 s later. This joint is included in the target variant's caps,
truth, published samples, identity and viewer FK; the fall is not a visual-only
rotation. The ball publishes contact fallback on impact. The target's physical
contact sensor can trigger a fall in the deaf take, but cannot supply advisory
or motion permission. The distributed stand-in plant uses truth datagrams only
for physical contact, and cell samples only for the listening target's advice.
Its flight integration uses at most 5 ms substeps inside each 20 ms publication
interval to detect narrow mesh contacts. It publishes the confirmed impact
position before integrating the deflection, and the target inspects every
received physical sample even when several arrive in one batch.
The simulator and the distributed plant both publish the conservative passive
promise above. Host proof timing does not establish a QNX scheduling bound.

`demos/golf/examples/fore_proof.rs` runs 20 seeds per take and is an ordinary bridge-feature
cargo test. Delivery delays are 0–20 ms with occasional extra 60 ms packets;
older packets cannot replace newer held states. It requires a strike, response
within 100 ms of the first in-flight sample, no dodge contact, all listening
pairs covered, zero claim/belief violations, ball containment at every 10 ms
truth sample, and every IPC round trip within 5 ms. The deaf take must contact
and finish falling. Reported misses include both physical mesh separation in the encounter window
and the conservative geometry-clearance lower bound, at 10 ms resolution.
Neither is an exact continuous-time minimum.

After building the bridge-feature binaries, `node scripts/test-fore-live.mjs`
runs both takes with three separate daemons and three separate controllers,
checking the live bridge for the dodge, fall and zero claim/belief violations.
Its logs are kept under `target/fore-live-*`.

## Crate layout and adding a demo

The root package remains `fore`. It owns the twin, bounds, wire protocol, clocks, cells and
membership, local IPC, networking, real-time ticker, generic geometry and clearance policy.
`fore::controller::{Twin, Publisher, Ticker}` is the robot-facing API: publish the sampled
state, ask the daemon about the plan, and hold when an answer is missing or untrusted.
`fore::dodge::Portion` retains absolute expiry and connection-generation checks; golf owns the
ball-arc advisory and escape-distance calculation.

`fored --config FILE --model-root DIRECTORY` reads a small serde JSON file. Each model entry
names its wire model and URDF, with optional mounting height or humanoid XML extension. Those
inputs participate in the same identity hashing as before. Cell rectangles and the optional
trusted ground contract are data. Fleet identities and base poses remain repeatable `--expect`
arguments; `--ignore ID` applies to the selected daemon, with no special target ID in fored.
The deaf take sets this option only for robot 22 in its manifest.

`demos/figure8`, `demos/jobs` and `demos/golf` own scenes, motion scripts, controller executables,
simulations, proofs and deployment manifests. Jobs reuses figure8's motion and delayed-network
simulator through a task interface. Generic fixture storage and tessellation remain in fore;
jobs constructs its platforms, ledges and parcel. The model assets stay in `models/`, preserving
viewer and Pages paths. Existing wire model variants and physical bounds remain in fore because
they are part of its unchanged protocol.

Each demo ships a thin bridge main calling `fore::bridge::runner::main(Some(&Demo))`. The
`Demo` trait supplies geometry, fixtures and an event source implementing `Simulation`; fore
owns the world, claim checks, WebSocket server, recording and replay. The root `fore-bridge`
binary is the generic replay tool. WebSocket/compression dependencies remain behind `bridge`;
controller and daemon cross-builds do not enable it.

Add a new workspace member, its `daemon.json` and `deployment.json`, and implement those bridge
traits. Use the existing config tests to compare daemon identities and cells with the scene.
The launcher discovers manifests from demo directories. It never dispatches a motion script.
Its command planning is separate from execution: `--dry-run` reads only local manifest data,
prints commands, and performs no node discovery or network operation. Legacy argument fixtures
check every deployed robot's bases, peers, ports, CPUs and motion options.

For node discovery, the launcher reads only `vms/<node>/output/options`, extracts
`OPT_MACADDR`, and selects the matching MAC's latest-expiring DHCP lease from
`FORE_LEASES` (default `/var/lib/misc/dnsmasq.leases`). `--node NAME=IP` overrides
lookup for that node. `--key` or `FORE_SSH_KEY` overrides the default SSH key path.
Normal execution reports short progress messages; `--verbose` shows full commands
and output. Failures always show the command and its output; `status` and `logs`
always display their results.
