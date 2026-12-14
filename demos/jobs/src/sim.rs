use fore::bridge::scene::Scene;
use fore_figure8::motion::Motion;
pub use fore_figure8::sim::Script;
pub use fore_figure8::sim::SimError;
pub use fore_figure8::sim::Simulation;
pub fn jobs(scene: Scene, seed: u64) -> Result<Simulation, SimError> {
    let scripts = scene
        .robots
        .iter()
        .map(|r| {
            let tree = scene
                .geometry(r.model)
                .ok_or(SimError::NoGeometry(r.id))?
                .tree();
            Ok((
                r.id,
                if r.id == 10 {
                    Script::humanoid(r.id, tree)?
                } else {
                    Script::arm(r.id, tree, crate::jobs::base(r.id), 0.)?
                },
            ))
        })
        .collect::<Result<Vec<_>, SimError>>()?;
    let mut sim = Simulation::new(scene.clone(), scripts, seed)?;
    for robot in &scene.robots {
        let shape = scene
            .geometry(robot.model)
            .ok_or(SimError::NoGeometry(robot.id))?;
        let mut motion = Motion::new(
            robot.model,
            shape.tree(),
            crate::jobs::base(robot.id),
            "still",
            0,
            1.,
        )?;
        let job = crate::jobs::Job::new(robot.id, shape.tree(), &mut motion)
            .map_err(anyhow::Error::from)?;
        sim.attach(robot.id, motion, Box::new(job))?;
    }
    Ok(sim)
}
impl fore_figure8::sim::Task for crate::jobs::Job {
    fn event(&self) -> Option<fore::wire::BoxEvent> {
        self.event()
    }
    fn receive(&mut self, sender: u32, event: Option<fore::wire::BoxEvent>) {
        self.receive(sender, event);
    }
    fn watch(&mut self, now: u64, answer: fore::local::Answer) {
        self.watch(now, answer);
    }
    fn update(&mut self, motion: &mut Motion, dt: u64, speed: f64) -> anyhow::Result<()> {
        Ok(self.update(motion, dt, speed)?)
    }
    fn sync_holder(&mut self, motion: &Motion) -> anyhow::Result<()> {
        Ok(self.sync_holder(motion)?)
    }
}
