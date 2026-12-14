use fore::bridge::scene::ModelGeometry;
use fore::bridge::scene::Scene;
use fore::bridge::scene::SceneError;
pub fn with_models(models: Vec<ModelGeometry>) -> Result<Scene, SceneError> {
    let mut scene = fore_figure8::scene::with_models(models)?;
    scene.cells = crate::cells::jobs()?;
    Ok(scene)
}
