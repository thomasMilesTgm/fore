use fore::bridge::scene::*;
use fore::model::Limits;
use fore::model::LinkSize;
use fore::model::Sizes;
use fore::wire::Model;

/// An arm 1 m long along X that turns about Z at up to 2 rad/s, on a base that does not
/// move.
const SPINNER: &str = r#"
        <robot name="spinner">
          <link name="base"><collision><geometry>
            <box size="0.25 0.25 0.25"/>
          </geometry></collision></link>
          <link name="arm"><collision><origin xyz="0.5 0 0"/><geometry>
            <box size="1 0.25 0.25"/>
          </geometry></collision></link>
          <joint name="turn" type="revolute">
            <parent link="base"/> <child link="arm"/>
            <axis xyz="0 0 1"/>
            <limit lower="-3" upper="3" velocity="2"/>
          </joint>
        </robot>"#;

/// Meshes within 0.125 m of each link's segment.
const SPINNER_SIZES: Sizes = Sizes {
    base_height: 0.,
    links: &[
        LinkSize::new("base", 0.125, 0.125, None),
        LinkSize::new("arm", 0.125, 1.125, Some([1., 0., 0.])),
    ],
};

/// A joint rate cap above the spinner's own 2 rad/s.
const SPINNER_LIMITS: Limits = Limits {
    base_speed: 0.,
    base_turn_rate: 0.,
    joint_turn_rate: 8.,
};

/// Two spinners in one cell: robot 1 at the origin and robot 2 at x = 3 m.
pub(crate) fn two_spinners() -> Scene {
    let geometry = ModelGeometry::new(Model::RebotArm, SPINNER, &SPINNER_SIZES, &SPINNER_LIMITS)
        .expect("the spinner's sizes name both its links");
    let robot = |id, name: &str| Robot {
        id,
        name: name.to_owned(),
        model: Model::RebotArm,
        cell: 0,
    };
    Scene {
        models: vec![geometry],
        robots: vec![robot(1, "left"), robot(2, "right")],
        cells: vec![Cell {
            id: 0,
            name: "CELL".to_owned(),
            x: 1.5,
            y: 0.,
            w: 5.,
            d: 3.,
        }],
    }
}
