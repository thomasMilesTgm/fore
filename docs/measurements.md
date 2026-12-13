# Measurements

These runs are observations under their stated conditions, not timing guarantees.
[design.md](design.md) states the current design and assumptions. Historical capsule results
are not displacement certificates.

## QNX scheduling and message passing (13 December 2026)

`examples/qnx_rt.rs` and `examples/qnx_ipc.rs` on node1 (QNX SDP 8.0 image, four cores, idle
host), one 3 s run of each timing row at 1 kHz. Loop and pulse rows are `|interval - period|`;
the ticker row is `|interval - periods due|`. Message rows are round trips.

| Test | n | Mean | p99 | Max |
| --- | ---: | ---: | ---: | ---: |
| Loop, priority 50, idle | 2,999 | 5.9 µs | 32.3 µs | 998.8 µs |
| Loop, priority 50, all cores loaded | 2,999 | 4.9 µs | 15.6 µs | 182.7 µs |
| Loop at the load's priority (9) | 2,999 | 6,614.9 µs | 7,994.5 µs | 12,009.7 µs |
| QNX timer pulses, priority 50 | 2,999 | 2.7 µs | 49.3 µs | 850.9 µs |
| Library ticker, 1 ms (`qnx_ipc tick 1 3`), 0 periods missed | 2,999 | 3.6 µs | 34.7 µs | 190.0 µs |
| `MsgSend`, client priority 15 (served at 15) | 20,000 | 4.3 µs | 10.1 µs | 40.3 µs |
| `MsgSend`, client priority 40 (served at 40) | 20,000 | 4.1 µs | 10.0 µs | 46.9 µs |
| Named query, `qnx_ipc client 15` | 20,000 | 7.5 µs | 13.9 µs | 67.0 µs |

These are single runs in a QEMU guest, not worst-case bounds. A 5 ms query timeout against a
server stalling 100 ms returned `Err(TimedOut)` after 5.29 ms.

## QNX golf compute sizing (13 December 2026)

Fresh `examples/sizing.rs` run on node1, QNX 8.0.0 x86pc with four CPUs, after fixing the
neighbour yaw fixture. The eight-neighbour case failed before the fix: `angle + PI` reached
8.64 rad, beyond the 8 rad input limit (`MAX_ANGLE_RADIANS`) that fore checks before calling golf. The fixture now uses the equivalent `angle - PI`.
The earlier scheduling and message-passing measurements above are unchanged.

| Robot | Links | Publish mean / p99 µs | Query mean / p99 µs | Mean core share | Robots on 1 / 2 CPUs |
| --- | --- | --- | --- | --- | --- |
| reBot arm | 10 | 0.3 / 0.5 | 45.0 / 50.7 | 0.45% | 78 / 168 |
| Humanoid | 24 | 0.3 / 0.3 | 255.8 / 323.5 | 2.56% | 16 / 30 |

“Links” counts `shape.tree().links().len()` in the sizing example, despite its output label
“Capsules”. Publish validates and encodes; query computes clearance with golf geometry.
Publishing runs at 50 Hz and queries at 100 Hz against eight same-model neighbours.
Neighbour geometry is fixed at 1.5 m, with synthetic age 30 ms plus clock drift allowance.
Own joints cycle through 64 postures; fixture updates are outside operation timings.

Timings include shape validation, freshness checks, uncontended locks, Arc clones, a reused
encoding buffer, snapshot clock estimates and clearance. They exclude UDP syscalls, IPC,
bus decoding, neighbour ingestion, clock exchange traffic, instrumentation and lock contention.
Mean core share estimates compute cost; it is not a schedulability guarantee.

CPU 0 is reserved from the example's FIFO work. Operation timings use CPU 1, priority 50
for publish and 40 for query; affinity and both priorities were granted. Arm publishing used
100,000 samples over 29.4 ms; querying used 8,882 samples over 400.0 ms. Humanoid publishing
used 100,000 samples over 34.6 ms; querying used 1,564 samples over 400.2 ms.

Fleet trials last 1 s and use CPUs 1 through k, including fixture updates and priority changes.
All trial affinity and priority requests were granted. Passing requires no missed periods and
at most 5 ms work in every 10 ms period. The search assumes monotonic capacity and stops within
5% or one robot; results are noisy. The table reports the passing end of each bracket:

| Robot | Worker CPUs | Passing / failing robots per CPU | Passing total robots |
| --- | --- | --- | --- |
| reBot arm | 1 | 78 / 80 | 78 |
| reBot arm | 2 | 84 / 88 | 168 |
| Humanoid | 1 | 16 / 17 | 16 |
| Humanoid | 2 | 15 / 16 | 30 |

The search caps fleets at 256 robots per CPU. Four- and eight-worker trials were not run:
the guest has only four CPUs, including reserved CPU 0. These are compute-only observations
in a VM, not deployed fleet capacities or worst-case bounds.

## Host protocol and controller runs — 12–13 December 2026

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
with zero violations, unchecked samples or unknown models. These measurements predate the bridge migration: the bridge then checked its capsule
claim, so those runs did not independently certify golf's mesh containment.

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

## Bridge runs — 13 December 2026

Method: release `fore-bridge --simulate --port PORT --record FILE` for simulation; for host
runs, omit `--simulate`, use loopback multicast and five release `fored` / `fore-robot` pairs
with the [design's robot layout](design.md#robot-ids). Stop after the stated wall duration.
Counts and movement come from recorded frames and controller status logs as specified below.
Exact original orchestration commands were not retained.

### Bridge displacement validation

On 13 December 2026, the migrated bridge ran for 30 seconds in simulation on port 18461 and
60 seconds with five host controllers and daemons on loopback, on port 18462. Both used release
binaries. Process durations include model loading; recorded sample spans were about 29.7 and
59.7 seconds. The original committed recording was not changed.

| Run | Link checks | Violations | Unchecked | Worst cap margin |
| --- | --- | --- | --- | --- |
| Simulated, 30 s | 656,558 | 0 | 0 | 1.108 mm |
| Five host robots, 60 s | 1,329,800 | 0 | 1 | 0 mm |

The historical 0 mm is a rounded report, not evidence of an exact tie. The live metric then rounded
to 0.001 mm, and recordings rounded it again to 0.1 mm. That recording cannot recover the original
margin. Review validation reproduced positive margins below 0.001 mm that previously printed as
zero. Metrics and recordings now preserve the worst margin's full precision. Exact zero remains
possible for identical source inputs at zero elapsed time; no margin is clamped to zero.

The host run had 74 uncertain cap checks and 257 uncertain belief checks, with no belief
violations, invalid states, dropped inputs or unknown models. The simulation had no uncertain
checks or belief violations. These are observations, not continuous-motion guarantees.

Movement below comes from the recorded 20 Hz frames, rounded to millimetres and milliradians.
Joint range is the largest revolute-joint excursion per robot. The base distance is the sum of
sampled translations; turning in place is not included.

| Robot | Simulated joint range | Host joint range | Simulated / host base distance |
| --- | --- | --- | --- |
| 1 | 2.4 rad | 2.0 rad | 0 / 0 m |
| 2 | 2.4 rad | 2.0 rad | 0 / 0 m |
| 3 | 2.4 rad | 2.0 rad | 0 / 0 m |
| 4 | 2.4 rad | 2.0 rad | 0 / 0 m |
| 10 | 0.7 rad | 0.7 rad | 10.201 / 23.190 m |


### Review validation

The review fixes were checked on 13 December 2026 with a 30 s simulation on port 18661 and a
60 s five-robot host workload on port 18662. Both used release binaries. Durations include model
loading; recordings contain 595 and 1,194 frames at 20 Hz. A temporary diagnostic for exact
zero-age ties was removed after the runs; no tie occurred in the final host run.

| Run | Link checks | Violations | Unchecked | Worst cap margin |
| --- | --- | --- | --- | --- |
| Simulated, 30 s | 657,568 | 0 | 0 | 1.1080182703893546 mm |
| Five host robots, 60 s | 1,328,866 | 0 | 0 | 0.0002686142922387891 mm |

The host run had 152 uncertain cap checks and 421 uncertain belief checks, with zero belief
violations, invalid states, dropped inputs or unknown models. Simulation had no uncertain checks
or belief violations. Each arm moved through 2.4 rad in simulation and 2.0 rad on the host.
The humanoid's joint excursion was 0.7 rad; its sampled base travel was 10.223 m and 23.170 m.
All five robots moved in both runs.

A separate host run alongside builds and simulation produced 1,330,096 cap checks, zero cap
violations, zero unchecked checks and a 0.00012638224667926856 mm worst margin. It had three belief
violations under the documented 2 ms transit assumption. The isolated repeat above had none;
these runs do not establish a hard transit bound.

Formatting and both all-target Clippy modes passed without warnings. Default tests passed 171
with one ignored; bridge tests passed 225 with two ignored. Regressions cover the large-yaw
controller query, publisher and continuous-joint bounds, failed reconstruction of existing and
new neighbours, bridge invalidation, rounded placement cancellation and margin reporting.

## QNX live runs — 13 December 2026

Reported by the orchestrator for the same build; no VMs were contacted during this review fix.
Method: two 4-core QNX 8.0 VMs, five robots, live host bridge, 61 seconds on an idle host.
Counters come from the bridge; round trips and missed periods come from controller status.
The exact launch commands and build identifier were not supplied.

| Metric | Idle host, 61 s |
| --- | --- |
| Cap link checks | 1,361,522 |
| Cap certificate failures | 0 |
| Unchecked | 26 |
| Cap uncertain | 881 |
| Belief certificate failures (reported as outside) | 0 |
| Belief uncertain | 1,330 |
| Worst cap margin | 0.000125 mm |
| Controller round trip means | 28–95 µs |
| Missed periods | 0 |

A second live run used the same build while the host was compiling. In its first 10 seconds,
it reported 10 belief failures (reported as outside), 653 uncertain cap checks, zero cap
certificate failures and 69–78 missed periods. The 2 ms transit assumption does not hold
under this host load. Those belief results cannot establish understated ages or geometry escape.

## Review cleanup — 13 December 2026

Queue layout: `cargo rustc --lib -- -Zprint-type-sizes` on x86_64 reports `Held` at 32 bytes,
`Seen` at 56 bytes and `Snapshot` at 928 bytes. The 16 × 128 reserved queue slots therefore
occupy 65,536 bytes (64 KiB), excluding queue metadata and separately allocated golf states.
Capsule arrays are absent from held states and snapshots. The clearance tests use golf states.
`cargo test --test allocation` verifies zero allocator calls for both demo models' queries,
planned updates, failure paths, snapshot copies and snapshot release across state replacement.

Simulation method:

```sh
cargo build --release --features bridge --bin fore-bridge
timeout --signal=INT 30s target/release/fore-bridge --simulate --port 18761 \
  --record target/review-sim.jsonl.gz
```

The timeout exits with status 124 after sending SIGINT; the bridge finishes the gzip trailer.
The recording has 594 frames spanning 29.651 seconds after model loading. Its final frame reports
656,558 cap checks, zero cap certificate failures, zero unchecked checks, zero uncertain cap or
belief checks, zero belief certificate failures, and a worst margin of
1.1080182703893546 mm. Invalid inputs, dropped inputs and unknown-model status counters are zero.
All five robots were live. No QNX VM was contacted.

Validation commands: `cargo fmt --check`, `cargo clippy --all-targets`,
`cargo clippy --all-targets --features bridge`, `cargo test`, `cargo test --features bridge`,
`cargo test --test allocation`, and `node --test viewer/test/*.mjs`.
Formatting and both Clippy modes pass without warnings. Default tests pass 171 with one ignored;
bridge tests pass 225 with two ignored. The separate allocation test passes. Node passes six
checks, including margin formatting, claim wording and the historical recording's captions.

## Hosted figure-eight recording (14 December 2026)

The committed `viewer/recordings/demo.jsonl.gz` records the five-robot figure-eight layout on two
QNX nodes with `golf_simulation` geometry and `golf_displacement` claim checks. There are 3,109
frames at 20 Hz, spanning 155.4 seconds, plus one hello line: 3,110 lines. The gzip file is
5,404,297 bytes (5.40 MB), decoding to 63,897,977 bytes. The host ran no other builds while it
recorded. Every daemon and controller reported 0 missed periods afterwards.

Arm-a1 (robot 1) holds incoming states for 120 ms from 39.45 to 72.95 seconds, while the humanoid
walks cell B's lobe. Times below are seconds from the first frame. An arm counts as tucking once
its base joint leaves the work cycle's 0 rad by more than 0.3 rad. The humanoid counts as stopped
while its recorded pose repeats exactly.

| Pass | Humanoid | Arms | Humanoid through the gap |
| --- | --- | --- | --- |
| Cell A, lap 1 | stopped 19.30–21.55 (2.25 s) | tuck from 21.80 and 22.00 | 22.70 |
| Cell B, lap 1 | never slowed | tuck from 48.00 and 48.10 | 51.95 |
| Cell A, lap 2 | stopped 85.65–87.10, 87.25–87.65 and 87.80–87.90 | tuck from 87.70 and 87.90 | 88.75 |
| Cell B, lap 2 | never slowed | tuck from 114.10 and 114.10 | 118.00 |
| Cell A, lap 3 | stopped 151.40–153.65 | tuck from 153.75 and 154.00 | 154.90 |

Each arm's membership stayed its home cell throughout; the humanoid joined both cells once and
never left either (0 LEAVE messages).

| Final counter | Result |
| --- | --- |
| Claim checks | 2,695,886 |
| Cap passed | 2,687,600 |
| Certificate failures | 0 |
| Unchecked | 0 |
| Cap uncertain | 8,286 |
| Belief passed | 2,687,408 |
| Belief violations | 0 |
| Belief uncertain | 8,478 |
| Worst cap margin | 0.00012620963554199616 mm |
| Invalid or dropped inputs | 0 |

These are the recording's sampled checks under the geometry, speed and clock assumptions,
not a continuous-motion proof. The closing caption states zero certificate failures in
2,695,886 claim checks.

An earlier take put the same 120 ms delay on arm-a1 while the humanoid waited at cell A. Arm-a1's
cone for the humanoid then grew by about 1.2 m (the humanoid's speed bound times the extra age),
so arm-a1's planned tuck had no clearance and it held; the humanoid kept waiting for the arms.
It stood for 19.4 s, until the delay was removed, with 0 certificate and 0 belief failures. That
is the conservative behaviour the rules ask for, but it is why the hosted take injects delay while
the humanoid is elsewhere. A loaded-host trial earlier the same morning, with a build running,
had 2 belief failures in about 2.9 million checks; its cap checks had none.

## Hosted golf demo recording (13 December 2026)

The previous committed recording, of the straight-line walk: 116.75 seconds, 2,598,978 claim
checks, 0 certificate failures, 0 belief violations, 2,323 cap-uncertain checks and 24
unchecked samples. Earlier measurements above describe separate runs.
