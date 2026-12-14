# Measurements

After the workspace restructure, jobs (20 seeds), figure eight (nominal and five stress
seeds), and golf (20 seeds per take) produced identical deterministic proof results,
with zero violations. Host wall-clock query durations and deadline-miss counters vary
with scheduling and were excluded from the comparison.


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

## Hosted jobs recording (14 December 2026)

The default hosted `viewer/recordings/demo.jsonl.gz` was recorded on two QNX nodes with
`cargo run -p fore-launch -- jobs start` and `fore-jobs-bridge --layout jobs --record ... --record-hz 20`.
All five robots own their twins and decide locally; the bridge records, not coordinates.
The file is 3,555,450 bytes gzip, 65,269,607 decoded bytes: one hello and 3,130 frames.
Raw frame time runs from 0.263 to 156.70 s (156.437 s playback). Caption times subtract
0.263 s. The following table uses raw frame time, verified from the recording.

| Receiver | Exact-pose stop | Arm 1 retreat begins | Placement (Pick event) | Arm pickup (HeldArm) | Transfer | Knock (Falling) | Tray | Human pickup |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| A1, initial parcel | — | — | 0.30 (seed) | 4.95 | 9.50 | 11.85 | 12.70 | 19.05 |
| B1 | 30.35–32.10 | 31.85 | 32.95 | 37.80 | 42.35 | 44.60 | 45.45 | 50.65 |
| A1 | 65.85–67.70 | 67.45 | 68.55 | 73.45 | 78.00 | 80.35 | 81.20 | 86.45 |
| B1 | 97.75–99.55 | 99.30 | 100.30 | 105.20 | 109.70 | 111.95 | 112.75 | 118.00 |
| A1 | 133.30–135.15 | 134.90 | 136.00 | 140.90 | 145.45 | 147.80 | 148.65 | 153.90 |

Stop intervals include the first pose that subsequent frames repeat exactly. Movement resumes
at 32.15, 67.75, 99.60 and 135.20 s: 1.80, 1.90, 1.85 and 1.90 s after stopping.
The first stop is at (1.85, -1.246), the second and fourth at (-2.55, -1.269),
and the third at (1.85, -1.245) metres, reflecting the new hand-over stand-off.
Retreat is the first recorded base-joint motion from REACH (-1.610 rad) toward READY (-0.950 rad).
Each stop precedes retreat, placement and pickup, in that order. The humanoid also waits
roughly 11 s at y = -1.6 for each tray delivery: these are job waits, not clearance holds.
The `Pick` parcel phase marks placement; `HeldArm` marks the completed arm pickup.

Every arm-a1 neighbor reports 120 ms injected delay from raw t = 30.70 until 61.25 s,
then zero. The explanation appears later, at playback 46 s, to leave the hand-off readable.
The sidecar has 12 captions spaced at least 3 s apart. `viewer/test/jobs-recording-captions.mjs`
checks every caption's exact prose and event timing, all parcel transitions, exact-pose stops,
retreat order, delay and metrics. Its optional `JOBS_RECORDING` and `JOBS_CAPTIONS` paths
support mutation checks without changing the committed artifacts. Validation passed all 22
`npm test --prefix viewer` tests and both `python3 scripts/test-viewer-server.py` tests.
Separate mutated inputs changed caption text, removed the first hand-over's repeated pose, and replaced every
B1 `HeldArm` phase with `Pick`; each invocation of the jobs caption test failed (exit 1).

| Last-frame counter | Result |
| --- | --- |
| Claim checks | 2,714,396 |
| Cap passed / uncertain | 2,708,210 / 6,186 |
| Cap certificate failures / unchecked | 0 / 0 |
| Belief passed / uncertain | 2,706,695 / 7,701 |
| Belief certificate failures | 0 |
| Worst cap margin | 0.00012111705820916363 mm |
| Invalid / dropped | 0 / 0 |

These are the last frame's values, including 2,714,396 checks, rather than the earlier
final bridge status's 2,702,076 (also 0.00012111705820916363 mm worst margin).
All recorded frames have zero cap and belief failures,
unchecked, invalid and dropped inputs. These sampled checks depend on the geometry, speed
and clock assumptions; they are not a continuous-motion proof.

The operator-reported QNX controller logs show zero missed and zero unanswered queries
for all five robots. The largest query round trip was 360.2 µs (humanoid), with
per-robot means of 94–237 µs. These controller statistics are separate from the
recording’s frame metrics.

## Hosted figure-eight recording (14 December 2026)

The previous demo is preserved as `viewer/recordings/figure8.jsonl.gz` with
`figure8.captions.json`, accessible via `?recording=figure8`. It records five robots on
two QNX nodes using `golf_displacement`: 3,109 frames at 20 Hz over 155.4 s, plus a hello.
It is 5,404,297 bytes gzip and 63,897,977 bytes decoded. Daemons and controllers reported
zero missed periods; no other host builds ran during capture.

Arm-a1's 120 ms delay runs from playback 39.45 to 72.95 s. Cell A stops precede arm tucks
and passage (first pass: stop 19.30–21.55, tucks 21.80/22.00, passage 22.70); cell B's
arms tuck early and the humanoid passes without slowing (51.95 and 118.00).
The retained caption test checks both laps against the renamed recording.

The final frame reports 2,695,886 checks, 2,687,600 cap passes, 8,286 cap-uncertain,
2,687,408 belief passes and 8,478 belief-uncertain checks. Cap and belief failures,
unchecked, invalid and dropped inputs are zero; worst cap margin is
0.00012620963554199616 mm. These remain sampled checks under the stated assumptions.

## Hosted golf demo recording (13 December 2026)

The previous committed recording, of the straight-line walk: 116.75 seconds, 2,598,978 claim
checks, 0 certificate failures, 0 belief violations, 2,323 cap-uncertain checks and 24
unchecked samples. Earlier measurements above describe separate runs.

## Ballistic trajectory cones, round 1 (14 December 2026)

Host x86_64; existing pinned golf revision; no QNX timing claim. The ball is a golf-generated
42.67 mm sphere. Model constants, the containment proof, contact-free validity contract and
Rust controller API are in [design.md](design.md#ballistic-cones-round-1). Local IPC remains v8;
projection is an in-process snapshot query. The existing five, arms and jobs layouts and both
proof source files are unchanged.

Validation commands and final results:

| Command | Result |
| --- | --- |
| `cargo fmt --check` | Pass |
| `cargo clippy --all-targets -- -D warnings` | Pass |
| `cargo clippy --all-targets --features bridge -- -D warnings` | Pass |
| `cargo test` | 209 passed, 1 existing ignored test |
| `cargo test --features bridge` | 285 passed, 2 existing ignored tests |
| `cargo test --features bridge --test ballistic -- --nocapture` | 12 passed |
| `npm ci --prefix viewer`, then `npm test --prefix viewer` | 22 passed |
| `cargo run -p fore-figure8 --release --features bridge --example figure8_proof` | Normal run plus stress seeds 1–5; three laps each; pass |
| `cargo run -p fore-jobs --release --features bridge --example jobs_proof` | Seeds 1–20; three complete cycles each; pass |

The ballistic suite checks 500 reproducible random trajectories, each with 150 varying-acceleration
steps and three age intervals per step (225,000 analytic containment comparisons). It also
checks exact v3 bytes and hash, truncation/invalid fields, unchanged v2 fixtures in the existing
suite, file/embedded identity agreement, ordinary ingestion and late contact sequences, unknown
model trust, expiry fallback, a stationary humanoid in an aimed or wide flight, a collision
between clear endpoints, shared work exhaustion and unbounded age. Actual golf_simulation
physics truth stays contained under 0.25 m/s² extra acceleration; 5 m/s² produces a cap failure.
A separate World fixture records the failure through the real bridge path. Unbounded belief
age does not disable the cap check.

| Timed workload | Requests | Worst wall time | 5 ms misses |
| --- | ---: | ---: | ---: |
| Projected humanoid clearance, 1.5 s, 75 continuous segments, one ball | 200 | 1.009038 ms | 0 |
| Figure-eight normal plus five stress runs | 1,200,860 | 1.908818 ms | 0 |
| Jobs, all twenty stress seeds | 6,343,245 | 2.166075 ms | 0 |

Projection timing excludes waypoint construction and transport. Two neighbours with 75 segments
each exceed the shared 128-query budget and return Untrusted exactly at 128, without partial
permission. The 4 ms compute guard is fail-closed; the controller still needs its end-to-end
5 ms timeout. These host observations are not a hard scheduling guarantee.

All serial proof runs have zero cap/belief violations, deadlocks, invalid or unchecked samples,
and full 12/12 directed-pair coverage. Jobs retains minimum humanoid/environment clearance
9.344515 mm and arm/environment clearance 29.343565 mm, with environment checks every 10 ms.
The total timed proof workload is 7,544,105 requests.

An initial figure-eight invocation overlapped compilation and test execution. It completed its
normal-run safety, liveness and coverage assertions but failed the timing assertion: seven
misses, worst 13.475517 ms. It is not counted as a timing pass. After compilation/tests completed,
the entire unchanged figure-eight proof was run serially, followed by the entire jobs proof;
those are the zero-miss results above. No proof threshold was relaxed.

## Round 2 IPC and contact-horizon investigation (2026-12-14)

This is a partial round-2 result: the fore scene, both takes, viewer additions and
20-seed fore acceptance proof are **not implemented**. No fore seed table or dodge
margin is claimed. The prerequisite is described under “Fore scene: contact horizon
prerequisite” in `docs/design.md`.

Local IPC v9 carries 65 waypoint slots, reconstructs each candidate outside the
neighbour lock, and shares the projection work deadline with reconstruction.
The host Unix-socket benchmark ran 200 requests, each with 60 continuous segments
against two neighbours (120 geometry queries), including FK, encoding and transport.
Its worst round trip was **2.917497 ms**, below the 5 ms deadline. The existing
in-process benchmark ran 200 requests of 75 intervals; worst **0.919149 ms**.
These are host observations, not a QNX timing guarantee.

The contact-expiry regression uses 14.765 m/s at 28.301 degrees, target x=16.5 m,
nominal target passage 1.269 s at z=1.036 m, and ground contact about 1.435 s.
A flight promise ending at 1.2 s cannot certify any of the tested 1.5 s paths:

| Candidate | Lateral speed | Certified gap |
| --- | --- | --- |
| Stay | 0 m/s | -43.737 m |
| Left | 0.5 m/s | -43.741 m |
| Right | 0.5 m/s | -43.741 m |

These are conservative query results, not collision measurements or scene outcomes.
The test has a 25 ms initial hold, 60 segments, and the unchanged round-1 bounds.

Validation ran serially, with no simultaneous proof/build workload:

- `cargo fmt --check` and clippy `--all-targets -D warnings`, with and without bridge.
- `cargo test -- --test-threads=1`: 213 passed, one existing ignored test.
- `cargo test --features bridge -- --test-threads=1`: 289 passed, one existing ignored test.
- Final ballistic/projection suite: 14 passed with bridge, including the 16.5 m probe.
- Unchanged figure-eight proof: normal plus stress seeds 1–5; 1,200,860 requests,
  worst 1.902598 ms, zero misses, zero claim/belief violations, full 12/12 coverage.
- Unchanged jobs proof: seeds 1–20; 6,343,245 requests, worst 2.178785 ms,
  zero misses, zero claim/belief violations, full 12/12 coverage on every seed.
- `npm test --prefix viewer`: all 22 tests passed; existing dependencies sufficed.

Together the existing proofs made 7,544,105 requests with no missed deadlines.
The IPC test additionally checks invalid counts, clocks, holds, waypoint order,
nonfinite geometry, exact bytes, expected-peer readiness and real transport.

## Passive contacts and precision review, 14 December 2026

The precision regression supplied by the reviewer is copied into
`tests/review_precision.rs`. Certified Golf clearance replaces the raw enclosure
query; the cancellation reproduction now returns a negative bound (about
−100,000 m), rather than the unsound +0.0713 m separation. That large uncertainty
is appropriate to the pathological intermediate placements; it is not a claim
that the real parts penetrate by that amount.

The passive-contact model and its assumptions are proved beside round 1 in
`docs/design.md`. Twenty deterministic seeds check containment through ground
bounces, with 1,500 samples per seed and three age intervals per sample. All pass.
A bridge test injects a 30 m/s contact impulse into a 1 m/s held sample, at 1 ms
elapsed and with unchanged position: its cap check fails, so displacement slack
cannot hide that energy gain. A second case checks a resting ball launched at
1 m/s by an elastic wall moving at the humanoid’s permitted 0.5 m/s: cap
compliance of the contacting body does not establish passivity. Resting samples
keep the unknown-contact fallback.

`examples/fore_probe.rs` is a feasibility probe, **not** a completed scene or
acceptance proof. It checks the real humanoid geometry against the passive ball
cone, with 60 continuous corridor segments, 25 ms startup hold, and 0.5 m/s lateral
speed. Distances are 12, 14, 16.5 and 18 m; horizontal speeds are 10, 13, 16 and
20 m/s; horizons are 0.75, 1, 1.25 and 1.5 s, retaining only horizons containing
the nominal encounter. Vertical launch speed targets z=1 m at that encounter.
The conservative contact time accounts for a 0.6 m target extent, possible
0.5 m/s approach, ballistic error, and ground contact. The probe includes only
the ball neighbour; adding a golfer cannot turn a refused candidate into a clear
one. No geometry/estimator bound or controller cap is reduced.

| Distance | Horizontal / vertical speed | Encounter | Horizon | Stay gap | Left/right gap |
|---|---|---|---|---|---|
| 16.5 m | 13 / 6.9719 m/s | 1.2692 s | 1.5 s | −8.9841 m | −8.8969 m |
| 12 m | 16 / 4.9442 m/s | 0.7500 s | 0.75 s | −0.9018 m | −0.9079 m |

The 16.5 m probe launches at 14.7515 m/s and 28.2048 degrees, with nominal ground
contact at 1.4260 s. Its earliest possible contact is conservatively 1.1415 s.
At 1.5 s the passive envelope has radius about 10.5963 m, compared with the
old 60.0263 m fallback. The target's 25 ms hold leaves at most 0.7375 m of lateral
travel. The new bound is substantially narrower but still does not certify this
candidate. These are probe parameters, not an implemented swing or measured take.

All 105 tested candidates are refused. These results demonstrate failure of these
candidate certificates, not impossibility of every possible policy or tighter
sound enclosure. The release probe's worst query was 0.477 ms. An initial
unoptimized dev run hit the work deadline and returned `Untrusted`; it was not
counted as a successful measurement.

The requested golfer, attached club, actual chip/contact simulation, dodge/deaf
control takes, topple rendering, `fore`/`fore-deaf` layouts and `fore_proof.rs`
remain **unimplemented**. The existing v9 projected IPC implementation remains
available. There are no completed scene parameters, all-pair coverage results or
query-deadline acceptance results for those takes.

| Seeds | Passive bounce containment | Fore dodge take | Fore deaf take |
|---|---|---|---|
| 0–19 | Passed individually | Not run; scene absent | Not run; scene absent |

Do not interpret the bounce seeds or the candidate grid as the requested two-take
20-seed acceptance proof.

Validation is serial. Both all-target clippy configurations use `-D warnings`.

| Check | Result |
|---|---|
| `cargo fmt --check` | Passed |
| `cargo clippy --all-targets -- -D warnings` | Passed |
| `cargo clippy --all-targets --features bridge -- -D warnings` | Passed |
| `cargo test -- --test-threads=1` | 218 passed |
| `cargo test --features bridge -- --test-threads=1` | 295 passed |
| Release figure-eight proof | Normal take and stress seeds 1–5 passed; 1,200,860 requests, worst 1.905536 ms, no deadline misses |
| Release jobs proof | Seeds 1–20 passed; 6,343,245 requests, worst 2.176163 ms, no deadline misses |
| `npm test --prefix viewer` | 22 passed |
| `python3 scripts/test-viewer-server.py` | 2 passed |
| Final ballistic and copied precision tests, without bridge | 15 passed |
| Final ballistic and copied precision tests, with bridge | 20 passed |
| Requested `fore_proof` and two scene takes | Not run: not implemented |

The existing proofs made 7,544,105 requests with zero cap/belief violations,
zero deadline misses, and full required 12/12 pair coverage in every run. Final
focused tests also exercise the signed-zero passive contract and moving-wall
counterexample. Fmt and both clippy configurations were repeated after those edits.

| Final focused query workload | Worst |
|---|---|
| In-process projection, 200 × 75 intervals, without bridge | 0.870220 ms |
| In-process projection, 200 × 75 intervals, with bridge | 0.868370 ms |
| IPC v9, 200 × 60 intervals × two neighbours, without bridge | 2.771447 ms |
| IPC v9, same workload with bridge | 3.111163 ms |
| Release passive-contact feasibility probe | 0.476714 ms |

IPC times include FK reconstruction and transport. These measured requests all
met the 5 ms deadline. They are API regression timings, not golf-scene acceptance
timings. The figure-eight and jobs proof sources, existing launch layouts and
viewer implementation remain unchanged.

## Drag and receiver exclusion follow-up (14 December 2026)

Changes 1 and 3 are implemented in the core; change 2's single `2u_max` increment
is rejected because moving impacts can repeat. Change 4 cannot reuse the existing
retreat certificate when its starting projected gap is nonpositive. See the
[analysis and proofs](design.md#drag-receiver-only-contact-exclusion-and-the-retreat-limit).
No geometry, sensor bound, work budget or humanoid cap was weakened. The drag
term is now part of the nominal dynamics, separately from the requested residual.

`fore_probe` retunes each launch for quadratic drag so that it still passes
through `(distance,0,1)` at the requested encounter time. It retains the original
105-candidate grid, 60 continuous segments and 25 ms initial hold, with the
receiver-only ground/environment query. Only the ball neighbour is present:
this is an optimistic feasibility calculation, not an all-pair scene proof.
Each sample's published passive contact threshold is zero; the receiver query
conditionally recomputes the threshold while preserving its original snapshot.
Ground contacts retain the passive reachable set and unknown contacts retain
fallback. All 105 full-horizon candidates still fail.

| Distance | Launch vx / vz (m/s) | Encounter (s) | Horizon (s) | Stay gap (m) | Best sidestep gap (m) |
|---|---|---|---|---|---|
| 16.5 | 13.55023 / 7.09627 | 1.269231 | 1.5 | -7.664306 | -7.351576 |
| 12 | 16.47519 / 5.0192 | 0.750000 | 0.75 | -0.298491 | -0.126638 |

The reference target can travel 0.622115 m laterally by the encounter at its
0.5 m/s cap after the 25 ms hold. The ball radius remains 21.335 mm; sigma_p is
5 mm, sigma_v is 0.05 m/s and residual acceleration is 0.2 m/s². These are probe
parameters, not a built golfer, club, strike or complete flight simulation.

At the fixed reference encounter, fresh ideal samples narrow the conditional
free-flight sphere as follows. The radius includes the ball body, estimator and
residual errors, and bounded integration error, but not a full time-segment's
additional age-interval travel. The other column uses the full rolling 1.5 s
horizon along a hypothetical continuous sidestep; these movements are NOT
permission granted by the requested policy.

| Sample time (s) | Radius at encounter (m) | Full-horizon sidestep gap (m) |
|---|---|---|
| 0.00 | 0.251128 | -7.351576 |
| 0.25 | 0.181315 | -13.020112 |
| 0.50 | 0.124040 | -17.304764 |
| 0.75 | 0.079291 | -20.366732 |
| 1.00 | 0.047057 | -23.752235 |
| 1.20 | 0.030278 | -27.301890 |
| 1.25 | 0.027334 | -27.743310 |

Thus the rough encounter-radius budget is borne out, but it is not the minimum
over the requested horizon. The horizon keeps moving beyond ground contact,
where a fresh sample still has to cover possible later bounces. Preserving an
improved negative lower bound would not certify the next executed step.

The smallest demonstrated alternative changes only the policy's permission
horizon: 40 ms portions refreshed every 20 ms, with positive projected separation
required for every portion. Over the ideal prescribed path from t=0 through
1.34 s, the minimum continuous lower gap is 0.361959 m. The minimum sampled
surface lower gap at 20 ms samples is 0.380099 m (includes 5 mm position
uncertainty); it is not an exact measured physical miss. There is no final miss
distance from an executed scene, because the requested policy authorises no
sidestep. The alternative needs controller deadline/expiry handling, a viability
argument for subsequent steps, and validation with delayed/noisy samples. This
probe is evidence for that change, not a substitute for those requirements.

| Seeds | Bounded drag truth, residual 0.1 m/s² | Excess residual 1 m/s² | Passive ground bounce | Requested dodge take | Requested deaf take |
|---|---|---|---|---|---|
| 0–19 | All contained | All detected by bridge cap check | All contained | Not run | Not run |
| Requested scene seeds 1–20 | Not a scene test | Not a scene test | Not a scene test | Scene absent | Scene absent |

The golfer, attached club, swing/strike, two IPC-controlled takes, topple,
`fore`/`fore-deaf` launch and bridge layouts, scene viewer changes and
`fore_proof.rs` remain absent. The in-process receiver exclusion is not activated
in the v9 daemon without a trusted scene environment configuration. Existing
five/arms/jobs code and proofs retain their behavior.

Serial validation of the final model and unchanged layouts:

| Check | Result | Wall time (s) |
|---|---|---|
| fmt | Passed | 0 |
| clippy | Passed | 1 |
| clippy-bridge | Passed | 1 |
| tests | Passed; 222 passed, 1 existing ignored | 17 |
| tests-bridge | Passed; 299 passed, 2 existing ignored | 53 |
| ballistic | Passed | 5 |
| probe | Passed | 2 |
| figure8 | Passed | 176 |
| jobs | Passed | 751 |
| viewer | Passed | 0 |
| viewer-server | Passed | 1 |

The final core checks were repeated after tightening numerical rounding/local
speed checks, eliminating unnecessary post-contact integration, and adding the
shared-budget regression. Proof sources and their exercised five/jobs paths
are unchanged. No builds or tests ran concurrently with the proofs.

Existing figure8 proof (zero cap/belief violations and full pair coverage in every run):

| Run/seed | Requests | Worst query | Deadline misses |
|---|---|---|---|
| normal 1 | 199670 | 2.001216ms | 0 |
| stress 1 | 200940 | 1.954588ms | 0 |
| stress 2 | 200080 | 1.969267ms | 0 |
| stress 3 | 199970 | 1.980847ms | 0 |
| stress 4 | 200370 | 1.972187ms | 0 |
| stress 5 | 199830 | 2.004967ms | 0 |

Existing jobs proof (zero cap/belief violations and full pair coverage in every run):

| Run/seed | Requests | Worst query | Deadline misses |
|---|---|---|---|
| 1 | 317025 | 2.161264ms | 0 |
| 2 | 317115 | 1.982597ms | 0 |
| 3 | 317400 | 2.311618ms | 0 |
| 4 | 317160 | 2.143031ms | 0 |
| 5 | 316965 | 2.015893ms | 0 |
| 6 | 317415 | 1.972844ms | 0 |
| 7 | 317055 | 1.986374ms | 0 |
| 8 | 317355 | 2.215ms | 0 |
| 9 | 316935 | 2.128832ms | 0 |
| 10 | 317355 | 1.987945ms | 0 |
| 11 | 317970 | 1.883776ms | 0 |
| 12 | 317025 | 1.885706ms | 0 |
| 13 | 317430 | 1.890216ms | 0 |
| 14 | 317475 | 1.881196ms | 0 |
| 15 | 316905 | 1.882306ms | 0 |
| 16 | 316905 | 1.885307ms | 0 |
| 17 | 317205 | 1.982676ms | 0 |
| 18 | 316470 | 1.883277ms | 0 |
| 19 | 316980 | 1.880937ms | 0 |
| 20 | 317100 | 1.882417ms | 0 |

Combined existing proof workload: 7,544,105 requests.

Final timing samples:

- projected clearance: 200 x 75 intervals, worst 1.124856ms
- v9 projected IPC: 200 x 60 intervals x 2 neighbours including FK and transport, worst 3.058862ms
- `BEST gap=-0.12663795 distance=12 mean_vx=16 launch_vx=16.47518641485087 vz=5.0192 impact=0.7500 horizon=0.75 published_contact_after=0.0000 direction=+1; worst query=704.252µs`
- `REFERENCE launch=[13.550230535257812, 0.0, 7.0962675899269945] speed=15.295939 angle=27.641090 encounter=1.269231 nominal_ground=1.427860`
- `ALTERNATIVE positive-step-only minimum_gap=0.361959 hypothetical_sampled_surface_lower_gap=0.380099 worst=478.554µs; no terminal viability or scene acceptance claim`


## Fore scene with advisory and expiring permission

This completed scene supersedes the earlier scene blockers above. The long-range
arc is advisory, in the same sense as the arms' watched-robot advisory. Only
positive all-neighbour projected clearance grants a short motion portion.

The target is 16.5 m from a ball resting at `(0,0,0.05)` m. The club head
launches it at `(13.55023,0,7.09627)` m/s: 15.296 m/s at 27.64 degrees,
with nominal encounter 1.269 s after launch and about 1.43 s to first ground
contact on the undisturbed arc. The quadratic drag coefficient is
0.00477056 m⁻¹, residual acceleration cap 0.2 m/s², and position/velocity
uncertainties 5 mm and 0.05 m/s. The scripted address lasts 2 s;
the proof's deaf contact occurs at scene time 4.260 s. Drag, residual
acceleration and passive-contact bounds are unchanged. Seeded lateral residual
acceleration is at most 0.04 m/s², identical between takes. Ground bounce uses
vertical restitution 0.45 and horizontal retention 0.8; target contact retains
0.2 of speed while deflecting backward/down. The fall reaches π/2 at 1.5 rad/s.

Each permission covers 40 ms, refreshed every 20 ms, including a 5 ms dispatch
hold. The moving part is capped at 0.5 m/s, yielding nominal 0.375 m/s progress
with repeated dispatch holds. Permission expires on its absolute timeline or
IPC reconnection. The v9 server uses the shared 128-query budget and 4 ms guard;
the controller refuses replies at or after 5 ms. Receiver-only contact
exclusion retains all other bodies and ground, with the original promise
covering history. The publisher conservatively allows passive contact from
zero, so these results do not rely on extending a contact-free promise from
unstamped plant truth.

No viability argument is needed for the containment claim: refusal holds,
and both hold and permitted motion respect the caps. Holding does not guarantee
that a moving ball misses. Liveness is demonstrated below, not claimed generally.

The release proof uses actual local IPC v9 transport, six-second takes, 10 ms
truth sampling, 20 ms publication/control, random 0–20 ms delivery delays and
1% additional 60 ms delays. All 40 takes pass: zero claim/belief violations,
600 ball-containment checks per take, all six directed pairs covered in dodge
and all five listening pairs in deaf. The intentionally unheard pair is absent,
not a violation. Every dodge responds 10 ms after its first in-flight sample,
and every deaf take contacts and falls. There are 1,340 projected requests,
no deadline misses, and a worst release IPC round trip of 0.373 ms.

Mesh miss is physical Golf collision-mesh separation near the encounter; the
other distance is the conservative geometry-clearance lower bound. Both are
sampled at 10 ms, not exact continuous-time minima. Negative deaf lower bounds
are overlapping enclosures; actual mesh contact separately confirms the hit.
These are complete-scene miss measurements, distinct from the earlier
idealized 0.362 m minimum permission gap. This scene includes dispatch holds,
delayed samples, the attached club, tee and target collision meshes. Its
smallest sampled mesh miss is 0.223816 m; the smallest sampled geometry lower
bound is 0.202353 m.

| Seed | Take | Mesh miss (m) | Clearance lower bound (m) | Response (ms) | Contact (s) | Fell | Queries | Worst (ms) |
|---|---|---:|---:|---:|---:|---|---:|---:|
| 1 | dodge | 0.228501 | 0.207019 | 10 | — | false | 67 | 0.276 |
| 2 | dodge | 0.245698 | 0.224139 | 10 | — | false | 67 | 0.218 |
| 3 | dodge | 0.239432 | 0.217912 | 10 | — | false | 67 | 0.242 |
| 4 | dodge | 0.234758 | 0.213242 | 10 | — | false | 67 | 0.259 |
| 5 | dodge | 0.250364 | 0.228811 | 10 | — | false | 67 | 0.266 |
| 6 | dodge | 0.223816 | 0.202353 | 10 | — | false | 67 | 0.259 |
| 7 | dodge | 0.250388 | 0.228811 | 10 | — | false | 67 | 0.260 |
| 8 | dodge | 0.234747 | 0.213242 | 10 | — | false | 67 | 0.255 |
| 9 | dodge | 0.239446 | 0.217912 | 10 | — | false | 67 | 0.258 |
| 10 | dodge | 0.245678 | 0.224139 | 10 | — | false | 67 | 0.373 |
| 11 | dodge | 0.228509 | 0.207019 | 10 | — | false | 67 | 0.259 |
| 12 | dodge | 0.255079 | 0.233485 | 10 | — | false | 67 | 0.261 |
| 13 | dodge | 0.230063 | 0.208575 | 10 | — | false | 67 | 0.272 |
| 14 | dodge | 0.244135 | 0.222582 | 10 | — | false | 67 | 0.291 |
| 15 | dodge | 0.240993 | 0.219468 | 10 | — | false | 67 | 0.257 |
| 16 | dodge | 0.233195 | 0.211686 | 10 | — | false | 67 | 0.220 |
| 17 | dodge | 0.251927 | 0.230369 | 10 | — | false | 67 | 0.259 |
| 18 | dodge | 0.225378 | 0.203909 | 10 | — | false | 67 | 0.261 |
| 19 | dodge | 0.248825 | 0.227254 | 10 | — | false | 67 | 0.257 |
| 20 | dodge | 0.236309 | 0.214799 | 10 | — | false | 67 | 0.248 |
| 1 | deaf | 0.000000 | -0.138598 | — | 4.260 | true | 0 | 0.000 |
| 2 | deaf | 0.000000 | -0.121323 | — | 4.260 | true | 0 | 0.000 |
| 3 | deaf | 0.000000 | -0.127605 | — | 4.260 | true | 0 | 0.000 |
| 4 | deaf | 0.000000 | -0.132316 | — | 4.260 | true | 0 | 0.000 |
| 5 | deaf | 0.000000 | -0.116612 | — | 4.260 | true | 0 | 0.000 |
| 6 | deaf | 0.000000 | -0.143309 | — | 4.260 | true | 0 | 0.000 |
| 7 | deaf | 0.000000 | -0.116612 | — | 4.260 | true | 0 | 0.000 |
| 8 | deaf | 0.000000 | -0.132316 | — | 4.260 | true | 0 | 0.000 |
| 9 | deaf | 0.000000 | -0.127605 | — | 4.260 | true | 0 | 0.000 |
| 10 | deaf | 0.000000 | -0.121323 | — | 4.260 | true | 0 | 0.000 |
| 11 | deaf | 0.000000 | -0.138598 | — | 4.260 | true | 0 | 0.000 |
| 12 | deaf | 0.000000 | -0.111901 | — | 4.260 | true | 0 | 0.000 |
| 13 | deaf | 0.000000 | -0.137028 | — | 4.260 | true | 0 | 0.000 |
| 14 | deaf | 0.000000 | -0.122894 | — | 4.260 | true | 0 | 0.000 |
| 15 | deaf | 0.000000 | -0.126035 | — | 4.260 | true | 0 | 0.000 |
| 16 | deaf | 0.000000 | -0.133887 | — | 4.260 | true | 0 | 0.000 |
| 17 | deaf | 0.000000 | -0.115042 | — | 4.260 | true | 0 | 0.000 |
| 18 | deaf | 0.000000 | -0.141739 | — | 4.260 | true | 0 | 0.000 |
| 19 | deaf | 0.000000 | -0.118183 | — | 4.260 | true | 0 | 0.000 |
| 20 | deaf | 0.000000 | -0.130746 | — | 4.260 | true | 0 | 0.000 |

Validation ran serially; wall times include command startup/builds.
Both clippy invocations used `--all-targets -- -D warnings`. The default tests
passed 227 tests (one ignored); bridge tests passed 305 (two ignored), including
the complete 40-take golf proof. Viewer unit tests passed all 24 checks.

| Check | Seconds | Result |
|---|---:|---|
| fmt | 0.246 | passed |
| clippy | 0.287 | passed |
| clippy-bridge | 0.242 | passed |
| tests | 15.808 | passed |
| tests-bridge | 61.355 | passed |
| viewer | 0.703 | passed |
| viewer-server | 1.066 | passed |
| live | 36.101 | passed |
| fore | 20.889 | passed |
| figure8 | 163.953 | passed |
| jobs | 726.733 | passed |
| probe | 2.462 | passed |
| browser | 225.353 | passed |
| golf-browser | 73.109 | passed |

The unchanged figure8 proof passed 1,200,860 requests; worst query 1.935202 ms, with zero deadline misses and violations.

The unchanged jobs proof passed 6,343,245 requests; worst query 2.177898 ms, with zero deadline misses and violations.

The complete browser regression passed, including mesh imports, picking, lifecycle,
controls, captions, corrupt STL, network/kernel fallback, the original live
layout and both golf takes. A focused rerun after widening the golf camera
verified that golfer 20 and target 22 are inside the viewport, the club and tee
are loaded, the ball marker is visible, and the upright/fallen poses render.
Generated geometry WASM was built from the existing pinned vendor source.

`node scripts/test-fore-live.mjs` also passed both takes using separate host
daemons and controllers. The final listening target moved 0.457499 m and
remained upright; the deaf target held its base and fell to 1.570796 rad.
There were zero invalid states, zero cap/claim violations and zero belief
violations. The runs performed 80,958 and 80,036 cap checks respectively;
248 and 111 belief checks were explicitly uncertain, not counted as successes.
The 5 ms flight substeps and per-sample physical-contact ingestion prevent the
20 ms publisher from skipping the mesh impact. These are host measurements,
not a measured QNX scheduling bound. No VM files or paths were inspected.

## Hosted golf recordings (15 December 2026)

The re-recorded two-node QNX takes are selectable at `?recording=fore` (dodge)
and `?recording=fore-deaf` (deaf). Jobs remains the hosted default. Both headers
identify three robots, `simulated: false`, 20 Hz and `golf_displacement` checks.
These are recordings of the robot plant on QNX, not footage of physical robots.
Both start at stored time 0.000; all times below are playback seconds. Poses are
rounded to millimetres and joint angles to three decimal places.

| Observation | Dodge | Deaf |
| --- | --- | --- |
| Retained frames / span | 208 / 10.350 s | 204 / 10.150 s |
| First airborne ball frame (strike evidence) | 3.550 s, following tee frame at 3.500 s | 3.550 s, following tee frame at 3.500 s |
| First target sidestep | 3.550 s, y = 0.007 m; same sampled frame as strike | None; y stays 0 |
| Target displacement at first ball frame beyond x = 16.5 m | 0.450 m at 4.800 s | Ball rebounds before crossing |
| Closest sampled ball surface to target collision mesh | 0.253421693 m at 4.750 s | 0.000000000 m at 4.800 s |
| Contact evidence | No fall or backward rebound | Fall first becomes 0.030 rad at 4.800 s; backward ball motion appears at 4.850 s |
| Fully fallen | Never; fall remains 0 | 1.571 rad at 5.850 s |
| Final cumulative claim checks / cap passes | 57,958 / 57,958 | 56,411 / 56,411 |
| Claim checks added between first and last retained frames | 53,556 | 52,014 |
| Final belief passes / uncertain | 57,716 / 242 | 56,300 / 111 |
| Claim violations / belief violations | 0 / 0 | 0 / 0 |
| Worst reported claim margin | 7.456033802354822 mm | 7.475714928596999 mm |
| Recording bytes, JSONL / gzip | 2,912,469 / 83,003 | 2,790,867 / 72,316 |
| Trajectory samples per emitted cone | 2–56 | 2–57 |
| Total trajectory samples per frame (all views, including absent cones) | 0–112 | 0–57 |
| Frames with a trajectory cone | 46 | 43 |
| Added trajectory field bytes per frame / total | 0–3,466 / 64,765 | 0–1,735 / 31,095 |

Trajectory byte counts include the leading comma, `trajectory_cone` key and its
compact JSON value, summed over all neighbors and views in the original JSONL;
they are uncompressed field overhead, not a difference between gzip file sizes.
Samples are 25 ms apart with a shorter final interval to ground contact; each cone
ends at `ground`, without a passive-contact segment. The strike frame holds 56
samples per listener in dodge and 57 in deaf. Dodge has cones for golfer 20 and
target 22; deaf has a cone only for golfer 20, never target 22.

At the dodge encounter (4.750 s, closest sampled mesh gap), the target's cone has
eight samples. Its sample nearest the target's x = 16.5 m is at x = 16.396 m,
z = 1.045 m, radius **0.029 m**, 0.041 s from the held state's sample time.
For comparison, the target's initial strike-frame prediction near the encounter
is x = 16.399 m, z = 1.043 m, radius **0.243 m** at prediction age 1.241 s.
These are recorded samples, not interpolated radii at exactly x = 16.5 m.
The deaf target has no trajectory radius at the encounter because it holds no
ball state. Ground truth overlays the target's cone only; select the golfer to
see the cone in the deaf take.

Every retained frame has zero violations, belief violations, unchecked samples,
invalid samples and dropped samples; both final cap-uncertain counts are zero.
Closing captions quote final cumulative counters. Trimming did not reset them:
the first frames already contain 4,402 and 4,397 checks respectively. The worst
margins are recorded claim margins, not physical miss distances.

The dodge target has a bounded ball neighbor when it starts moving. The deaf
target never has the ball in its neighbor list, although it hears the golfer.
The claim concerns containment in listeners' beliefs, so the deaf collision does
not itself violate it. The controller uses clearance-permitted 40 ms motion
portions (`demos/golf/src/scene.rs` and `demos/figure8/src/main.rs`). The 20 Hz recording
shows motion and views, but contains no individual permission replies and cannot
independently audit every 40 ms decision. Strike and dodge appearing in the same
frame does not establish zero sensor-to-controller latency.

Mesh gaps are reproducible without simulation or QNX access:

```sh
cargo run --features bridge --example recording_golf_gap -- \
  viewer/recordings/fore.jsonl.gz viewer/recordings/fore-deaf.jsonl.gz
```

This reconstructs recorded ball and target poses against the plant's collision
meshes, clamping the rounded final fall angle from 1.571 to its π/2 joint limit.
The minimum is over recorded frames, not continuous time. This deaf take has a
zero-gap contact sample; the subsequent rebound and growing fall joint also
establish impact. The dodge's 0.450 m sidestep differs from its 0.253 m mesh gap.

The caption tests pin address/backswing, strike, reception, immediate dodge,
passing, contact/rebound, fall, exact counters, durations, caption order and all
frame violations. They also assert cone ownership, strike sample counts, sample
limits and the dodge encounter sample. Ten temporary-copy mutation checks all
failed with exit 1: in each take delay caption 2 by 0.5 s, remove the strike,
inject a belief violation, remove all trajectory cones, and remove the dodge or
deaf fall. The committed originals were unchanged by mutation checks.

Validation: all 29 viewer tests and both committed-take golf browser cases passed.
The browser checks local meshes, default framing, captions, dodge/fall, reset,
ball-trail framing, cone visibility/ownership and absence of console exceptions.
No Rust changed; the mesh-gap reconstruction above was run, without rerunning
jobs or figure-eight proofs.

Both key images were recaptured and visually inspected at 3.550 s:
`docs/images/golf/fore-key.png` shows ground truth with the target's trajectory
cone; `docs/images/golf/fore-deaf-key.png` selects the golfer to show its cone.
The deaf target's own view and ground truth correctly have no trajectory cone.
The elevated side camera shows the full flight from left to right. The yellow
ball marker is enlarged for visibility; its two-second trail is observed truth,
not the predicted cone, and reconstructs on seeking or looping. Jobs retains its
existing camera and overlay default.
