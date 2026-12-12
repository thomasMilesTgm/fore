//! Smoke test for the golf CAD kernel on QNX: modelling, Booleans, clearance queries, STEP import.
//!   golf_smoke [file.step ...]
use std::error::Error;
use std::time::Instant;

use golf::clearance::MeshedFaces;
use golf::clearance::distance;
use golf::modelling_api::Location;
use golf::modelling_api::Part;
use golf::modelling_api::ReadOptions;
use golf::modelling_api::export_step;
use golf::modelling_api::import_step;
use golf::ops::BooleanOp;
use golf::ops::{self};
use golf::spaces::Isometry3;
use golf::spaces::Vector3;

fn main() -> Result<(), Box<dyn Error>> {
    // Modelling API: plate with a hole, round-tripped through STEP.
    let t = Instant::now();
    let mut plate = Part::cuboid(100., 60., 5., None)?;
    let hole = Part::cylinder(3., 10., Some(&Location::translation(40., 20., 0.)?))?;
    plate.cut(&hole)?;
    let volume = plate.volume()?;
    let step = export_step(&[&plate])?;
    let back = import_step(step.as_bytes(), &ReadOptions::default())?;
    println!(
        "model ok   volume={volume:.3} mm^3  step={} bytes  reimported parts={} complete={}  {:?}",
        step.len(),
        back.num_parts(),
        back.complete,
        t.elapsed()
    );

    // Kernel: Boolean cut, then repeated clearance queries against a moving part.
    let t = Instant::now();
    let (mut block, _) = ops::cuboid(40., 30., 10.)?;
    let (mut pin, _) = ops::cylinder(1., 20.)?;
    pin.edit(|op| op.move_by(&Isometry3::from_translation(Vector3::new(5., 5., -5.))))?;
    ops::boolean(&mut block, &pin, BooleanOp::Cut)?;
    println!(
        "boolean ok faces={}  {:?}",
        block.faces().count(),
        t.elapsed()
    );

    let (rod, _) = ops::cylinder(4., 50.)?;
    let fixed = MeshedFaces::borrowed(&block, None)?;
    let mover = MeshedFaces::borrowed(&rod, None)?;
    let n = 200;
    let mut worst = std::time::Duration::ZERO;
    let mut nearest = f64::INFINITY;
    let t = Instant::now();
    for i in 0..n {
        let q = Instant::now();
        let at = Isometry3::from_translation(Vector3::new(60. + f64::from(i), 0., 0.));
        let d = distance(&fixed, &mover.moved(&at)?)?;
        worst = worst.max(q.elapsed());
        nearest = nearest.min(d.distance);
    }
    let total = t.elapsed();
    println!(
        "clearance ok {n} queries  mean={:?} worst={:?}  nearest={nearest:.3} mm",
        total / n,
        worst
    );

    for path in std::env::args().skip(1) {
        let t = Instant::now();
        let bytes = std::fs::read(&path)?;
        match import_step(&bytes, &ReadOptions::default()) {
            Ok(read) => println!(
                "step ok    {path}: {} bytes, parts={} complete={} warnings={}  {:?}",
                bytes.len(),
                read.num_parts(),
                read.complete,
                read.warnings.len(),
                t.elapsed()
            ),
            Err(e) => println!("step FAIL  {path}: {e}"),
        }
    }
    Ok(())
}
