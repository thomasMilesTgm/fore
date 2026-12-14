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
            fore::bounds::Shape::load_urdf_with_sizes(
                model,
                path,
                if model == fore::wire::Model::RebotArm {
                    &fore_jobs::ARM
                } else {
                    fore::model::Sizes::of(model)
                },
            )
        })
        .collect::<Result<_, _>>()?;
        Ok(crate::scene::with_models(models)?)
    }
    fn simulation(&self, scene: Scene, options: &Options) -> anyhow::Result<Box<dyn Simulation>> {
        anyhow::ensure!(
            options.fault.is_none(),
            "jobs does not support fault injection"
        );
        Ok(Box::new(crate::sim::jobs(scene, options.seed)?))
    }
    fn fixtures(&self) -> anyhow::Result<Vec<fore::bridge::frame::Fixture>> {
        Ok(crate::environment::fixtures()?)
    }
}
