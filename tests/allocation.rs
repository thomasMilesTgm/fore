use fore::bounds::Models;
use fore::bounds::Shape;
use fore::bounds::Workspace;
use fore::clock::Exchange;
use fore::local::Answer;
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
            ballistic: None,
            box_event: None,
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
            let (current, plan) = query
                .motion_poses(&shape, pose, &joints, &joints)
                .expect("both poses");
            assert_eq!(fresh.motion_clearance(1, current, plan), expected);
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
