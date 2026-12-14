use fore::bridge::scene::ModelGeometry;
use fore::bridge::scene::Robot;
use fore::bridge::scene::Scene;
use fore::bridge::scene::SceneError;
use fore::model::Limits;
use fore::model::Sizes;
use fore::wire::Model;
/// The demo of `docs/design.md`: two cells of two arms each, and a humanoid that walks past
/// both.
pub fn demo(arm_urdf: &str, humanoid_urdf: &str) -> Result<Scene, SceneError> {
    let models = [(Model::RebotArm, arm_urdf), (Model::Rpo, humanoid_urdf)]
        .into_iter()
        .map(|(model, urdf)| {
            ModelGeometry::new(model, urdf, Sizes::of(model), &Limits::of(model))
                .map_err(|source| SceneError::Model { model, source })
        })
        .collect::<Result<_, _>>()?;
    with_models(models)
}

pub fn with_models(models: Vec<ModelGeometry>) -> Result<Scene, SceneError> {
    let robot = |id, name: &str, model, cell| Robot {
        id,
        name: name.to_owned(),
        model,
        cell,
    };
    Ok(Scene {
        models,
        robots: vec![
            robot(1, "arm-a1", Model::RebotArm, 0),
            robot(2, "arm-a2", Model::RebotArm, 0),
            robot(3, "arm-b1", Model::RebotArm, 1),
            robot(4, "arm-b2", Model::RebotArm, 1),
            robot(10, "humanoid-1", Model::Rpo, 0),
        ],
        cells: crate::cells::demo()?,
    })
}
