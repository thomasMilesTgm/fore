use fore::ballistic::Sample;
use fore::ballistic::{self};
use fore::bounds::Shape;
use fore::model::Limits;
use fore::model::LinkSize;
use fore::model::Sizes;
use fore::wire::Model;
use fore::wire::Pose;

#[test]
fn projected_clearance_covers_cancelled_placement_operands() -> anyhow::Result<()> {
    const URDF: &str = "<robot name='cancel'>
      <link name='base'/><link name='a'/><link name='b'/>
      <link name='tip'><collision><geometry><sphere radius='0.001'/></geometry></collision></link>
      <joint name='a' type='fixed'><parent link='base'/><child link='a'/><origin xyz='10000000000000000 0 0'/></joint>
      <joint name='b' type='fixed'><parent link='a'/><child link='b'/><origin xyz='0.1 0 0'/></joint>
      <joint name='c' type='fixed'><parent link='b'/><child link='tip'/><origin xyz='-10000000000000000 0 0'/></joint>
    </robot>";
    const SIZES: Sizes = Sizes {
        base_height: 0.,
        links: &[
            LinkSize::new("base", 0., 0., None),
            LinkSize::new("a", 0., 0., None),
            LinkSize::new("b", 0., 0., None),
            LinkSize::new("tip", 0.001, 0.001, None),
        ],
    };
    let shape = Shape::new(Model::RebotArm, URDF, &SIZES, &Limits::of(Model::RebotArm))?;
    let own = shape.positioned(
        Pose {
            x: 0.,
            y: 0.,
            yaw: 0.,
        },
        &[],
    )?;
    let ball_shape = ballistic::shape()?;
    let ball = Sample {
        position: [0.1, 0., 0.],
        velocity: [20., 0., 0.],
        free_until: 1.,
        contact: false,
    };
    let other = ball_shape.positioned_state(&ball.state(&ball_shape, 0))?;
    let direct_gap = own
        .projected_gap(&other, 0., 0.)
        .expect("finite supported query");
    let snapshot = fore::twin::Snapshot {
        at_ns: 0,
        hold_ns: 0,
        unlisted: None,
        seen: [fore::twin::Seen {
            robot: 42,
            seq: 1,
            state: Some(1),
            age_ns: Some(0),
            delay_ns: Some(0),
            geometry: Some(std::sync::Arc::new(other)),
        }]
        .into_iter()
        .collect(),
    };
    let poses = [
        fore::twin::TimedPose {
            offset_ns: 0,
            geometry: &own,
        },
        fore::twin::TimedPose {
            offset_ns: 1_000,
            geometry: &own,
        },
    ];
    let answer =
        snapshot.projected_clearance(10, &poses, &mut fore::twin::ProjectedWork::default());
    println!(
        "direct gap={direct_gap}; projected answer={answer:?}; exact fixed-joint sum places own sphere at x=0.1 m"
    );
    // Fixed own geometry and a 20 m/s ball overlap throughout this microsecond.
    match answer {
        fore::local::Answer::Measured { gap_m, .. } => assert!(
            gap_m <= 0.,
            "colliding geometry must not certify separation"
        ),
        fore::local::Answer::Untrusted { .. } => {}
        other => panic!("known neighbour disappeared: {other:?}"),
    }
    Ok(())
}
