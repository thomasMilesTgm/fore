//! Loaded-model contact verification for every jobs pick and placement.
use fore::jobs::*;
use fore::joints::Tree;
use fore::wire::Model;
fn main() -> anyhow::Result<()> {
    let arm = Tree::from_urdf(&std::fs::read_to_string(fore::bounds::ARM_URDF_PATH)?)?;
    let human = Tree::from_urdf(&std::fs::read_to_string(fore::bounds::HUMANOID_URDF_PATH)?)?;
    for cell in 0..2 {
        for (name, tree, model, pose, q, spot) in [
            (
                "arm 1 pick",
                &arm,
                Model::RebotArm,
                base(1 + 2 * cell as u32),
                PICK.to_vec(),
                pick(cell),
            ),
            (
                "arm 1 transfer",
                &arm,
                Model::RebotArm,
                base(1 + 2 * cell as u32),
                TRANSFER.to_vec(),
                transfer(cell),
            ),
            (
                "arm 2 contact",
                &arm,
                Model::RebotArm,
                base(2 + 2 * cell as u32),
                TRANSFER.to_vec(),
                transfer(cell),
            ),
            (
                "humanoid tray",
                &human,
                Model::Rpo,
                stance(tray(cell)),
                human_joints(&human, false)?,
                tray(cell),
            ),
            (
                "humanoid place",
                &human,
                Model::Rpo,
                stance(pick(cell)),
                human_joints(&human, true)?,
                pick(cell),
            ),
        ] {
            tree.check_positions(&q)?;
            let actual = contact(tree, model, pose, &q)?;
            let error = distance(actual, spot);
            println!("cell {cell} {name}: {actual:?}, error={error:.9} m");
            anyhow::ensure!(error < CONTACT_TOLERANCE, "contact missed");
        }
    }
    let drop = fore::model::JOBS_PLATFORM_HEIGHT - TRAY_HEIGHT;
    anyhow::ensure!(drop >= 0.3, "drop too small");
    anyhow::ensure!(TRAY_HEIGHT > 0.529402 + 0.1, "insufficient reach margin");
    println!(
        "platform={} m; tray={} m; parcel={} m; drop={drop:.3} m; tolerance={} m; fixed \
        humanoid base={} m",
        fore::model::JOBS_PLATFORM_HEIGHT,
        TRAY_HEIGHT,
        BOX_SIZE,
        CONTACT_TOLERANCE,
        fore::model::RPO.base_height
    );
    Ok(())
}
