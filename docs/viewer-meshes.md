# Viewer geometry and verification

The viewer imports the two pinned URDF models through `golf_js.Robot.from_urdf`. It fetches every
mesh referenced by visual or collision elements, without simplification or browser STL cleanup.
The revisions match `scripts/fetch-models`. Local models are tried first; Pages hosts none.

Import runs once per model on the main thread. This briefly blocks animation during setup, but
keeps subsequent poses synchronous with the frame's interpolated enclosures and cones. Each of
the four arms and one humanoid loads visual and collision assemblies once. Golf owns joint order,
limits, mimic joints, geometry and kinematics. Fore maps independent joints by name and converts
radians/metres to degrees/millimetres. It does not clamp or invent missing joint values.

Golf exports one part per link. Cinema exposes each body's occurrence below that link's named
group, so all occurrences receive the link's world placement. The visual arms expose 34 body
occurrences each, the humanoid 24. The reusable packed matrices update through `setPlacements`;
unchanged inputs reuse the previous placements. Cinema retains picking, bounds and link outlines.
The Z-up millimetre stage scales metre-based frame overlays once at their interop root.

Visual, Visual + claim overlay, Collision and Capsules are available with the selector or V.
The default overlay combines translucent collision geometry with the published golf enclosures
and neighbour cones: “what the claim is checked against”. Browser geometry does not produce claim
results. Any import, assembly or pose failure retains published capsules with its reason shown.
Cinema's native assembly tree sits outside the stage, in the sidebar on desktop and after the
results on phones. Expand a robot to inspect its nested links; clicking a row highlights it.
Fore's 0–9 selection, follow, replay and live controls remain available.

## Build

`scripts/build-viewer-vendor` builds both libraries from `FORE_DESIGNONCE_REVISION`, a single pin.
It is a commit on the `golf-sim-robots` branch of thomasMilesTgm/DesignOnce. The script builds from
that revision's archive under `target/`; `FORE_DESIGNONCE_SOURCE` may name a local jj checkout at the
same revision, which is copied, never edited. Pages builds from the archive.

Rust 1.99.1, wasm-bindgen 0.2.129 and checksum-verified Binaryen 129 produce the browser WASM.
The build unsets `WASM_BINDGEN_MULTI_VALUE` and strips target features before wasm-bindgen,
retaining the generated pose binding's stack return ABI. Release uses opt-level z, LTO, one
codegen unit and abort panics; Binaryen then applies `-Oz`. The viewer explicitly downloads and
decompresses deterministic gzip WASM. Neither raw nor compressed WASM is committed.

## Reproduce

```sh
scripts/build-viewer-vendor
npm ci --prefix viewer --cache target/npm-cache
npm test --prefix viewer
cargo build -p fore-figure8 --features bridge --bin fore-figure8-bridge --example viewer_placements
node viewer/test/browser/placements.mjs
node viewer/test/browser/browser.mjs
node viewer/test/browser/benchmark.mjs   # screenshots and measurements go to target/
```

The placement comparison loads the actual web WASM in Node and compares full world matrices
against the Rust twin's pinned golf_simulation on five unmodified recording frames. The browser
regression covers both geometry layers, nested tree selection, every body occurrence, shortcuts,
picking, camera controls, replay, corrupt mesh/URDF/WASM failures and live simulation.
The benchmark blocks local models and fonts, disables browser caches, fetches pinned upstream
assets and reports response bytes, readiness and frame rates. It dismisses the intro before
capturing 1600×1000 and 390×844 screenshots, plus 1280×800 and phone controls.

## Measured performance

Single-run observations on 13 December 2026, using the pinned upstream model repositories.
Reproduce with the benchmark above; rendering performance depends on the GPU and driver.

| Configuration | Result |
| --- | --- |
| Cold upstream load | 17 s; about 86 MB total responses, including models |
| RTX 2070 SUPER via ANGLE/Vulkan | Visual 34 fps; overlay, collision and capsules 60 fps |
| SwiftShader software rendering | Under 1 fps |
