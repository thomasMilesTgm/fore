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
            let mut launch = [
                speed,
                0.,
                (1. - 0.05 + 0.5 * 9.80665 * impact * impact) / impact,
            ];
            for _ in 0..12 {
                let (p, _, _) =
                    ballistic::flight([0., 0., 0.05], launch, impact).expect("bounded shot");
                launch[0] += (distance - p[0]) / impact;
                launch[2] += (1. - p[2]) / impact;
            }
            let vz = launch[2];
            for horizon in [0.75_f64, 1., 1.25, 1.5] {
                // Restrict probes to horizons that actually include the nominal encounter.
                if horizon < impact {
                    continue;
                }
                let sample = ballistic::Sample {
                    position: [0., 0., 0.05],
                    velocity: launch.map(|x| x as f32),
                    free_until: 0.,
                    contact: false,
                }
                .with_passive_contacts_after(0.)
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
                    let answer =
                        snapshot.projected_clearance_above_ground(22, &poses, 0., &mut work);
                    worst = worst.max(work.elapsed);
                    if let Answer::Measured { gap_m, .. } = answer {
                        let label = format!(
                            "distance={distance} mean_vx={speed} launch_vx={} vz={vz:.4} impact={impact:.4} horizon={horizon} published_contact_after={:.4} direction={direction:+}",
                            launch[0],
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
    late_sample_probe(&human, &ball_shape, &joints)?;
    Ok(())
}

// Diagnostic only: the lateral path below is NOT authorised by the requested retreat rule.
fn late_sample_probe(human: &Shape, ball_shape: &Shape, joints: &[f32]) -> anyhow::Result<()> {
    let encounter = 16.5 / 13.;
    let mut launch = [13., 0., 7.];
    for _ in 0..12 {
        let (p, _, _) = ballistic::flight([0., 0., 0.05], launch, encounter).expect("shot");
        launch[0] += (16.5 - p[0]) / encounter;
        launch[2] += (1. - p[2]) / encounter;
    }
    let mut ground_lo = encounter;
    let mut ground_hi = 2.;
    for _ in 0..40 {
        let mid = (ground_lo + ground_hi) / 2.;
        let (p, _, _) = ballistic::flight([0., 0., 0.05], launch, mid).expect("ground root");
        if p[2] > ballistic::RADIUS {
            ground_lo = mid;
        } else {
            ground_hi = mid;
        }
    }
    println!(
        "REFERENCE launch={launch:?} speed={:.6} angle={:.6} encounter={encounter:.6} nominal_ground={ground_hi:.6}",
        launch[0].hypot(launch[2]),
        launch[2].atan2(launch[0]).to_degrees()
    );
    let snapshot = |t: f64| -> anyhow::Result<(ballistic::Sample, Snapshot)> {
        let (p, v, _) = ballistic::flight([0., 0., 0.05], launch, t).expect("flight");
        let sample = ballistic::Sample {
            position: p.map(|x| x as f32),
            velocity: v.map(|x| x as f32),
            free_until: -0.,
            contact: false,
        };
        let snap = Snapshot {
            at_ns: (t * 1e9) as u64,
            hold_ns: 0,
            unlisted: None,
            seen: [Seen {
                robot: 21,
                seq: 1,
                state: Some(1),
                age_ns: Some(0),
                delay_ns: Some(0),
                geometry: Some(Arc::new(
                    ball_shape.positioned_state(&sample.state(ball_shape, 0))?,
                )),
            }]
            .into_iter()
            .collect(),
        };
        Ok((sample, snap))
    };
    let path = |now: f64, horizon: f64, moving: bool| -> Result<Vec<_>, _> {
        (0..=60)
            .map(|k| {
                let t = now + horizon * k as f64 / 60.;
                human.positioned(
                    Pose {
                        x: 16.5,
                        y: if moving {
                            (0.5 * (t - 0.025).max(0.)) as f32
                        } else {
                            0.
                        },
                        yaw: std::f32::consts::PI,
                    },
                    joints,
                )
            })
            .collect()
    };
    for t in [0., 0.25, 0.5, 0.75, 1., 1.2, 1.25] {
        let (ball, snap) = snapshot(t)?;
        let remaining = encounter - t;
        let radius = ballistic::Sample {
            free_until: 2.,
            ..ball
        }
        .sphere(remaining, remaining)
        .expect("encounter")
        .radius;
        let mut gaps = Vec::new();
        for moving in [false, true] {
            let geometry = path(t, 1.5, moving)?;
            let poses = geometry
                .iter()
                .enumerate()
                .map(|(k, geometry)| TimedPose {
                    offset_ns: k as u64 * 25_000_000,
                    geometry,
                })
                .collect::<Vec<_>>();
            let answer = snap.projected_clearance_above_ground(
                22,
                &poses,
                0.,
                &mut ProjectedWork::default(),
            );
            gaps.push(answer);
        }
        println!(
            "LATE sample={t:.3} encounter_radius={radius:.6} stay={:?} hypothetical_sidestep={:?}",
            gaps[0], gaps[1]
        );
    }
    let mut minimum = f32::INFINITY;
    let mut miss = f64::INFINITY;
    let mut worst = std::time::Duration::ZERO;
    // Alternative: certify ONLY each executed 20 ms step, with 20 ms dispatch allowance.
    // This is positive short-horizon separation, not a projected-retreat certificate.
    for k in 0..=65 {
        let t = k as f64 * 0.02;
        let (_, snap) = snapshot(t)?;
        let geometry = path(t, 0.04, true)?;
        let poses = geometry
            .iter()
            .enumerate()
            .map(|(i, geometry)| TimedPose {
                offset_ns: (0.04 * i as f64 / 60. * 1e9).round() as u64,
                geometry,
            })
            .collect::<Vec<_>>();
        let mut work = ProjectedWork::default();
        let answer = snap.projected_clearance_above_ground(22, &poses, 0., &mut work);
        let Answer::Measured { gap_m, .. } = answer else {
            anyhow::bail!("short-step refused: {answer:?}");
        };
        minimum = minimum.min(gap_m);
        worst = worst.max(work.elapsed);
        let other = snap.seen[0].geometry.as_deref().expect("ball");
        miss = miss.min(
            geometry[0]
                .projected_gap(other, 0., 0.)
                .expect("instant gap"),
        );
    }
    println!(
        "ALTERNATIVE positive-step-only minimum_gap={minimum:.6} hypothetical_sampled_surface_lower_gap={miss:.6} worst={worst:?}; no terminal viability or scene acceptance claim"
    );
    Ok(())
}
