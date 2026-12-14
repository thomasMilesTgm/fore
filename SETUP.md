# Setup

Fore targets **QNX OS 8.0** on x86_64, running in QEMU. These steps were worked out on an x86_64
Linux host.

|             |                                                                               |
| ----------- | ----------------------------------------------------------------------------- |
| QNX version | QNX SDP 8.0 (free non-commercial licence via QNX Everywhere)                  |
| Target      | `x86_64-pc-qnx`, run in QEMU VMs built with `mkqnximage`                      |
| Toolchain   | Rust nightly with `-Zbuild-std`, linking with `qcc` (GCC 12.2.0) from the SDP |

## 1. Install the tools

- **Rust** via [rustup](https://rustup.rs). `rust-toolchain.toml` selects nightly and the `rust-src`
  component automatically.
- **QNX SDP 8.0**: get a licence from QNX Everywhere, install QNX Software Center, and use it to
  install the SDP. The steps below assume the default location, `~/qnx800`.
- **QEMU** (`qemu-system-x86_64`) with KVM access, plus `brctl` (`bridge-utils`), `ifconfig`
  (`net-tools`) and `dnsmasq`, which the SDP's VM scripts call.
- **bash**, **OpenSSH** (`ssh`, `scp`, `ssh-keygen`), **git** and **python3**, which the scripts in
  `scripts/` call: `scripts/vm` uses OpenSSH, `scripts/fetch-models` uses git and `cargo run -p fore-launch -- five viewer`
  uses python3 to serve the page. Nothing else has to be installed.

## 2. Build

The QNX targets are tier 3, so `rustup target add` does not work for them. The standard library is
built from source instead; `.cargo/config.toml` already enables that.

Load the SDP environment (the script is for bash), then build:

```bash
source ~/qnx800/qnxsdp-env.sh
cargo qnx-x86          # alias for: cargo build --target x86_64-pc-qnx
```

Output goes to `target/x86_64-pc-qnx/`. Add `--release` for optimized, stripped binaries.
`cargo qnx-arm` builds for `aarch64-unknown-qnx` in the same way.

The tests run on the host and need the robot models: run `scripts/fetch-models`, then `cargo test`.

## 3. Set up the VM network (once per host boot)

The VMs attach to a host bridge, `br0` at `172.31.1.1/24`, with `dnsmasq` handing out addresses. The
SDP ships a script that creates it. First check on the host:

```bash
brctl show
```

Expect the bridge table with **no `virbr0` row**. In NAT mode, the SDP's
`host/common/mkqnximage/qemu/net.sh` exits without setting up `br0` when `virbr0` exists,
and its `runimage` selects `virbr0` even if `br0` also exists. That would invalidate the
lease-file, firewall and `172.31.1.1` assumptions below. The simplest option is a dedicated
Linux lab host without an active libvirt network. If `virbr0` exists, use such a host before
continuing; do not remove a bridge used by other guests. Keep `virbr0` absent while running
this lab, and repeat this check before starting the VMs.

Then create `br0`:

```bash
sudo ~/qnx800/host/common/mkqnximage/qemu/net.sh \
    "$(qemu-system-x86_64 --help | grep qemu-bridge-helper | head -n 1 | sed 's/.*default=\([^)]*\)).*/\1/')" \
    /etc/qemu/bridge.conf nat
```

Check `ifconfig br0`: expect `UP`, address `172.31.1.1` and netmask `255.255.255.0`.

If the host runs a firewall, it also has to let the bridge through:

```bash
# firewalld: without this the VMs never get an address
sudo firewall-cmd --zone=trusted --add-interface=br0
sudo firewall-cmd --zone=trusted --add-forward

# Docker (or anything else that drops forwarded traffic): without this the VMs cannot reach each other
sudo iptables -I FORWARD -i br0 -o br0 -j ACCEPT
```

None of this persists across a reboot.

## 4. Create and start the VMs

Each node is one VM in its own directory under `vms/`, which is ignored by git. `scripts/vm` wraps
the SDP's `mkqnximage`:

```bash
for node in node1 node2; do
    scripts/vm create $node     # 4 cores, 2 GB RAM, 768 MB data disk
    scripts/vm start $node      # boots in the background
    scripts/vm wait $node       # until it answers on the SSH port; prints its address
done

scripts/vm ip node1             # its address
scripts/vm ssh node1 uname -a
```

Leave both nodes running for the next steps. `scripts/vm stop <node>` shuts one down when you are finished.

The first `create` also makes `vms/id_ed25519`, the key used to log in to the nodes. A node's
console is written to `vms/<node>/output/qemu.out`. If `start` or `wait` fails, check that the
network from step 3 is still up. `scripts/vm -h` lists the commands and the environment variables
for an SDP or a dnsmasq lease file in another place.

## 5. Deploy and run

`scripts/vm push` copies files to `/data` on a node. For example, the `golf` smoke test:

```bash
cargo qnx-x86 --release --example golf_smoke
scripts/vm push node1 target/x86_64-pc-qnx/release/examples/golf_smoke
scripts/vm ssh node1 /data/golf_smoke
```

## 6. Check that the nodes can talk

`examples/net_smoke.rs` is a TCP and UDP echo test:

```bash
cargo qnx-x86 --release --example net_smoke
for node in node1 node2; do
    scripts/vm push $node target/x86_64-pc-qnx/release/examples/net_smoke
done

scripts/vm ssh node1 '/data/net_smoke listen 9000' </dev/null &
scripts/vm ssh node2 "/data/net_smoke send $(scripts/vm ip node1):9000"
```

It should print `tcp ok` and `udp ok`.

## 7. Run the robots

Each node runs a twin daemon (`fored`) and a stand-in robot (the demo controller) for every robot it
hosts.

```bash
scripts/fetch-models      # once: the robots' URDFs go to the nodes
cargo run -p fore-launch -- arms build        # fored and fore-figure8-robot for QNX
cargo run -p fore-launch -- arms push
cargo run -p fore-launch -- arms start        # one arm on each node (or: cargo run -p fore-launch -- five start)
cargo run -p fore-launch -- arms status       # threads with their priorities, and each log's last line
cargo run -p fore-launch -- arms logs node1
cargo run -p fore-launch -- arms stop
```

`cargo run -p fore-launch -- arms start` stops any robots already running first, and checks that each robot it
starts is still running a second later. `FORE_ROBOT_ARGS` passes more options to every
the demo controller: `FORE_ROBOT_ARGS=--ignore-twin cargo run -p fore-launch -- five start` shows what the twin
prevents. The logs in `/data/log` grow by about 40 MB a day for each robot.

In layout `five`, robots compute membership from reach. The middle arms span both cells;
the outer arms use their home cell. The humanoid automatically joins and
leaves both cells from its sampled base pose. Its daemon's one-second log lists cumulative
`joins`, `leaves`, and current `cells`. All daemons must use the demo's configured geometry.

To see every message the robots send, decoded, for two seconds on the host:

```bash
cargo run --example fore_dump -- 172.31.1.1 2
```

## 8. Open the viewer

The viewer is a web page fed by `fore-bridge`, a program on the host that listens to the robots,
checks the claim and serves what it hears over a WebSocket. One command builds and starts the
bridge and serves the page:

```bash
cargo run -p fore-launch -- five viewer --simulate     # robots simulated inside the bridge: no nodes needed
cargo run -p fore-launch -- five viewer  # the robots on the QNX nodes, heard on 172.31.1.1
```

Open the address it prints (`http://localhost:8123/`). Ctrl-C stops both. The page does not work
when opened as a file.

- Live mode fetches the robot models, which are downloaded from their own projects and are not part of
  this repository. `cargo run -p fore-launch -- five viewer` fetches them on its first run (about 74 MB into `models/`,
  with `scripts/fetch-models`).
- The first run also builds the bridge, which takes a few minutes.
- The page includes its 3D libraries locally and uses system fonts; replay needs no CDN.
- `--port` and `--ws-port` move the page and the WebSocket off 8123 and 8124, `--interface` names
  another host address on the robots' network, and `--fault 2` with `--simulate` makes robot 2
  break its speed cap, so that the claim check can be seen to fail. `cargo run -p fore-launch -- five viewer --help` lists
  everything.

In the page, click a robot (or press `1` to `5`) to see the world as that robot does: its
neighbors as cones coloured by age, the robots it has not heard as fog. The slider sets that
robot's injected delay. `0` returns to ground truth. The address takes `?select=arm-a1`,
`&delay=120`, `&twins`, `&follow` and `&cam=x,y,z,tx,ty,tz` to start in a given view.

The bridge runs on its own as `cargo run -p fore-figure8 --features bridge --bin fore-figure8-bridge -- --help`.


### Record and replay

Record on the host while the robots run on the two QNX VMs:

```bash
cargo run -p fore-figure8 --features bridge --bin fore-figure8-bridge -- --layout five --record /tmp/demo.jsonl.gz --record-hz 10
```

Ctrl-C finishes the gzip file. For testing add `--simulate`; do not commit that as the live demo.
`--record-hz` accepts 1 through 20, defaults to 20, and only decimates the file. It contains the
hello and exact served frame text for each retained timestamp. Display rounding is described in
[design.md](docs/design.md#recording-and-replay). Keep the committed recording below about 5 MB.

Play without building a bridge, fetching models or contacting the VMs (Python 3 only):

```bash
cargo run -p fore-launch -- five viewer --replay /tmp/demo.jsonl.gz
```

Open the printed address. The launcher serves that one file without copying it into the repository.
The page has play/pause, scrubbing and speed controls; the delay slider is disabled.
To replay over the normal WebSocket instead:

```bash
cargo run --features bridge --bin fore-bridge -- --replay /tmp/demo.jsonl.gz
python3 scripts/viewer-server.py 8123 viewer ""
```

Open `http://localhost:8123/`. Bridge replay loops in real time and needs no models. The page uses
meshes when available, otherwise solid published capsules. These show the latest published twin,
not a reconstructed ground-truth mesh. Cones, fog and recorded claim counts remain.

The Pages workflow deploys `viewer/`, including `vendor/` and `recordings/`, excluding the models
symlink. Once Pages is enabled, a push to main publishes it. Hosted pages default to
`recordings/demo.jsonl.gz`; local pages default to the bridge. Asset paths work under `/fore/`.
An explicit `?replay=recordings/other.jsonl.gz` selects another recording. Model files are never served by Pages: the viewer tries `models/` first, then fetches them from the
upstream repositories at the commits pinned in `viewer/model-sources.js`.

## Rust launcher and node addresses

Use `cargo run -p fore-launch -- <demo> <action>` with `figure8`, `jobs` or `golf`, or a layout
alias (`arms`, `five`, `fore`, `fore-deaf`). `--dry-run` works for every action, including the
viewer. For example:

```sh
cargo run -p fore-launch -- fore-deaf start --dry-run --node node1=172.31.1.101 --node node2=172.31.1.102
```

Without overrides, remote actions read `OPT_MACADDR` from each node's
`vms/<node>/output/options` and select that MAC's latest-expiring DHCP lease from
`FORE_LEASES` (default `/var/lib/misc/dnsmasq.leases`), just as `scripts/vm` does.
`--node NAME=IP` bypasses lookup for that node. Normal execution prints short step
summaries; `--verbose` prints full commands and output. Failed commands and their
output are always shown, as are the results of `status` and `logs`.
The SSH key defaults to `vms/id_ed25519`; `--key` or `FORE_SSH_KEY` overrides it.
`QNX_SDP` selects the SDP (default `~/qnx800`). Build uses nightly, `-Zbuild-std`,
release and the workspace's stripped release profile.

The launcher pushes the daemon, the selected demo controller, model archive and JSON config.
Start stops all old/demo controllers, starts every daemon and waits for its ready log, then
starts controllers. Log names remain `/data/log/fored-ID.log` and `fore-robot-ID.log`.
`FORE_ROBOT_ARGS` is parsed as shell words and passed as arguments, preserving quoted values.

The viewer subcommand accepts `--record FILE`, `--record-hz N`, `--replay FILE`, `--port N`
and `--ws-port N`. Ctrl-C terminates and reaps both its bridge and page server.
