use fore::bridge::runner::Options;
use fore::bridge::runner::Simulation;
use fore::bridge::scene::Scene;
pub struct Demo;
impl fore::bridge::Demo for Demo {
    fn scene(&self, _options: &Options) -> anyhow::Result<Scene> {
        crate::scene::scene().map_err(Into::into)
    }
    fn simulation(&self, scene: Scene, options: &Options) -> anyhow::Result<Box<dyn Simulation>> {
        Ok(Box::new(crate::sim::ForeSimulation::new(
            scene,
            options.seed,
            options.layout.as_deref() == Some("fore-deaf"),
        )))
    }
}
