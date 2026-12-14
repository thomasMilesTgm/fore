//! Ball flight bounds in metres and seconds. Constants are simulated estimator assumptions.
use crate::bounds::Shape;
use crate::bounds::TwinError;
use crate::wire::Model;
use crate::wire::Pose;
use crate::wire::State;

/// Arithmetic guard for the bounded number of operations in a sphere evaluation.
const SPHERE_ROUNDING_OPS: f64 = 64.;
pub const RADIUS: f64 = 0.04267 / 2.;
pub const SIGMA_P: f64 = 0.005;
pub const SIGMA_V: f64 = 0.05;
/// Residual acceleration: a simulation contract, not a measured real-ball guarantee.
pub const A_MAX: f64 = 0.2;
/// rho * Cd * area / (2 * mass), using the scene brief's ball and still air.
pub const DRAG_K: f64 = 1.225 * 0.25 * 1.43e-3 / (2. * 0.0459);
const INTEGRATION_STEP: f64 = 0.01;
const INTEGRATION_LIMIT: usize = 4096;

pub fn acceleration(velocity: [f64; 3]) -> [f64; 3] {
    let drag = DRAG_K * norm(velocity);
    std::array::from_fn(|i| GRAVITY[i] - drag * velocity[i])
}

/// Bounded explicit midpoint integration of nominal flight. Returns position, velocity and
/// a conservative position integration error; it never consumes the residual allowance.
pub fn flight(position: [f64; 3], velocity: [f64; 3], t: f64) -> Option<([f64; 3], [f64; 3], f64)> {
    if !t.is_finite() || t < 0. || !position.iter().chain(&velocity).all(|x| x.is_finite()) {
        return None;
    }
    let steps = (t / INTEGRATION_STEP).ceil().max(1.) as usize;
    if steps > INTEGRATION_LIMIT {
        return None;
    }
    let h = t / steps as f64;
    // Exact speed cannot grow faster than gravity. Numerical nodes are checked against S.
    let speed = (norm(velocity) + norm(GRAVITY) * t + 1.).next_up();
    let l = (2. * DRAG_K * speed).next_up();
    let f = (norm(GRAVITY) + DRAG_K * speed * speed).next_up();
    // ||D²(-k |v| v)|| <= 6k, including the Lipschitz extension through v=0.
    let k = (7. * (6. * DRAG_K) * f * f / 24. + l * l * f / 6.).next_up();
    let mut p = position;
    let mut v = velocity;
    let mut ep = 0.;
    let mut ev = 0.;
    for _ in 0..steps {
        let a = acceleration(v);
        let mid = std::array::from_fn(|i| v[i] + h * a[i] / 2.);
        // Include the exact local solution starting at this numerical node, not only
        // the global exact solution and the numerical midpoint, in the derivative ball.
        if (norm(v) + norm(GRAVITY) * h).max(norm(mid)) > speed {
            return None;
        }
        let b = acceleration(mid);
        let rounding = 128. * f64::EPSILON * (1. + norm(p) + speed + f) * (1. + h);
        let outward = 1. + 128. * f64::EPSILON;
        ep = ((ep + h * (1. + l * h / 2.) * ev + l * f * h.powi(3) / 6. + rounding) * outward)
            .next_up();
        ev = (((1. + l * h + l * l * h * h / 2.) * ev + k * h.powi(3) + rounding) * outward)
            .next_up();
        p = std::array::from_fn(|i| p[i] + h * mid[i]);
        v = std::array::from_fn(|i| v[i] + h * b[i]);
    }
    (ep.is_finite() && p.iter().chain(&v).all(|x| x.is_finite())).then_some((p, v, ep))
}
pub const GRAVITY: [f64; 3] = [0., 0., -9.80665];
/// Enforced even across contacts, including impulses (no teleportation).
pub const SPEED_CAP: f64 = 40.;
pub const URDF: &str = "<robot name='golf-ball'><link name='ball'><collision><geometry><sphere radius='0.021335'/></geometry></collision></link></robot>";

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    /// Nonnegative: contact-free duration, then unknown-contact fallback.
    /// Negative (including -0): passive-only contacts after abs(duration).
    /// Use `with_passive_contacts_after` to make this stronger environment promise.
    pub free_until: f32,
    pub contact: bool,
}

impl PartialEq for Sample {
    fn eq(&self, other: &Self) -> bool {
        self.position == other.position
            && self.velocity == other.velocity
            && self.free_until.to_bits() == other.free_until.to_bits()
            && self.contact == other.contact
    }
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
    /// Resting observation. A subsequent external strike remains covered by the fallback
    /// until a fresh post-strike flight sample; rest is not a no-future-contact promise.
    pub fn resting(position: [f32; 3]) -> Self {
        Self {
            position,
            velocity: [0.; 3],
            free_until: 0.,
            contact: true,
        }
    }

    pub fn is_resting(&self) -> bool {
        self.contact && self.velocity == [0.; 3]
    }

    /// Promise no contact before `seconds`, then nonincreasing world-frame centre speed
    /// at impacts. Powered contacts and spin-to-translation energy transfer invalidate it.
    pub fn with_passive_contacts_after(mut self, seconds: f32) -> Option<Self> {
        if !seconds.is_finite() || seconds < 0. || self.contact {
            return None;
        }
        self.free_until = -seconds.abs();
        self.check()?;
        Some(self)
    }

    pub fn passive_contacts(&self) -> bool {
        self.free_until.is_sign_negative() && !self.contact
    }

    pub fn contact_free_until(&self) -> f64 {
        f64::from(self.free_until.abs())
    }

    /// World-frame speed bound, including acceleration between any number of passive impacts.
    pub fn passive_speed_bound(&self, t: f64) -> f64 {
        norm(self.velocity.map(f64::from)) + SIGMA_V + (norm(GRAVITY) + A_MAX) * t
    }

    pub fn check(&self) -> Option<()> {
        (self
            .position
            .iter()
            .chain(&self.velocity)
            .all(|v| v.is_finite())
            && self.free_until.is_finite()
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
        let (centre, radius) = if self.passive_contacts() && hi > self.contact_free_until() {
            let tc = self.contact_free_until();
            let flight = Self {
                free_until: f32::MAX,
                ..*self
            }
            .sphere(lo.min(tc), tc)?;
            // Integrate the speed envelope after the earliest possible contact. Do not
            // numerically integrate an irrelevant, possibly very old free-flight midpoint.
            let travel = (norm(self.velocity.map(f64::from)) + SIGMA_V) * (hi - tc)
                + (norm(GRAVITY) + A_MAX) * (hi - tc) * (hi + tc) / 2.;
            (flight.centre, flight.radius + travel)
        } else if self.contact || (!self.passive_contacts() && hi > self.contact_free_until()) {
            (p, RADIUS + SIGMA_P + SPEED_CAP * hi)
        } else {
            let mid = lo + (hi - lo) / 2.;
            let (centre, _, integration_error) = flight(p, self.velocity.map(f64::from), mid)?;
            let travel = (norm(self.velocity.map(f64::from)) + norm(GRAVITY) * hi) * (hi - lo) / 2.;
            (
                centre,
                RADIUS + SIGMA_P + SIGMA_V * hi + A_MAX * hi * hi / 2. + travel + integration_error,
            )
        };
        // Outward allowance for the bounded number of f64 arithmetic operations, including
        // cancellation at large coordinates. Overflow is refused, never a clear result.
        let radius = (radius
            + SPHERE_ROUNDING_OPS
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
    hash.update(b"fore-ballistic-v3-drag\0");
    hash.update(geometry);
    hash.update(crate::bounds::SIMULATION_REVISION.as_bytes());
    for value in [
        RADIUS,
        SIGMA_P,
        SIGMA_V,
        A_MAX,
        GRAVITY[0],
        GRAVITY[1],
        GRAVITY[2],
        SPEED_CAP,
        DRAG_K,
        INTEGRATION_STEP,
    ] {
        hash.update(value.to_le_bytes());
    }
    hash.finalize().into()
}
