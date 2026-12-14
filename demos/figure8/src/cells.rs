use fore::cells::ARM_URDF;
use fore::cells::Cell;
use fore::joints::Tree;
use fore::model::DiscoveryReach;
use fore::model::Limits;
use fore::model::Sizes;
use fore::twin::TwinError;
use fore::wire::Model;
const MIN_REGION_WIDTH: f64 = 6.4;
const MIN_REGION_DEPTH: f64 = 3.5;
pub fn demo() -> Result<Vec<Cell>, TwinError> {
    let tree = Tree::from_urdf(ARM_URDF)?;
    let cones = DiscoveryReach::new(
        &tree,
        Sizes::of(Model::RebotArm),
        &Limits::of(Model::RebotArm),
    )?;
    let reach = cones.reach(&tree);
    // Each region encloses both fixed arms' complete reach, and the original floor outline.
    Ok([
        (0, "CELL A", -3.05_f32, -1.35_f32),
        (1, "CELL B", 1.35_f32, 3.05_f32),
    ]
    .into_iter()
    .map(|(id, name, left, right)| Cell {
        id,
        name: name.to_owned(),
        x: (f64::from(left) + f64::from(right)) / 2.,
        y: 0.,
        w: (f64::from(right) - f64::from(left) + 2. * reach).max(MIN_REGION_WIDTH),
        d: (2. * reach).max(MIN_REGION_DEPTH),
    })
    .collect())
}
