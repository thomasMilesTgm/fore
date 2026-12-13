# Viewer mesh measurements

Measured on 13 December 2026 with `/opt/google/chrome/chrome`, headless SwiftShader
(software rendering), 1600 × 1000, device scale 1. These are not GPU performance claims.
The benchmark disables the browser cache, blocks local model URLs, fetches the pinned upstream
files, pauses the recording at 30 seconds and selects arm-a1. Each mode samples animation frames
for five seconds. Network timings vary; these are single runs, not medians.

| Geometry | Unique triangles | First complete model | All models | Mesh fps | Overlay fps | Capsule fps |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Chosen | 41,387 | 3.20 s | 6.99 s | 15.80 | 8.79 | 13.86 |
| Full selected STLs | 1,066,223 | 8.22 s | 17.08 s | 1.39 | 0.94 | 2.80 |

Model downloads: 53,314,006 STL bytes plus 42,865 URDF bytes = **53,356,871 bytes**.
The table above is the initial mesh-selection run. The final WASM build and first-visit measurements
below supersede its startup and transfer measurements. Capsules draw while models load.
The full run keeps much larger geometry resident even in capsule mode; compare the chosen run's
capsule rate as the ordinary fallback baseline. Warm-up, CPU load and software-renderer queues
can change five-second samples.

The arm's collision STLs fetch almost the same bytes as its visuals (21,546,440 vs 21,548,456),
but use ten meshes instead of 34. The humanoid's collision URDF mostly uses primitives, so its
24 visual STLs are retained (31,767,566 bytes). Each file at or below 1,500 triangles stays full.
Larger files first try edge collapse at 0.5% relative error. Where seams prevent reaching the
budget, vertex clustering reduces it further. Clustering has no certified deviation bound; small
features and surface quality are lost. These are display meshes, never clearance geometry.

Some original STLs cannot be imported directly by the pinned golf: duplicate directed edges and
ambiguous inward shells are rejected. The loader separates conflicting edges into sheets and
imports connected shells separately. This preserves every nondegenerate triangle after the chosen
decimation. Both benchmark variants use this normalization. Every sheet goes through `import_stl`
and golf tessellation. Millimetre conversion uses binary STL coordinates, so display vertices also
carry f32 rounding. The claim overlay comes unchanged from the bridge.

## Pose and regression checks

One frame at t=30.05 s includes all five robots. `examples/viewer_placements.rs` loads the pinned
URDFs through golf_simulation, maps independent joints by name (degrees or millimetres), and
exports world link origins. The Node test uses the viewer's actual URDF parser and posing function,
including fixed origins, joint axes, mimic joints and base pose. All **64 origins** agree within
**4.501732759706498e-16 metres**. The comparison isolates kinematics; simplified surfaces are not
claimed to match the certified geometry.

To reproduce, extract a complete frame from the gzip recording as `target/pose-frame.json`, then:

```sh
cargo run --features bridge --example viewer_placements -- target/pose-frame.json > target/golf-placements.json
node viewer/test/urdf.mjs target/pose-frame.json target/golf-placements.json
cargo build --features bridge --bin fore-bridge
node viewer/test/browser/browser.mjs
node viewer/test/browser/benchmark.mjs
node viewer/test/browser/benchmark.mjs --full
```

The browser regression covers capsules before meshes, local offline meshes, geometry modes,
keyboard selection, picking, orbit, follow, replay seek/captions, failed-fetch notices, forced-empty-STL fallback and the
local simulated bridge with live controls. Screenshots are saved under
`target/meshes-shots/` (override with `FORE_SCREENSHOT_DIR`): `final-meshes.png`,
`final-overlay.png`, `final-capsules.png`, `full-meshes.png`, `selected-overlay.png`,
`fetch-failed-capsules.png`, `empty-stl-capsules.png`, and `live-local-models.png`.

## WASM build and delivery

The original 30,960,973-byte module had no DWARF debug sections. Its `name` section occupied
10,726,562 bytes; code occupied 19,770,519 bytes and data 408,178 bytes. Removing all custom
sections alone left 20,234,141 bytes. The original Cargo build used default release settings
(opt-level 3, no full LTO, 16 codegen units); wasm-bindgen retained names.

Golf exports its full modelling API, including operations and STEP/Parasolid support that this
viewer does not use. There is no STL-only feature in the pinned golf_js/golf_bind crates.
The optional Python and cadmpeg features are already disabled. We retained the upstream API
rather than maintaining a fork of its generated bindings.

Both candidate builds used Rust 1.99.1, LTO, one codegen unit, abort panics and stripped debug
info. wasm-bindgen 0.2.129 defaults to release (there is no `--release` flag); we explicitly
removed names and producers. Raw Cargo output still includes binding metadata, so compare
post-bindgen sizes when choosing the build.

| Step | opt-level z bytes | opt-level s bytes |
| --- | ---: | ---: |
| Cargo release, before wasm-bindgen | 28,284,464 | 25,163,472 |
| wasm-bindgen, names/producers removed | 12,069,281 | 13,496,512 |
| Binaryen 129 `wasm-opt -Oz` | **9,703,080** | 11,245,732 |
| Deterministic gzip of chosen build | **4,081,029** | — |

Binaryen 116 in `~/.cargo/bin` could not parse this Rust output. Binaryen 129 in the Nix store
worked; the rebuild script downloads the same release under `target/` and verifies its SHA-256.
A run through that download path reproduced the chosen sizes. All builds stay under `target/`.

The optimized module exceeds the 8 MB cutoff, so neither raw nor compressed WASM is committed.
Pages builds from DesignOnce `9798e36b8a101e2a6dfa9b11adf74aa9f1098850`, caches Cargo and build
inputs, and stages only the gzip binary. All workflow actions are pinned by full commit SHA.
For development, run `scripts/build-viewer-vendor --wasm-only`; the full command also rebuilds
Cinema. Generated WASM stays under ignored build paths.

On 13 December, the deployed `.wasm` URL returned 404, so its automatic compression could not
be established. The deployed `recordings/demo.jsonl.gz` returned 200, `application/gzip`, length
4,861,786, without Content-Encoding. The worker therefore fetches an explicit `.wasm.gz` and
uses DecompressionStream. It also accepts an already HTTP-decoded response. This guarantees
compressed delivery on a plain static server without depending on Pages' WASM MIME handling.
The loading notice counts response-body bytes for WASM and meshes while capsules stay visible.

## Final cold-cache comparison

Fresh Chrome profile for each run, cache disabled in both page and worker, SwiftShader,
1600 × 1000. Runs were sequential without competing builds or browser tests. First-party assets
came from the local Python server without HTTP compression; models came from pinned upstream
URLs. Fonts and local model URLs were blocked. These are local cold-browser measurements,
not deployed Pages timings or a bandwidth-throttled simulation. The old viewer and original
WASM were preserved under `target/` for the before run. Network timing varies.

| First-visit response bodies | Before bytes | After bytes |
| --- | ---: | ---: |
| WASM (raw before, gzip after) | 30,960,973 | 4,081,029 |
| JavaScript, including worker imports | 2,206,017 | 2,208,775 |
| Recording gzip | 4,861,786 | 4,861,786 |
| Meshes and URDFs | 53,356,871 | 53,356,871 |
| HTML, CSS and captions | 20,211 | 20,211 |
| **Total response bodies** | **91,405,858** | **64,528,672** |
| **Chrome transfer total, including HTTP overhead** | **91,414,537** | **64,537,279** |

| Measurement | Before | After |
| --- | ---: | ---: |
| First complete robot | 3.445 s | 3.378 s |
| All models visible | 7.142 s | 7.750 s |
| Mesh / overlay / capsule fps | 15.52 / 8.81 / 13.75 | 15.76 / 8.84 / 14.02 |
| Default triangles | 41,387 | 41,387 |

Transfer fell by 26,877,258 bytes (29.4%); model bytes and conversion still dominate startup.
The final full-mesh run used 1,066,223 triangles, first robot at 10.377 s and all models at
23.338 s; mesh / overlay / capsule rates were 1.37 / 0.97 / 2.98 fps.
The benchmark script writes request-level totals, timings and geometry under `target/`. It
attaches to workers before they execute, so the WASM request is included; page-only Resource
Timing would omit it.

Final checks: formatting, both Clippy configurations without warnings, Rust tests 171 passed /
1 ignored and bridge tests 225 passed / 2 ignored; 11 Node test groups. The browser covers
byte-progress visibility, replay, captions, controls, local meshes, mesh and kernel download
failures, and live bridge playback. The 64-origin pose comparison remains
4.501732759706498e-16 metres. The Pages staging command was checked locally; hosted deployment
was not run or pushed.

## Per-file choices

Conversion times include simplification, sheet splitting, golf import and tessellation, excluding
fetching. One file's geometry is shared by all instances. Full conversion times are from the
separate full run, so this is a policy comparison rather than a controlled microbenchmark.

| Model / file | Fetched bytes | Full triangles | Drawn triangles | Choice | Chosen / full conversion ms |
| --- | ---: | ---: | ---: | --- | ---: |
| arm / link1.STL | 337,184 | 6,742 | 1,427 | vertex clustering | 98 / 143 |
| arm / base_link.STL | 4,079,784 | 81,594 | 989 | vertex clustering | 408 / 1224 |
| arm / link2.STL | 5,091,884 | 101,836 | 728 | vertex clustering | 389 / 1778 |
| arm / link3.STL | 3,855,084 | 77,100 | 985 | vertex clustering | 304 / 1159 |
| arm / link4.STL | 2,859,284 | 57,184 | 1,284 | vertex clustering | 314 / 945 |
| arm / link5.STL | 2,259,184 | 45,182 | 1,188 | vertex clustering | 294 / 779 |
| arm / gripper_base.stl | 592,384 | 11,846 | 1,237 | vertex clustering | 82 / 138 |
| arm / left_finger.stl | 238,584 | 4,770 | 1,500 | edge collapse | 29 / 65 |
| arm / right_finger.stl | 238,584 | 4,770 | 1,500 | edge collapse | 36 / 75 |
| arm / link6.STL | 1,994,484 | 39,888 | 1,151 | vertex clustering | 209 / 752 |
| humanoid / base_link.STL | 2,500,034 | 49,999 | 1,397 | vertex clustering | 311 / 808 |
| humanoid / left_thigh_yaw_link.STL | 2,500,084 | 50,000 | 932 | vertex clustering | 305 / 678 |
| humanoid / left_ankle_pitch_link.STL | 66,884 | 1,336 | 1,336 | full | 9 / 9 |
| humanoid / left_thigh_roll_link.STL | 2,500,084 | 50,000 | 1,490 | vertex clustering | 283 / 742 |
| humanoid / left_thigh_pitch_link.STL | 2,500,084 | 50,000 | 1,074 | vertex clustering | 215 / 762 |
| humanoid / left_knee_link.STL | 2,348,784 | 46,974 | 1,411 | vertex clustering | 178 / 403 |
| humanoid / left_ankle_roll_link.STL | 1,151,984 | 23,038 | 1,134 | vertex clustering | 128 / 248 |
| humanoid / right_thigh_yaw_link.STL | 2,500,084 | 50,000 | 940 | vertex clustering | 293 / 659 |
| humanoid / right_ankle_pitch_link.STL | 66,884 | 1,336 | 1,336 | full | 14 / 10 |
| humanoid / right_thigh_roll_link.STL | 2,500,084 | 50,000 | 1,456 | vertex clustering | 299 / 712 |
| humanoid / right_thigh_pitch_link.STL | 2,500,084 | 50,000 | 1,115 | vertex clustering | 239 / 792 |
| humanoid / right_knee_link.STL | 2,232,384 | 44,646 | 897 | vertex clustering | 186 / 469 |
| humanoid / right_ankle_roll_link.STL | 1,044,784 | 20,894 | 1,184 | vertex clustering | 108 / 241 |
| humanoid / left_arm_pitch_link.STL | 371,684 | 7,432 | 1,167 | vertex clustering | 56 / 82 |
| humanoid / left_arm_roll_link.STL | 201,084 | 4,020 | 1,159 | vertex clustering | 32 / 41 |
| humanoid / left_elbow_pitch_link.STL | 201,084 | 4,020 | 1,159 | vertex clustering | 45 / 49 |
| humanoid / left_arm_yaw_link.STL | 1,012,684 | 20,252 | 1,453 | vertex clustering | 119 / 226 |
| humanoid / torso_link.STL | 2,500,084 | 50,000 | 1,479 | vertex clustering | 340 / 724 |
| humanoid / left_elbow_yaw_link.STL | 641,084 | 12,820 | 1,155 | vertex clustering | 84 / 145 |
| humanoid / right_arm_pitch_link.STL | 371,684 | 7,432 | 1,172 | vertex clustering | 52 / 77 |
| humanoid / right_arm_roll_link.STL | 201,084 | 4,020 | 1,159 | vertex clustering | 30 / 39 |
| humanoid / right_elbow_pitch_link.STL | 201,084 | 4,020 | 1,180 | vertex clustering | 41 / 40 |
| humanoid / right_arm_yaw_link.STL | 1,012,684 | 20,252 | 1,467 | vertex clustering | 110 / 202 |
| humanoid / right_elbow_yaw_link.STL | 641,084 | 12,820 | 1,146 | vertex clustering | 82 / 140 |
