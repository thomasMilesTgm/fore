# Plan

Working plan for the QNX Global Hackathon submission. Deadline: **Wednesday 16 Dec 2026, 06:00
AEDT** (15 Dec, 2:00 pm Eastern). Target: submitted by Tuesday evening.

## What we are submitting

1. **`fore`**, in the Robotics & Medical category (and in the running for the Grand Prize and the
   "Best Use of QNX-specific Technologies" bonus).
2. **A tutorial** for the Best Codelab / Tutorial bonus: Part 1 "Rust on QNX 8.0 in QEMU"
   (standalone, the submitted URL), Part 2 "Run a `fore` network".
3. **Maybe** an entry in Open-Source Contribution & Ports: golf_simulation's new robot API, built
   for `fore` and run on QNX. The work is on the `golf-sim-robots` and
   `golf-clearance-mesh-faces` branches of the DesignOnce fork; Tom opens the upstream PRs.

## The demo

One claim, shown and measured: **a robot is always inside the space its neighbors think it could be
in**, with no central coordinator.

- Two cells, each with reBot arms whose reach overlaps.
- A roboto_origin humanoid walks from one cell to the other on a slower "wireless" link.
- The viewer shows ground truth beside one robot's fog-of-war view. Turning up link latency grows
  the cones, and an arm slows or stops when a neighbor's cone crosses its planned path.
- On screen: violations of the claim (target: zero), cone size against latency, publish jitter.

Each QNX VM plays the companion computer from the README: it listens to a robot's joint states and
runs the twin.

## Architecture

A Cargo workspace: the `fore` library and daemon, three demo crates, a Rust launcher, and one web viewer.

| Piece | Runs on | Job |
| --- | --- | --- |
| `fore-{figure8,jobs,golf}-robot` | QNX VM | Stand-in for the robot and its controller. Simulates motion (`golf_simulation` for arms, path playback for the humanoid), emits joint states, asks `fored` whether its planned path is clear and slows or stops if not. |
| `fored` | QNX VM | The twin daemon. Joint states in, pose and cone out. Publishes on a QNX timer at fixed priority, tracks neighbors, answers local queries over native message passing, runs geometry on low-priority worker threads. |
| `fore-bridge` | Linux host | Passive observer. Collects ground truth and every robot's view, serves them to the viewer over WebSocket, checks the claim, records and replays runs. |
| `viewer/` | Browser | 3D view (golf enclosures today; real meshes through golf_js next). Ground truth, per-robot view, latency control, live metrics. Plays a committed recording with no other setup. |

Decisions:

- **Wire format:** UDP, one documented binary message: robot id, sequence, timestamp, joint state,
  plan and model id. Portable on purpose, so a non-QNX peer could join later.
- **`dt`:** each pair of robots estimates clock offset and delay from round-trip timestamps. `dt`
  is an upper bound on the age of a neighbor's last update.
- **Geometry:** golf_simulation loads each robot from its URDF and meshes, bounds every link's
  speed from the controller's joint caps, and certifies clearance between grown robots and the
  claim check (displacement bounds). `fore`'s own capsules and kinematics are gone (PR #5).
- **Wire state:** joints plus a model id (a hash of the URDF, meshes, caps and golf revision);
  every receiver rebuilds the bounds (PR #4).
- **Discovery:** one multicast group per cell; robots subscribe to the cells their query region
  touches. Fallback if multicast does not cross the VM bridge: a static peer list per cell.
- **Latency control:** added delay in `fored`'s receive path, set from the viewer. No host changes
  needed, and labelled as injected.
- **QNX-only code** lives in one module behind `cfg(target_os = "qnx")`: priorities, core pinning,
  timer pulses, message passing.

## Milestones

Each one ends with something that runs, committed.

### M0: foundations (Saturday)

- [x] Rebuild the VMs with 4 cores and a larger data disk; strip release binaries
  (`scripts/vm`).
- [x] Settle two unknowns: timer resolution for a 1 kHz loop, and multicast across the VM bridge.
- [x] Script that fetches the arm and humanoid meshes from their upstream repos
  (`scripts/fetch-models`). Uses the DM arm: the RS arm's original model has no upstream licence.
- [x] Viewer: five robots from the bridge, live or simulated (`viewer/`, `cargo run -p fore-launch -- five viewer`).
  Ground truth, neighbor views and cap and belief checks share the same stream.

### M1: two arms, live (Sunday)

- [x] Wire format (`src/wire.rs`, `docs/wire.md`).
- [x] Library under the twin: robot bounds and an upper bound on message age from ping and pong
  (`src/bounds.rs`, `src/clock.rs`). Started as `fore`'s own kinematics and capsules; now
  golf_simulation (see below). Each step reviewed by a clean reviewer; see `docs/design.md`.
- [x] QNX pieces: a publish ticker on a timer pulse, the query channel over native message passing
  by name, shared UDP sockets (`src/rt.rs`, `src/local.rs`, `src/net.rs`), proven on the VMs by
  `examples/qnx_ipc.rs`. Reviewed; the controller always gets control back within its timeout.
- [x] `fored` publishing, receiving and answering queries; `fore-robot` driving one arm per VM
  (`cargo run -p fore-launch -- arms start`). Arms slow and stop as the gap closes; a robot whose daemon dies holds
  position. Reviewed; all review fixes folded in.
- [x] `fore-bridge` checking the claim and feeding the viewer; viewer showing one robot's view
  (`src/bridge/`, `viewer/`). Reviewed; the cap check runs on each robot's own clock.
- **Done when:** two VMs run, and the viewer shows ground truth and one arm's view of the other.

### M2: the full story (Monday)

- [x] Path queries over message passing; arms slow or stop on a conflict.
- [x] Humanoid, second cell, subscription hand-over between cells (LEAVE message, cell regions
  from each robot's reach). Live on the VMs: hand-overs with 0 violations in 2 million link
  checks. Review in progress.
- [x] Latency control and claim checker. [x] Recording and replay; the viewer on GitHub Pages
  plays a committed QNX recording with captions (PRs #2, #3).
- [x] Thread-scaling benchmark (`examples/sizing.rs`). On a QNX node with golf geometry: about
  78 arms or 16 humanoids per CPU, compute only (13 Dec). [x] Sizing table in the README.
- [x] Exact geometry through golf, done as a full move onto golf_simulation instead of a layer.
- **Done when:** the whole demo runs start to finish without intervention. Done.

### M2.5: golf_simulation (Sunday 13 Dec, cut-off Monday 18:00, met Sunday)

- [x] golf_simulation robot API on the fork: URDF import with meshes and mimics, placements,
  certified speed bounds (with controller joint rates), clearance, displacement bounds,
  enclosures. Three review rounds, signed off, pushed to `golf-sim-robots`.
- [x] golf clearance fix (refinement left mesh faces), pushed to `golf-clearance-mesh-faces`.
- [x] Joint-state wire format and model ids (PR #4); `fore` on golf_simulation (PR #5). Two clean
  reviews; the first found two soundness bugs, fixed with regressions. Live on QNX: 0 missed
  periods, 1.35 million claim checks, 0 certificate failures.
- [x] Re-record the Pages demo on golf geometry and retime its captions (PR #6).
- [x] Viewer draws the real meshes, fetched at runtime from the upstream repos (PRs #7, #8).

### M2.6: robots as golf assemblies in Cinema (go/no-go Monday 14 Dec 12:00, met Sunday)

- [x] golf_simulation on the fork: URDF visual geometry beside collision geometry, links exported
  as a named nested golf assembly, owned reusable poses with packed world matrices, a wasm build
  check. Reviewed (one blocker: inline named materials), fixed, signed off.
- [x] golf_js robot binding through golf_bind: `Robot.from_urdf`, links, joints, visual and
  collision assemblies, `RobotPose` (122 KB of wasm).
- [x] Cinema JS keeps nested assembly hierarchy and adds `Model.setPlacements`. Reviewed (two
  blockers: panel refresh cost, sparse path arrays), fixed: 140-part restyle 63 ms to 3.8 ms.
  All pushed to `golf-sim-robots` at 1edfa308.
- [x] `fore` viewer on golf assemblies (PR #9): placements match the Rust twin within 5e-13 mm;
  on an RTX 2070 SUPER, Visual 34 fps and the other modes 60 fps; all robots in about 18 s.
- [x] Neighbour cones steady: the bridge reports the peak age in each frame interval; demo
  re-recorded (0 claim and 0 belief violations in 2,598,978 checks).
- [ ] Tom: run Buck2 and `bargo chores` on both fork branches, then open the upstream PRs.

### M3: ship (Tuesday)

- **Feature freeze at midday.** After that, only fixes and polish.
- [x] README finished: live viewer and credited still, QNX mechanisms with file/function pointers,
  QNX compute sizing table, measured results, build and replay instructions; "work in progress" removed.
- [ ] Demo video linked from the README after upload.
- [x] Licence files, model credits and licences; GitHub detects Apache-2.0, with the
  MIT OR Apache-2.0 choice retained in the README and Cargo metadata.
- [x] Tutorial Parts 1 and 2 published (PRs #11 and #13). Every QNX step in both was run on the
  VMs on 13 Dec.
- [x] Pages workflow on Node 24 actions, pinned by SHA (PR #12).
- [x] Figure-eight demo (PRs #15, #16): the humanoid walks between each cell's arms. In cell A it
  stops until the arms tuck; in cell B the arms tuck early and it never slows. Arms hear only their
  own cell. Re-recorded on QNX: 155.4 s, 0 certificate failures in 2,695,886 claim checks.
- [x] Jobs demo (PR #18), now the hosted recording; the figure eight stays at `?recording=figure8`
  and in Tutorial Part 2. A parcel circulates A1 → A2 → tray → humanoid → B1 → B2 → tray →
  humanoid → A1. At each hand-off the humanoid's clearance stops it until arm 1 pulls back.
  Environment modelled with golf. Recorded on QNX: 156.4 s, four hand-offs, 0 certificate
  failures in 2,714,396 claim checks, 0 missed queries.
- [x] Hosted both QNX golf takes with event-checked captions, recording links, golf framing,
  browser captures and measured gaps; Jobs remains the default.
- [x] Devpost text, video script and recording checklist drafted for Tom's review.
- [ ] Tom: record, edit and upload the video (public YouTube, under three minutes).
- [ ] Tom: decide the open-source entry, eligibility and form questions; paste the text; submit.

## If we fall behind

Cut in this order:

1. Open-source contribution submission
2. Golf assemblies in the viewer (keep the mesh viewer of PR #8)
3. Second cell and hand-over (humanoid walks through one cell)
4. Live latency control (show two fixed latencies)
5. Tutorial Part 2

Never cut: the claim checker, the viewer, the video, Tuesday's freeze.

## Risks

| Risk | Plan |
| --- | --- |
| Clearance on real arm geometry may be too slow | Measured: golf_simulation's 8-neighbour query is 47 µs (arm) and 263 µs (humanoid) on the host, inside the 20 ms period. |
| Timing measured in a VM is not a guarantee | Say so in the README and video; show the mechanism and the contrast. |
| VMs above 4 cores are untested | Benchmark at 2 and 4 in a VM; try a larger VM for 8, otherwise report 8 from the host and label it. |
| Model licences ([arm](https://github.com/Seeed-Projects/reBot-DevArm/blob/afdbca95a088a2510375db7808abb2e0a36ac44b/LICENSE) and [humanoid](https://github.com/Roboparty/roboto_origin/blob/d94afba45ef029c5f77a268751ee638cc64c84d0/modules/rpo_description/LICENSE) CERN-OHL-W-2.0) | Fetch meshes by script, never commit or serve them; the viewer fetches them from upstream. |
| Host network setup is lost on reboot | Steps are in `SETUP.md`. |

## Already proven

- Rust builds for `x86_64-pc-qnx` and runs on QNX 8.0 VMs.
- TCP and UDP between two VMs (`examples/net_smoke.rs`).
- `golf` modelling, Booleans, clearance and STEP import on QNX (`examples/golf_smoke.rs`).
- `golf_simulation`'s robot arm example on QNX, about 1.4 times faster than real time.
- QNX priorities, core pinning, timer pulses and message passing with priority inheritance, called
  from Rust (`examples/qnx_rt.rs`).
- A 1 kHz loop at priority 50 holds its 1 ms spacing to about 5 µs on average (99th percentile
  16 µs) with every core loaded; at the load's priority it is off by 6.6 ms (re-run 13 Dec for the
  tutorial). Fore uses whole-millisecond periods with the VMs' default nominal 1 ms tick;
  see [clock configuration and QNX sources](docs/design.md#publishing-on-qnx).
- Multicast between nodes and to the host, with groups kept separate
  (`examples/mcast_smoke.rs`). The host has to join on the VM bridge's address.

## Decisions needed

- Where the tutorial is hosted (suggestion: GitHub Pages from this repo). The repository is
  public (not yet publicised); the viewer is live at https://thomasmilestgm.github.io/fore/.

## Submission checklist

- [x] Public repository with a licence file detected on the repository page
- [x] Build and run instructions naming the QNX version, target and toolchain
- [x] Text description of features and functionality
- [x] Explanation of QNX use, pointing at files and functions, with a live viewer and still
- [ ] QNX explanation linked to demo footage after video upload
- [ ] Video under three minutes, public on YouTube, no third-party trademarks or copyrighted music
- [ ] Category selected: Robotics & Medical
- [ ] Tutorial URL entered in the codelab field

## Workspace restructure (15 Dec)

- [x] Extract controller connection/publication API and standalone figure8, jobs and golf crates.
- [x] Configure the demo-agnostic daemon with JSON; use demo-owned bridge inputs.
- [x] Replace deployment/viewer shell wrappers with a tested Rust command planner and launcher.
- [x] Complete final proof comparison, host/browser checks and QNX cross-build; proof comparison noted in `docs/measurements.md`.
- [x] Tom: run the QNX deployment trials. Golf, jobs and figure eight built, pushed, started and stopped through the launcher with node overrides; zero violations.
