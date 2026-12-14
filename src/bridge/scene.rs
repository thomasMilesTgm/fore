//! The robots and cells the bridge is told about, and each model's geometry.

use crate::model::Limits;
use crate::model::Sizes;
use crate::wire::Model;

#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    #[error(transparent)]
    Cells(#[from] crate::twin::TwinError),
    #[error("could not construct the {} model", model_name(*.model))]
    Model {
        model: Model,
        source: crate::bounds::TwinError,
    },
}

/// The name the viewer knows a model by.
pub fn model_name(model: Model) -> &'static str {
    match model {
        Model::RebotArm => "rebot_arm",
        Model::Rpo => "rpo",
        Model::Golfer => "golfer",
        Model::Target => "target",
        Model::GolfBall => "golf-ball",
    }
}

pub use crate::bounds::Shape as ModelGeometry;

#[derive(Clone, Debug, PartialEq)]
pub struct Robot {
    pub id: u32,
    pub name: String,
    pub model: Model,
    /// The cell it starts in. A walking robot's states say which cell it is in now.
    pub cell: u8,
}

pub use crate::cells::Cell;

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub models: Vec<ModelGeometry>,
    pub robots: Vec<Robot>,
    pub cells: Vec<Cell>,
}

impl Scene {
    /// The demo of `docs/design.md`: two cells of two arms each, and a humanoid that walks past
    /// both.
    pub fn demo(arm_urdf: &str, humanoid_urdf: &str) -> Result<Self, SceneError> {
        let models = [(Model::RebotArm, arm_urdf), (Model::Rpo, humanoid_urdf)]
            .into_iter()
            .map(|(model, urdf)| {
                ModelGeometry::new(model, urdf, Sizes::of(model), &Limits::of(model))
                    .map_err(|source| SceneError::Model { model, source })
            })
            .collect::<Result<_, _>>()?;
        Self::with_models(models)
    }

    pub fn with_models(models: Vec<ModelGeometry>) -> Result<Self, SceneError> {
        let robot = |id, name: &str, model, cell| Robot {
            id,
            name: name.to_owned(),
            model,
            cell,
        };
        let jobs = models.iter().any(|g| {
            g.model == Model::RebotArm && g.base_height == crate::model::JOBS_PLATFORM_HEIGHT
        });
        Ok(Self {
            models,
            robots: vec![
                robot(1, "arm-a1", Model::RebotArm, 0),
                robot(2, "arm-a2", Model::RebotArm, 0),
                robot(3, "arm-b1", Model::RebotArm, 1),
                robot(4, "arm-b2", Model::RebotArm, 1),
                robot(10, "humanoid-1", Model::Rpo, 0),
            ],
            cells: if jobs {
                crate::cells::jobs()?
            } else {
                crate::cells::demo()?
            },
        })
    }

    pub fn geometry(&self, model: Model) -> Option<&ModelGeometry> {
        self.models.iter().find(|geometry| geometry.model == model)
    }

    /// The place in [`Scene::robots`] of the robot with this id.
    pub fn robot_index(&self, id: u32) -> Option<usize> {
        self.robots.iter().position(|robot| robot.id == id)
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;
    use crate::model::LinkSize;

    /// An arm 1 m long along X that turns about Z at up to 2 rad/s, on a base that does not
    /// move.
    const SPINNER: &str = r#"
        <robot name="spinner">
          <link name="base"><collision><geometry>
            <box size="0.25 0.25 0.25"/>
          </geometry></collision></link>
          <link name="arm"><collision><origin xyz="0.5 0 0"/><geometry>
            <box size="1 0.25 0.25"/>
          </geometry></collision></link>
          <joint name="turn" type="revolute">
            <parent link="base"/> <child link="arm"/>
            <axis xyz="0 0 1"/>
            <limit lower="-3" upper="3" velocity="2"/>
          </joint>
        </robot>"#;

    /// Meshes within 0.125 m of each link's segment.
    const SPINNER_SIZES: Sizes = Sizes {
        base_height: 0.,
        links: &[
            LinkSize::new("base", 0.125, 0.125, None),
            LinkSize::new("arm", 0.125, 1.125, Some([1., 0., 0.])),
        ],
    };

    /// A joint rate cap above the spinner's own 2 rad/s.
    const SPINNER_LIMITS: Limits = Limits {
        base_speed: 0.,
        base_turn_rate: 0.,
        joint_turn_rate: 8.,
    };

    /// Two spinners in one cell: robot 1 at the origin and robot 2 at x = 3 m.
    pub(crate) fn two_spinners() -> Scene {
        let geometry =
            ModelGeometry::new(Model::RebotArm, SPINNER, &SPINNER_SIZES, &SPINNER_LIMITS)
                .expect("the spinner's sizes name both its links");
        let robot = |id, name: &str| Robot {
            id,
            name: name.to_owned(),
            model: Model::RebotArm,
            cell: 0,
        };
        Scene {
            models: vec![geometry],
            robots: vec![robot(1, "left"), robot(2, "right")],
            cells: vec![Cell {
                id: 0,
                name: "CELL".to_owned(),
                x: 1.5,
                y: 0.,
                w: 5.,
                d: 3.,
            }],
        }
    }
}
