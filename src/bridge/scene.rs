//! The robots and cells the bridge is told about, and each model's geometry.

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
    pub fn geometry(&self, model: Model) -> Option<&ModelGeometry> {
        self.models.iter().find(|geometry| geometry.model == model)
    }

    /// The place in [`Scene::robots`] of the robot with this id.
    pub fn robot_index(&self, id: u32) -> Option<usize> {
        self.robots.iter().position(|robot| robot.id == id)
    }
}

#[cfg(test)]
#[path = "../../tests/support/scene.rs"]
pub(crate) mod fixtures;
