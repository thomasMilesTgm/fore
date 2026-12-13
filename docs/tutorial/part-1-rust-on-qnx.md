# Part 1: Rust on QNX 8.0 in QEMU

Build a Rust program for QNX, boot two virtual machines, and send data between them.
Then use QNX timer pulses and synchronous messages from Rust.
You need Rust experience, but no QNX or robotics background.

The examples live in `fore`, a robot networking project. This part uses its small test programs
and VM helper only. You do not need robot models, the viewer, or a running robot network.

**Validation:** host builds and checks passed. On 13 December
2026, sections 3–7 were run as written on this project's two QEMU VMs, built with QNX SDP 8.0.
Each VM had four cores, and the host was idle. QNX compilation, hello world, timers, IPC,
timeouts and networking all ran. Section 2's VM creation and sudo network commands are the
commands used to build these VMs, as described in [SETUP.md](../../SETUP.md).
They were not re-run for this tutorial. The timing numbers and source addresses below will
differ on your machines.

## 1. Get the tools and examples

Use an x86_64 Linux host with KVM access. Install these prerequisites as described in
[SETUP.md](../../SETUP.md#1-install-the-tools):

| Tool | What it supplies |
| --- | --- |
| QNX SDP 8.0 and a licence | QNX headers, libraries, `qcc`, and `mkqnximage` |
| rustup | Nightly Rust and the `rust-src` component |
| QEMU with KVM | `qemu-system-x86_64` and accelerated x86_64 guests |
| bridge-utils, net-tools, dnsmasq | `brctl`, `ifconfig`, and guest DHCP |
| Bash and OpenSSH | The helper shell, `ssh`, `scp`, and `ssh-keygen` |

The setup notes use the free non-commercial licence through QNX Everywhere. Install the SDP
through QNX Software Center with your licence, following QNX’s official
[installation, licence deployment and Software Center walkthrough][qnx-install].
The commands assume its default location, `~/qnx800`. A different installation needs `QNX_SDP` set for the VM helper and a matching
path when sourcing the environment.

Get the source from [the repository](https://github.com/thomasMilesTgm/fore), using
**Code → Download ZIP**, and extract it. Open Bash in the extracted repository root.
Keep all host terminals in that directory. Paths below are relative to it unless absolute.
The toolchain file selects nightly and requests `rust-src`; the first Cargo invocation may
install them through rustup.

Host:

```bash
command -v rustup cargo qemu-system-x86_64 brctl ifconfig dnsmasq ssh scp ssh-keygen bash
scripts/vm -h
```

Expect a path for each installed command, then help listing `create`, `start`, `wait`, `stop`,
`ip`, `ssh`, and `push`. Install any missing prerequisites before proceeding.
The VM script additionally uses standard Linux shell tools, including `awk`, `sed` and `timeout`.

Host — check the SDP and licence before building:

```bash
source ~/qnx800/qnxsdp-env.sh
qcc -V
qcc
```

Expect `qcc -V` to list installed compiler versions and targets, including an x86_64 variant
such as `gcc_ntox86_64`. For [QNX's licence check][qnx-license-check], plain `qcc` should print
`no files to process` rather than a licence error; this diagnostic can have a nonzero exit status.
Resolve licence errors in QNX Software Center before continuing.

[qnx-install]: https://www.qnx.com/developers/docs/8.0/com.qnx.doc.qnxsdp.quickstart/topic/install_host.html
[qnx-license-check]: https://www.qnx.com/developers/docs/qsc/com.qnx.doc.qsc.inst_larg_org/topic/build_server_developer_steps.html

## 2. Build images, boot two VMs, and connect by SSH

The guests share the host bridge `br0`, at `172.31.1.1/24`. The SDP network helper starts
`dnsmasq` to give each VM an address. Guest addresses are discovered from leases; do not hardcode
an address from someone else's run.

Host — preflight before network setup and each VM start:

```bash
brctl show
```

Expect a bridge table with **no `virbr0` row**. In NAT mode, the SDP's
`host/common/mkqnximage/qemu/net.sh` exits without creating or configuring `br0` if `virbr0`
exists. Its `runimage` then prefers `virbr0`, even if `br0` also exists. The lease-file,
firewall and `MCAST_IF=172.31.1.1` settings in this tutorial would no longer match.
If `virbr0` exists, the simplest option is to use a dedicated Linux lab host without an active
libvirt network, then repeat this check. Do not remove a bridge used by other guests.
Keep `virbr0` absent throughout the lab.

**Host, once per host boot.** This is the command from SETUP.md:

```bash
sudo ~/qnx800/host/common/mkqnximage/qemu/net.sh \
    "$(qemu-system-x86_64 --help | grep qemu-bridge-helper | head -n 1 | sed 's/.*default=\([^)]*\)).*/\1/')" \
    /etc/qemu/bridge.conf nat
```

Check `ifconfig br0`: expect `UP`, address `172.31.1.1` and netmask `255.255.255.0`.
The lease and SSH checks below confirm that guests can obtain addresses and connect.

**Host — if using firewalld:**

```bash
sudo firewall-cmd --zone=trusted --add-interface=br0
sudo firewall-cmd --zone=trusted --add-forward
```

Expect successful rule updates. Without them, this project saw guests receive no DHCP address.
**Host — if Docker or another firewall drops forwarded traffic:**

```bash
sudo iptables -I FORWARD -i br0 -o br0 -j ACCEPT
```

Success normally has no output. This permits traffic between guests on the bridge. Host-to-guest
SSH alone does not prove that forwarding works. These settings do not persist across reboot.
Use them on the dedicated lab bridge; the firewalld rule trusts traffic arriving there.

**Host:**

```bash
for node in node1 node2; do
    scripts/vm create $node
    scripts/vm start $node
    scripts/vm wait $node
done

scripts/vm ip node1
scripts/vm ssh node1 uname -a
```

For each node, expect `built node1`, then `started node1 (console: vms/node1/output/qemu.out)`
with the corresponding node name, then its DHCP address. `uname -a` should identify QNX.
`wait` waits for the SSH port, not authentication; the final SSH command tests login too.

[`scripts/vm`](../../scripts/vm) creates a separate image directory per node. This is its image
command, shown as an excerpt, not another command to run:

```bash
mkqnximage --noprompt --type=qemu --arch=x86_64 --hostname="$node" --ssh-ident="$key.pub" \
    --cpu=4 --ram=2G --data-size=768 >build.log 2>&1
```

Each VM has four cores, 2 GB RAM and a 768 MB data disk. The first creation generates a local
SSH key; only its public half goes into the images. Keep the private key local and unpublished.
The helper logs in as root and disables SSH host-key checking for these disposable lab guests.

The helper starts QEMU from each image directory with this exact command:

```bash
mkqnximage --noprompt --run=-h >run.log 2>&1 </dev/null
```

Do not pipe this command's output. `mkqnximage` leaves output open after launching QEMU, which
can leave a pipe waiting forever. It can also return success before QEMU immediately exits.
The helper checks the QEMU PID after starting it.

Generated files are not in the checkout: `vms/node1/build.log` records image creation,
`vms/node1/run.log` records launch, and `vms/node1/output/qemu.out` contains the console.
The same paths exist under `node2` after creation. `output/options` holds the generated MAC
address. `FORE_LEASES` overrides the default lease file, `/var/lib/misc/dnsmasq.leases`.
The helper chooses the latest-expiring lease for that MAC after a rebuild.

## 3. Cross-compile hello world

QNX is a tier-3 Rust target. There is no prebuilt standard library to install with
`rustup target add`. Build it from source with nightly's `-Zbuild-std` support.

[`rust-toolchain.toml`](../../rust-toolchain.toml) selects:

```toml
[toolchain]
channel = "nightly"
components = ["rust-src"]
```

[`.cargo/config.toml`](../../.cargo/config.toml) supplies the build-std setting and aliases:

```toml
[unstable]
build-std = ["std", "panic_abort"]

[alias]
qnx-arm = "build --target aarch64-unknown-qnx"
qnx-x86 = "build --target x86_64-pc-qnx"
```

`cargo qnx-x86` expands to `cargo build --target x86_64-pc-qnx`. The configuration enables
`-Zbuild-std` without repeating it on the command line. The target uses `qcc` as its linker;
there is no extra linker override in this repository. Source the SDP environment in each build
shell so `qcc`, `QNX_HOST` and `QNX_TARGET` refer to the installed SDP.

Here is the complete [`examples/hello_qnx.rs`](../../examples/hello_qnx.rs):

```rust
fn main() {
    println!("Hello from Rust on {}!", std::env::consts::OS);
}
```

Host:

```bash
cargo run --example hello_qnx
```

Expect `Hello from Rust on linux!` after Cargo's build output.

**Host:**

```bash
source ~/qnx800/qnxsdp-env.sh
cargo qnx-x86 --release --example hello_qnx
scripts/vm push node1 target/x86_64-pc-qnx/release/examples/hello_qnx
scripts/vm ssh node1 /data/hello_qnx
```

**Example output:**

```text
Hello from Rust on qnx!
```

`push` copies to the guest's `/data` directory. `--release` also strips binaries through
[`Cargo.toml`](../../Cargo.toml), useful on the small guest disk.

## 4. Call the QNX kernel from Rust

Most standard Rust APIs work without writing FFI. Native channels and timer pulses need more.
The repository's `libc` 0.2.191 bindings omit some QNX calls and disagree with some SDP 8.0 types.
[`src/qnx_sys.rs`](../../src/qnx_sys.rs) declares those pieces against the SDP headers.

These are excerpts from that file:

```rust
pub(crate) type Rcvid = i64;
```

```rust
#[repr(C)]
pub(crate) struct Itimerspec {
    pub it_value: libc::timespec,
    pub it_interval: libc::timespec,
}
```

Within its `unsafe extern "C"` block:

```rust
pub(crate) fn MsgReceive(
    chid: c_int,
    msg: *mut c_void,
    bytes: usize,
    info: *mut libc::_msg_info64,
) -> Rcvid;
```

QNX 8.0 receive IDs are 64 bits. Using the `libc` declaration's `c_int` cuts the ID in half;
use the same `Rcvid` type for `MsgReply` and `MsgError`. A return value of zero identifies a
pulse; minus one is an error; a message has a receive ID used for its reply.

The other gaps are timer creation/arming/deletion, the pulse structure, `SIGEV_PULSE`, and the
name-service/dispatch calls. The pulse event's code and priority occupy a union that `libc`
keeps private. The local `PulseEvent` has C layout, explicit padding and size/alignment checks.
QNX puts `it_value` before `it_interval`, the reverse of Linux. Do not copy Linux layouts.
The header names beside each declaration tell you where to check the ABI in your SDP.

**Host**, in the SDP build shell:

```bash
cargo qnx-x86 --release --example qnx_rt --example qnx_ipc
scripts/vm push node1 target/x86_64-pc-qnx/release/examples/qnx_rt \
    target/x86_64-pc-qnx/release/examples/qnx_ipc
```

Expect both examples to build and transfer. The next two steps exercise these declarations on
QNX. A host build alone cannot check code behind `cfg(target_os = "qnx")`.

## 5. Run a 1 kHz loop with timer pulses

A pulse is a small kernel-delivered notification. Create a channel and a connection to it, arm
an interval timer with a pulse event, then block receiving pulses. Each timer expiration wakes
the receiver. The pulse carries a priority, so that priority must match the intended loop.

[`examples/qnx_ipc.rs`](../../examples/qnx_ipc.rs) configures its ticker like this:

```rust
let period = Duration::from_millis(period_ms);
set_priority(Priority::PUBLISH)?;
rt::pin_to_cpu(TICK_CPU)?;
let started_at = rt::current_priority();
let mut ticker = Ticker::new(period, options.pulse.unwrap_or(Priority::PUBLISH))?;
```

`Priority::PUBLISH` is 50 and `TICK_CPU` is 0. [`src/rt.rs`](../../src/rt.rs) sets `SCHED_FIFO`
with `pthread_setschedparam`. [`src/rt/qnx.rs`](../../src/rt/qnx.rs) pins the thread through
`ThreadCtl(_NTO_TCTL_RUNMASK)`. Its pointer argument carries the mask value itself.
Pinning prevents migration; it does not reserve a core against other threads or the host.

The lower-level pulse loop in [`examples/qnx_rt.rs`](../../examples/qnx_rt.rs) records each wake:

```rust
let wakes: Vec<i64> = (0..cycles)
    .map(|_| match receive(chid) {
        Incoming::Pulse(PULSE_TICK) => now_ns(),
        Incoming::Pulse(code) => panic!("expected a tick pulse, got code {code}"),
        Incoming::Request(rcvid) => panic!("expected a tick pulse, got {rcvid}"),
    })
    .collect();
```

Here `receive` wraps `MsgReceive`. The library ticker uses `MsgReceivePulse` and counts expired
deadlines from the monotonic clock, draining queued pulses so old ticks do not become fresh work.

**Host:**

```bash
scripts/vm ssh node1 '/data/qnx_ipc tick 1 3'
scripts/vm ssh node1 '/data/qnx_rt 3'
```

**Example output:**

```text
1 ms ticker, thread priority 50 before the first tick and 50 after the last, |interval - periods due|: n=2999 mean=3.6us p99=34.7us max=190.0us
    periods missed: 0 ()
    shortest interval between ticks: 810.0us

cores=4  each timing test: 3s at 1000Hz
loop and timer pulse rows: |interval - period|, period 1000us; MsgSend rows: round trip
1000Hz loop, priority 50, idle               n=2999   mean=      5.9us p99=     32.3us max=     998.8us
1000Hz loop, priority 50, all cores loaded   n=2999   mean=      4.9us p99=     15.6us max=     182.7us
1000Hz loop, same priority as the load (9)   n=2999   mean=   6614.9us p99=   7994.5us max=   12009.7us
1000Hz QNX timer pulses, priority 50         n=2999   mean=      2.7us p99=     49.3us max=     850.9us
MsgSend round trip, client priority 15       n=20000  mean=      4.3us p99=     10.1us max=      40.3us
    server (base priority 10) served these requests at priority {15}
MsgSend round trip, client priority 40       n=20000  mean=      4.1us p99=     10.0us max=      46.9us
    server (base priority 10) served these requests at priority {40}
```

The first command runs the library timer-pulse loop with a 1 ms period for three seconds.
Expect a `1 ms ticker` row with thread priority 50 before and after, `mean`, `p99`, and `max`
in microseconds, then `periods missed` and the shortest interval. An idle run aims for zero
missed periods; record the actual result rather than treating zero as guaranteed.

The second command prints `cores=4`, then scheduling comparisons, a `1000Hz QNX timer pulses`
row and message round trips. It compares priority 50 when idle and loaded with a loop at the
load's priority, 9. Its interval error is `|interval - period|`. The library ticker additionally
accounts for missed periods, so its metric is `|interval - periods due|`.

Measured interval errors from one 3 s run of each test on an idle host, not a latency bound:

| Test | Mean | p99 | Maximum |
| --- | --- | --- | --- |
| Library timer-pulse ticker, priority 50 | 3.6 µs | 34.7 µs | 190.0 µs |
| Absolute-sleep loop, priority 50, idle | 5.9 µs | 32.3 µs | 998.8 µs |
| Absolute-sleep loop, priority 50, all guest cores loaded | 4.9 µs | 15.6 µs | 182.7 µs |
| Absolute-sleep loop, load priority 9 | 6614.9 µs | 7994.5 µs | 12009.7 µs |
| QNX timer pulses, priority 50 | 2.7 µs | 49.3 µs | 850.9 µs |

The idle loop's 998.8 µs maximum and the pulse row's 850.9 µs maximum come from single
3 s runs. These data do not explain either maximum or why the loaded row looks better than
idle. These maxima are observations, not bounds.

Why 1 ms? QNX 8.0 defaults to a nominal 1 kHz (1 ms) tick for normal timers, despite being
tickless. Boot-time [procnto -C] changes that frequency, subject to hardware rounding;
[ClockPeriod()] queries the actual period but cannot change it at runtime in QNX 8.0.
The inspected `vms/node{1,2}/output/build/ifs.build` files use
`procnto-smp-instr -mr -d 0777 -u 0777`, without `-C`, selecting the default.
The `scripts/vm create` command above supplies no clock override. This is image configuration,
not a runtime measurement.

Fore requires positive whole-millisecond periods to match that default normal-timer granularity.
It does not request [high-resolution timers], which use hardware granularity via
`TIMER_TOLERANCE` below the tick size and require `PROCMGR_AID_HIGH_RESOLUTION_TIMER`.
Whole milliseconds are Fore's policy, not a QNX API restriction.
[Timer quantization] can add a constant phase to deadline lateness, so the example measures
interval error. Host descheduling can still delay a QEMU guest, whatever its QNX priority.

[procnto -C]: https://www.qnx.com/developers/docs/8.0/com.qnx.doc.neutrino.utilities/topic/p/procnto.html
[ClockPeriod()]: https://www.qnx.com/developers/docs/8.0/com.qnx.doc.neutrino.lib_ref/topic/c/clockperiod.html
[high-resolution timers]: https://www.qnx.com/developers/docs/8.0/com.qnx.doc.neutrino.prog/topic/timing_tolerance.html
[Timer quantization]: https://www.qnx.com/developers/docs/8.0/com.qnx.doc.neutrino.prog/topic/timing_Delays.html

## 6. Exchange messages between processes found by name

QNX message passing is synchronous: the client blocks in `MsgSend`, the server receives a
request with `MsgReceive`, and `MsgReply` releases the client. The receiving thread inherits
the sender's priority. The name service lets the processes connect without sharing a channel ID
in advance. This is local IPC on one VM, separate from the network exercise below.

**Terminal A:**

```bash
scripts/vm ssh node1 '/data/qnx_ipc server'
```

**Example output:**

```text
serving "fore-qnx-ipc", waiting at priority 5, taking 0ns over each answer
```

Wait for `serving "fore-qnx-ipc", waiting at priority 5` before continuing.
The server stays running. **Terminal B:**

```bash
scripts/vm ssh node1 '/data/qnx_ipc client 15'
scripts/vm ssh node1 '/data/qnx_ipc client 40'
```

**Example output:**

```text
query round trip, client priority 15: n=20000 mean=7.5us p99=13.9us max=67.0us
    the server answered these at priority 15
query round trip, client priority 40: n=20000 mean=7.6us p99=14.5us max=60.8us
    the server answered these at priority 40
```

Each client sent 20,000 queries. These bare `qnx_ipc` round trips averaged about 7.5 µs.
The server answered at each client's priority.
Run the clients sequentially; another client can affect the server's effective priority.
The example fails if any reply has the wrong answer or serving priority.

[The recorded QNX live run](../measurements.md#qnx-live-runs--13-december-2026) measured controller
round-trip means of **28–95 µs** across five robots on two four-core VMs over 61 seconds on an
idle host. Those queries included application work. They are separate from the bare `qnx_ipc`
round trips above and are not a measurement of bare `MsgSend` cost.

The project hit a timeout trap: letting `name_attach` create the channel enables
`_NTO_CHF_UNBLOCK`. A client asking to unblock can then remain held until the server releases
it. A timeout alone was insufficient when the server had already received the request.

[`src/local/qnx.rs`](../../src/local/qnx.rs) instead creates a channel explicitly, then passes
it through `dispatch_create_channel` to `name_attach`. This excerpt selects only disconnect
notifications, leaving `_NTO_CHF_UNBLOCK` off:

```rust
// SAFETY: `ChannelCreate` takes no pointers.
let chid = unsafe { libc::ChannelCreate(libc::_NTO_CHF_DISCONNECT) };
let chid = OsError::check("ChannelCreate", chid)?;
```

Before each `MsgSend`, the client sets `TimerTimeout` with both `_NTO_TIMEOUT_SEND` and
`_NTO_TIMEOUT_REPLY`. This covers waiting for receipt and waiting for a reply. The receive
loop also answers `_IO_CONNECT` messages from `name_open`, handles disconnect pulses, and
tolerates a reply failing because the client already timed out.

Check timeout behaviour. **Terminal B:**

```bash
scripts/vm ssh node1 'slay -f qnx_ipc'
```

**Example output** (Terminal A):

```text
Terminated
```

Terminal A's server should exit. Restart it in **Terminal A**:

```bash
scripts/vm ssh node1 '/data/qnx_ipc server 100'
```

**Example output:**

```text
serving "fore-qnx-ipc", waiting at priority 5, taking 100ms over each answer
```

Wait for the serving line showing a 100 ms stall. In **Terminal B**:

```bash
scripts/vm ssh node1 '/data/qnx_ipc late 5'
scripts/vm ssh node1 'slay -f qnx_ipc'
```

**Example output:**

```text
a query with a timeout of 5ms returned after 5.292168ms: Err(TimedOut)
```

The timeout check exited with status 0. Terminal A printed `Terminated`.

Expect `Err(TimedOut)` after roughly the requested 5 ms, not after the server's 100 ms stall.
The example permits 5 ms of timeout slack and fails if the client remains held longer.
This is a regression check, not a worst-case promise under arbitrary host load.
The final command stops the test server.

## 7. Send UDP and multicast between VMs and the host

First test unicast with [`examples/net_smoke.rs`](../../examples/net_smoke.rs).
**Host, with the SDP environment loaded:**

```bash
cargo qnx-x86 --release --example net_smoke --example mcast_smoke
for node in node1 node2; do
    scripts/vm push $node target/x86_64-pc-qnx/release/examples/net_smoke \
        target/x86_64-pc-qnx/release/examples/mcast_smoke
done
```

Expect both binaries to build and transfer to both nodes.
**Terminal A:**

```bash
scripts/vm ssh node1 '/data/net_smoke listen 9000'
```

**Example output:**

```text
listening on tcp+udp :9000
```

Wait for `listening on tcp+udp :9000`. In **Terminal B**:

```bash
scripts/vm ssh node2 "/data/net_smoke send $(scripts/vm ip node1):9000"
scripts/vm ssh node1 'slay -f net_smoke'
```

**Example output:**

```text
tcp ok  492.095µs
udp ok  179.214µs
```

Terminal A printed `Terminated` when the listener stopped.
The sender checks that the echoed bytes match. If SSH works but this test fails, check the
host's bridge forwarding rules from step 2.

Multicast delivers one datagram to each joined listener. The following group and port come
from the repository's cell-0 network configuration: `239.70.82.1:7400`.
[`examples/mcast_smoke.rs`](../../examples/mcast_smoke.rs) joins with:

```rust
socket.join_multicast_v4(&group, &interface)?;
```

First build the host listener, before starting its short receive window. **Host:**

```bash
cargo build --example mcast_smoke
```

Expect a successful host build. Then **Terminal A**:

```bash
scripts/vm ssh node1 '/data/mcast_smoke listen 239.70.82.1 7400'
```

**Example output:**

```text
joined 239.70.82.1:7400
```

When it prints `joined 239.70.82.1:7400`, immediately send from **Terminal B**:

```bash
scripts/vm ssh node2 '/data/mcast_smoke send 239.70.82.1 7400'
```

**Example output:**

```text
sent 3 to 239.70.82.1:7400
```

**Example output** (Terminal A, after sending):

```text
got "fore! #0" from 172.31.1.139:12570
got "fore! #1" from 172.31.1.139:12570
got "fore! #2" from 172.31.1.139:12570
received 3
```

The listener ends after its default five-second window.
UDP can lose packets; `received 0` exits with failure. If you missed the window, repeat with
both terminals ready.

Now replace the VM listener with a host listener. **Terminal A:**

```bash
MCAST_IF=172.31.1.1 target/debug/examples/mcast_smoke listen 239.70.82.1 7400
```

After the joined line, repeat the same node2 send command in Terminal B.

**Example output** (node2 sender):

```text
sent 3 to 239.70.82.1:7400
```

**Host listener output:**

```text
joined 239.70.82.1:7400
got "fore! #0" from 172.31.1.139:53515
got "fore! #1" from 172.31.1.139:53515
got "fore! #2" from 172.31.1.139:53515
received 3
```

`MCAST_IF` is a local IP address, not the interface name `br0`.
Without it, a multihomed host can join on the wrong interface and hear nothing.
The example sends with multicast TTL 1 and enables multicast loopback.

## 8. Troubleshoot the failures encountered here

These fixes come from [SETUP.md](../../SETUP.md), the VM and demo helpers, and the QNX source.
Generated logs and installed SDP paths below exist only after setup on your machine.

| Symptom | Fix |
| --- | --- |
| rustup has no QNX standard library | Use nightly, `rust-src` and build-std (step 3). |
| `qcc` or SDP files are missing | Source the SDP environment; check `QNX_SDP` (step 3). |
| No guest DHCP address | Restore the bridge and firewalld rules after reboot (step 2). |
| SSH works; VM-to-VM traffic fails | Permit bridge forwarding through Docker's chain (step 2). |
| Lease exists but SSH fails | Inspect the node's `output/qemu.out` console and `run.log`. |
| Address lookup is missing or stale | Check `FORE_LEASES` and the MAC in `output/options`. |
| Image launcher hangs in a pipeline | Redirect output and stdin as the helper does (step 2). |
| Launcher succeeds but QEMU exits | Use the helper's PID check and inspect `run.log`. |
| Guest disk fills with binaries | Use stripped release builds and the helper's larger disk. |
| Copying over a running binary fails | Stop it before `push`; a just-stopped file may stay busy. |
| Receive/reply uses a broken ID | Use `i64` receive IDs in all related declarations (step 4). |
| `libc` lacks pulse fields or timer calls | Use the SDP-based declarations in step 4. |
| A sub-millisecond period is refused | Use whole milliseconds (step 5). |
| Lateness looks like constant jitter | Separate tick phase from interval error (step 5). |
| Client stays blocked past timeout | Create a channel without the unblock flag (step 6). |
| Host hears no multicast | Set `MCAST_IF` to the bridge address (step 7). |

To finish the lab, **Host**:

```bash
scripts/vm stop node1
scripts/vm stop node2
```

Expect `stopped node1` and `stopped node2`. The images remain for your next session.

## 9. Where to go next

Part 2, **Run a fore network**, comes later. It will use these VMs for robot state publishers,
local controller queries and a host viewer. Until then, [SETUP.md](../../SETUP.md#7-run-the-robots)
contains the existing demo commands. You have exercised the OS and network
mechanisms without needing the robot application.
