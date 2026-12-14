# Demos

Each crate owns its controllers, scene, simulation, proofs and `deployment.json` manifest.

| Crate | Layouts | Controller | Bridge |
| --- | --- | --- | --- |
| `fore-figure8` | `five`, `arms` | `fore-figure8-robot` | `fore-figure8-bridge` |
| `fore-jobs` | `jobs` | `fore-jobs-robot` | `fore-jobs-bridge` |
| `fore-golf` | `fore`, `fore-deaf` | `fore-golf-robot` | `fore-golf-bridge` |

From the repository root:

```sh
cargo run -p fore-launch -- jobs viewer --simulate
cargo run -p fore-launch -- jobs build --dry-run
cargo run -p fore-launch -- jobs start --dry-run
cargo run -p fore-jobs --release --features bridge --example jobs_proof -- 20
cargo run -p fore-figure8 --release --features bridge --example figure8_proof
cargo run -p fore-golf --release --features bridge --example fore_proof
```

`fore-launch <demo> build|push|start|stop|status|logs|viewer` discovers manifests under
`demos/`. `figure8` defaults to `five`; `golf` defaults to `fore`. Layout aliases also work.
`daemon.json` supplies model paths, mounting and cell geometry; the launcher copies it to
`/data/fore-<demo>-daemon.json`. Models remain shared fetched assets in `models/`.

The jobs controller and simulator reuse figure8's motion implementation. Jobs supplies a task
hook for cargo delivery, keeping the shared transport and query ordering identical. The root
crate owns clearance policy and IPC, not demo scripts. Its historical unit regressions compile
the motion code only as a test fixture.

To add a demo, add a workspace member depending on `fore`, implement `fore::bridge::Demo` and
`fore::bridge::Simulation` behind your crate's `bridge` feature, and provide a deployment
manifest and daemon config. Follow the configuration agreement tests in the existing demos.
No daemon dispatch table or launcher source change is needed.
