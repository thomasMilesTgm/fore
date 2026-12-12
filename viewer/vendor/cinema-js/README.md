Cinema JS and golf_js are built from DesignOnce revision
9798e36b8a101e2a6dfa9b11adf74aa9f1098850, matching fore's Cargo.toml.
Copyright Admix Pty. Ltd.; MIT OR Apache-2.0. See the accompanying licence files.

Rebuild with scripts/build-viewer-vendor. It uses Cargo (Rust 1.99.1 with the wasm32 target),
wasm-bindgen 0.2.129 and esbuild 0.25.12. Three.js 0.180.0 is bundled in Cinema.
Golf's web bindings live in ../golf-js/; fore imports them in mesh-worker.js.
The binary is generated locally or in Pages CI, never committed. `--wasm-only` rebuilds it
with size optimization, LTO and Binaryen 129, then writes deterministic gzip for the worker.
The Cinema worker is shipped for completeness; fore uses its own STL conversion worker.

Fore uses Cinema's renderer/navigation and its version-specific Three.js interop for the
robot hierarchy, golf-tessellated buffers, floor, and enclosure shaders. No separate Three.js
runtime is served. Keep the pinned Cinema build and interop code together when upgrading.
