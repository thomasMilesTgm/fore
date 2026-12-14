# Fore! /fɔː/

`fore` is a distributed digital twin for robots on QNX 8.0. Each robot owns its twin and
shares it with nearby robots, without a central coordinator.

The claim: **a robot is always inside the space its neighbors think it could be in**, under
stated geometry, speed and clock assumptions. The demo checks sampled poses; it is not a safety
certification or a proof of continuous containment.

**[Open the live viewer](https://thomasmilestgm.github.io/fore/)** — it replays a recorded QNX run.
Select a robot to see its neighbors' possible positions. During the injected receive delay,
older information grows larger cones and the controller slows or holds position.

[![Arm-b1’s view at 31.0 seconds: the humanoid stopped with the parcel at B1’s hand-over spot, its cone overlapping B1’s, cell A’s arms in fog](docs/images/viewer-neighbours.png)](https://thomasmilestgm.github.io/fore/)

Viewer capture at 31.0 s with arm-b1 selected and Visual + claim overlay. The humanoid carries
the parcel from cell A; B1 is reaching into the hand-over spot, so the humanoid's own clearance
check has stopped it short. Green cones surround the neighbors arm-b1 hears; cell A's arms are in
fog, because an arm never hears the other cell.
Robot models and renderer are credited below; this is a rendered still, not redistributed mesh
data.

The two QNX golf takes are also available: [dodge](https://thomasmilestgm.github.io/fore/?recording=fore)
and [deaf target](https://thomasmilestgm.github.io/fore/?recording=fore-deaf). The listening target
sidesteps out of its predicted ball trajectory cone; the deaf target has no ball
cone and is hit and falls. Select the golfer to see its cone in the deaf take.
Both report zero claim violations.
The viewer's link row switches between Jobs and the two takes; Jobs stays the default.
See [timings, sampled mesh gaps and counter scope](docs/measurements.md#hosted-golf-recordings-15-december-2026).

[![The target’s predicted ball trajectory cone just after strike at 3.550 seconds](docs/images/golf/fore-key.png)](https://thomasmilestgm.github.io/fore/?recording=fore)

Dodge at 3.550 s in ground truth, showing the target’s predicted trajectory cone.
The yellow ball marker is enlarged for visibility; the later closest sampled mesh
gap is 0.253 m. Models and renderer
are credited below.

## How it works

A robot publishes joint positions, base pose and a model hash. Its neighbors reconstruct the
geometry with `golf_simulation` and grow it by each link's speed bound times the age of the sample.
A late publication makes the cone larger, never younger. Multicast subscriptions follow spatial
cells, so robots exchange states where their reach overlaps.

| Piece | Job |
| --- | --- |
| `fore-{figure8,jobs,golf}-robot` | Simulated robot and controller; sends joints and asks whether its plan is clear. |
| `fored` | QNX twin daemon; publishes states, tracks neighbors and answers clearance queries. |
| Demo bridge binaries / `fore-bridge --replay` | Host observer; checks sampled ground truth and records frames for the viewer. |
| `viewer/` | Shows meshes, held states, cones and recorded check results. |

The bridge is demo instrumentation, not a coordinator. Robots do not depend on it.
Unknown models, unbounded ages or a missing query reply make the controller hold position.
[Design and assumptions](docs/design.md) · [Wire protocol](docs/wire.md)

## QNX mechanisms

QNX controls when the twin samples, publishes and answers its controller. Bounded sample age is
what turns a speed bound into a useful spatial bound. Network delay still enlarges the cone.

| Mechanism | Use in fore | Source: file and function/type |
| --- | --- | --- |
| Monotonic timer pulses, absolute deadlines | Wake periodic work; count missed periods from elapsed time and drain queued pulses. | [src/rt/qnx.rs](src/rt/qnx.rs): `Timer::start`, `Timer::wait`, `Timer::receive_tick` |
| `SCHED_FIFO` priorities | Keep publishing above background work; the query server inherits the caller's priority. | [src/rt.rs](src/rt.rs): `set_fifo_priority`, `Priority`; [src/bin/fored.rs](src/bin/fored.rs): `publish`, `serve` |
| `ThreadCtl(_NTO_TCTL_RUNMASK)` | Pin the publishing thread to its assigned core. | [src/rt/qnx.rs](src/rt/qnx.rs): `pin_to_cpu` |
| Private pulse channel and side connection | Deliver timer events without using a file-descriptor connection id. | [src/rt/qnx.rs](src/rt/qnx.rs): `Channel::create`, `Connection::attach` |
| `name_attach` / `name_open`, `MsgSend` / `MsgReceive` / `MsgReply` | Find the local twin by name and serve synchronous clearance requests with priority inheritance. | [src/local/qnx.rs](src/local/qnx.rs): `Server::bind`, `Client::connect`, both `exchange` methods |
| `TimerTimeout` on send and reply | Release a controller whose twin does not answer; retries retain the original deadline. | [src/local/qnx.rs](src/local/qnx.rs): `Client::exchange` |
| Explicit channel without `_NTO_CHF_UNBLOCK` | Let the kernel enforce the timeout without waiting for the server's permission. | [src/local/qnx.rs](src/local/qnx.rs): `Server::bind` |
| Disconnect pulses | Detach server-side connections when clients close or die. | [src/local/qnx.rs](src/local/qnx.rs): `heed` |
| Multicast UDP and loopback sockets | Share cell states, join relevant groups and receive the local joint bus. Portable sockets, also run on QNX. | [src/net.rs](src/net.rs): `listener`, `sender`, `loopback_listener`, `send_multicast_by` |
| SDP kernel ABI declarations | Supply missing timer/name-service calls and QNX's receive-id width and timer layout. | [src/qnx_sys.rs](src/qnx_sys.rs): `MsgReceive`, `MsgReply`, `Rcvid`, `Itimerspec` |

Fore relies on QNX's default nominal **1 ms clock tick** and accepts whole-millisecond periods;
it does not change `ClockPeriod`. See [clock configuration](docs/design.md#publishing-on-qnx).

## Measured results

All figures below are observations, not worst-case bounds. Methods and conditions are in
[measurements](docs/measurements.md).

| Evidence | Result |
| --- | --- |
| [Hosted recording](docs/measurements.md#hosted-jobs-recording-14-december-2026): five robots, two QNX VMs, parcel jobs, 156.437 s | 2,714,396 link claim checks; zero certificate failures, 6,186 cap-uncertain checks and 0 unchecked samples. Four hand-offs show the humanoid stopping, arm 1 retreating, placement and pickup. Figure eight remains available with `?recording=figure8`. |
| [Scheduling under load](docs/measurements.md#qnx-scheduling-and-message-passing-13-december-2026): 1 kHz loop, priority 50 | Mean absolute interval error 4.9 µs, p99 15.6 µs; at the load's priority, mean 6,614.9 µs. |
| [Native messages and timeout](docs/measurements.md#qnx-scheduling-and-message-passing-13-december-2026) | Priority-40 client served at 40; mean round trip 4.1 µs. A 5 ms timeout returned after 5.29 ms against a stalled server. |

**QNX golf compute sizing, 13 December 2026**, on node1 (four-core QNX 8.0 VM):
publish at 50 Hz and query at 100 Hz against eight same-model neighbors.

| Robot | Links | Publish mean / p99 µs | Query mean / p99 µs | Mean core share | Robots on 1 / 2 CPUs |
| --- | --- | --- | --- | --- | --- |
| reBot arm | 10 | 0.3 / 0.5 | 45.0 / 50.7 | 0.45% | 78 / 168 |
| Humanoid | 24 | 0.3 / 0.3 | 255.8 / 323.5 | 2.56% | 16 / 30 |

Fleet figures are bracketed trial results with no missed periods and at most 50% of each
10 ms period spent in work. They exclude networking, IPC and concurrent ingestion;
mean core share is not a schedulability guarantee.
[Method, samples and capacity brackets](docs/measurements.md#qnx-golf-compute-sizing-13-december-2026).

## Build, run and replay

Use an x86_64 Linux host, **QNX SDP 8.0**, QEMU and Rust **nightly** with `rust-src`.
The QNX target is **`x86_64-pc-qnx`**, linked by SDP's `qcc`.
[rust-toolchain.toml](rust-toolchain.toml) selects nightly;
[.cargo/config.toml](.cargo/config.toml) enables `-Zbuild-std` for `std` and `panic_abort`.

After loading your SDP environment and creating the two nodes as described in [SETUP.md](SETUP.md):

```bash
cargo run -p fore-launch -- jobs build
scripts/fetch-models
cargo run -p fore-launch -- jobs push
cargo run -p fore-launch -- jobs start
cargo run -p fore-launch -- jobs viewer
# When finished:
cargo run -p fore-launch -- jobs stop
```

The `five` demo sends the humanoid around a figure eight through both cells' arm gaps. Cell A's
arms yield late, so the humanoid stops and then passes; cell B's arms tuck early so it passes at
full speed. Each controller decides from its own twin's answers. Run `cargo run -p fore-launch -- five viewer --simulate`
for the same controller demo on the host, without QNX. The host simulation releases motion
after 100 ms; it does not use the production startup barrier. The humanoid joins both cells
and stays in both (2 joins, 0 leaves); arms hear only their cell partner and the humanoid.
LEAVE is sent when a robot moves beyond a cell's departure threshold, which this route never
does. The two-arm layout remains available.

The `jobs` demo circulates a 0.16 m parcel between elevated arms and a humanoid
courier. Arm 2 knocks it from a 1.10 m platform into a 0.75 m collection tray;
the humanoid picks it up and places it at the other cell's platform edge. Arm 1
reaches over that spot, stopping the incoming courier for 1.5–4 s before yielding
aside. The courier places and steps back before arm 1 completes its pick.
The arm's approach remains subject to its own clearance gate.
No crouching or hand-to-hand clearance exception is used. Try
`cargo run -p fore-launch -- jobs viewer --simulate` on the host. `fored` loads `demos/jobs/daemon.json`, and `fore-jobs-robot` owns the jobs controller; `cargo run -p fore-launch -- jobs start` supplies the full
fleet configuration.

The `jobs` demo requires restarting all five robots together. A lone holder restart can lose
the only published parcel state, and a lone A1 restart can reseed it. Parcel ownership is not
persisted; restart recovery would require a durable ownership protocol. Coordinated restart
is the supported demo operation.

`cargo test -p fore-jobs --release --features bridge --test jobs_environment` verifies the golf
environment, robot waypoint clearances and parcel contacts.
`cargo run -p fore-jobs --example jobs_reach` additionally checks the FK attachment points.
`cargo run -p fore-jobs --release --features bridge --example jobs_proof` checks three full
cycles under 75 s, each hand-over’s continuous humanoid stop and pick after the
humanoid steps clear, box continuity, complete pair coverage, no clearance stop longer than 15 s,
and zero claim/belief violations.
See [the jobs design and acceptance report](docs/design.md#jobs-parcel-demo).
`five` remains the figure-eight layout used by Tutorial Part 2; `arms` is unchanged.

Live viewing selects a demo crate through the launcher. For example,
`cargo run -p fore-launch -- jobs viewer` fetches models, builds `fore-jobs-bridge` and starts
it with the page server. `FORE_BRIDGE_BIN` can select an already-built host binary.

Replay locally with the small Rust launcher and Python 3, without QNX or model downloads:

```bash
cargo run -p fore-launch -- five viewer --replay viewer/recordings/demo.jsonl.gz
```

Open the printed URL. Replay has pause, seek and speed controls. Choose **Visual + claim overlay**
to see collision geometry, published enclosures and the selected robot's neighbor cones.
The browser displays recorded results; it does not run the claim checker. Models load from pinned
upstream sources, with capsules as the fallback. A fresh checkout has no generated WASM, so it
shows capsules only: run [`scripts/build-viewer-vendor`](scripts/build-viewer-vendor) first (Rust
1.99.1 with `wasm32-unknown-unknown`) to see the robot assemblies and collision overlay locally, or
use the [hosted viewer](https://thomasmilestgm.github.io/fore/). See [viewer details](docs/viewer-meshes.md).

Tutorial: [Part 1: Rust on QNX 8.0 in QEMU](docs/tutorial/part-1-rust-on-qnx.md).
See [SETUP.md](SETUP.md) to run the network and viewer.

## What's real and what isn't

- QNX runs the daemons and controllers in QEMU VMs. The robots are simulated; humanoid walking
  is kinematic playback, not a balance controller.
- VM timing demonstrates the mechanisms, not a hardware timing guarantee.
- Checks cover sampled poses of held states visible to the bridge, not all states or motion
  between samples. Passes depend on model geometry, enforced speed caps and clock bounds.
- A failed displacement certificate can reflect a conservative bound; it does not alone prove
  that geometry escaped. The separate belief check also assumes bounded transit differences.
- The viewer's rounded, capped display geometry is not a containment certificate.
  See [the claim check](docs/design.md#the-claim-check).

## Credits and licences

- [DesignOnce](https://github.com/designonce/DesignOnce): `golf`, `golf_simulation`, `golf_js`
  and Cinema JS, **MIT OR Apache-2.0**. Fore uses the
  [`golf-sim-robots` fork branch](https://github.com/thomasMilesTgm/DesignOnce/tree/golf-sim-robots),
  pinned in [Cargo.toml](Cargo.toml) and [the viewer build script](scripts/build-viewer-vendor).
- [Three.js](https://threejs.org/), **MIT**; [included licence](viewer/vendor/cinema-js/LICENSE-three.txt).
- [reBot-DevArm](https://github.com/Seeed-Projects/reBot-DevArm/tree/afdbca95a088a2510375db7808abb2e0a36ac44b),
  DM arm, commit `afdbca95a088a2510375db7808abb2e0a36ac44b`,
  [CERN-OHL-W-2.0](https://github.com/Seeed-Projects/reBot-DevArm/blob/afdbca95a088a2510375db7808abb2e0a36ac44b/LICENSE).
- [roboto_origin](https://github.com/Roboparty/roboto_origin/tree/d94afba45ef029c5f77a268751ee638cc64c84d0),
  commit `d94afba45ef029c5f77a268751ee638cc64c84d0`,
  [CERN-OHL-W-2.0](https://github.com/Roboparty/roboto_origin/blob/d94afba45ef029c5f77a268751ee638cc64c84d0/modules/rpo_description/LICENSE).

Robot models are fetched, never committed; they retain their upstream licences.
Fore is licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

The golf-ball motion model is the start of a “fore!” demo: a fast object shares
its trajectory model so another robot can plan against a predicted cone instead
of a top-speed blob. It now includes deterministic quadratic drag, bounded
integration error, 0.2 m/s² residual uncertainty, and a passive-contact envelope.
Club strikes and unknown or energy-adding contacts retain conservative fallback.

Run `cargo run -p fore-launch -- fore viewer --simulate` for the golf scene, or use `--layout fore-deaf`
to see the target hit and topple. `cargo run -p fore-launch -- fore start` and `fore-deaf` run the three
controllers across the two nodes. The golfer's attached club strikes a ball toward a target
16.5 m away. As with the arms' watched-robot advisory, the predicted flight chooses a sidestep;
only positive clearance over a 40 ms portion grants movement, refreshed every 20 ms through
local IPC v9. The joke has a real point: a fast object can share its trajectory model, and a
robot can choose against its predicted arc while checking permission against conservative
cones. The trajectory tube shows the held ball state’s predicted flight and growing
radius through ground contact, in each listener’s view and in ground truth when
the target holds one. The yellow
ball halo is a visibility marker, not collision geometry. Run
`cargo run -p fore-golf --release --features bridge --example fore_proof` for 20 seeds of each take,
including IPC deadlines, containment and all listening pairs. See the
[scene contract](docs/design.md#fore-golf-scene) and [measurements](docs/measurements.md).
