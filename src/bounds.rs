//! Robot geometry boundary. Kinematics, clearance and containment live behind this module.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use golf::modelling_api::Location;
use golf_simulation::physics::robot::BaseSpeed;
use golf_simulation::physics::robot::Robot;
use golf_simulation::physics::robot::RobotError;
use golf_simulation::physics::robot::RobotQueryError;
use golf_simulation::physics::robot::RobotState;

use crate::cone::ConeError;
use crate::cone::Cones;
use crate::cone::Limits;
use crate::cone::Sizes;
pub use crate::cone::gap;
use crate::kinematics;
use crate::kinematics::KinematicsError;
use crate::kinematics::Tree;
use crate::wire;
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
    #[error("an angle exceeds the supported magnitude of {MAX_ANGLE_RADIANS} radians")]
    AngleRange,
    #[error("a dependent joint disagrees with its URDF mimic")]
    MimicMismatch,
    #[error("a mesh digest manifest is missing or malformed")]
    MeshDigest,
    #[error(transparent)]
    Robot(#[from] RobotError),
    #[error(transparent)]
    Query(#[from] RobotQueryError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Xml(#[from] roxmltree::Error),
    #[error(transparent)]
    Location(#[from] golf::modelling_api::ModelError),
    #[error("model exceeds the bounded capsule capacity")]
    TooManyLinks,
    #[error("model id does not match the loaded URDF, geometry and limits")]
    ModelMismatch,
    #[error("the joint state is for a {got:?}, and this robot is a {expected:?}")]
    WrongModel { expected: Model, got: Model },
    #[error(transparent)]
    Kinematics(#[from] KinematicsError),
    #[error(transparent)]
    Cone(#[from] ConeError),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub(crate) model: Model,
    pub(crate) model_id: wire::ModelId,
    pub(crate) tree: Tree,
    pub(crate) cones: Cones,
    pub(crate) base_height: f32,
    robot: Option<Arc<RobotModel>>,
}

impl Shape {
    pub fn new(
        model: Model,
        urdf: &str,
        sizes: &Sizes,
        limits: &Limits,
    ) -> Result<Self, TwinError> {
        let tree = Tree::from_urdf(urdf)?;
        if tree.links().len() > MAX_BOUND_CAPSULES {
            return Err(TwinError::TooManyLinks);
        }
        Ok(Self {
            model,
            robot: None,
            model_id: model_id(urdf, sizes, limits),
            cones: Cones::new(&tree, sizes, limits)?,
            tree,
            base_height: sizes.base_height,
        })
    }

    pub fn from_urdf(model: Model, urdf: &str) -> Result<Self, TwinError> {
        Self::new(model, urdf, Sizes::of(model), &Limits::of(model))
    }

    pub fn load_urdf(model: Model, path: &Path) -> Result<Self, TwinError> {
        let xml = std::fs::read_to_string(path)?;
        let mut shape = Self::from_urdf(model, &xml)?;
        let robot = Robot::load_urdf(path)?;
        if robot.links().len() > MAX_BOUND_CAPSULES {
            return Err(TwinError::TooManyLinks);
        }
        let limits = Limits::of(model);
        let mut rates = vec![0.; robot.joint_count()];
        shape.model_id = file_model_id(path, model)?;
        let mut inputs = vec![0; robot.joint_count()];
        let mut wire_indices = vec![None; robot.links().len()];
        for (link_index, link) in robot.links().iter().enumerate() {
            if let Some(joint) = link
                .joint()
                .filter(|j| j.kind != golf_simulation::physics::robot::RobotJointKind::Fixed)
            {
                let motion = shape
                    .tree
                    .moving_joints()
                    .into_iter()
                    .find(|(candidate, _)| candidate.name == joint.name)
                    .ok_or(TwinError::ModelMismatch)?
                    .1;
                wire_indices[link_index] = Some(motion.index);
                if let Some(index) = link.position_index() {
                    inputs[index] = motion.index;
                    let rate = limits.joint_rate(motion);
                    rates[index] = match motion.kind {
                        kinematics::MotionKind::Prismatic => rate * MM_PER_METRE,
                        _ => rate.to_degrees(),
                    };
                }
            }
        }
        let speeds = robot.speed_bounds_with(
            BaseSpeed {
                translation_mm_s: limits.base_speed * MM_PER_METRE,
                rotation_degrees_s: limits.base_turn_rate.to_degrees(),
            },
            &rates,
        )?;
        shape.robot = Some(Arc::new(RobotModel {
            robot,
            speeds,
            inputs,
            wire_indices,
            id: shape.model_id,
        }));
        Ok(shape)
    }

    pub fn check_pose(&self, pose: Pose, joints: &[f32]) -> Result<(), TwinError> {
        if self.uses_golf() {
            self.robot_inputs(pose, joints).map(|_| ())
        } else {
            Ok(self.tree.check_positions(joints)?)
        }
    }

    pub fn uses_golf(&self) -> bool {
        self.robot.is_some()
    }

    fn query_workspace(&self) -> Result<QueryWorkspace, TwinError> {
        let state = self
            .robot
            .as_ref()
            .map(|model| {
                let positions = model
                    .robot
                    .links()
                    .iter()
                    .filter_map(|link| link.position_index().map(|index| (index, link.joint())))
                    .collect::<Vec<_>>();
                let mut values = vec![0.; model.robot.joint_count()];
                for (index, joint) in positions {
                    if let Some(joint) = joint {
                        values[index] = 0_f64.clamp(joint.limits[0], joint.limits[1]);
                    }
                }
                GeometryState::try_new(model.clone(), |model| {
                    model.robot.state(&values, Location::IDENTITY)
                })
                .map(|geometry| OwnedState {
                    geometry,
                    sample: None,
                })
            })
            .transpose()?;
        Ok(QueryWorkspace { state })
    }

    pub fn model(&self) -> Model {
        self.model
    }

    pub fn id(&self) -> wire::ModelId {
        self.model_id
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
        self.positioned(pose, joints)?.capsules()
    }

    pub fn positioned(&self, pose: Pose, joints: &[f32]) -> Result<Positioned<'_>, TwinError> {
        self.robot_inputs(pose, joints)?;
        let base = kinematics::base_frame(pose, f64::from(self.base_height));
        Ok(Positioned {
            shape: self,
            frames: self.tree.link_frames(joints, base)?,
        })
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
        if state.model_id != self.model_id {
            return Err(TwinError::ModelMismatch);
        }
        if self.uses_golf() {
            self.robot_inputs(state.pose, &state.joints)?;
        } else {
            self.tree.check_positions(&state.joints)?;
        }
        Ok(state)
    }

    pub fn published(
        &self,
        joint_state: &Message,
        cell: u8,
        seq: u32,
    ) -> Result<Message, TwinError> {
        let state = self.checked(joint_state)?;
        if !self.uses_golf() {
            self.capsules(state.pose, &state.joints)?;
        }
        Ok(Message {
            robot: joint_state.robot,
            seq,
            sent_ns: joint_state.sent_ns,
            body: wire::Body::State(State {
                cell,
                ..state.clone()
            }),
        })
    }
}

pub const MAX_BOUND_CAPSULES: usize = 64;
pub type Capsules = arrayvec::ArrayVec<Capsule, MAX_BOUND_CAPSULES>;

pub struct Workspace {
    frames: Vec<golf::spaces::Isometry3>,
    retained: Vec<Arc<OwnedState>>,
    query: QueryWorkspace,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            frames: Vec::with_capacity(MAX_BOUND_CAPSULES),
            retained: Vec::new(),
            query: QueryWorkspace { state: None },
        }
    }
}

impl Workspace {
    pub fn for_shape(shape: &Shape) -> Result<Self, TwinError> {
        Ok(Self {
            query: shape.query_workspace()?,
            ..Self::default()
        })
    }

    pub fn planned(
        &mut self,
        shape: &Shape,
        pose: Pose,
        joints: &[f32],
    ) -> Result<Option<&OwnedState>, TwinError> {
        self.query.update(shape, pose, joints)
    }

    pub fn robot_state(
        &mut self,
        shape: &Shape,
        pose: Pose,
        joints: &[f32],
    ) -> Result<Option<Arc<OwnedState>>, TwinError> {
        let Some(model) = &shape.robot else {
            return Ok(None);
        };
        let (positions, base) = shape.robot_inputs(pose, joints)?;
        // Only the ingest worker releases the last reference. A query snapshot never frees a state.
        self.retained.retain(|state| Arc::strong_count(state) > 1);
        let state = Arc::new(OwnedState {
            geometry: GeometryState::try_new(model.clone(), |model| {
                model.robot.state(&positions, base)
            })?,
            sample: Some((pose, joints.iter().copied().collect())),
        });
        self.retained.push(state.clone());
        Ok(Some(state))
    }

    pub fn capsules(
        &mut self,
        shape: &Shape,
        pose: Pose,
        joints: &[f32],
    ) -> Result<Capsules, TwinError> {
        let base = kinematics::base_frame(pose, f64::from(shape.base_height));
        shape
            .tree
            .link_frames_into(joints, base, &mut self.frames)?;
        Ok(shape
            .cones
            .capsule_iter(&self.frames, Duration::ZERO)?
            .collect::<Result<Capsules, _>>()?)
    }

    pub fn prepare(
        &mut self,
        models: &Models,
        state: &State,
    ) -> Result<Option<Capsules>, TwinError> {
        let Some(shape) = models.get(&state.model_id) else {
            return Ok(None);
        };
        if shape.model != state.model {
            return Err(TwinError::WrongModel {
                expected: shape.model,
                got: state.model,
            });
        }
        self.capsules(shape, state.pose, &state.joints).map(Some)
    }
}

// At most 8 radians makes the f64 degree round trip error less than 4e-15 radians.
// Golf reserves 1e-12 times spatial size per link, plus joint angular allowances.
pub const MAX_ANGLE_RADIANS: f64 = 8.;
const MANIFEST_FIELDS: usize = 3;
const DIGEST_HEX_WIDTH: usize = 2 * std::mem::size_of::<wire::ModelId>();
const MM_PER_METRE: f64 = 1000.;
pub const SIMULATION_REVISION: &str = "9798e36b8a101e2a6dfa9b11adf74aa9f1098850";

pub struct RobotModel {
    robot: Robot,
    speeds: Vec<f64>,
    inputs: Vec<usize>,
    wire_indices: Vec<Option<usize>>,
    id: wire::ModelId,
}

impl std::fmt::Debug for RobotModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RobotModel").field("id", &self.id).finish()
    }
}

impl PartialEq for RobotModel {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

self_cell::self_cell! {
    pub struct GeometryState {
        owner: Arc<RobotModel>,
        #[covariant]
        dependent: RobotState,
    }
}

pub struct OwnedState {
    geometry: GeometryState,
    sample: Option<(Pose, arrayvec::ArrayVec<f32, { wire::MAX_JOINTS }>)>,
}

impl OwnedState {
    fn borrow_owner(&self) -> &Arc<RobotModel> {
        self.geometry.borrow_owner()
    }

    fn borrow_dependent(&self) -> &RobotState<'_> {
        self.geometry.borrow_dependent()
    }
}

impl std::fmt::Debug for OwnedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnedState")
            .field("model", self.borrow_owner())
            .finish()
    }
}

impl PartialEq for OwnedState {
    fn eq(&self, other: &Self) -> bool {
        self.borrow_owner() == other.borrow_owner()
            && self.borrow_dependent().placements() == other.borrow_dependent().placements()
    }
}

pub struct QueryWorkspace {
    state: Option<OwnedState>,
}

impl QueryWorkspace {
    pub fn update(
        &mut self,
        shape: &Shape,
        pose: Pose,
        joints: &[f32],
    ) -> Result<Option<&OwnedState>, TwinError> {
        let (positions, base) = shape.robot_inputs(pose, joints)?;
        let Some(state) = &mut self.state else {
            return Ok(None);
        };
        if state.borrow_owner().id != shape.id() {
            return Err(TwinError::ModelMismatch);
        }
        state
            .geometry
            .with_dependent_mut(|_, state| state.update(&positions, base))?;
        state.sample = Some((pose, joints.iter().copied().collect()));
        Ok(Some(state))
    }
}

impl Shape {
    fn robot_inputs(
        &self,
        pose: Pose,
        joints: &[f32],
    ) -> Result<(arrayvec::ArrayVec<f64, { wire::MAX_JOINTS }>, Location), TwinError> {
        self.tree.check_positions(joints)?;
        if ![pose.x, pose.y, pose.yaw].iter().all(|v| v.is_finite()) {
            return Err(KinematicsError::NotFinite.into());
        }
        if f64::from(pose.yaw).abs() > MAX_ANGLE_RADIANS {
            return Err(TwinError::AngleRange);
        }
        let mut positions = arrayvec::ArrayVec::from_iter(std::iter::repeat_n(0., joints.len()));
        for joint in self
            .tree
            .links()
            .iter()
            .filter_map(|link| link.joint.as_ref().and_then(|joint| joint.motion.as_ref()))
        {
            let value = f64::from(joints[joint.index]);
            if joint.kind != kinematics::MotionKind::Prismatic && value.abs() > MAX_ANGLE_RADIANS {
                return Err(TwinError::AngleRange);
            }
            positions[joint.index] = match joint.kind {
                kinematics::MotionKind::Prismatic => value * MM_PER_METRE,
                _ => value.to_degrees(),
            };
        }
        if let Some(model) = &self.robot {
            for (index, link) in model.robot.links().iter().enumerate() {
                if let (Some(wire_index), Some(joint)) = (model.wire_indices[index], link.joint())
                    && !(joint.limits[0]..=joint.limits[1]).contains(&positions[wire_index])
                {
                    return Err(RobotQueryError {
                        robot: 0,
                        link: Some(index),
                        reason: "position outside URDF limits",
                    }
                    .into());
                }
                if let Some(mimic) = link.mimic() {
                    let own = model.wire_indices[index].ok_or(TwinError::ModelMismatch)?;
                    let target =
                        model.wire_indices[mimic.target].ok_or(TwinError::ModelMismatch)?;
                    if positions[own] != mimic.multiplier.mul_add(positions[target], mimic.offset) {
                        return Err(TwinError::MimicMismatch);
                    }
                }
            }
        }
        let base = Location::translation(
            f64::from(pose.x) * MM_PER_METRE,
            f64::from(pose.y) * MM_PER_METRE,
            f64::from(self.base_height) * MM_PER_METRE,
        )? * Location::rotation(0., 0., f64::from(pose.yaw).to_degrees())?;
        let positions = match &self.robot {
            Some(model) => model.inputs.iter().map(|index| positions[*index]).collect(),
            None => positions,
        };
        Ok((positions, base?))
    }
}

impl OwnedState {
    pub fn gap(&self, other: &Self, age_seconds: f32) -> Option<f32> {
        let model = other.borrow_owner();
        let growth = model
            .speeds
            .iter()
            .map(|speed| {
                if *speed == 0. || age_seconds == 0. {
                    0.
                } else {
                    (*speed * f64::from(age_seconds)).next_up()
                }
            })
            .collect::<arrayvec::ArrayVec<_, MAX_BOUND_CAPSULES>>();
        let zero = [0.; MAX_BOUND_CAPSULES];
        let bound = self
            .borrow_dependent()
            .clearance(
                &zero[..self.borrow_owner().robot.links().len()],
                other.borrow_dependent(),
                &growth,
            )
            .ok()??;
        let metres = (bound.distance_mm / MM_PER_METRE).next_down();
        let nearest = metres as f32;
        let gap = if f64::from(nearest) > metres {
            nearest.next_down()
        } else {
            nearest
        };
        gap.is_finite().then_some(gap)
    }
}

pub fn file_model_id(path: &Path, model: Model) -> Result<wire::ModelId, TwinError> {
    use sha2::Digest;
    let xml = std::fs::read_to_string(path)?;
    let document = roxmltree::Document::parse(&xml)?;
    let directory = path.parent().unwrap_or(Path::new("."));
    let mut hash = sha2::Sha256::new();
    hash.update(b"fore-golf-model-v2\0");
    hash.update(model_id(&xml, Sizes::of(model), &Limits::of(model)));
    hash.update(SIMULATION_REVISION.as_bytes());
    let manifest = std::fs::read_to_string(path.with_extension("mesh-digests")).ok();
    for mesh in document
        .descendants()
        .filter(|node| node.has_tag_name("mesh"))
    {
        let Some(filename) = mesh.attribute("filename") else {
            continue;
        };
        let selected = mesh
            .ancestors()
            .find(|node| node.has_tag_name("link"))
            .is_some_and(|link| {
                let collision = link.children().any(|node| node.has_tag_name("collision"));
                mesh.ancestors()
                    .any(|node| node.has_tag_name(if collision { "collision" } else { "visual" }))
            });
        let file = directory.join(filename.strip_prefix("file://").unwrap_or(filename));
        let (length, digest): (u64, [u8; 32]) = match std::fs::read(file) {
            Ok(bytes) => (bytes.len() as u64, sha2::Sha256::digest(&bytes).into()),
            Err(error) if !selected && error.kind() == std::io::ErrorKind::NotFound => {
                let line = manifest
                    .as_deref()
                    .and_then(|text| {
                        text.lines()
                            .find(|line| line.split('\t').next() == Some(filename))
                    })
                    .ok_or(TwinError::MeshDigest)?;
                let fields = line.split('\t').collect::<Vec<_>>();
                if fields.len() != MANIFEST_FIELDS
                    || fields[2].len() != DIGEST_HEX_WIDTH
                    || !fields[2].is_ascii()
                {
                    return Err(TwinError::MeshDigest);
                }
                let length = fields[1]
                    .parse::<u64>()
                    .map_err(|_| TwinError::MeshDigest)?;
                let mut digest = [0; 32];
                for (index, byte) in digest.iter_mut().enumerate() {
                    *byte = u8::from_str_radix(&fields[2][index * 2..index * 2 + 2], 16)
                        .map_err(|_| TwinError::MeshDigest)?;
                }
                (length, digest)
            }
            Err(error) => return Err(error.into()),
        };
        hash.update((filename.len() as u64).to_le_bytes());
        hash.update(filename.as_bytes());
        hash.update(length.to_le_bytes());
        hash.update(digest);
    }
    Ok(hash.finalize().into())
}

pub struct Positioned<'a> {
    shape: &'a Shape,
    frames: Vec<golf::spaces::Isometry3>,
}

impl Positioned<'_> {
    pub fn capsules(&self) -> Result<Vec<Capsule>, TwinError> {
        Ok(self.shape.cones.capsules(&self.frames, Duration::ZERO)?)
    }

    #[cfg(feature = "bridge")]
    pub fn claim<'a>(
        &'a self,
        held: &'a [Capsule],
        elapsed_ns: u64,
        belief_age: f32,
    ) -> impl Iterator<Item = ((check::Margin, check::Margin), check::Margin)> + 'a {
        check::cap_margins(self.shape.cones.links(), &self.frames, held, elapsed_ns).zip(
            check::margins(self.shape.cones.links(), &self.frames, held, belief_age),
        )
    }
}

/// SHA-256 of the versioned model encoding specified in docs/design.md.
pub fn model_id(urdf: &str, sizes: &Sizes, limits: &Limits) -> wire::ModelId {
    use sha2::Digest;
    let mut hash = sha2::Sha256::new();
    hash.update(b"fore-model-v1\0");
    hash.update((urdf.len() as u64).to_le_bytes());
    hash.update(urdf.as_bytes());
    hash.update(sizes.base_height.to_le_bytes());
    hash.update((sizes.links.len() as u64).to_le_bytes());
    sizes.links.iter().for_each(|link| {
        hash.update((link.link.len() as u64).to_le_bytes());
        hash.update(link.link.as_bytes());
        hash.update(link.radius.to_le_bytes());
        hash.update(link.extent.to_le_bytes());
        hash.update([u8::from(link.tip.is_some())]);
        if let Some(tip) = link.tip {
            tip.iter()
                .for_each(|value| hash.update(value.to_le_bytes()));
        }
    });
    [
        limits.base_speed,
        limits.base_turn_rate,
        limits.joint_turn_rate,
    ]
    .iter()
    .for_each(|value| hash.update(value.to_le_bytes()));
    hash.finalize().into()
}

#[derive(Clone, Debug)]
pub struct Models(std::collections::BTreeMap<wire::ModelId, Shape>);

impl Models {
    pub fn new(shapes: impl IntoIterator<Item = Shape>) -> Self {
        Self(
            shapes
                .into_iter()
                .map(|shape| (shape.id(), shape))
                .collect(),
        )
    }

    pub fn get(&self, id: &wire::ModelId) -> Option<&Shape> {
        self.0.get(id)
    }
}

#[cfg(target_os = "qnx")]
pub const ARM_URDF_PATH: &str = "/data/models/rebot_arm/urdf/ReBot_Arm_DM.urdf";
#[cfg(target_os = "qnx")]
pub const HUMANOID_URDF_PATH: &str = "/data/models/rpo/urdf/rpo.urdf";
#[cfg(not(target_os = "qnx"))]
pub const ARM_URDF_PATH: &str = "models/rebot_arm/urdf/ReBot_Arm_DM.urdf";
#[cfg(not(target_os = "qnx"))]
pub const HUMANOID_URDF_PATH: &str = "models/rpo/urdf/rpo.urdf";

/// A rounded cylinder around part of a robot: every point within `radius` of the segment from
/// `a` to `b`, in the world frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub radius: f32,
    /// The fastest this part can move, in metres per second.
    pub speed: f32,
}

impl Capsule {
    /// Grown radius rounded up: negative age is zero, NaN gives infinity, and zero speed
    /// preserves the radius at every non-NaN age.
    pub fn radius_after(&self, age_seconds: f32) -> f32 {
        if age_seconds.is_nan() {
            return f32::INFINITY;
        }
        if self.speed == 0. {
            return self.radius;
        }
        let grown = f64::from(self.radius) + f64::from(self.speed) * f64::from(age_seconds.max(0.));
        let nearest = grown as f32;
        match f64::from(nearest) < grown {
            true => nearest.next_up(),
            false => nearest,
        }
    }
}

#[cfg(test)]
mod capsule_tests {
    use super::*;
    #[test]
    fn a_capsule_grows_with_age() {
        let capsule = Capsule {
            a: [0.; 3],
            b: [1., 0., 0.],
            radius: 0.25,
            speed: 2.,
        };
        assert_eq!(capsule.radius_after(0.), 0.25);
        assert_eq!(capsule.radius_after(0.5), 1.25);
        assert_eq!(capsule.radius_after(-1.), 0.25);
        assert_eq!(capsule.radius_after(f32::NEG_INFINITY), 0.25);
        assert_eq!(capsule.radius_after(f32::INFINITY), f32::INFINITY);
        assert_eq!(capsule.radius_after(f32::NAN), f32::INFINITY);
        // The growth is under half the step between `f32`s at 0.25.
        assert_eq!(capsule.radius_after(1e-9), 0.25_f32.next_up());
    }

    #[test]
    fn a_capsule_with_no_speed_keeps_its_radius_at_an_infinite_age() {
        let capsule = Capsule {
            a: [0.; 3],
            b: [1., 0., 0.],
            radius: 0.25,
            speed: 0.,
        };
        assert_eq!(capsule.radius_after(f32::INFINITY), 0.25);
    }
}

#[cfg(test)]
mod model_tests {
    use super::*;
    use crate::cone::LinkSize;

    const URDF: &str = "<robot name=\"one\"><link name=\"base\"/></robot>";
    const SIZES: Sizes = Sizes {
        base_height: 0.,
        links: &[LinkSize::new("base", 0.125, 0.25, Some([0., 0., 0.125]))],
    };
    const LIMITS: Limits = Limits {
        base_speed: 0.,
        base_turn_rate: 0.,
        joint_turn_rate: 1.,
    };

    #[test]
    fn identity_covers_exact_urdf_geometry_and_speed_limits() {
        let id = model_id(URDF, &SIZES, &LIMITS);
        const EXPECTED: wire::ModelId = [
            0x05, 0x8c, 0x11, 0x3e, 0x18, 0x7f, 0x42, 0xaa, 0xcf, 0x3d, 0x93, 0x33, 0xec, 0x45,
            0xe4, 0x60, 0xfc, 0x98, 0x3d, 0x9d, 0x53, 0xb1, 0x34, 0x63, 0x27, 0x43, 0x7a, 0x4f,
            0x01, 0x66, 0x00, 0xa3,
        ];
        assert_eq!(id, EXPECTED);
        assert_ne!(id, model_id(&format!("{URDF}\n"), &SIZES, &LIMITS));
        assert_ne!(
            id,
            model_id(
                URDF,
                &Sizes {
                    base_height: 1.,
                    ..SIZES
                },
                &LIMITS
            )
        );
        for link in [
            LinkSize {
                link: "other",
                ..SIZES.links[0]
            },
            LinkSize {
                radius: 0.25,
                ..SIZES.links[0]
            },
            LinkSize {
                extent: 0.5,
                ..SIZES.links[0]
            },
            LinkSize {
                tip: None,
                ..SIZES.links[0]
            },
            LinkSize {
                tip: Some([0., 1., 0.125]),
                ..SIZES.links[0]
            },
        ] {
            let sizes = Sizes {
                links: Box::leak(Box::new([link])),
                ..SIZES
            };
            assert_ne!(id, model_id(URDF, &sizes, &LIMITS));
        }
        for limits in [
            Limits {
                base_speed: 1.,
                ..LIMITS
            },
            Limits {
                base_turn_rate: 1.,
                ..LIMITS
            },
            Limits {
                joint_turn_rate: 2.,
                ..LIMITS
            },
        ] {
            assert_ne!(id, model_id(URDF, &SIZES, &limits));
        }
    }
}

#[cfg(test)]
mod golf_tests {
    use super::*;

    #[test]
    fn angular_range_covers_publishing_receipt_and_continuous_joints() {
        const URDF: &str = "<robot name='spin'><link name='base'/><link name='tip'/>
            <joint name='spin' type='continuous'><parent link='base'/><child link='tip'/>
            <axis xyz='0 0 1'/><limit velocity='1'/></joint></robot>";
        const SIZES: Sizes = Sizes {
            base_height: 0.,
            links: &[
                crate::cone::LinkSize::new("base", 0.01, 0.01, None),
                crate::cone::LinkSize::new("tip", 0.01, 0.01, None),
            ],
        };
        let shape = Shape::new(Model::RebotArm, URDF, &SIZES, &Limits::of(Model::RebotArm))
            .expect("continuous joint");
        for angle in [
            -8_f32,
            8.,
            8_f32.next_up(),
            -8_f32.next_up(),
            f32::from_bits(0x60d5d494),
        ] {
            for base in [false, true] {
                let state = State {
                    model: Model::RebotArm,
                    model_id: shape.id(),
                    cell: 0,
                    pose: Pose {
                        x: 0.,
                        y: 0.,
                        yaw: if base { angle } else { 0. },
                    },
                    joints: vec![if base { 0. } else { angle }],
                    plan: vec![0.],
                    horizon_ms: 0,
                };
                let message = Message {
                    robot: 2,
                    seq: 1,
                    sent_ns: 0,
                    body: wire::Body::State(state.clone()),
                };
                let accepted = f64::from(angle).abs() <= MAX_ANGLE_RADIANS;
                assert_eq!(shape.published(&message, 0, 1).is_ok(), accepted);
                assert_eq!(
                    shape.positioned(state.pose, &state.joints).is_ok(),
                    accepted
                );
                let mut table = crate::twin::Neighbours::new(1);
                assert_eq!(
                    crate::twin::ingest(
                        &mut table,
                        &mut Workspace::default(),
                        &Models::new([shape.clone()]),
                        &message,
                        0
                    )
                    .is_ok(),
                    accepted
                );
            }
        }
    }

    #[test]
    fn the_hashed_revision_is_the_locked_golf_simulation_revision() {
        let lock = include_str!("../Cargo.lock");
        let source = lock
            .split("[[package]]")
            .find(|package| package.contains("name = \"golf_simulation\"\n"))
            .and_then(|package| package.lines().find(|line| line.starts_with("source = ")))
            .unwrap_or_default();
        let locked = format!("rev={SIMULATION_REVISION}#{SIMULATION_REVISION}\"");
        assert!(source.ends_with(&locked), "{source}");
    }

    #[test]
    fn golf_mapping_preserves_wire_joint_order_units_and_base_pose() {
        for (model, path) in [
            (Model::RebotArm, ARM_URDF_PATH),
            (Model::Rpo, HUMANOID_URDF_PATH),
        ] {
            let shape = Shape::load_urdf(model, Path::new(path)).expect("fetched model");
            let controller = crate::motion::Motion::new(
                model,
                &shape.tree,
                Pose {
                    x: 0.,
                    y: 0.,
                    yaw: 0.,
                },
                "still",
                0,
                1.,
            )
            .expect("controller");
            let caps = controller.rate_caps();
            let golf = shape.robot.as_ref().expect("golf model");
            let mut rates = vec![0.; golf.robot.joint_count()];
            for link in golf.robot.links() {
                if let (Some(index), Some(joint)) = (link.position_index(), link.joint()) {
                    let rate = caps[golf.inputs[index]];
                    rates[index] = match joint.kind {
                        golf_simulation::physics::robot::RobotJointKind::Prismatic => {
                            rate * MM_PER_METRE
                        }
                        _ => rate.to_degrees(),
                    };
                }
            }
            let limits = Limits::of(model);
            assert_eq!(
                golf.speeds,
                golf.robot
                    .speed_bounds_with(
                        BaseSpeed {
                            translation_mm_s: limits.base_speed * MM_PER_METRE,
                            rotation_degrees_s: limits.base_turn_rate.to_degrees(),
                        },
                        &rates
                    )
                    .expect("controller rate bounds")
            );
            let mut joints = shape
                .tree
                .moving_joints()
                .iter()
                .enumerate()
                .map(|(index, (_, motion))| {
                    let fraction = (index + 1) as f64 / (shape.tree.joint_count() + 1) as f64;
                    (motion.lower * (1. - fraction) + motion.upper * fraction) as f32
                })
                .collect::<Vec<_>>();
            if model == Model::RebotArm {
                joints[7] = -joints[6];
            }
            let pose = Pose {
                x: 1.25,
                y: -0.5,
                yaw: 0.75,
            };
            let expected = shape
                .tree
                .link_frames(
                    &joints,
                    kinematics::base_frame(pose, f64::from(shape.base_height)),
                )
                .expect("wire frames");
            let mut workspace = Workspace::for_shape(&shape).expect("workspace");
            let state = workspace
                .planned(&shape, pose, &joints)
                .expect("planned")
                .expect("golf");
            let placements = state.borrow_dependent().placements().expect("valid state");
            let robot = &state.borrow_owner().robot;
            for (index, link) in robot.links().iter().enumerate() {
                let wire_index = shape
                    .tree
                    .links()
                    .iter()
                    .position(|wire| wire.name == link.name())
                    .expect("same named link");
                let expected_mm = expected[wire_index].translation * MM_PER_METRE;
                let error = golf::spaces::rounding::over(
                    robot.links().len(),
                    expected_mm.abs().max_element(),
                );
                assert!((placements[index].position() - expected_mm).length() <= error);
                for axis in [
                    golf::spaces::Vector3::X,
                    golf::spaces::Vector3::Y,
                    golf::spaces::Vector3::Z,
                ] {
                    let expected_axis = expected[wire_index].rotation * axis;
                    let error = golf::spaces::rounding::over(robot.links().len(), 1.);
                    assert!((placements[index].vector(axis) - expected_axis).length() <= error);
                }
            }
            if model == Model::RebotArm {
                joints[7] = 0.;
                assert!(matches!(
                    workspace.planned(&shape, pose, &joints),
                    Err(TwinError::MimicMismatch)
                ));
            }
        }
    }
}
