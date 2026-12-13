// Emit the twin's full world placements for an unmodified recording frame.
use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Context;
use golf::modelling_api::Location;
use golf::modelling_api::Vector3;
use golf_simulation::physics::robot::Robot;
use golf_simulation::physics::robot::RobotJointKind;
use serde::Deserialize;

const MM_PER_METRE: f64 = 1000.;

#[derive(Deserialize)]
struct Frame {
    truth: Vec<Truth>,
}

#[derive(Deserialize)]
struct Truth {
    id: u32,
    model: String,
    pose: Pose,
    joints: BTreeMap<String, f64>,
}

#[derive(Deserialize)]
struct Pose {
    x: f64,
    y: f64,
    z: f64,
    yaw: f64,
}

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).context("pass a frame JSON path")?;
    let frame: Frame = serde_json::from_slice(&std::fs::read(path)?)?;
    let origins = frame
        .truth
        .iter()
        .map(|truth| -> anyhow::Result<_> {
            let path = match truth.model.as_str() {
                "rebot_arm" => "models/rebot_arm/urdf/ReBot_Arm_DM.urdf",
                "rpo" => "models/rpo/urdf/rpo.urdf",
                name => anyhow::bail!("unknown model {name}"),
            };
            let robot = Robot::load_urdf(Path::new(path))?;
            let mut positions = vec![0.; robot.joint_count()];
            for link in robot.links() {
                if let Some(index) = link.position_index() {
                    let joint = link.joint().context("moving link has no joint")?;
                    let value = *truth.joints.get(&joint.name).context("missing joint")?;
                    positions[index] = if joint.kind == RobotJointKind::Prismatic {
                        value * MM_PER_METRE
                    } else {
                        value.to_degrees()
                    };
                }
            }
            let pose = &truth.pose;
            let base = (Location::translation(
                pose.x * MM_PER_METRE,
                pose.y * MM_PER_METRE,
                pose.z * MM_PER_METRE,
            )? * Location::rotation(0., 0., pose.yaw.to_degrees())?)?;
            let state = robot.state(&positions, base)?;
            let links = robot
                .links()
                .iter()
                .zip(state.placements()?)
                .map(|(link, at)| {
                    (link.name().to_owned(), {
                        let [x, y, z] =
                            [Vector3::X, Vector3::Y, Vector3::Z].map(|axis| at.vector(axis));
                        let p = at.position();
                        [
                            x.x, x.y, x.z, 0., y.x, y.y, y.z, 0., z.x, z.y, z.z, 0., p.x, p.y, p.z,
                            1.,
                        ]
                    })
                })
                .collect::<BTreeMap<_, _>>();
            Ok((truth.id, links))
        })
        .collect::<anyhow::Result<BTreeMap<_, _>>>()?;
    println!("{}", serde_json::to_string(&origins)?);
    Ok(())
}
