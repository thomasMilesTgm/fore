//! Static fixtures and movable cargo geometry, in millimetres internally and metres on the wire.
//! These parts never participate in runtime cones or robot-to-robot claims.
use golf::modelling_api::Location;
use golf::modelling_api::Part;

#[derive(Debug, thiserror::Error)]
pub enum EnvironmentError {
    #[error("environment CAD construction or tessellation failed: {0}")]
    Cad(#[from] golf::modelling_api::ModelError),
    #[error("environment fixture {0} has an incomplete tessellation")]
    Mesh(&'static str),
}

pub struct Fixture {
    pub name: &'static str,
    pub cell: u8,
    pub part: Part,
}

pub struct Environment {
    pub fixtures: Vec<Fixture>,
    /// Centred at the origin; cargo truth supplies its placement.
    pub parcel: Part,
}

pub fn cuboid(centre: [f32; 3], size: [f32; 3]) -> Result<Part, EnvironmentError> {
    // This pinned modelling API centres cuboids; golf_ops itself starts at a corner.
    let at = centre.map(|v| f64::from(v) * 1000.);
    Ok(Part::cuboid(
        f64::from(size[0]) * 1000.,
        f64::from(size[1]) * 1000.,
        f64::from(size[2]) * 1000.,
        Some(&Location::translation(at[0], at[1], at[2])?),
    )?)
}

impl Environment {
    pub fn parcel_at(&self, spot: [f32; 3]) -> Result<Part, EnvironmentError> {
        let mut parcel = self.parcel.fork()?;
        parcel.move_by(&Location::translation(
            f64::from(spot[0]) * 1000.,
            f64::from(spot[1]) * 1000.,
            f64::from(spot[2]) * 1000.,
        )?)?;
        Ok(parcel)
    }
}

#[cfg(feature = "bridge")]
pub fn fixtures(
    environment: &Environment,
) -> Result<Vec<crate::bridge::frame::Fixture>, EnvironmentError> {
    // A tenth of a millimetre chord error is below the 5 mm environment margin.
    const CHORD_MM: f64 = 0.1;
    const ANGLE_DEG: f64 = 15.;
    environment
        .fixtures
        .iter()
        .map(|f| (f.name, &f.part))
        .chain(std::iter::once(("parcel", &environment.parcel)))
        .map(|(name, part)| {
            let mesh = part.mesh(CHORD_MM, ANGLE_DEG)?;
            if !mesh.issues.is_empty() || !mesh.open_edges.is_empty() {
                return Err(EnvironmentError::Mesh(name));
            }
            Ok(crate::bridge::frame::Fixture {
                name,
                points: mesh
                    .points
                    .iter()
                    .map(|p| p.to_array().map(|v| v / 1000.))
                    .collect(),
                triangles: mesh.triangles,
            })
        })
        .collect()
}
