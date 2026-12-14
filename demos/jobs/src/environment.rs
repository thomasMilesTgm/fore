use fore::environment::Environment;
use fore::environment::EnvironmentError;
use fore::environment::Fixture;
use fore::environment::cuboid;

use crate::jobs;
pub fn environment() -> Result<Environment, EnvironmentError> {
    let mut fixtures = Vec::new();
    for cell in 0..2 {
        let h = fore_jobs::PLATFORM_HEIGHT;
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
    Ok(Environment {
        fixtures,
        parcel: cuboid([0.; 3], [jobs::BOX_SIZE; 3])?,
    })
}

#[cfg(feature = "bridge")]
pub fn fixtures() -> Result<Vec<fore::bridge::frame::Fixture>, EnvironmentError> {
    fore::environment::fixtures(&environment()?)
}
