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
  `scripts/` call: `scripts/vm` uses OpenSSH, `scripts/fetch-models` uses git and `scripts/viewer`
  uses python3 to serve the page. Nothing else has to be installed.

## 2. Build

The QNX targets are tier 3, so `rustup target add` does not work for them. The standard library is
built from source instead; `.cargo/config.toml` already enables that.

Load the SDP environment (the script is for bash), then build:

```bash
source ~/qnx800/qnxsdp-env.sh
cargo qnx-x86          # alias for: cargo build --target x86_64-pc-qnx
```

The binary is written to `target/x86_64-pc-qnx/debug/fore`. `cargo qnx-arm` builds for
`aarch64-unknown-qnx` in the same way.

## 3. Set up the VM network (once per host boot)

The VMs attach to a host bridge, `br0` at `172.31.1.1/24`, with `dnsmasq` handing out addresses. The
SDP ships a script that creates it:

```bash
sudo ~/qnx800/host/common/mkqnximage/qemu/net.sh \
    "$(qemu-system-x86_64 --help | grep qemu-bridge-helper | head -n 1 | sed 's/.*default=\([^)]*\)).*/\1/')" \
    /etc/qemu/bridge.conf nat
```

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

Each node is one VM in its own directory. `vms/` is ignored by git.

```bash
mkdir -p vms
ssh-keygen -q -t ed25519 -N '' -f vms/id_ed25519      # key used to log in to the VMs

for node in node1 node2; do
    mkdir -p vms/$node
    (cd vms/$node &&
        mkqnximage --type=qemu --arch=x86_64 --hostname=$node --ssh-ident=$PWD/../id_ed25519.pub &&
        mkqnximage --run=-h > run.log 2>&1 < /dev/null)
done
```

`--run=-h` starts the VM in the background, with its console written to `output/qemu.out`. Redirect
its output as shown; piping it makes the command hang. Stop a VM with `mkqnximage --stop` from its
directory.

Find the VMs' addresses once they have booted:

```bash
cat /var/lib/misc/dnsmasq.leases
```

## 5. Deploy and run

```bash
scp -i vms/id_ed25519 target/x86_64-pc-qnx/debug/fore root@<node-ip>:/data/
ssh -i vms/id_ed25519 root@<node-ip> /data/fore
```

## 6. Check that the nodes can talk

`examples/net_smoke.rs` is a TCP and UDP echo test:

```bash
cargo qnx-x86 --example net_smoke
scp -i vms/id_ed25519 target/x86_64-pc-qnx/debug/examples/net_smoke root@<node1-ip>:/data/
scp -i vms/id_ed25519 target/x86_64-pc-qnx/debug/examples/net_smoke root@<node2-ip>:/data/

ssh -i vms/id_ed25519 root@<node1-ip> '/data/net_smoke listen 9000' &
ssh -i vms/id_ed25519 root@<node2-ip> '/data/net_smoke send <node1-ip>:9000'
```

It should print `tcp ok` and `udp ok`.

## 7. Open the viewer

The viewer is a web page. It needs the robot models, which are downloaded from their own projects
and are not part of this repository. `scripts/viewer` fetches them itself on its first run (about
74 MB into `models/`, with `scripts/fetch-models`), then serves the page:

```bash
scripts/viewer            # serves http://localhost:8123/
scripts/viewer 9001       # or on another port
```

Open the URL it prints. The page does not work when opened as a file.

For now it shows made-up motion, labelled "mock data", and loads its 3D libraries from a CDN, so it
needs an internet connection.
