# Viewer mesh quality and measurements

Both robots use every visual STL at the pinned upstream revisions: 34 unique files for the
arm and 24 for the humanoid. There is no triangle budget, edge collapse or vertex clustering.
Meshoptimizer is removed from the viewer and vendor build. Geometry is shared between robot
instances; four arms and one humanoid draw 2,356,987 triangles in mesh mode.

| Model | Files | STL bytes | Source triangles | Drawable triangles |
| --- | ---: | ---: | ---: | ---: |
| Arm visual | 34 | 21,548,456 | 430,912 | 430,909 |
| Humanoid visual | 24 | 31,767,566 | 635,311 | 633,351 |
| Total unique geometry | 58 | 53,316,022 | 1,066,223 | 1,064,260 |

URDFs add 42,865 bytes, for **53,358,887 model bytes**. Source and drawable counts differ only
because coincident and degenerate facets are removed, not because surfaces are simplified.

## Surface preparation and appearance

The worker normalizes binary or ASCII STL without moving source vertices. It removes coincident
facets, including reversed duplicates, and repairs winding across manifold edges. Residual
conflicting directed edges are separated, then connected components are imported individually.
This matters because these visual exports are not uniformly valid solids: treating disconnected
inward shells as cavities can fail, while leaving coincident facets creates z-fighting.

Every retained surface passes through `golf_js.import_stl` and golf tessellation. The pinned
importer makes open components into sheets and closed components into solids; the viewer does
not cap openings or invent solid interiors. Coordinates convert from metres to golf millimetres
and back, with the existing binary-f32 rounding. Exact tessellation seams are welded for display,
and corner normals average neighboring faces within a **40-degree crease**. Hard edges stay
sharp. A final coincident/zero-area check protects the rendered buffers.

URDF materials survive cloning and selection, including alpha and darker joint/hardware colours.
Unspecified materials use a cool neutral arm colour or warm neutral humanoid colour. The arm's
silver, black and yellow visual parts now remain distinct. Selection, stale and fog treatments
still apply without permanently replacing material colours.

Cinema owns the camera, navigation and renderer. Its Three.js interop supplies hemisphere,
key and fill lighting, ACES filmic tone mapping and soft floor shadows from the actual meshes.
Thin imported surfaces do not receive self-shadows, avoiding shadow acne; capsules retain their
cheap shadow proxies. No second Three.js runtime or fork of Cinema or golf is needed.

The loading notice reports WASM bytes, STL bytes and meshes ready / total. Both URDFs are read
before mesh loading so the total covers both models. Each model keeps its published capsules
until all its meshes succeed. A failed mesh or WASM download retains capsules and a specific
notice. Overlay, captions and bridge claim checks are unchanged by display geometry.

## Layout and built-in controls

The outlined element behind the Fore! card was Cinema's **Assembly panel**
(`.golf-assembly-tree`), not a focus outline on the card. `assemblyTree: false` removes it from
layout and keyboard focus. Fore already has a robot selector, and its articulated interop
objects are not Cinema assembly entries.

The stage reserves its own rectangle between the desktop sidebars and above playback controls.
Camera framing, picking and projected labels use that rectangle. Narrow screens use normal page
flow: title, stage, caption, robot selector, controls, replay and results. All controls remain
reachable by scrolling; neither the claim panel nor playback is stacked over the stage.

Cinema's view cube (including home, roll and theme buttons), measurement/reference panel,
ruler, motion gizmo and Assembly tree are deliberately hidden. Selection-group buttons and
reference badges stay hidden because CAD selection/reference tools are inactive. The navigation
hint remains visible inside the stage. Mouse/touch orbit, pan and zoom remain active; Fore's
Reset view button and selection shortcuts own the corresponding application actions.

## Measurements

| Measurement | Before | After |
| --- | ---: | ---: |
| Unique drawable triangles | 41,387 | 1,064,260 |
| STL + URDF response bytes | 53,356,871 | 53,358,887 |
| First complete model | 4.744 s | 17.447 s |
| All meshes ready | 12.896 s | 41.758 s |
| Mesh fps | 5.69 | 1.00 |
| Overlay fps | 3.32 | 0.80 |
| Capsule fps | 2.61 | 16.25 |

Measured locally on 13 December 2026 using headless Chrome and **SwiftShader software
rendering**, at 1600 × 1000, device scale 1. A GPU will be faster; no hardware-GPU rate was
measured. These are single cold-browser runs, not medians or deployed Pages timings. Browser
and worker caches were disabled, local model URLs blocked, and models fetched from pinned
upstream URLs. First-party assets came from the local Python server. Fonts were blocked.
No other builds or browser tests from this workspace ran during the final measurement.
Host load was not controlled.

Complete-model times are measured from navigation through the next animation frame after
model installation. After three warm-up frames per mode, FPS samples run for five seconds at t=30 seconds with arm-a1
selected. Full geometry stays resident even in capsule mode. Software-renderer queues and
network timing make these results variable. Response-body bytes exclude HTTP overhead. The final first-visit total was 64,485,383 bytes,
including JavaScript, 4,081,029 WASM bytes and the 4,861,786-byte recording.

## Verification and screenshots

Local before/after screenshots at **1600×1000, 1280×800 and 390×844** are in
`/home/user/code/qnx-hackathon/.agent-runs/mesh-quality-shots/`, named
`before-WIDTHxHEIGHT.png` and `after-WIDTHxHEIGHT.png`. The intro is dismissed, playback is
paused at 30 seconds, ground truth selected and mesh mode enabled. Additional final images show
the opening pose, overlay, capsules and the phone's scrolled controls/results. Panel rectangles
are checked for intersections at all three sizes. The arm's gripper and covers and the humanoid's
limbs and body panels are visible; phone users can zoom the stage for individual surface detail.

The browser regression covers published capsules before meshes, 58 offline visual meshes,
geometry modes, keyboard selection, picking, orbit, follow, replay seeking/captions, failed
URDF/mesh/kernel fetches, an empty STL and the local live bridge. Node tests cover winding,
coincident facets, crease normals, invalid/empty geometry, download behavior and URDF poses.
The repeated kinematics comparison checks 64 link origins within 2.6413408003403804e-16 metres;
render cleanup does not change URDF placements or the bridge's certified geometry.

Checks: `cargo fmt --check`, both all-target Clippy configurations with no warnings,
`cargo test` (171 passed, 1 ignored), `cargo test --features bridge` (225 passed, 2 ignored),
12 Node test groups, the browser regression and the viewer-server isolation test passed.
No QNX build, push or hosted deployment was performed.

Reproduce from the repository root, with fetched models and built WASM:

```sh
npm ci --prefix viewer
npm test --prefix viewer
cargo build --features bridge --bin fore-bridge
node viewer/test/browser/browser.mjs
FORE_SCREENSHOT_DIR=target/meshes-shots node viewer/test/browser/benchmark.mjs
```

The benchmark prints request-level bytes, per-file conversion times, triangle counts, readiness,
FPS, built-in visibility and layout rectangles as JSON. `FORE_BENCH_VIEWER_ROOT` selects a
preserved local baseline and `FORE_SHOT_LABEL` labels its screenshots.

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

