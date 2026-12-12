//! Robot geometry boundary. Kinematics, clearance and containment live behind this module.

use std::time::Duration;

use crate::cone::ConeError;
use crate::cone::Cones;
use crate::cone::Limits;
use crate::cone::Sizes;
pub use crate::cone::gap;
use crate::kinematics;
use crate::kinematics::KinematicsError;
use crate::kinematics::Tree;
use crate::wire;
use crate::wire::Capsule;
use crate::wire::Message;
use crate::wire::Model;
use crate::wire::Pose;
use crate::wire::State;
#[cfg(feature = "bridge")]
#[path = "bridge/check.rs"]
pub mod check;

#[derive(Debug, thiserror::Error)]
pub enum TwinError {
    #[error("the message is not a state")]
    NotAState,
    #[error("the joint state is for a {got:?}, and this robot is a {expected:?}")]
    WrongModel { expected: Model, got: Model },
    #[error(transparent)]
    Kinematics(#[from] KinematicsError),
    #[error(transparent)]
    Cone(#[from] ConeError),
}

#[derive(Clone, Debug)]
pub struct Shape {
    model: Model,
    tree: Tree,
    cones: Cones,
    base_height: f64,
}

impl Shape {
    pub fn new(
        model: Model,
        tree: Tree,
        sizes: &Sizes,
        limits: &Limits,
    ) -> Result<Self, TwinError> {
        Ok(Self {
            model,
            cones: Cones::new(&tree, sizes, limits)?,
            tree,
            base_height: f64::from(sizes.base_height),
        })
    }

    pub fn from_urdf(model: Model, urdf: &str) -> Result<Self, TwinError> {
        let tree = Tree::from_urdf(urdf)?;
        Self::new(model, tree, Sizes::of(model), &Limits::of(model))
    }

    pub fn reach(&self) -> f64 {
        self.cones.reach(&self.tree)
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// One capsule per link, holding the robot with its base at `pose` and its joints at
    /// `joints`. Joints outside their limits are refused.
    pub fn capsules(&self, pose: Pose, joints: &[f32]) -> Result<Vec<Capsule>, TwinError> {
        let base = kinematics::base_frame(pose, self.base_height);
        let frames = self.tree.link_frames(joints, base)?;
        Ok(self.cones.capsules(&frames, Duration::ZERO)?)
    }

    /// Validates model identity and joint limits. The plan is not checked.
    pub fn checked<'a>(&self, joint_state: &'a Message) -> Result<&'a State, TwinError> {
        let wire::Body::State(state) = &joint_state.body else {
            return Err(TwinError::NotAState);
        };
        if state.model != self.model {
            return Err(TwinError::WrongModel {
                expected: self.model,
                got: state.model,
            });
        }
        self.tree.check_positions(&state.joints)?;
        Ok(state)
    }

    /// Preserves joints, plan and sample time, adding sample-time capsules.
    pub fn published(
        &self,
        joint_state: &Message,
        cell: u8,
        seq: u32,
    ) -> Result<Message, TwinError> {
        let state = self.checked(joint_state)?;
        Ok(Message {
            robot: joint_state.robot,
            seq,
            sent_ns: joint_state.sent_ns,
            body: wire::Body::State(State {
                cell,
                capsules: self.capsules(state.pose, &state.joints)?,
                ..state.clone()
            }),
        })
    }
}
