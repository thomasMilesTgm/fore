use fore::bounds::Models;
use fore::bounds::Shape;
use fore::bounds::Workspace;
use fore::clock::Exchange;
use fore::local::Answer;
use fore::twin::Heard;
use fore::twin::Neighbours;
use fore::wire::Body;
use fore::wire::Message;
use fore::wire::Model;
use fore::wire::Pose;
use fore::wire::State;

#[path = "support/allocation.rs"]
mod allocation;
use allocation::COUNT;

#[test]
fn reconstruction_commit_and_query_do_not_use_the_allocator() {
    let names = (0..fore::bounds::MAX_BOUND_CAPSULES)
        .map(|index| Box::leak(format!("link{index}").into_boxed_str()) as &'static str)
        .collect::<Vec<_>>();
    let links = names
        .iter()
        .map(|name| format!("<link name='{name}'/>"))
        .collect::<String>();
    let joints = names
        .windows(2)
        .enumerate()
        .map(|(index, pair)| {
            let kind = if index < fore::wire::MAX_JOINTS {
                "revolute"
            } else {
                "fixed"
            };
            format!(
                "<joint name='j{index}' type='{kind}'><parent link='{}'/><child link='{}'/>\
            <axis xyz='0 0 1'/><limit lower='-1' upper='1' effort='1' velocity='1'/></joint>",
                pair[0], pair[1]
            )
        })
        .collect::<String>();
    let sizes = fore::cone::Sizes {
        base_height: 0.,
        links: Box::leak(
            names
                .iter()
                .map(|name| fore::cone::LinkSize::new(name, 0.125, 0.125, None))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        ),
    };
    let shape = Shape::new(
        Model::RebotArm,
        &format!("<robot name='maximum'>{links}{joints}</robot>"),
        &sizes,
        &fore::cone::Limits::of(Model::RebotArm),
    )
    .expect("maximum supported model");
    let models = Models::new([shape.clone()]);
    let mut workspace = Workspace::default();
    let mut table = Neighbours::new(1);
    let mut state = State {
        model: Model::RebotArm,
        model_id: shape.id(),
        cell: 0,
        pose: Pose {
            x: 0.,
            y: 0.,
            yaw: 0.,
        },
        horizon_ms: 0,
        joints: shape
            .tree()
            .moving_joints()
            .iter()
            .map(|(_, joint)| {
                let (lower, upper) = joint.limits_as_f32();
                (lower + upper) / 2.
            })
            .collect(),
        plan: Vec::new(),
    };
    let mut message = Message {
        robot: 2,
        seq: 0,
        sent_ns: 0,
        body: Body::State(state.clone()),
    };
    let own = workspace
        .capsules(&shape, state.pose, &state.joints)
        .expect("own");
    let expected_gap = fore::bounds::gap(&own, &own, 0.).expect("gap").distance;
    COUNT.set(Some(0));
    for seq in 0..200 {
        message.seq = seq;
        message.sent_ns = u64::from(seq);
        table.ping(2, u64::from(seq));
        table.pong(
            2,
            Exchange {
                ping_sent_ns: u64::from(seq),
                ping_received_ns: u64::from(seq),
                pong_sent_ns: u64::from(seq),
                pong_received_ns: u64::from(seq),
            },
        );
        assert_eq!(
            fore::twin::ingest(
                &mut table,
                &mut workspace,
                &models,
                &message,
                u64::from(seq)
            )
            .expect("ingest"),
            Heard::Kept
        );
        assert_eq!(
            table.snapshot(u64::from(seq)).clearance(1, Some(&own)),
            Answer::Measured {
                gap_m: expected_gap,
                neighbour: 2,
                neighbour_age_ns: 0
            }
        );
        if let Body::State(state) = &mut message.body {
            state.cell = 1;
        }
        assert_eq!(
            fore::twin::ingest(
                &mut table,
                &mut workspace,
                &models,
                &message,
                u64::from(seq)
            )
            .expect("duplicate"),
            Heard::Duplicate
        );
        assert!(!table.leave(2, 1, seq));
        if let Body::State(state) = &mut message.body {
            state.cell = 0;
        }
    }
    // Fill every publisher queue, including their first physical writes, then reuse all slots.
    table.set_hold(fore::twin::MAX_HOLD_MS);
    for robot in 2..=17 {
        message.robot = robot;
        for seq in 200..329 {
            message.seq = seq;
            assert_eq!(
                fore::twin::ingest(&mut table, &mut workspace, &models, &message, 200)
                    .expect("full table"),
                if seq == 328 {
                    Heard::Backlog
                } else {
                    Heard::Kept
                }
            );
        }
    }
    for robot in 2..=17 {
        assert!(table.leave(robot, 0, 329));
    }
    message.robot = 18;
    message.seq = 330;
    if let Body::State(state) = &mut message.body {
        state.model_id = [0; 32];
    }
    assert_eq!(
        fore::twin::ingest(&mut table, &mut workspace, &models, &message, 200).expect("unknown"),
        Heard::UnknownModel
    );
    assert_eq!(
        table.snapshot(200).clearance(1, Some(&own)),
        Answer::Untrusted { neighbour: 18 }
    );
    if let Body::State(state) = &mut message.body {
        state.model_id = shape.id();
    }
    message.seq += 1;
    message.sent_ns = 200;
    table.set_hold(0);
    assert_eq!(
        fore::twin::ingest(&mut table, &mut workspace, &models, &message, 200).expect("recovered"),
        Heard::Kept
    );
    table.ping(18, 200);
    table.pong(
        18,
        Exchange {
            ping_sent_ns: 200,
            ping_received_ns: 200,
            pong_sent_ns: 200,
            pong_received_ns: 200,
        },
    );
    assert_eq!(
        table.snapshot(200).clearance(1, Some(&own)),
        Answer::Measured {
            gap_m: expected_gap,
            neighbour: 18,
            neighbour_age_ns: 0
        }
    );
    state.joints[0] = f32::MAX;
    assert!(
        workspace
            .capsules(&shape, state.pose, &state.joints)
            .is_err()
    );
    assert!(table.leave(18, 0, 400));
    let calls = COUNT.replace(None);
    assert_eq!(calls, Some(0));
}

#[test]
fn golf_queries_and_snapshot_release_do_not_use_the_allocator() {
    for (model, path) in [
        (Model::RebotArm, fore::bounds::ARM_URDF_PATH),
        (Model::Rpo, fore::bounds::HUMANOID_URDF_PATH),
    ] {
        let shape = Shape::load_urdf(model, std::path::Path::new(path)).expect("fetched model");
        let models = Models::new([shape.clone()]);
        let mut ingest = Workspace::default();
        let mut query = Workspace::for_shape(&shape).expect("query storage");
        let mut table = Neighbours::new(1);
        let pose = Pose {
            x: 0.,
            y: 0.,
            yaw: 0.,
        };
        let joints = vec![0.; shape.tree().joint_count()];
        let state = State {
            model,
            model_id: shape.id(),
            cell: 0,
            pose: Pose { x: 3., ..pose },
            horizon_ms: 0,
            joints: joints.clone(),
            plan: joints.clone(),
        };
        let mut message = Message {
            robot: 2,
            seq: 1,
            sent_ns: 0,
            body: Body::State(state),
        };
        table.ping(2, 0);
        table.pong(
            2,
            Exchange {
                ping_sent_ns: 0,
                ping_received_ns: 0,
                pong_sent_ns: 0,
                pong_received_ns: 0,
            },
        );
        fore::twin::ingest(&mut table, &mut ingest, &models, &message, 0).expect("ingest");
        let snapshot = table.snapshot(1_000_000);
        let own = query.planned(&shape, pose, &joints).expect("planned");
        let expected = snapshot.robot_clearance(1, own);
        assert!(matches!(expected, Answer::Measured { neighbour: 2, .. }));
        COUNT.set(Some(0));
        assert_eq!(
            snapshot.robot_clearance(1, None),
            Answer::Untrusted { neighbour: 1 }
        );
        let mut untrusted = snapshot.clone();
        untrusted.seen[0].age_ns = None;
        assert_eq!(
            untrusted.robot_clearance(1, own),
            Answer::Untrusted { neighbour: 2 }
        );
        untrusted.seen[0].age_ns = Some(u64::MAX);
        assert!(matches!(
            untrusted.robot_clearance(1, own),
            Answer::Measured { neighbour: 2, .. }
        ));
        untrusted.seen.clear();
        assert_eq!(untrusted.robot_clearance(1, own), Answer::NoNeighbours);
        drop(untrusted);
        for _ in 0..100 {
            let own = query
                .planned(&shape, pose, &joints)
                .expect("reused planned state");
            assert_eq!(snapshot.robot_clearance(1, own), expected);
            let fresh = table.snapshot(1_000_000);
            assert_eq!(fresh.robot_clearance(1, own), expected);
        }
        assert!(
            query
                .planned(
                    &shape,
                    Pose {
                        x: f32::NAN,
                        ..pose
                    },
                    &joints
                )
                .is_err()
        );
        assert!(query.planned(&shape, pose, &[]).is_err());
        let calls = COUNT.replace(None);
        assert_eq!(calls, Some(0));

        message.seq += 1;
        fore::twin::ingest(&mut table, &mut ingest, &models, &message, 1_000_000)
            .expect("replacement");
        let newer = table.snapshot(1_000_000);
        assert!(table.leave(2, 0, 3));
        COUNT.set(Some(0));
        drop(snapshot);
        drop(newer);
        assert_eq!(COUNT.replace(None), Some(0));
    }
}
