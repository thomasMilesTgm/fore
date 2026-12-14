//! Ball flight bounds in metres and seconds. Constants are simulated estimator assumptions.
use crate::bounds::Shape;
use crate::bounds::TwinError;
use crate::wire::Model;
use crate::wire::Pose;
use crate::wire::State;

pub const RADIUS: f64 = 0.04267 / 2.;
pub const SIGMA_P: f64 = 0.005;
pub const SIGMA_V: f64 = 0.05;
pub const A_MAX: f64 = 0.5;
pub const GRAVITY: [f64; 3] = [0., 0., -9.80665];
/// Enforced even across contacts, including impulses (no teleportation).
pub const SPEED_CAP: f64 = 40.;
pub const URDF: &str = "<robot name='golf-ball'><link name='ball'><collision><geometry><sphere radius='0.021335'/></geometry></collision></link></robot>";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    /// Certified contact-free duration from this sample. Zero selects speed-cap fallback.
    pub free_until: f32,
    pub contact: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Sphere {
    pub centre: [f64; 3],
    pub radius: f64,
}

pub(crate) fn norm(p: [f64; 3]) -> f64 {
    p[0].hypot(p[1]).hypot(p[2])
}
pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    norm(std::array::from_fn(|i| a[i] - b[i]))
}

impl Sample {
    pub fn check(&self) -> Option<()> {
        (self
            .position
            .iter()
            .chain(&self.velocity)
            .all(|v| v.is_finite())
            && self.free_until.is_finite()
            && self.free_until >= 0.
            && norm(self.velocity.map(f64::from)) + SIGMA_V <= SPEED_CAP)
            .then_some(())
    }

    /// Encloses every physical age in [lo, hi], including clock uncertainty.
    pub fn sphere(&self, lo: f64, hi: f64) -> Option<Sphere> {
        self.check()?;
        if !lo.is_finite() || !hi.is_finite() || lo < 0. || hi < lo {
            return None;
        }
        let p = self.position.map(f64::from);
        let (centre, radius) = if self.contact || hi > f64::from(self.free_until) {
            (p, RADIUS + SIGMA_P + SPEED_CAP * hi)
        } else {
            let mid = lo + (hi - lo) / 2.;
            let centre = std::array::from_fn(|i| {
                p[i] + f64::from(self.velocity[i]) * mid + GRAVITY[i] * mid * mid / 2.
            });
            let travel = (norm(self.velocity.map(f64::from)) + norm(GRAVITY) * hi) * (hi - lo) / 2.;
            (
                centre,
                RADIUS + SIGMA_P + SIGMA_V * hi + A_MAX * hi * hi / 2. + travel,
            )
        };
        // Outward allowance for the bounded number of f64 arithmetic operations, including
        // cancellation at large coordinates. Overflow is refused, never a clear result.
        let radius = (radius
            + 64.
                * f64::EPSILON
                * (norm(p)
                    + norm(self.velocity.map(f64::from)) * hi
                    + norm(GRAVITY) * hi * hi / 2.
                    + radius
                    + 1.))
            .next_up();
        (centre.iter().all(|v| v.is_finite()) && radius.is_finite())
            .then_some(Sphere { centre, radius })
    }

    pub fn state(self, shape: &Shape, cell: u8) -> State {
        State {
            ballistic: Some(self),
            box_event: None,
            model: Model::GolfBall,
            model_id: shape.id(),
            cell,
            pose: Pose {
                x: self.position[0],
                y: self.position[1],
                yaw: 0.,
            },
            horizon_ms: 0,
            joints: vec![],
            plan: vec![],
        }
    }
}

/// Golf constructs the collision sphere; the identity also binds the flight semantics.
pub fn shape() -> Result<Shape, TwinError> {
    Shape::from_urdf(Model::GolfBall, URDF)
}

pub(crate) fn identity(geometry: crate::wire::ModelId) -> crate::wire::ModelId {
    use sha2::Digest;
    use sha2::Sha256;
    let mut hash = Sha256::new();
    hash.update(b"fore-ballistic-v1\0");
    hash.update(geometry);
    hash.update(crate::bounds::SIMULATION_REVISION.as_bytes());
    for value in [
        RADIUS, SIGMA_P, SIGMA_V, A_MAX, GRAVITY[0], GRAVITY[1], GRAVITY[2], SPEED_CAP,
    ] {
        hash.update(value.to_le_bytes());
    }
    hash.finalize().into()
}
