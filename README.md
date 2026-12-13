# Fore! /fɔː/

> _a warning shout used by players to alert others who may be in the path of an errant golf ball_
>
> > Or in this case, a system allowing robots to use a
> > [`golf`](https://github.com/designonce/DesignOnce) digital twin that other robots can be alerted
> > to (get it?).

`fore` is a distributed digital twin for networked robots, with no central coordinator. Every robot
owns its own twin and shares it with whoever is nearby.

It makes one promise: **a robot is always inside the space its neighbors think it could be in.**

<!-- TODO: demo clip and video link -->

## The problem

Robots sharing a space usually rely on one central system that knows where everything is. That
system is a bottleneck and a single point of failure, and it gets harder to keep up with every robot
you add.

`fore` gets rid of it. Robots tell each other directly, and only the robots that need to know.

## How it works

Each robot knows three things about itself:

- where it is, as well as its sensors allow,
- where it _plans to be_ a moment from now,
- where it _could be_ a moment from now: everywhere it can physically reach in that time.

Robots query the network for a region of physical space, typically the space right around
themselves. From each robot's perspective this looks like a "fog of war" view of the whole network:
other robots appear from the fog whenever they are, or could be, inside that region.

How sharp is that view?

- A robot's twin of itself is as accurate as its sensors.
- Its twin of a neighbor is only as fresh as the last update it received. Call that age `dt`.
- So a neighbor is never a single pose. It is a cone of everywhere that neighbor could have reached
  in `dt`.

Wired robots in a manufacturing cell have a tiny `dt` and a tight cone. A humanoid walking through
on wireless has a bigger `dt` and a bigger cone. The view gets less precise, but it is never wrong.

This is also why it scales: a robot only talks to robots whose cones could reach the space it cares
about. The cost depends on how crowded its neighborhood is, not on the size of the fleet.

Robots publish joint positions, base pose and a SHA-256 model id in wire version 2. Every daemon
loads both demo models and reconstructs neighbour bounds once on receipt. The hash covers the exact
URDF bytes, every referenced mesh, geometry tables, speed caps and the golf_simulation revision;
an unknown id is counted as `unknown_model` and the
controller holds position until a known model and usable clock bound arrive. Version 1 is refused.
Arm states are 140 bytes (formerly 428), humanoid states
260 bytes (formerly 996), including the FORE header and the controller's plan fields. Views
reference held states by robot and sequence. The bridge still sends capsules to the browser, so
viewer frames keep the capsule arrays. The included recording uses golf displacement checks.
`golf_simulation` does the robot geometry, clearance and claim check. The bridge compares
golf’s certified per-link displacement with each link’s speed bound times age. This certifies
sampled poses under the model, speed and clock assumptions; it does not check continuous motion.
A “certificate failed” result does not prove geometry escaped: the displacement bound may be
conservative. Legacy recordings retain their capsule-check wording and original results.
[The protocol](docs/design.md#model-identity-and-receiver-requirements)
specifies the hash and required receiver models.

## Why QNX

The promise is only as good as its timing.

- QNX bounds the robot's side: when it samples, plans and publishes.
- The network bounds the link.
- `fore` turns those two bounds into the size of the cone.

Ages are counted from the moment a robot sampled its joints, so a late publish never makes a cone
too small. It makes it bigger, and robots stop more often than they need to. A real-time OS keeps
publishing on time, so the cones stay tight enough to be useful.

What `fore` uses QNX for:

- **Timer pulses at a fixed priority.** Each robot's twin publishes every 20 ms from a thread at
  `SCHED_FIFO` priority 50, kept on one CPU and woken by a timer pulse. A late wake-up is
  counted against the timer's deadlines, not hidden. [`src/rt/qnx.rs`](src/rt/qnx.rs)
- **Native message passing.** The robot's controller asks its twin "is my planned motion clear?"
  with `MsgSend` on a named channel. The twin answers at the controller's priority, inherited
  through the message. A twin that does not answer within 5 ms releases the controller, and the
  robot holds position.
  [`src/local/qnx.rs`](src/local/qnx.rs)
- **Kernel declarations Rust's `libc` lacks or gets wrong for QNX 8.0**, written from the SDP
  headers, each with the header it comes from. [`src/qnx_sys.rs`](src/qnx_sys.rs)

Which thread does what, and at what priority, is in [`src/bin/fored.rs`](src/bin/fored.rs).

## Adopting it

A robot vendor does not have to port their control stack to QNX. There are three ways in:

- **Companion computer.** A small QNX box in the cabinet, listening to the joint states the main
  controller already produces. Where the robot is, plus its speed limits, is enough to work out
  where it could be, so this works with an unmodified robot.
- **Spare cores.** If the robot already runs QNX, `fore` runs on a few cores set aside for it.
- **Same chip.** The QNX Hypervisor keeps the existing Linux stack as a guest, with `fore` running
  natively beside it.

Adoption can also be staged: observe only, then wire in a slow-down or stop signal, then share plans
for tighter cones.

Earlier compute-only sizing with version 1 capsule publishing, measured on a QNX VM (4 cores,
real-time priorities granted).
Each robot publishes at 50 Hz and asks for clearance at 100 Hz against 8 neighbors, and a core
counts as full at half load:

| Robot | Capsules | Publish | Clearance query | Robots per core |
| --- | --- | --- | --- | --- |
| reBot arm | 10 | 1.4 µs | 30 µs | about 144 |
| Humanoid | 24 | 2.6 µs | 175 µs | about 28 |

That is compute only: network and message-passing time are not in it. The query dominates, and it
grows with the number of neighbors, not the size of the fleet. `examples/sizing.rs` produces this
table.

## Try it

`fore` targets QNX OS 8.0 on x86_64, running in QEMU. See [SETUP.md](SETUP.md) for build and run
instructions.

Play the demo with Python 3 (capsules work without a WASM build):

```bash
scripts/viewer --replay viewer/recordings/demo.jsonl.gz
```

Open the printed URL. The included demo records five robots on two QNX VMs: 116.75 seconds
at 20 Hz, in a 4.86 MB gzip file (4,861,786 bytes). It reports zero certificate failures in
2,598,850 claim checks. Playback has pause, scrubbing and 0.5×/1×/2× speed. The page draws published capsules immediately, then loads the pinned robot meshes from upstream.
No QNX, Rust or bridge is needed. A failed model download keeps its capsules and displays a notice.

The geometry selector (or **V**) switches between meshes, meshes with the claim overlay, and
capsules. The overlay is on by default: golf's published enclosures and the selected robot's
neighbour cones show what the claim is checked against. Captions and results still come from the
recording, not from browser geometry checks.

STLs pass through `golf_js.import_stl` in a worker and golf tessellates each part. Cinema JS draws
those buffers and owns the camera and renderer. Both robots use their full visual STLs without
simplification, with URDF colours and crease-aware smooth normals. Topology cleanup removes
coincident facets and repairs winding before golf import; it never changes the bridge's
enclosures or claim results. See [viewer measurements](docs/viewer-meshes.md) for
per-file choices, load timings, software-rendering rates and the placement comparison.

Pages serves no robot model files. Models are fetched from `raw.githubusercontent.com` at exactly
the revisions in `scripts/fetch-models`. A local viewer tries `models/` first. Offline use needs
local models; the first-party renderer and generated WASM are served with the page.
WASM is not committed: the optimized module is 9.70 MB (4.08 MB gzip). Pages builds it from
DesignOnce revision `9798e36b8a101e2a6dfa9b11adf74aa9f1098850` with cached Cargo inputs.
For local mesh rendering, first run `scripts/build-viewer-vendor --wasm-only`. Without it,
playback remains available with capsules and a mesh-unavailable notice. WASM and mesh downloads
show received bytes and meshes ready / total while capsules remain visible for each loading model.
The stage has its own space between the desktop panels. On phones, controls and results follow
the stage in a scrollable page. Cinema’s unused Assembly panel is deliberately hidden.

Rebuild the vendored libraries with `scripts/build-viewer-vendor` (Cargo, npm, curl and tar).
Install Rust 1.99.1 with `wasm32-unknown-unknown` first, or set `FORE_WASM_TOOLCHAIN` to an installed
compatible toolchain. The script builds under `target/` from the same DesignOnce revision as
Cargo.toml and installs wasm-bindgen 0.2.129 and checksum-verified Binaryen 129 there.
It uses size optimization, LTO, one codegen unit, abort panics, stripped names and `wasm-opt -Oz`.
The worker fetches a deterministic `.wasm.gz` and decompresses it, including on static servers
without automatic WASM compression. `--wasm-only` needs no npm. Linux x86_64 is the default
Binaryen download; set `FORE_WASM_OPT` to a compatible optimizer on another platform. It does not modify a DesignOnce checkout.
For viewer tests, run `npm ci --prefix viewer`, then `npm test --prefix viewer`.
`node viewer/test/browser/browser.mjs` checks local meshes, controls, captions and failed fetches in Chrome;
`node viewer/test/browser/benchmark.mjs` measures cold upstream loads in SwiftShader (full visual meshes). Both commands run from the repository root with
`/opt/google/chrome/chrome` in headless mode.
They save screenshots to `target/meshes-shots/`; set `FORE_SCREENSHOT_DIR` to override it.
The browser check requires local models, built WASM and `cargo build --features bridge --bin fore-bridge`.
The URDF tests require fetched models.

Hosted preview (available once Pages is enabled):
[Try Fore!](https://thomasmilestgm.github.io/fore/).

## What's real and what isn't

- The robots are simulated, and the QNX nodes are QEMU VMs, not hardware.
- Timing measured inside a VM shows the mechanism working. Hard numbers need real hardware.
- The humanoid's walking is kinematic playback, not a balance controller.

**Status: work in progress.** Five robots run on two QNX VMs: two cells of two arms, and a humanoid
that walks between them and hands over from one cell to the other. A bridge on the host checks the
promise on every ground-truth sample and feeds the viewer.

## Credits

- [`golf`, golf_js and Cinema JS](https://github.com/designonce/DesignOnce) for geometry,
  simulation and rendering (MIT OR Apache-2.0).
- [reBot-DevArm](https://github.com/Seeed-Projects/reBot-DevArm) for the arm model ([CERN-OHL-W-2.0](https://github.com/Seeed-Projects/reBot-DevArm/blob/afdbca95a088a2510375db7808abb2e0a36ac44b/LICENSE)).
- [roboto_origin](https://github.com/Roboparty/roboto_origin) for the humanoid model ([CERN-OHL-W-2.0](https://github.com/Roboparty/roboto_origin/blob/d94afba45ef029c5f77a268751ee638cc64c84d0/modules/rpo_description/LICENSE)).

## License

`fore` is licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option.

The robot models are not part of this repository and keep their own licenses: see the projects
linked above.
