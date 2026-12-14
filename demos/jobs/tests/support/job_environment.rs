//! Offline CAD queries shared by the host tests and acceptance proof.
use std::sync::Arc;

use fore::bounds::OwnedState;
use fore::bounds::Shape;
use fore::environment::Environment;
use golf::clearance::MeshedFaces;
use golf::modelling_api::Part;

// Physical acceptance margins: moving arm links clear fixtures by 20 mm;
// the courier's narrow hand-over passage must retain 5 mm.
#[allow(dead_code)]
pub const ARM_CLEARANCE_M: f64 = 0.020;
#[allow(dead_code)]
pub const HUMAN_CLEARANCE_M: f64 = 0.005;

pub fn faces(part: &Part) -> anyhow::Result<MeshedFaces<'static>> {
    Ok(MeshedFaces::of_part(Arc::new(part.snapshot()), None)?)
}

pub struct RobotMeshes {
    links: Vec<(String, Vec<MeshedFaces<'static>>)>,
    bounds: Vec<Vec<golf::modelling_api::BoundingBox>>,
}
impl RobotMeshes {
    pub fn new(shape: &Shape) -> anyhow::Result<Self> {
        let bounds = shape
            .collision_parts()
            .iter()
            .map(|(_, parts)| {
                parts
                    .iter()
                    .map(|p| p.bounding_box())
                    .collect::<Result<_, _>>()
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            bounds,
            links: shape
                .collision_parts()
                .into_iter()
                .map(|(name, parts)| {
                    Ok((
                        name,
                        parts.iter().map(faces).collect::<anyhow::Result<_>>()?,
                    ))
                })
                .collect::<anyhow::Result<_>>()?,
        })
    }
    #[allow(dead_code)] // Also compiled by the route proof, which queries links in place.
    pub fn placed(&self, state: &OwnedState) -> anyhow::Result<Vec<(&str, MeshedFaces<'static>)>> {
        let mut out = Vec::new();
        for ((name, parts), location) in self.links.iter().zip(state.placements()?) {
            for part in parts {
                out.push((name.as_str(), part.moved_by(location.pose())?));
            }
        }
        Ok(out)
    }
}

// Budget 64 f64 operations for transformed corners, coordinate subtraction and norm.
const BOUNDS_ROUNDOFF_ULPS: f64 = 64.;

pub struct Clearance {
    pub environment: Environment,
    fixtures: Vec<MeshedFaces<'static>>,
    pub minimum: f64,
    pub witness: String,
}
impl Clearance {
    pub fn new() -> anyhow::Result<Self> {
        let environment = fore_jobs::environment::environment()?;
        let fixtures = environment
            .fixtures
            .iter()
            .map(|f| faces(&f.part))
            .collect::<anyhow::Result<_>>()?;
        Ok(Self {
            environment,
            fixtures,
            minimum: f64::INFINITY,
            witness: String::new(),
        })
    }
    /// Minimum CAD surface separation. The bolted base/platform interface is intentional.
    pub fn check(
        &mut self,
        robot: &RobotMeshes,
        state: &OwnedState,
        cell: Option<u8>,
        margin: f64,
    ) -> anyhow::Result<()> {
        for (index, ((name, parts), location)) in
            robot.links.iter().zip(state.placements()?).enumerate()
        {
            for (part, bounds) in parts.iter().zip(&robot.bounds[index]) {
                let world_bounds = golf::bvh::Aabb::around((0..8).map(|mask| {
                    location.pose()
                        * golf::spaces::Vector3::from_array(std::array::from_fn(|i| {
                            if mask & (1 << i) == 0 {
                                bounds.min[i]
                            } else {
                                bounds.max[i]
                            }
                        }))
                }));
                let mut placed = None;
                for (fixture, target) in self.environment.fixtures.iter().zip(&self.fixtures) {
                    if cell == Some(fixture.cell)
                        && name == "base_link"
                        && fixture.name == "platform"
                    {
                        continue;
                    }
                    let b = target.mesh().bounds();
                    let lower = (0..3)
                        .map(|i| {
                            (world_bounds.min[i] - b.max[i])
                                .max(b.min[i] - world_bounds.max[i])
                                .max(0.)
                                .powi(2)
                        })
                        .sum::<f64>()
                        .sqrt();
                    // CAD bounding boxes only reject far pairs; all reported distances and
                    // all near-pair decisions come from golf clearance, in world coordinates.
                    let scale = (0..3)
                        .flat_map(|i| {
                            [
                                world_bounds.min[i],
                                world_bounds.max[i],
                                b.min[i],
                                b.max[i],
                                bounds.min[i],
                                bounds.max[i],
                                location.pose().translation()[i],
                            ]
                        })
                        .map(f64::abs)
                        .fold(1_f64, f64::max);
                    let roundoff = BOUNDS_ROUNDOFF_ULPS * f64::EPSILON * scale;
                    if lower > self.minimum.max(margin) * 1000. + roundoff {
                        continue;
                    }
                    if placed.is_none() {
                        placed = Some(part.moved_by(location.pose())?);
                    }
                    let placed = placed
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("missing placed mesh for {name}"))?;
                    // Robot collisions are STL triangles and fixtures have planar faces.
                    // Query those placed surfaces with golf's BVH: the pinned analytic
                    // refinement can escape trimmed faces and report a spurious zero.
                    let gap = placed.mesh().distance(target.mesh()) / 1000.;
                    anyhow::ensure!(
                        gap >= margin,
                        "{name} / {} cell {}: gap={gap:.9} m, required={margin} m",
                        fixture.name,
                        fixture.cell
                    );
                    if gap < self.minimum {
                        self.minimum = gap;
                        self.witness = format!("{name} / {} cell {}", fixture.name, fixture.cell);
                    }
                }
            }
        }
        Ok(())
    }
}
