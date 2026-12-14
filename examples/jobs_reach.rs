//! Reach preflight for jobs. This is not the multi-cycle acceptance proof.
use fore::joints::Tree;
use fore::model::RPO;
use fore::model::Sizes;

fn main() -> anyhow::Result<()> {
    let tree = Tree::from_urdf(&std::fs::read_to_string(fore::bounds::HUMANOID_URDF_PATH)?)?;
    for side in ["left", "right"] {
        let shoulder = tree
            .links()
            .iter()
            .position(|l| l.name == format!("{side}_arm_pitch_link"))
            .unwrap();
        let hand = tree
            .links()
            .iter()
            .position(|l| l.name == format!("{side}_elbow_yaw_link"))
            .unwrap();
        let zero = tree.placements(
            golf::spaces::Isometry3::from_parts(
                golf::spaces::Vector3::new(0., 0., f64::from(RPO.base_height)),
                golf::spaces::Rotation3::IDENTITY,
            ),
            &vec![0.; tree.joint_count()],
        )?;
        // Torso yaw and planar base pose preserve shoulder height. Every descendant rotation
        // can at most point each translation straight down. This bound ignores joint limits,
        // so it is more generous than any reachable hand pose.
        let shoulder_z = zero[shoulder].translation.z;
        let mut length = 0.;
        let mut index = hand;
        while index != shoulder {
            let joint = tree.links()[index].joint.as_ref().unwrap();
            length += joint.origin.translation.length();
            index = joint.parent;
        }
        let extent = Sizes::of(fore::wire::Model::Rpo)
            .links
            .iter()
            .find(|s| s.link == tree.links()[hand].name)
            .unwrap()
            .extent;
        let lower = shoulder_z - length - f64::from(extent);
        println!(
            "{side}: shoulder={shoulder_z:.6} m, chain={length:.6} m, hand extent={extent:.6} m; every hand point z >= {lower:.6} m"
        );
        anyhow::ensure!(lower > 0.4, "revisit floor pickup analysis");
    }
    println!(
        "A small box on the floor cannot be picked by an arm pose at the current fixed pelvis height. Crouching needs a represented vertical base displacement and its motion must remain bounded."
    );
    Ok(())
}
