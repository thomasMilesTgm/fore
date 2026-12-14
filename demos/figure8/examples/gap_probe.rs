//! Loaded-model clearance through both tucked arms, across one full gait and 20–60 ms ages.
use std::path::Path;

use anyhow::Context;
use fore::bounds::Shape;
use fore::local::Answer;
use fore::wire::Model;
use fore::wire::Pose;
use fore_figure8::motion::Motion;
use fore_figure8::motion::SLOW_DOWN_M;

const SPACINGS_M: [f32; 2] = [0.8, 1.7];
const AGES_S: [f32; 3] = [0.02, 0.04, 0.06];
const PROBE_STEP_M: f32 = 0.05;
const PROBE_HALF_STEPS: i32 = 24;
const GAIT_TICKS: u64 = 121;
const TUCK_TICKS: u64 = 400;
const TICK_NS: u64 = fore_figure8::motion::CONTROL_PERIOD.as_nanos() as u64;
const NEAR_OBSERVATION_NS: u64 = 3_000_000_000;
const OBSERVATION_AGE_NS: u64 = 40_000_000;

fn main() -> anyhow::Result<()> {
    let arm = Shape::load_urdf(Model::RebotArm, Path::new(fore::bounds::ARM_URDF_PATH))?;
    let human = Shape::load_urdf(Model::Rpo, Path::new(fore::bounds::HUMANOID_URDF_PATH))?;
    for width in SPACINGS_M {
        let mut tucked = Vec::new();
        let mut busy = Vec::new();
        for (x, yaw) in [(-width / 2., 0.), (width / 2., std::f32::consts::PI)] {
            let mut motion = Motion::new(
                Model::RebotArm,
                arm.tree(),
                Pose { x, y: 0., yaw },
                "reach",
                0,
                1.,
            )?;
            motion.enable_yield(arm.tree(), fore_figure8::motion::CELL_A_YIELD_GAP_M)?;
            busy.push(arm.positioned(motion.pose(), motion.joints())?);
            let near = Answer::Measured {
                gap_m: 0.,
                neighbour: 10,
                neighbour_age_ns: OBSERVATION_AGE_NS,
                retreat_gain_m: 0.,
                watched_pose: Some(Pose {
                    x: x + fore_figure8::motion::CELL_HALF_SPACING_M * yaw.cos(),
                    y: -1.,
                    yaw: 0.,
                }),
            };
            motion.observe(0, near);
            motion.observe(NEAR_OBSERVATION_NS, near);
            for _ in 0..TUCK_TICKS {
                motion.step(TICK_NS, 1.);
            }
            anyhow::ensure!(motion.tucked(), "tuck did not reach its joint target");
            tucked.push(arm.positioned(motion.pose(), motion.joints())?);
        }
        println!(
            "spacing={width:.1} m, busy arm-to-arm gap at 20 ms: {:.4} m",
            busy[0]
                .gap(&busy[1], AGES_S[0])
                .with_context(|| format!("unbounded busy arm gap at spacing {width} m"))?
        );
        let mut minima = [f32::INFINITY; 3];
        let mut gait = Motion::new(
            Model::Rpo,
            human.tree(),
            Pose {
                x: -2.5,
                y: 0.,
                yaw: 0.,
            },
            "walk",
            0,
            1.,
        )?;
        for _ in 0..GAIT_TICKS {
            for yi in -PROBE_HALF_STEPS..=PROBE_HALF_STEPS {
                let own = human.positioned(
                    Pose {
                        x: 0.,
                        y: yi as f32 * PROBE_STEP_M,
                        yaw: std::f32::consts::FRAC_PI_2,
                    },
                    &gait.plan(),
                )?;
                for (i, age) in AGES_S.into_iter().enumerate() {
                    for other in &tucked {
                        minima[i] = minima[i].min(own.gap(other, age).with_context(|| {
                            format!(
                                "unbounded tucked gap: spacing={width} m, y step={yi}, age={age} s"
                            )
                        })?);
                    }
                }
            }
            gait.step(TICK_NS, 1.);
        }
        println!("spacing={width:.1} m, minima at ages 20/40/60 ms: {minima:?} m");
        if width == SPACINGS_M[1] {
            anyhow::ensure!(
                minima.iter().all(|gap| *gap >= SLOW_DOWN_M),
                "chosen gap cannot pass at full speed"
            );
        }
    }
    Ok(())
}
