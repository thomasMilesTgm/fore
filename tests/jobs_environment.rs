#[path = "support/job_environment.rs"]
mod queries;
use std::path::Path;

use fore::bounds::ARM_URDF_PATH;
use fore::bounds::HUMANOID_URDF_PATH;
use fore::bounds::Shape;
use fore::jobs::*;
use fore::wire::Model;

// Rounded f32 spot coordinates need at most 0.1 mm for contact classification.
const SUPPORT_CONTACT_MM: f64 = 0.1;
// Within 2.6 degrees of vertical identifies the opposing support faces.
const SUPPORT_NORMAL_Z: f64 = 0.999;
// The fingers may stop within 5 mm of the parcel surface.
const GRASP_GAP_M: f64 = 0.005;

#[test]
fn cad_waypoints_and_supports() -> anyhow::Result<()> {
    let arm = Shape::load_urdf_with_sizes(
        Model::RebotArm,
        Path::new(ARM_URDF_PATH),
        &fore::model::JOBS_ARM,
    )?;
    let human = Shape::load_urdf(Model::Rpo, Path::new(HUMANOID_URDF_PATH))?;
    let arm_meshes = queries::RobotMeshes::new(&arm)?;
    let human_meshes = queries::RobotMeshes::new(&human)?;
    let mut arm_clear = queries::Clearance::new()?;
    let mut human_clear = queries::Clearance::new()?;
    for cell in 0..2 {
        for id in [1 + 2 * u32::from(cell), 2 + 2 * u32::from(cell)] {
            for q in [PARK, TRANSFER]
                .into_iter()
                .chain((id % 2 == 1).then_some(PICK))
                .chain((id % 2 == 1).then_some(REACH))
                .chain((id % 2 == 1).then_some(READY))
            {
                arm.tree().check_positions(&q)?;
                arm_clear.check(
                    &arm_meshes,
                    &arm.positioned(base(id), &q)?,
                    Some(cell),
                    queries::ARM_CLEARANCE_M,
                )?;
            }
        }
        let over = contact(
            arm.tree(),
            Model::RebotArm,
            base(1 + 2 * u32::from(cell)),
            &REACH,
        )?;
        let spot = pick(cell);
        assert!((over[0] - spot[0]).abs() < 0.01);
        assert!((over[1] - spot[1]).abs() < 0.06);
        assert!(over[1] < spot[1] && over[2] > spot[2] + 0.14);
        println!("cell {cell} anticipatory reach contact={over:?}; pick={spot:?}");
        for (spot, high) in [(tray(cell), false), (pick(cell), true)] {
            human_clear.check(
                &human_meshes,
                &human.positioned(stance(spot), &human_joints(human.tree(), high)?)?,
                None,
                0.005,
            )?;
        }
    }
    println!(
        "arm minimum={} m {}; human stance minimum={} m {}",
        arm_clear.minimum, arm_clear.witness, human_clear.minimum, human_clear.witness
    );
    Ok(())
}

#[test]
fn parcel_contacts_and_resting_surfaces() -> anyhow::Result<()> {
    use golf::clearance::Overlap;
    use golf::clearance::{self};
    let environment = fore::environment::Environment::new()?;
    let arm = Shape::load_urdf_with_sizes(
        Model::RebotArm,
        Path::new(ARM_URDF_PATH),
        &fore::model::JOBS_ARM,
    )?;
    let human = Shape::load_urdf(Model::Rpo, Path::new(HUMANOID_URDF_PATH))?;
    let arms = queries::RobotMeshes::new(&arm)?;
    let humans = queries::RobotMeshes::new(&human)?;
    let mut largest_gap = 0_f64;
    let mut largest_rest_gap = 0_f64;
    let mut deepest_rest_overlap = 0_f64;
    for cell in 0..2 {
        for (spot, surface) in [
            (pick(cell), "pick ledge"),
            (transfer(cell), "platform"),
            (tray(cell), "collection tray"),
        ] {
            let parcel = queries::faces(&environment.parcel_at(spot)?)?;
            let surface = environment
                .fixtures
                .iter()
                .find(|f| f.cell == cell && f.name == surface)
                .unwrap();
            let c =
                clearance::contacts(&parcel, &queries::faces(&surface.part)?, SUPPORT_CONTACT_MM)?;
            largest_rest_gap = largest_rest_gap.max(c.nearest.distance / 1000.);
            // 0.1 mm contact tolerance accommodates f32 spot arithmetic. Require opposing
            // horizontal faces and an overlap no deeper than that tolerance.
            assert!(
                c.nearest.distance <= SUPPORT_CONTACT_MM,
                "rest gap: {:?}",
                c.nearest
            );
            assert!(c.faces.iter().any(|f| matches!(
                f.how,
                clearance::How::Facing {normal, gap}
                    if normal.z.abs() > SUPPORT_NORMAL_Z && gap.abs() <= SUPPORT_CONTACT_MM
            )));
            match c.overlap {
                Overlap::None => {}
                Overlap::Volume { bounds, volume, .. } => {
                    let depth = bounds.map_or(0., |b| b.max.z - b.min.z);
                    deepest_rest_overlap = deepest_rest_overlap.max(depth / 1000.);
                    assert!(volume <= SUPPORT_CONTACT_MM || depth <= SUPPORT_CONTACT_MM)
                }
                other => panic!("unverified support overlap: {other:?}"),
            }
        }
        for (model, meshes, pose, q, spot, grippers) in [
            (
                &arm,
                &arms,
                base(1 + 2 * cell as u32),
                PICK.to_vec(),
                pick(cell),
                &["end_link", "finger_left_link", "finger_right_link"][..],
            ),
            (
                &arm,
                &arms,
                base(1 + 2 * cell as u32),
                TRANSFER.to_vec(),
                transfer(cell),
                &["end_link", "finger_left_link", "finger_right_link"][..],
            ),
            (
                &arm,
                &arms,
                base(2 + 2 * cell as u32),
                TRANSFER.to_vec(),
                transfer(cell),
                &["end_link", "finger_left_link", "finger_right_link"][..],
            ),
            (
                &human,
                &humans,
                stance(tray(cell)),
                human_joints(human.tree(), false)?,
                tray(cell),
                &["left_elbow_yaw_link"][..],
            ),
            (
                &human,
                &humans,
                stance(pick(cell)),
                human_joints(human.tree(), true)?,
                pick(cell),
                &["left_elbow_yaw_link"][..],
            ),
        ] {
            let parcel = queries::faces(&environment.parcel_at(spot)?)?;
            let mut gap = f64::INFINITY;
            for (_, part) in meshes
                .placed(&model.positioned(pose, &q)?)?
                .into_iter()
                .filter(|(name, _)| grippers.contains(name))
            {
                gap = gap.min(clearance::distance(&part, &parcel)?.distance / 1000.);
            }
            println!(
                "cell {cell} gripper {:?} parcel gap={gap:.9} m",
                model.model()
            );
            assert!(gap <= GRASP_GAP_M, "gripper misses parcel");
            largest_gap = largest_gap.max(gap);
        }
    }
    println!(
        "largest gripper/parcel gap={largest_gap:.9} m; rest gap={largest_rest_gap:.9} m; rest \
        overlap depth={deepest_rest_overlap:.9} m; resting tolerance=0.0001 m"
    );
    Ok(())
}

#[test]
fn mounting_contact_and_collision_rejection() -> anyhow::Result<()> {
    let arm = Shape::load_urdf_with_sizes(
        Model::RebotArm,
        Path::new(ARM_URDF_PATH),
        &fore::model::JOBS_ARM,
    )?;
    let meshes = queries::RobotMeshes::new(&arm)?;
    let mut clear = queries::Clearance::new()?;
    for cell in 0..2 {
        let platform = queries::faces(
            &clear
                .environment
                .fixtures
                .iter()
                .find(|f| f.cell == cell && f.name == "platform")
                .unwrap()
                .part,
        )?;
        for id in [1 + 2 * u32::from(cell), 2 + 2 * u32::from(cell)] {
            for (_, part) in meshes
                .placed(&arm.positioned(base(id), &PARK)?)?
                .into_iter()
                .filter(|(name, _)| *name == "base_link")
            {
                let c = golf::clearance::contacts(&part, &platform, SUPPORT_CONTACT_MM)?;
                assert!(c.nearest.distance <= SUPPORT_CONTACT_MM);
                // The supplied base STL is an open surface, so a volume Boolean is
                // unavailable. Golf's placed mesh bounds certify that the entire mounting
                // surface is at or above the platform top within the contact tolerance.
                assert!(
                    part.mesh().bounds().min.z
                        >= platform.mesh().bounds().max.z - SUPPORT_CONTACT_MM
                );
            }
        }
    }
    // The former PARK pose really crosses the platform. This must fail the CAD check,
    // including after a valid state establishes a finite broad-phase rejection distance.
    clear.check(
        &meshes,
        &arm.positioned(base(1), &PARK)?,
        Some(0),
        queries::ARM_CLEARANCE_M,
    )?;
    let old_park = [0., -1.57, -0.1, 0., 0., 0., 0.04, -0.04];
    assert!(
        clear
            .check(
                &meshes,
                &arm.positioned(base(1), &old_park)?,
                Some(0),
                queries::ARM_CLEARANCE_M,
            )
            .is_err()
    );
    Ok(())
}
