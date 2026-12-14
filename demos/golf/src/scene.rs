//! Shared golf layout and scripts. Distances in metres, time in seconds.
use fore::bounds::Shape;
use fore::wire::Model;
use fore::wire::Pose;
use fore::wire::State;
pub const ADDRESS_SECONDS: f64 = 2.;
pub const DURATION_NS: u64 = 6_000_000_000;
pub const TARGET_X: f32 = 16.5;
pub const LAUNCH: [f64; 3] = [13.55023, 0., 7.09627];
pub const TEE: [f64; 3] = [0., 0., 0.05];
pub fn base(id: u32) -> Pose {
    Pose {
        x: match id {
            20 => -0.24483505,
            22 => TARGET_X,
            _ => 0.,
        },
        y: if id == 20 { -0.17275 } else { 0. },
        yaw: if id == 22 { std::f32::consts::PI } else { 0. },
    }
}
pub fn shapes() -> Result<Vec<Shape>, fore::bounds::TwinError> {
    Ok(vec![
        humanoid(Model::Golfer)?,
        fore::ballistic::shape()?,
        humanoid(Model::Target)?,
    ])
}
pub fn state(shape: &Shape, id: u32, t: f64, pose: Pose, fall: Option<f64>) -> State {
    let mut joints = vec![0.; shape.tree().joint_count()];
    for (joint, motion) in shape.tree().moving_joints() {
        if id == 20 && joint.name == "left_arm_pitch_joint" {
            let t = (t - ADDRESS_SECONDS).max(0.);
            joints[motion.index] = if t < 0.5 {
                0.2 + 0.8 * t
            } else {
                (0.6 - 1.2 * (t - 0.5)).max(-0.6)
            } as f32;
        }
        if joint.name == "fall" {
            joints[motion.index] = fall.map_or(0., |at| {
                ((t - at) * 1.5).clamp(0., std::f64::consts::FRAC_PI_2)
            }) as f32;
        }
    }
    State {
        ballistic: None,
        box_event: None,
        model: shape.model(),
        model_id: shape.id(),
        cell: 0,
        pose,
        horizon_ms: 40,
        plan: joints.clone(),
        joints,
    }
}
#[cfg(feature = "bridge")]
pub fn scene() -> Result<fore::bridge::scene::Scene, fore::bounds::TwinError> {
    Ok(fore::bridge::scene::Scene {
        models: shapes()?,
        robots: vec![
            fore::bridge::scene::Robot {
                id: 20,
                name: "golfer".into(),
                model: Model::Golfer,
                cell: 0,
            },
            fore::bridge::scene::Robot {
                id: 21,
                name: "golf-ball".into(),
                model: Model::GolfBall,
                cell: 0,
            },
            fore::bridge::scene::Robot {
                id: 22,
                name: "target".into(),
                model: Model::Target,
                cell: 0,
            },
        ],
        cells: cells(),
    })
}

/// Extend the pinned humanoid; mesh digests remain part of its variant identity.
pub fn humanoid(model: Model) -> Result<Shape, fore::bounds::TwinError> {
    Shape::humanoid_variant(
        model,
        std::path::Path::new(fore::bounds::HUMANOID_URDF_PATH),
        fragment(model),
    )
}
pub fn fragment(model: Model) -> &'static str {
    match model {
        Model::Golfer => include_str!("golfer.xml"),
        Model::Target => include_str!("target.xml"),
        _ => "",
    }
}

pub fn cells() -> Vec<fore::cells::Cell> {
    vec![fore::cells::Cell {
        id: 0,
        name: "FORE".into(),
        x: 10.,
        y: 0.,
        w: 40.,
        d: 8.,
    }]
}

/// Restrict the plant's Golf contact result to the club head, excluding shaft/body contacts.
pub fn head_contact(
    shape: &Shape,
    state: &State,
    ball: fore::ballistic::Sample,
) -> Result<bool, fore::joints::KinematicsError> {
    use golf::spaces::Isometry3;
    use golf::spaces::Rotation3;
    use golf::spaces::Vector3;
    let placements = shape.tree().placements(
        Isometry3::from_parts(
            Vector3::new(
                f64::from(state.pose.x),
                f64::from(state.pose.y),
                f64::from(fore::model::GOLFER.base_height),
            ),
            Rotation3::from_axis_angle(Vector3::Z, f64::from(state.pose.yaw)),
        ),
        &state.joints,
    )?;
    let Some(index) = shape
        .tree()
        .links()
        .iter()
        .position(|link| link.name == "club")
    else {
        return Ok(false);
    };
    let at = placements[index];
    let local = at.rotation.inverse()
        * (Vector3::from_array(ball.position.map(f64::from)) - at.translation);
    let distance2 = local
        .to_array()
        .into_iter()
        .zip([0.025, 0., -0.763626])
        .zip([0.06, 0.03, 0.02])
        .map(|((p, centre), half)| ((p - centre).abs() - half).max(0.).powi(2))
        .sum::<f64>();
    Ok(distance2 <= fore::ballistic::RADIUS.powi(2))
}

/// Narrow-phase plant contact on Golf's placed collision meshes. A negative
/// capsule clearance alone is only a possible collision, not a simulated hit.
pub struct ContactMeshes {
    target: Vec<Vec<golf::clearance::MeshedFaces<'static>>>,
    ball: golf::clearance::MeshedFaces<'static>,
}
impl ContactMeshes {
    pub fn new(target: &Shape, ball: &Shape) -> anyhow::Result<Self> {
        let faces = |part: &golf::modelling_api::Part| {
            golf::clearance::MeshedFaces::of_part(std::sync::Arc::new(part.snapshot()), None)
        };
        let target = target
            .collision_parts()
            .iter()
            .map(|(_, parts)| parts.iter().map(faces).collect::<Result<Vec<_>, _>>())
            .collect::<Result<Vec<_>, _>>()?;
        let parts = ball.collision_parts();
        let ball = faces(&parts[0].1[0])?;
        Ok(Self { target, ball })
    }
    pub fn touches(
        &self,
        target: &fore::bounds::OwnedState,
        ball: &fore::bounds::OwnedState,
    ) -> anyhow::Result<bool> {
        if target.physical_gap(ball).is_none_or(|gap| gap > 0.) {
            return Ok(false);
        }
        Ok(self.gap(target, ball)? <= 1e-9)
    }

    /// Sampled physical mesh separation, in metres; zero for intersection/containment.
    pub fn gap(
        &self,
        target: &fore::bounds::OwnedState,
        ball: &fore::bounds::OwnedState,
    ) -> anyhow::Result<f64> {
        let ball_at = ball.placements()?[0].pose();
        let radius = fore::ballistic::RADIUS * 1000.;
        let mut minimum = f64::INFINITY;
        for (parts, location) in self.target.iter().zip(target.placements()?) {
            // Keep the large STL BVHs fixed. Move only the small sphere into link space.
            let local = location.pose().inverse()?.compose(ball_at)?;
            let centre = local.translation();
            for part in parts {
                let a = part.mesh().bounds();
                let lower = (0..3)
                    .map(|i| {
                        (a.min[i] - centre[i])
                            .max(centre[i] - a.max[i])
                            .max(0.)
                            .powi(2)
                    })
                    .sum::<f64>()
                    .sqrt()
                    - radius;
                if lower > minimum + 1e-9 {
                    continue;
                }
                if (0..3).all(|i| centre[i] >= a.min[i] && centre[i] <= a.max[i])
                    && part.mesh().contains(&centre)
                {
                    return Ok(0.);
                }
                let ball = self.ball.moved_by(local)?;
                minimum = minimum.min(ball.mesh().distance(part.mesh()));
                if minimum == 0. {
                    return Ok(0.);
                }
            }
        }
        Ok(minimum / 1000.)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn variant_identity_matches_the_daemon_query_workspace() {
        for (id, model) in [(20, super::Model::Golfer), (22, super::Model::Target)] {
            let shape = super::humanoid(model).unwrap();
            let state = super::state(&shape, id, 0., super::base(id), None);
            let mut workspace = fore::bounds::Workspace::for_shape(&shape).unwrap();
            let (current, plan) = workspace
                .motion_poses(&shape, state.pose, &state.joints, &state.plan)
                .unwrap();
            assert!(current.is_some() && plan.is_some());
        }
    }
}
