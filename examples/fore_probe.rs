//! Feasibility probe, not a scene acceptance proof: uses the real projected query and caps.
use std::sync::Arc;

use fore::ballistic;
use fore::bounds::Shape;
use fore::local::Answer;
use fore::twin::ProjectedWork;
use fore::twin::Seen;
use fore::twin::Snapshot;
use fore::twin::TimedPose;
use fore::wire::Model;
use fore::wire::Pose;
fn main() -> anyhow::Result<()> {
    let human = Shape::load_urdf(
        Model::Rpo,
        std::path::Path::new(fore::bounds::HUMANOID_URDF_PATH),
    )?;
    let ball_shape = ballistic::shape()?;
    let joints = vec![0.; human.tree().joint_count()];
    let mut best = (f32::NEG_INFINITY, String::new());
    let mut worst = std::time::Duration::ZERO;
    for distance in [12., 14., 16.5, 18.] {
        for speed in [10., 13., 16., 20.] {
            let impact = distance / speed;
            let vz = (1. - 0.05 + 0.5 * 9.80665 * impact * impact) / impact;
            for horizon in [0.75_f64, 1., 1.25, 1.5] {
                // Restrict probes to horizons that actually include the nominal encounter.
                if horizon < impact {
                    continue;
                }
                // Conservative first possible target contact: target can approach at its cap,
                // with a 0.6 m whole-body horizontal extent and the full ballistic error.
                let earliest = ((distance - 0.6 - ballistic::SIGMA_P)
                    / (speed
                        + fore::model::RPO_WALKING_SPEED
                        + ballistic::SIGMA_V
                        + 0.5 * ballistic::A_MAX * horizon))
                    .max(0.);
                let ground = (vz - ballistic::SIGMA_V
                    + ((vz - ballistic::SIGMA_V).powi(2)
                        + 2. * (9.80665 + ballistic::A_MAX)
                            * (0.05 - ballistic::RADIUS - ballistic::SIGMA_P))
                        .sqrt())
                    / (9.80665 + ballistic::A_MAX);
                let sample = ballistic::Sample {
                    position: [0., 0., 0.05],
                    velocity: [speed as f32, 0., vz as f32],
                    free_until: 0.,
                    contact: false,
                }
                .with_passive_contacts_after((earliest.min(ground) as f32).next_down())
                .expect("finite passive contract");
                let snapshot = Snapshot {
                    at_ns: 0,
                    hold_ns: 0,
                    unlisted: None,
                    seen: [Seen {
                        robot: 21,
                        seq: 1,
                        state: Some(1),
                        age_ns: Some(0),
                        delay_ns: Some(0),
                        geometry: Some(Arc::new(
                            ball_shape.positioned_state(&sample.state(&ball_shape, 0))?,
                        )),
                    }]
                    .into_iter()
                    .collect(),
                };
                for direction in [-1., 0., 1.] {
                    let geometry = (0..=60)
                        .map(|k| {
                            let t = horizon * k as f64 / 60.;
                            human.positioned(
                                Pose {
                                    x: distance as f32,
                                    y: (direction
                                        * fore::model::RPO_WALKING_SPEED
                                        * (t - 0.025).max(0.))
                                        as f32,
                                    yaw: std::f32::consts::PI,
                                },
                                &joints,
                            )
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let poses = geometry
                        .iter()
                        .enumerate()
                        .map(|(k, geometry)| TimedPose {
                            offset_ns: (horizon * k as f64 / 60. * 1e9).round() as u64,
                            geometry,
                        })
                        .collect::<Vec<_>>();
                    let mut work = ProjectedWork::default();
                    let answer = snapshot.projected_clearance(22, &poses, &mut work);
                    worst = worst.max(work.elapsed);
                    if let Answer::Measured { gap_m, .. } = answer {
                        let label = format!(
                            "distance={distance} speed={speed} vz={vz:.4} impact={impact:.4} horizon={horizon} earliest={:.4} direction={direction:+}",
                            sample.contact_free_until()
                        );
                        println!("{label} gap={gap_m:.6}");
                        if gap_m > best.0 {
                            best = (gap_m, label);
                        }
                    } else {
                        anyhow::bail!("probe refused: {answer:?}");
                    }
                }
            }
        }
    }
    println!("BEST gap={} {}; worst query={worst:?}", best.0, best.1);
    Ok(())
}
