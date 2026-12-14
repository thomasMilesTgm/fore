# Part 2: Run a fore network

Run two robot arms on QNX, then add a second cell and a walking humanoid.
Watch what each robot knows about its neighbours. Add delay, stop a daemon, and replay a run.

Start with [Part 1](part-1-rust-on-qnx.md). You need its two VM images, host network,
Rust toolchain and QNX SDP. Run commands from the repository root in Bash.
**Host**, **Terminal A** and **Terminal B** all mean shells on the Linux host.
Commands through `scripts/vm ssh` run inside a guest.
You also need Python 3 and Git for the model downloader.

**Validation:** on 13 December 2026, these steps ran on this project's two QNX 8.0 VMs.
Each VM had four cores, and the host was idle. The run covered model checks, host and QNX builds,
deployment, both layouts, delay, daemon restart, the figure eight, recording, replay and shutdown.
Steps 5–8 were rerun on 14 December 2026 on the five-robot figure-eight layout.
The models were already up to date. Delay used the same WebSocket message as the viewer slider:
200 ms, then 0 ms in the earlier run; 150 ms, then 0 ms in the rerun. The markers below identify those actions.
Timings, counters and addresses will differ on your machines. Output blocks are short excerpts.

## 1. Fetch the models and build

Each robot has two processes. `fore-figure8-robot` simulates its joints and asks whether its next
motion is clear. `fored` shares those joints and answers using its neighbours' growing cones.
The host's `fore-figure8-bridge` checks sampled motion and feeds the browser.

**Host:**

```bash
scripts/fetch-models
cargo build -p fore-figure8 --features bridge --bin fore-figure8-bridge
```

The downloader puts the pinned arm and humanoid models in `models/rebot_arm` and `models/rpo`.
It prints each download's source and size. This run found both models already present:

Example output:

```text
rebot_arm: up to date
rpo: up to date
```

These messages come from [`scripts/fetch-models:37`](../../scripts/fetch-models#L37).
Troubleshooting: `models/` must be a real directory, not a symlink.
Both daemons load both models.
Their model identities must agree, including mesh digests and speed caps.
See [model identity](../design.md#model-identity-and-receiver-requirements) for the full rule.

**Host:**

```bash
cargo run -p fore-launch -- arms build
```

Historical QNX output below retains the `fore-robot` log prefix. The controller executable is now
`fore-figure8-robot`; log names and messages are unchanged.

Example output (excerpts):

```text
   Compiling fore v0.1.0 (/home/user/code/qnx-hackathon/fore-tutorial-2)
    Finished `release` profile [optimized] target(s) in 51.61s
```

This sources `${QNX_SDP:-$HOME/qnx800}/qnxsdp-env.sh`, then runs
`cargo build --release --target x86_64-pc-qnx -Zbuild-std -p fore --bin fored -p fore-figure8 --bin fore-figure8-robot`
([`launcher`](../../launch/src/lib.rs)).
The binaries go in `target/x86_64-pc-qnx/release/`. The bridge stays on Linux.

## 2. Deploy and start two arms

Part 1 stopped the VMs. Bring them back after checking its host network setup.

**Host:**

```bash
for node in node1 node2; do
    scripts/vm start "$node"
    scripts/vm wait "$node"
done
cargo run -p fore-launch -- arms stop
cargo run -p fore-launch -- arms push
cargo run -p fore-launch -- arms start
```

Example output (excerpts):

```text
node1 is already running
172.31.1.83
node2 is already running
172.31.1.139
stopped the robots on node1
stopped the robots on node2
pushed to node1
pushed to node2
ready daemon 1 (rebot-arm) on node1
ready daemon 2 (rebot-arm) on node2
started controller 1 (rebot-arm) on node1
started controller 2 (rebot-arm) on node2
```

These VMs were already running. If stopped, `start` prints a console path instead
([`scripts/vm:102`](../../scripts/vm#L102)). `wait` prints each VM's address.
Stopping the robots first lets `push` replace the binaries. It also copies the geometry to
`/data/models/`.

Sources: [`launcher`](../../launch/src/lib.rs),
[`launcher`](../../launch/src/lib.rs) and
[`launcher`](../../launch/src/lib.rs).
All daemons become ready before any controller starts. Each gets the initial fleet through
`--expect`. Controllers hold until the expected neighbours have states and clock bounds.

**Host:**

```bash
cargo run -p fore-launch -- arms status
cargo run -p fore-launch -- arms logs node1 20
cargo run -p fore-launch -- arms logs node2 20
```

Example output (excerpts):

```text
== node1
10592277 fored               50f RECEIVE        publish
10649622 fore-figure8-robot  40f RECEIVE        1
== node2
 8462357 fored               50f RECEIVE        publish
 8519702 fore-figure8-robot  40f RECEIVE        1
== /data/log/fore-robot-1.log
fore-robot: startup released: expected neighbours have states and clock bounds
fore-robot: seq 201 speed 1.00 slowest 0.00 Measured { gap_m: 0.6003619, neighbour: 2, neighbour_age_ns: 20320879 } server priority 40 queries 101 unanswered 0 round trip mean_us 22.4 max_us 37.4 …
== /data/log/fored-1.log
fored: ready: sockets open and all workers started
fored: publishing: joint states are arriving
fored: published 311 missed 0 send_failed 0 unpublishable 0 heard 255 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 8 queries 624 untrusted_plans 0 gap_m 0.082 hold_ms 0 set_delays 0 neighbours 1 [robot 2 age_us 27142 delay_us 129] …
== /data/log/fore-robot-2.log
fore-robot: startup released: expected neighbours have states and clock bounds
fore-robot: seq 100 speed 1.00 slowest 1.00 Measured { gap_m: 0.6099198, neighbour: 1, neighbour_age_ns: 10466250 } server priority 40 queries 100 unanswered 0 round trip mean_us 23.3 max_us 126.9 …
== /data/log/fored-2.log
fored: ready: sockets open and all workers started
fored: publishing: joint states are arriving
fored: published 520 missed 0 send_failed 0 unpublishable 0 heard 316 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 8 queries 522 untrusted_plans 0 gap_m 0.077 hold_ms 0 set_delays 0 neighbours 1 [robot 1 age_us 14393 delay_us 190] …
```

`status` prints `== node1` and `== node2`, process rows, and each log's last line.
`logs` prints headings such as `== /data/log/fored-1.log`
([`launcher`](../../launch/src/lib.rs), [`launcher`](../../launch/src/lib.rs)).
Sources: [`src/bin/fored.rs:394`](../../src/bin/fored.rs#L394),
[`src/bin/fored.rs:951`](../../src/bin/fored.rs#L951) and
[`demos/figure8/src/main.rs`](../../demos/figure8/src/main.rs).
Use a larger line count if startup has scrolled out of the last 20 lines.

The daemon's counters include `published`, `missed`, `heard`, `queries`, `gap_m` and `hold_ms`
([`src/bin/fored.rs:988`](../../src/bin/fored.rs#L988)).
`published` and `queries` should increase. `missed` counts publish deadlines missed.
The controller reports `speed`, `slowest`, `unanswered` and round-trip times
([`demos/figure8/src/main.rs`](../../demos/figure8/src/main.rs)).
`slowest` is the lowest speed scale during the last reporting interval. It is not a joint speed.

The [publish loop](../../src/bin/fored.rs#L604) uses Part 1's timer ticker every 20 ms,
at priority 50 on one CPU. Published states retain the joint sample time.
The [query server](../../src/bin/fored.rs#L482) uses the named channel `fore-query-<id>`.
On QNX it inherits the controller's priority. The controller allows 5 ms for a reply,
then holds position. [Queries](../design.md#queries) explains the clearance rule.

## 3. Open the live viewer and add delay

**Terminal A:**

```bash
cargo run -p fore-launch -- five viewer --interface 172.31.1.1 --verbose
```

Example output (excerpts):

```text
viewer: open http://localhost:8123/?live
viewer: Ctrl-C stops it
fore-bridge: listening on 172.31.1.1 for cells [0, 1], ground truth and views
fore-bridge: viewers connect to ws://localhost:8124
fore-bridge: 1 s  450 msg/s  2/5 robots live  2 views  0 viewers  checked 1970  cap certificate failed 0  unchecked 2 …
```

Open `http://localhost:8123/?live`. Leave Terminal A running.
The script starts both the bridge and the page server. Do not start another bridge on port 8124.
The URL comes from [`launcher viewer`](../../launch/src/main.rs).
The bridge prints its listener and WebSocket addresses
([`src/bridge/runner.rs`](../../src/bridge/runner.rs),
[`src/bridge/runner.rs`](../../src/bridge/runner.rs)). Their order can vary.
The bridge knows the five-robot scene, so `2/5 robots live` is right for this layout
([`src/bridge/runner.rs`](../../src/bridge/runner.rs)).
Capsules remain available while meshes load, or if a model or renderer fails to load.

Select **arm-a1**. Choose **Visual + claim overlay** or **Capsules** in the geometry selector.
The neighbour cone shows where arm-a2 could be, given the state arm-a1 holds and its age.
The displayed cone and age use the peak over the frame interval. The gap is instantaneous.
Move **Injected delay** from 0 to 200 ms. Watch the cone widen.
Arm-a1 should slow or hold when its planned clearance shrinks. Compare several motion cycles;
its speed also changes with the scripted pose. The daemon log shows the held age and the hold.

Example output (excerpts):

```text
$ (viewer slider: arm-a1 delay 200 ms)
```

The slider delays incoming states at the selected robot. It does not slow the network itself.
The labels and 0–200 ms range come from
[`viewer/index.html:114`](../../viewer/index.html#L114).
The bridge sends the command to the daemon's learned address
([`src/bridge/runner.rs`](../../src/bridge/runner.rs)).
The daemon applies it in [`src/bin/fored.rs:868`](../../src/bin/fored.rs#L868).

**Terminal B:**

```bash
cargo run -p fore-launch -- arms logs node1 5
```

Example output (excerpts):

```text
== /data/log/fore-robot-1.log
fore-robot: seq 9250 speed 0.00 slowest 0.00 Measured { gap_m: -0.31015593, neighbour: 2, neighbour_age_ns: 217703188 } server priority 40 queries 100 unanswered 0 …
== /data/log/fored-1.log
fored: published 4621 missed 0 send_failed 0 unpublishable 0 heard 4561 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 94 queries 9242 untrusted_plans 0 gap_m -0.344 hold_ms 200 set_delays 1 neighbours 1 [robot 2 age_us 226631 delay_us 114] …
```

Look for `hold_ms 200` in the daemon and a reduced `speed` or `slowest` in the controller.
In step 2, arm-a1 reported `age_us 27142` with `hold_ms 0`. Here it reports
`age_us 226631` with `hold_ms 200`, and the controller holds at `speed 0.00`.
Those fields come from the status formats cited in step 2.
The controller uses full speed at a gap of at least 0.15 m, stops at 0.05 m or less,
and scales between them. An untrusted neighbour also means stop.
Return the slider to **0 ms** before continuing. Wait for fresh states and clearance to recover.
This run first crept at `speed 0.02`,
then reached `speed 1.00`. Clearing delay does not guarantee immediate full speed.

Example output (excerpts):

```text
$ (viewer slider: arm-a1 delay 0 ms)
== /data/log/fore-robot-1.log
fore-robot: seq 9956 speed 0.02 slowest 0.00 Measured { gap_m: 0.05205717, neighbour: 2, neighbour_age_ns: 12108679 } server priority 40 queries 101 unanswered 0 …
fore-robot: seq 10358 speed 1.00 slowest 0.27 Measured { gap_m: 0.5080724, neighbour: 2, neighbour_age_ns: 8956986 } server priority 40 queries 101 unanswered 0 …
== /data/log/fored-1.log
fored: published 5172 missed 0 send_failed 0 unpublishable 0 heard 5112 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 105 queries 10345 untrusted_plans 0 gap_m 0.436 hold_ms 0 set_delays 2 neighbours 1 [robot 2 age_us 25867 delay_us 135] …
```

## 4. Stop one daemon and watch its neighbour

Keep the `arms` layout for this step. Node 2 has exactly one daemon: arm-a2's.
Let the arms run for several seconds before stopping it.

**Terminal B:**

```bash
scripts/vm ssh node2 'slay -f fored'
```

Status lines are written once a second. Wait a few seconds, then read the logs; repeat if needed:

```bash
cargo run -p fore-launch -- arms logs node2 5
cargo run -p fore-launch -- arms logs node1 5
```

Example output (excerpts):

```text
== /data/log/fore-robot-2.log
fore-robot: seq 11569 speed 0.00 slowest 0.00 twin not answering queries 0 unanswered 101 …
== /data/log/fore-robot-1.log
fore-robot: seq 11364 speed 0.62 slowest 0.00 Measured { gap_m: 0.1122361, neighbour: 2, neighbour_age_ns: 21008508 } server priority 40 queries 101 unanswered 0 …
fore-robot: seq 11465 speed 0.00 slowest 0.00 Measured { gap_m: -1.8152063, neighbour: 2, neighbour_age_ns: 551308904 } server priority 40 queries 101 unanswered 0 …
fore-robot: seq 11766 speed 0.00 slowest 0.00 Measured { gap_m: -13.58549, neighbour: 2, neighbour_age_ns: 3562526424 } server priority 40 queries 100 unanswered 0 …
```

Select **arm-a1** in the viewer. Arm-a2's last state stays in its neighbour table.
Its cone grows until arm-a1 cannot certify clearance and stops.
Arm-a2's controller also stops because its own daemon no longer answers.
Its status includes `twin not answering` and `speed 0.00`
([`demos/figure8/src/main.rs`](../../demos/figure8/src/main.rs),
[`demos/figure8/src/main.rs`](../../demos/figure8/src/main.rs)).
Both controllers still publish ground truth. A bridge count of live robots does not mean
both daemons are alive.

Silence does not remove a known neighbour. Only a valid departure or leaving its last shared
cell can remove it. See [hand-over](../design.md#hand-over-between-cells).
This is why stopping a daemon cannot make its neighbour's path look empty.

Restart only arm-a2's daemon with the same options as the `arms` launcher.
Do not use `cargo run -p fore-launch -- arms start` here: that would restart both controllers too.

**Terminal B:**

```bash
node1_ip=$(scripts/vm ip node1)
node2_ip=$(scripts/vm ip node2)
scripts/vm ssh node2 "/data/fored --id 2 --model rebot-arm --cell 0 \
    --config /data/fore-figure8-daemon.json --model-root /data \
    --interface $node2_ip --port 7400 --bus-port 7401 \
    --peer 1@$node1_ip:7400 \
    --expect 1@rebot-arm@-1.7,0,0 --expect 2@rebot-arm@-0.9,0,3.1415927 \
    >>/data/log/fored-2.log 2>&1 </dev/null &"
cargo run -p fore-launch -- arms logs node2 10
cargo run -p fore-launch -- arms logs node1 5
```

Example output (excerpts):

```text
== /data/log/fore-robot-2.log
fore-robot: seq 12374 speed 0.00 slowest 0.00 twin not answering queries 0 unanswered 101 round trip mean_us 0.0 max_us 0.0 missed 0 unsent 0 self_untrusted 0 startup FAILED: readiness timeout; holding
fore-robot: startup released: expected neighbours have states and clock bounds
fore-robot: seq 12475 speed 1.00 slowest 0.00 Measured { gap_m: 0.42247838, neighbour: 1, neighbour_age_ns: 19489699 } server priority 40 queries 76 unanswered 25 …
== /data/log/fored-2.log
fored: ready: sockets open and all workers started
fored: publishing: joint states are arriving
== /data/log/fore-robot-1.log
fore-robot: seq 12772 speed 1.00 slowest 1.00 Measured { gap_m: 0.60692495, neighbour: 2, neighbour_age_ns: 9819895 } server priority 40 queries 100 unanswered 0 …
== /data/log/fored-1.log
fored: published 6425 missed 0 send_failed 0 unpublishable 0 heard 5829 late 0 duplicates 0 backlog 0 table_full 0 restarts 1 rejected 0 dropped 0 pongs 120 queries 12851 untrusted_plans 0 gap_m 0.603 hold_ms 0 set_delays 2 neighbours 1 [robot 2 age_us 24947 delay_us 105] …
```

Wait for `fored: ready: sockets open and all workers started` again.
Repeat the log commands after a few seconds. The controller reconnects and waits for readiness.
Fresh states and a new clock bound let the neighbours recover when clearance permits.
The daemon counts detected restarts in `restarts`; it recognises a sequence reset more than
50 behind the previous state. The earlier wait makes that reset visible.
The log excerpt includes `startup FAILED: readiness timeout; holding` before release.
[`Startup`](../../demos/figure8/src/main.rs) reports this after ten seconds without readiness.
It keeps sampling and holding. It does not exit or release on timeout.
A new connection generation resets the barrier. A ready reply releases it, and clearance
then sets the speed. The timeout line here still says `twin not answering`.
The controller's reconnect loop is in
[`demos/figure8/src/main.rs`](../../demos/figure8/src/main.rs).

## 5. Run five robots and watch the figure eight

**Terminal B:**

```bash
cargo run -p fore-launch -- five start
cargo run -p fore-launch -- arms status
cargo run -p fore-launch -- arms logs node1 10
cargo run -p fore-launch -- arms logs node2 10
```

Example output (excerpts):

```text
ready daemon 1 (rebot-arm) on node1
ready daemon 2 (rebot-arm) on node1
ready daemon 10 (rpo) on node1
ready daemon 3 (rebot-arm) on node2
ready daemon 4 (rebot-arm) on node2
started controller 1 (rebot-arm) on node1
started controller 2 (rebot-arm) on node1
started controller 10 (rpo) on node1
started controller 3 (rebot-arm) on node2
started controller 4 (rebot-arm) on node2
...
== node1
 2785301 fored               50f RECEIVE        publish
 2973720 fore-figure8-robot  40f RECEIVE        1
...
/data/log/fored-1.log: fored: published 642 missed 0 send_failed 0 unpublishable 0 heard 1118 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 35 queries 2566 untrusted_plans 0 gap_m 1.257 hold_ms 0 set_delays 0 neighbours 2 [robot 2 age_us 19021 delay_us 41] [robot 10 age_us 13031 delay_us 35] joins 0 leaves 0 cells [0] unknown_model 0 ...
/data/log/fored-10.log: fored: published 1088 missed 0 send_failed 0 unpublishable 0 heard 2175 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 55 queries 1088 untrusted_plans 0 gap_m 1.304 hold_ms 0 set_delays 0 neighbours 4 [robot 1 age_us 13080 delay_us 71] [robot 2 age_us 26063 delay_us 70] [robot 3 age_us 15863 delay_us 132] [robot 4 age_us 11827 delay_us 101] joins 1 leaves 0 cells [0, 1] unknown_model 0 ...
/data/log/fored-2.log: fored: published 592 missed 0 send_failed 0 unpublishable 0 heard 1186 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 35 queries 2372 untrusted_plans 0 gap_m 1.297 hold_ms 0 set_delays 0 neighbours 2 [robot 1 age_us 11034 delay_us 34] [robot 10 age_us 18025 delay_us 35] joins 0 leaves 0 cells [0] unknown_model 0 ...
== node2
 2228245 fored               50f RECEIVE        publish
 2351127 fore-figure8-robot  40f RECEIVE        1
...
/data/log/fored-3.log: fored: published 494 missed 0 send_failed 0 unpublishable 0 heard 988 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 27 queries 1976 untrusted_plans 0 gap_m 3.421 hold_ms 0 set_delays 0 neighbours 2 [robot 4 age_us 14040 delay_us 50] [robot 10 age_us 22370 delay_us 128] joins 0 leaves 0 cells [1] unknown_model 0 ...
/data/log/fored-4.log: fored: published 444 missed 0 send_failed 0 unpublishable 0 heard 1055 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 28 queries 1780 untrusted_plans 0 gap_m 4.246 hold_ms 0 set_delays 0 neighbours 2 [robot 3 age_us 7034 delay_us 48] [robot 10 age_us 11385 delay_us 124] joins 0 leaves 0 cells [1] unknown_model 0 ...
...
== /data/log/fore-robot-10.log
fore-robot: startup released: expected neighbours have states and clock bounds
fore-robot: seq 301 speed 1.00 slowest 0.00 Measured { gap_m: 0.94339645, neighbour: 2, neighbour_age_ns: 26105613, watched_pose: None } server priority 40 queries 100 unanswered 0 ...
```

`start` stops the arms layout and clears its logs. Save any output you need first.
The startup lines use the same formats as step 2, in this order:

| Node | Robot ID | Name | Model in startup line |
| --- | --- | --- | --- |
| node1 | 1 | arm-a1 | rebot-arm |
| node1 | 2 | arm-a2 | rebot-arm |
| node1 | 10 | humanoid-1 | rpo |
| node2 | 3 | arm-b1 | rebot-arm |
| node2 | 4 | arm-b2 | rebot-arm |

This is the [`five` layout](../../demos/figure8/deployment.json).
Each daemon now has a separate ping/control port, `7500 + id`, and a local joint bus port,
`7600 + id`. Cell states still use multicast port 7400.
The viewer should reach `5/5 robots live` and five views. Its counters continue from step 3.

Select **humanoid-1** and watch a full figure eight. It stays a member of both
cells throughout: this run reports `joins 1 leaves 0 cells [0, 1]` and all four arm neighbours.
Each arm reports `joins 0 leaves 0` and a single home cell: `[0]` for arm-a1 and arm-a2,
`[1]` for arm-b1 and arm-b2.
The arms hear only their own cell partner and the humanoid, never the other cell's arms.
Watch how the humanoid and arms change speed as clearance changes along the route.
The startup excerpt shows the humanoid at `speed 1.00` with `slowest 0.00`;
it does not establish where along the route it held.

After a lap, inspect its daemon log:

**Terminal B:**

```bash
scripts/vm ssh node1 'tail -n 20 /data/log/fored-10.log'
```

Example output (excerpts):

```text
fored: published 6208 missed 0 send_failed 0 unpublishable 0 heard 12413 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 259 queries 6208 untrusted_plans 0 gap_m 2.366 hold_ms 0 set_delays 0 neighbours 4 [robot 1 age_us 11082 delay_us 47] [robot 2 age_us 24073 delay_us 43] [robot 3 age_us 16170 delay_us 135] [robot 4 age_us 12168 delay_us 141] joins 1 leaves 0 cells [0, 1] unknown_model 0 ...
...
fored: published 8116 missed 0 send_failed 0 unpublishable 0 heard 16228 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 335 queries 8116 untrusted_plans 0 gap_m 1.015 hold_ms 0 set_delays 0 neighbours 4 [robot 1 age_us 8092 delay_us 64] [robot 2 age_us 21094 delay_us 54] [robot 3 age_us 6602 delay_us 123] [robot 4 age_us 22584 delay_us 98] joins 1 leaves 0 cells [0, 1] unknown_model 0 ...
```

`joins` and `leaves` count subscription changes. Repeat the command during the route;
after its first states are discovered, the humanoid's membership remains `[0, 1]`. LEAVE still exists in the protocol: a robot
sends it when its reach and departure margin no longer intersect a cell. This figure-eight
route never takes the humanoid beyond that departure threshold.

[`Membership::update`](../../src/cells.rs#L99) selects cells from body reach, base speed and pose.
The [publish loop](../../src/bin/fored.rs#L636) updates membership from the sampled state.
[`Handover::publish`](../../src/bin/fored.rs#L157) joins before publishing to a new cell.
It sends the same state sequence to every member cell and repeats a departure five times.
[The design](../design.md#hand-over-between-cells) gives the reach rule and delivery assumptions.

## 6. Record and replay

Keep Terminal A's viewer running. Start a recording bridge in Terminal B on a separate
WebSocket port. Both bridges hear multicast; each has its own counters and start time.
The recording bridge needs no browser connection to record.
Its options are listed in [`src/bridge/runner.rs`](../../src/bridge/runner.rs);
`cargo run -p fore-launch -- five viewer` also accepts `--record` and `--record-hz`.

**Terminal B:**

```bash
target/debug/fore-figure8-bridge --layout five --interface 172.31.1.1 --port 8125 \
    --record target/tutorial-run.jsonl.gz --record-hz 20
```

Example output (excerpts):

```text
fore-bridge: listening on 172.31.1.1 for cells [0, 1], ground truth and views
fore-bridge: viewers connect to ws://localhost:8125
fore-bridge: 1 s  1049 msg/s  5/5 robots live  5 views  0 viewers  checked 17246  cap certificate failed 0  unchecked 13  worst margin 0.00026874178702485096 mm  invalid 0 belief certificate failed 0 uncertain 389 certified 16857  dropped 0 cap passed 16857 uncertain 389 unknown_model 0
```

Expect `fore-bridge: viewers connect to ws://localhost:8125`, from
[`src/bridge/runner.rs`](../../src/bridge/runner.rs).
Let the humanoid complete a figure eight. In the live viewer, add 150 ms delay to **arm-a1**,
then return it to 0 ms, as the action markers below show.
The recorder hears those changed views too. This command replaces any previous file at that path.

Press **Ctrl-C in Terminal B** and wait for the prompt. This finishes the gzip file
([`src/bridge/runner.rs`](../../src/bridge/runner.rs)).
Then press **Ctrl-C in Terminal A** to stop the live viewer and its bridge.
In the run shown, a script stopped the viewer's bridge directly, so its last line reads
`viewer: fore-bridge stopped`; after Ctrl-C you see the viewer's own shutdown instead.
The live bridge's final status has different counters from the recorder.
The recorder's last printed status precedes its final saved frame.

Example output (excerpts):

```text
$ (viewer slider: arm-a1 delay 150 ms)
$ (viewer slider: arm-a1 delay 0 ms)
$ (Ctrl-C in terminal B)
...
fore-bridge: 68 s  1050 msg/s  5/5 robots live  5 views  0 viewers  checked 1196346  cap certificate failed 0  unchecked 13  worst margin 0.00012608392544777303 mm  invalid 0 belief certificate failed 0 uncertain 4746 certified 1191600  dropped 0 cap passed 1191701 uncertain 4645 unknown_model 0
$ (Ctrl-C in terminal A)
...
fore-bridge: 778 s  1050 msg/s  5/5 robots live  5 views  0 viewers  checked 13515268  cap certificate failed 0  unchecked 21  worst margin 0.00012596210382620487 mm  invalid 0 belief certificate failed 0 uncertain 47235 certified 13468033  dropped 0 cap passed 13469212 uncertain 46056 unknown_model 0
viewer: fore-bridge stopped (its message is above)
```

**Host:**

```bash
ls -lh target/tutorial-run.jsonl.gz
cargo run -p fore-launch -- five viewer --replay target/tutorial-run.jsonl.gz
```

Example output (excerpts):

```text
-rw-r--r-- 1 user user 2.4M Dec 14 10:59 target/tutorial-run.jsonl.gz
viewer: playing recorded run: target/tutorial-run.jsonl.gz
viewer: open http://localhost:8123/?replay=replay.jsonl.gz
viewer: Ctrl-C stops it
```

Source: [`launcher viewer`](../../launch/src/main.rs).
Open that URL. Pause, scrub, and change playback speed.
The delay slider is read-only. Replay needs neither running robots nor a bridge.
It shows the recorded results; it does not check rounded display geometry again.
See [recording and replay](../design.md#recording-and-replay) for the file format.

## 7. Read the claim counters

Open **The claim → Details** in the viewer. These labels come from
[`viewer/index.html:85`](../../viewer/index.html#L85) and
[`viewer/ui.js:162`](../../viewer/ui.js#L162).

| Counter | What it means |
| --- | --- |
| Links checked | Per-link cap checks, not robot incidents. |
| cap certificate failed | Golf could not certify containment even with the upper age bound. |
| Cap check · clock bounds | Certified and uncertain cap checks. |
| Smallest cap margin | The smallest reported growth budget minus displacement bound. |
| Not checkable | Missing held states, or truth sampled before the held state. |
| Belief check · 2 ms transit assumption | Separate certified, failed and uncertain belief checks. |

The cap check compares two samples on the same robot's clock, with a 200 ppm clock-rate bound.
The belief check uses the age reported by the observing robot. It assumes at most 2 ms difference
between truth and view transit times. An uncertain result is not a pass.

[`src/bridge/check.rs:20`](../../src/bridge/check.rs#L20) calls golf's `displacement_bounds`
and compares each link's bound with its speed cap times age.
[`src/bridge/world.rs`](../../src/bridge/world.rs) classifies and counts the results.
`cap_passed + cap_uncertain + violations = checked`.
The terminal status also reports `invalid`, `dropped` and `unknown_model`
([`src/bridge/runner.rs`](../../src/bridge/runner.rs)).
These expose unusable input, queue loss and incompatible models. They are not successful checks.

This recording had zero failed cap and belief certificates. It also had uncertain checks.
The final saved metrics below include frames after the recorder's last terminal status:
`checked` rises from `1196346` to `1213066`. The saved frame has `leaves: 0`.
A failed certificate does not prove geometry escaped: the displacement bound may be conservative.
Checks cover sampled poses and only states named in received views. They do not prove continuous
motion safe or cover a robot never heard. Read [the claim check](../design.md#the-claim-check)
for the assumptions behind each result.

Print the last frame's metrics from the recording:

```bash
zcat target/tutorial-run.jsonl.gz | tail -n 1 | python3 -c 'import json, sys; [print(f"{k}: {v}") for k, v in sorted(json.load(sys.stdin)["metrics"].items())]'
```

Example output (excerpts):

```text
belief_passed: 1208227
belief_uncertain: 4839
belief_violations: 0
cap_passed: 1208351
cap_uncertain: 4715
checked: 1213066
dropped: 0
invalid: 0
leaves: 0
messages_per_s: 1050
unchecked: 13
violations: 0
worst_margin_mm: 0.00012608392544777303
```

## 8. Stop everything

Press **Ctrl-C** in the replay terminal. The recording remains in `target/`.

**Host:**

```bash
cargo run -p fore-launch -- arms stop
cargo run -p fore-launch -- arms status
scripts/vm stop node1
scripts/vm stop node2
```

Example output (excerpts):

```text
stopped the robots on node1
stopped the robots on node2
== node1
/data/log/fore-robot-1.log: fore-robot: seq 83064 speed 0.12 slowest 0.06 Measured { gap_m: 0.062154394, neighbour: 2, neighbour_age_ns: 23311248, watched_pose: None } server priority 40 queries 100 unanswered 0 ...
...
== node2
/data/log/fore-robot-3.log: fore-robot: seq 82768 speed 0.00 slowest 0.00 Measured { gap_m: -2.6859226, neighbour: 10, neighbour_age_ns: 397924539, watched_pose: None } server priority 40 queries 101 unanswered 0 ...
/data/log/fore-robot-4.log: fore-robot: seq 82679 speed 0.00 slowest 0.00 Measured { gap_m: -3.6655002, neighbour: 10, neighbour_age_ns: 602134193, watched_pose: None } server priority 40 queries 101 unanswered 0 ...
/data/log/fored-3.log: fored: published 41414 missed 0 send_failed 0 unpublishable 0 heard 82792 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 1662 queries 165654 untrusted_plans 0 gap_m -8.472 hold_ms 0 set_delays 0 neighbours 2 [robot 4 age_us 22124 delay_us 40] [robot 10 age_us 994101 delay_us 171] joins 0 leaves 0 cells [1] unknown_model 0 ...
/data/log/fored-4.log: fored: published 41363 missed 0 send_failed 0 unpublishable 0 heard 82853 late 0 duplicates 0 backlog 0 table_full 0 restarts 0 rejected 0 dropped 0 pongs 1663 queries 165456 untrusted_plans 0 gap_m -8.471 hold_ms 0 set_delays 0 neighbours 2 [robot 3 age_us 10108 delay_us 78] [robot 10 age_us 1098291 delay_us 146] joins 0 leaves 0 cells [1] unknown_model 0 ...
stopped node1
stopped node2
```

Expect `stopped the robots on node1` and `stopped the robots on node2`
([`launcher`](../../launch/src/lib.rs)).
`status` showed no fore process rows. It still prints the old log tails; those are not
running processes. `stop` stops node1 first. While node2 was still running, node1's robots
went silent. Their cones grew, so node2's arms held at `speed 0.00`, with controller
gaps `-2.6859226` and `-3.6655002` m. Their daemon tails report `gap_m -8.472`
and `gap_m -8.471`.
This is the claim working: silence makes the known space larger. It does not prove a collision.
`status` prints each log's last line even after stop. Finally expect `stopped node1` and `stopped node2`
([`scripts/vm:135`](../../scripts/vm#L135)).

You have run the timer, query and multicast mechanisms from Part 1 as a robot network.
[The design](../design.md) connects the processes, cells, clock bounds and claim checks in detail.
