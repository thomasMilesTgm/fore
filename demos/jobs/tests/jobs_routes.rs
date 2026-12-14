#[path = "support/job_environment.rs"]
mod queries;
use fore::bounds::Shape;
use fore::wire::Model;
use fore_figure8::motion::Motion;
use fore_jobs::jobs::*;
#[test]
fn every_directed_corridor_clears_the_environment() -> anyhow::Result<()> {
    let arm = Shape::load_urdf_with_sizes(
        Model::RebotArm,
        std::path::Path::new(fore::bounds::ARM_URDF_PATH),
        &fore_jobs::ARM,
    )?;
    let meshes = queries::RobotMeshes::new(&arm)?;
    for (a, qa) in [
        ("park", PARK),
        ("pick", PICK),
        ("reach", REACH),
        ("ready", READY),
        ("transfer", TRANSFER),
    ] {
        for (b, qb) in [
            ("park", PARK),
            ("pick", PICK),
            ("reach", REACH),
            ("ready", READY),
            ("transfer", TRANSFER),
        ] {
            let mut clear = queries::Clearance::new()?;
            let mut m = Motion::new(Model::RebotArm, arm.tree(), base(1), "still", 0, 1.)?;
            m.start_at(base(1), &qa);
            let mut path = std::collections::VecDeque::from(arm_route(&qa, &qb, &m.rate_caps()));

            let mut arrived = false;
            for tick in 0..1000 {
                clear
                    .check(
                        &meshes,
                        &arm.positioned(m.pose(), m.joints())?,
                        Some(0),
                        queries::ARM_CLEARANCE_M,
                    )
                    .map_err(|e| anyhow::anyhow!("{a}->{b} tick={tick}: {e}"))?;
                if m.arrived() {
                    if let Some(q) = path.pop_front() {
                        m.target(base(1), &q);
                    } else {
                        arrived = true;
                        break;
                    }
                }
                m.step(10_000_000, 1.);
            }
            anyhow::ensure!(arrived, "{a}->{b} did not arrive");
        }
    }
    Ok(())
}
