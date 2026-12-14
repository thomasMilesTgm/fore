use fore::bridge::runner::Options;
use fore::bridge::runner::Simulation;
use fore::bridge::scene::Scene;
pub struct Demo;
impl fore::bridge::Demo for Demo {
    fn scene(&self, options: &Options) -> anyhow::Result<Scene> {
        let models = [
            (fore::wire::Model::RebotArm, &options.arm_urdf),
            (fore::wire::Model::Rpo, &options.humanoid_urdf),
        ]
        .into_iter()
        .map(|(model, path)| {
            fore::bounds::Shape::load_urdf_with_sizes(model, path, fore::model::Sizes::of(model))
        })
        .collect::<Result<_, _>>()?;
        let mut scene = crate::scene::with_models(models)?;
        match options.layout.as_deref().unwrap_or("five") {
            "arms" => {
                scene.robots.retain(|r| r.id == 1 || r.id == 2);
            }
            "five" => {}
            other => anyhow::bail!("unknown figure8 layout {other}"),
        }
        Ok(scene)
    }
    fn simulation(&self, scene: Scene, options: &Options) -> anyhow::Result<Box<dyn Simulation>> {
        let make = if options.layout.as_deref() == Some("arms") {
            crate::sim::Simulation::arms
        } else {
            crate::sim::Simulation::demo
        };
        Ok(Box::new(make(scene, options.seed, options.fault)?))
    }
}
