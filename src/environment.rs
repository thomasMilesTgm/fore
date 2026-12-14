//! Jobs CAD, in millimetres inside golf and metres at the recording boundary.
//! These parts never participate in runtime cones or robot-to-robot claims.
use golf::modelling_api::Location;
use golf::modelling_api::Part;

use crate::jobs;

#[derive(Debug, thiserror::Error)]
pub enum EnvironmentError {
    #[error("jobs CAD construction or tessellation failed: {0}")]
    Cad(#[from] golf::modelling_api::ModelError),
    #[error("jobs fixture {0} has an incomplete tessellation")]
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

fn cuboid(centre: [f32; 3], size: [f32; 3]) -> Result<Part, EnvironmentError> {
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
    pub fn new() -> Result<Self, EnvironmentError> {
        let mut fixtures = Vec::new();
        for cell in 0..2 {
            let h = crate::model::JOBS_PLATFORM_HEIGHT;
            let transfer = jobs::transfer(cell);
            let pick = jobs::pick(cell);
            let tray = jobs::tray(cell);
            let mut platform = cuboid([transfer[0], 0., h / 2.], [1.4, 0.6, h])?;
            // Both arms' fingers extend below the parcel centre. Cut a recess while
            // retaining a central 120 mm square support at the transfer surface.
            let mut pocket = cuboid([transfer[0], transfer[1], h - 0.075], [0.4, 0.4, 0.17])?;
            let island = cuboid([transfer[0], transfer[1], h - 0.075], [0.12, 0.12, 0.19])?;
            pocket.cut(&island)?;
            platform.cut(&pocket)?;
            // The narrow cantilever leaves room for the humanoid forearm. The parcel's
            // centre remains inside the support, 15 mm behind its front edge.
            let ledge = cuboid([pick[0], pick[1] + 0.15, h - 0.04], [0.06, 0.33, 0.08])?;
            // A tabletop on a narrow pedestal leaves the stance's feet on the floor.
            let mut table = cuboid(
                [tray[0], tray[1], jobs::TRAY_HEIGHT - 0.02],
                [0.42, 0.42, 0.04],
            )?;
            let leg = cuboid(
                [tray[0], tray[1], (jobs::TRAY_HEIGHT - 0.04) / 2.],
                [0.1, 0.1, jobs::TRAY_HEIGHT - 0.04],
            )?;
            table.fuse(&leg)?;
            for (name, part) in [
                ("platform", platform),
                ("pick ledge", ledge),
                ("collection tray", table),
            ] {
                fixtures.push(Fixture { name, cell, part });
            }
        }
        Ok(Self {
            fixtures,
            parcel: cuboid([0.; 3], [jobs::BOX_SIZE; 3])?,
        })
    }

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
pub fn fixtures() -> Result<Vec<crate::bridge::frame::Fixture>, EnvironmentError> {
    // A tenth of a millimetre chord error is below the 5 mm environment margin.
    const CHORD_MM: f64 = 0.1;
    const ANGLE_DEG: f64 = 15.;
    let environment = Environment::new()?;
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
