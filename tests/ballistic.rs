use std::sync::Arc;

use fore::ballistic::*;
use fore::bounds::Shape;
use fore::local::Answer;
use fore::twin::ProjectedWork;
use fore::twin::Seen;
use fore::twin::Snapshot;
use fore::twin::TimedPose;
use fore::wire::Body;
use fore::wire::Message;
use fore::wire::Model;
use fore::wire::Pose;

fn sample(y: f32) -> Sample {
    Sample {
        position: [-10., y, 1.],
        velocity: [20., 0., 2.4516625],
        free_until: 2.,
        contact: false,
    }
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2])
}

// Independent fine-step RK4 truth; does not call the production bounded integrator.
fn truth_step(p: &mut [f64; 3], v: &mut [f64; 3], residual: [f64; 3], dt: f64) {
    let rhs = |v: [f64; 3]| {
        let speed = v[0].hypot(v[1]).hypot(v[2]);
        std::array::from_fn::<_, 3, _>(|i| GRAVITY[i] - DRAG_K * speed * v[i] + residual[i])
    };
    let a = rhs(*v);
    let vb = std::array::from_fn(|i| v[i] + dt * a[i] / 2.);
    let b = rhs(vb);
    let vc = std::array::from_fn(|i| v[i] + dt * b[i] / 2.);
    let c = rhs(vc);
    let vd = std::array::from_fn(|i| v[i] + dt * c[i]);
    let d = rhs(vd);
    for i in 0..3 {
        p[i] += dt * (v[i] + 2. * vb[i] + 2. * vc[i] + vd[i]) / 6.;
        v[i] += dt * (a[i] + 2. * b[i] + 2. * c[i] + d[i]) / 6.;
    }
}
#[cfg(feature = "bridge")]
fn truth_at(ball: Sample, t: f64, residual: [f64; 3]) -> Sample {
    let mut p = ball.position.map(f64::from);
    let mut v = ball.velocity.map(f64::from);
    let steps = (t / 0.001).ceil() as usize;
    for _ in 0..steps {
        truth_step(&mut p, &mut v, residual, t / steps as f64);
    }
    Sample {
        position: p.map(|x| x as f32),
        velocity: v.map(|x| x as f32),
        ..ball
    }
}

#[test]
fn analytic_containment_random_acceleration_histories_and_uncertain_ages() {
    let mut seed = 7_u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 11) as f64 / ((1_u64 << 53) as f64) * 2. - 1.
    };
    for _ in 0..500 {
        let ball = sample(random() as f32);
        let mut direction = || {
            let v = [random(), random(), random()];
            let n = v[0].hypot(v[1]).hypot(v[2]).max(1.);
            v.map(|x| x / n)
        };
        let dp = direction().map(|x| x * SIGMA_P);
        let dv = direction().map(|x| x * SIGMA_V);
        let mut p: [f64; 3] = std::array::from_fn(|i| f64::from(ball.position[i]) + dp[i]);
        let mut v: [f64; 3] = std::array::from_fn(|i| f64::from(ball.velocity[i]) + dv[i]);
        for k in 1..=150 {
            let a = direction().map(|x| x * A_MAX);
            truth_step(&mut p, &mut v, a, 0.01);
            let t = k as f64 * 0.01;
            for (lo, hi) in [(t, t), (0., t + 0.02), ((t - 0.01).max(0.), t + 0.02)] {
                let s = ball
                    .sphere(lo, hi)
                    .expect("valid ballistic test fixture or operation");
                assert!(distance(p, s.centre) + RADIUS <= s.radius);
            }
        }
    }
}

#[test]
fn wire_v3_exact_bytes_and_refusals() {
    let shape = shape().expect("embedded ball geometry");
    assert_eq!(
        shape.id(),
        [
            0, 238, 162, 109, 58, 180, 88, 248, 71, 142, 56, 173, 82, 111, 184, 176, 100, 38, 69,
            142, 113, 90, 129, 41, 169, 116, 68, 210, 28, 121, 90, 210
        ]
    );
    let ball = Sample {
        position: [1., 2., 3.],
        velocity: [4., 5., 6.],
        free_until: 1.5,
        contact: true,
    };
    let msg = Message {
        robot: 42,
        seq: 7,
        sent_ns: 123,
        body: Body::State(ball.state(&shape, 1)),
    };
    let bytes = msg
        .encode()
        .expect("valid ballistic test fixture or operation");
    let mut expected = b"FORE\x03\x01\x00\x00".to_vec();
    expected.extend(42_u32.to_le_bytes());
    expected.extend(7_u32.to_le_bytes());
    expected.extend(123_u64.to_le_bytes());
    expected.extend([2, 1, 0, 0]);
    expected.extend(shape.id());
    for x in [1_f32, 2., 0.] {
        expected.extend(x.to_le_bytes());
    }
    expected.extend([0; 4]);
    for x in [1_f32, 2., 3., 4., 5., 6., 1.5] {
        expected.extend(x.to_le_bytes());
    }
    expected.extend([1, 0, 0, 0]);
    assert_eq!(bytes, expected);
    assert_eq!(bytes.len(), 108);
    assert_eq!(
        Message::decode(&bytes).expect("valid ballistic test fixture or operation"),
        msg
    );
    for n in 0..bytes.len() {
        assert!(Message::decode(&bytes[..n]).is_err(), "{n}");
    }
    for (index, value) in [(4, 2), (104, 2), (105, 1), (26, 1), (27, 2)] {
        let mut bad = bytes.clone();
        bad[index] = value;
        assert!(Message::decode(&bad).is_err());
    }
    let mut bad = bytes.clone();
    bad[88..92].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(Message::decode(&bad).is_err());
}

fn snapshot(ball: Sample) -> Snapshot {
    let shape = shape().expect("embedded ball geometry");
    Snapshot {
        at_ns: 0,
        hold_ns: 0,
        unlisted: None,
        seen: [Seen {
            robot: 42,
            seq: 1,
            state: Some(1),
            age_ns: Some(0),
            delay_ns: Some(0),
            geometry: Some(Arc::new(
                shape
                    .positioned_state(&ball.state(&shape, 0))
                    .expect("valid ballistic test fixture or operation"),
            )),
        }]
        .into_iter()
        .collect(),
    }
}
fn human() -> fore::bounds::OwnedState {
    let shape = Shape::load_urdf(
        Model::Rpo,
        std::path::Path::new(fore::bounds::HUMANOID_URDF_PATH),
    )
    .expect("valid ballistic test fixture or operation");
    let joints = shape
        .tree()
        .moving_joints()
        .iter()
        .map(|(_, m)| {
            let (lo, hi) = m.limits_as_f32();
            0_f32.clamp(lo, hi)
        })
        .collect::<Vec<_>>();
    shape
        .positioned(
            Pose {
                x: 0.,
                y: 0.,
                yaw: 0.,
            },
            &joints,
        )
        .expect("valid ballistic test fixture or operation")
}
fn gap(a: Answer) -> f32 {
    match a {
        Answer::Measured { gap_m, .. } => gap_m,
        other => panic!("{other:?}"),
    }
}

#[test]
fn projected_humanoid_impact_wide_flight_budget_and_deadline() {
    let human = human();
    let poses = (0..=75)
        .map(|i| TimedPose {
            offset_ns: i * 20_000_000,
            geometry: &human,
        })
        .collect::<Vec<_>>();
    let mut worst = std::time::Duration::ZERO;
    for y in [0., 4.] {
        let snap = snapshot(sample(y));
        for _ in 0..100 {
            let mut work = ProjectedWork::default();
            let answer = snap.projected_clearance(10, &poses, &mut work);
            assert_eq!(gap(answer) > 0., y != 0.);
            assert_eq!(work.queries, 75);
            assert!(!work.exhausted);
            assert!(work.elapsed < fore::local::QUERY_TIMEOUT);
            worst = worst.max(work.elapsed);
        }
    }
    println!("projected clearance: 200 x 75 intervals, worst {worst:?}");
    let mut snap = snapshot(sample(4.));
    let mut second = snap.seen[0].clone();
    second.robot = 43;
    snap.seen.push(second);
    let mut work = ProjectedWork::default();
    assert!(matches!(
        snap.projected_clearance(10, &poses, &mut work),
        Answer::Untrusted { .. }
    ));
    assert_eq!(work.queries, 128);
    assert!(work.exhausted);
    snap.seen[0].age_ns = None;
    assert!(matches!(
        snap.projected_clearance(10, &poses, &mut work),
        Answer::Untrusted { .. }
    ));
    assert!(matches!(
        snap.projected_clearance(10, &[], &mut work),
        Answer::Untrusted { .. }
    ));
}

#[test]
fn contact_and_expiry_keep_old_packets_conservative() {
    let ball = sample(0.);
    let expired = ball
        .sphere(2., 3.)
        .expect("valid ballistic test fixture or operation");
    assert_eq!(expired.centre, ball.position.map(f64::from));
    assert!(expired.radius >= RADIUS + SIGMA_P + 3. * SPEED_CAP);
    let contact = Sample {
        contact: true,
        ..ball
    };
    assert!(
        contact
            .sphere(0., 0.1)
            .expect("valid ballistic test fixture or operation")
            .radius
            >= RADIUS + SIGMA_P + 4.
    );
    assert!(ball.sphere(0., f64::INFINITY).is_none());
    assert!(ball.sphere(1., 0.).is_none());
}

#[cfg(feature = "bridge")]
#[test]
fn bridge_catches_extra_unmodelled_acceleration() {
    let shape = shape().expect("embedded ball geometry");
    let ball = sample(0.);
    let held = shape
        .positioned_state(&ball.state(&shape, 0))
        .expect("valid ballistic test fixture or operation");
    for acceleration in [0., 0.1, 1.] {
        let truth = truth_at(ball, 0.5, [0., acceleration, 0.]);
        let truth = shape
            .positioned_state(&truth.state(&shape, 0))
            .expect("valid ballistic test fixture or operation");
        let claims = truth
            .claim(&held, 500_000_000, 0.5)
            .expect("valid ballistic test fixture or operation");
        assert_eq!(claims[0].cap.1.metres >= 0., acceleration < 1.);
    }
}

#[cfg(feature = "bridge")]
#[test]
fn world_uses_receiver_cones_and_records_motion_model_failure() {
    use fore::bridge::Event;
    use fore::bridge::scene::Robot;
    use fore::bridge::scene::Scene;
    use fore::bridge::world::World;
    use fore::wire::ViewEntry;
    let shape = shape().expect("embedded ball geometry");
    let scene = Scene {
        models: vec![shape.clone()],
        cells: vec![],
        robots: vec![
            Robot {
                id: 10,
                name: "observer".into(),
                model: Model::GolfBall,
                cell: 0,
            },
            Robot {
                id: 42,
                name: "ball".into(),
                model: Model::GolfBall,
                cell: 0,
            },
        ],
    };
    let ball = sample(0.);
    for (acceleration, violates) in [(0., false), (20., true)] {
        let mut world = World::new(scene.clone(), 0, false);
        world.apply(
            Event::Published {
                robot: 42,
                seq: 1,
                sent_ns: 0,
                state: ball.state(&shape, 0),
            },
            0,
        );
        world.apply(
            Event::View {
                viewer: 10,
                entries: vec![ViewEntry {
                    robot: 42,
                    seq: 1,
                    age_ns: 500_000_000,
                    delay_ns: 0,
                    injected_ns: 0,
                }],
            },
            500_000_000,
        );
        let truth = truth_at(ball, 0.5, [0., acceleration, 0.]);
        world.apply(
            Event::Truth {
                robot: 42,
                sent_ns: 500_000_000,
                state: truth.state(&shape, 0),
            },
            500_000_000,
        );
        let metrics = world.frame(500_000_000).metrics;
        assert_eq!(metrics.checked, 1);
        assert_eq!(metrics.violations > 0, violates);
        assert_eq!(metrics.invalid, 0);
        assert_eq!(metrics.unchecked, 0);
    }
}

#[test]
fn corridor_cannot_skip_a_collision_between_clear_endpoints() {
    let shape = Shape::load_urdf(
        Model::Rpo,
        std::path::Path::new(fore::bounds::HUMANOID_URDF_PATH),
    )
    .expect("valid ballistic test fixture or operation");
    let joints = shape
        .tree()
        .moving_joints()
        .iter()
        .map(|(_, m)| {
            let (lo, hi) = m.limits_as_f32();
            0_f32.clamp(lo, hi)
        })
        .collect::<Vec<_>>();
    let a = shape
        .positioned(
            Pose {
                x: -3.,
                y: 0.,
                yaw: 0.,
            },
            &joints,
        )
        .expect("valid ballistic test fixture or operation");
    let b = shape
        .positioned(
            Pose {
                x: 3.,
                y: 0.,
                yaw: 0.,
            },
            &joints,
        )
        .expect("valid ballistic test fixture or operation");
    let ball = Sample {
        position: [0., 0., 1.],
        velocity: [0., 0., 4.903325],
        free_until: 2.,
        contact: false,
    };
    let snap = snapshot(ball);
    let other = snap.seen[0]
        .geometry
        .as_deref()
        .expect("valid ballistic test fixture or operation");
    assert!(
        a.projected_gap(other, 0., 0.)
            .expect("valid ballistic test fixture or operation")
            > 0.
    );
    assert!(
        b.projected_gap(other, 1., 1.)
            .expect("valid ballistic test fixture or operation")
            > 0.
    );
    let poses = [
        TimedPose {
            offset_ns: 0,
            geometry: &a,
        },
        TimedPose {
            offset_ns: 1_000_000_000,
            geometry: &b,
        },
    ];
    assert!(gap(snap.projected_clearance(10, &poses, &mut ProjectedWork::default())) < 0.);
}

#[test]
fn ballistic_geometry_cannot_be_relabelled_as_a_larger_sphere() {
    assert!(Shape::from_urdf(Model::GolfBall, &URDF.replace("0.021335", "1.0")).is_err());
}

#[cfg(feature = "bridge")]
#[test]
fn independent_drag_truth_is_contained_and_excess_residual_fails() {
    let shape = shape().expect("ball");
    for seed in 0..20 {
        let ball = Sample {
            position: [0., 0., 10.],
            velocity: [13., 0., 7. + seed as f32 * 0.01],
            free_until: 2.,
            contact: false,
        };
        let held = shape
            .positioned_state(&ball.state(&shape, 0))
            .expect("held");
        for extra in [0.1, 1.] {
            let mut failed = false;
            for k in 1..=150 {
                let t = k as f64 * 0.01;
                let actual = truth_at(ball, t, [0., extra, 0.]);
                let truth = shape
                    .positioned_state(&actual.state(&shape, 0))
                    .expect("truth");
                let claims = truth
                    .claim(&held, (t * 1e9).round() as u64, t as f32)
                    .expect("claims");
                failed |= claims[0].cap.1.metres < 0.;
            }
            assert_eq!(failed, extra > A_MAX, "seed={seed} residual={extra}");
        }
    }
}

#[cfg(feature = "bridge")]
#[test]
fn unbounded_belief_does_not_disable_the_ball_cap_check() {
    let shape = shape().expect("embedded ball geometry");
    let ball = sample(0.);
    let held = shape
        .positioned_state(&ball.state(&shape, 0))
        .expect("valid ballistic test fixture or operation");
    let truth = shape
        .positioned_state(
            &Sample {
                position: [100., 100., 100.],
                ..ball
            }
            .state(&shape, 0),
        )
        .expect("valid ballistic test fixture or operation");
    let claims = truth
        .claim(&held, 500_000_000, f32::INFINITY)
        .expect("valid ballistic test fixture or operation");
    assert!(claims[0].cap.1.metres < 0.);
    assert_eq!(claims[0].belief.metres, f64::INFINITY);
}

#[test]
fn wire_ingest_preserves_flight_and_contact_sequence() {
    use fore::bounds::Models;
    use fore::bounds::Workspace;
    use fore::clock::Exchange;
    use fore::twin::Heard;
    use fore::twin::Neighbours;
    use fore::twin::ingest;
    let shape = shape().expect("embedded ball geometry");
    let models = Models::new([shape.clone()]);
    let mut table = Neighbours::new(10);
    let mut workspace = Workspace::default();
    let mut message = Message {
        robot: 42,
        seq: 1,
        sent_ns: 0,
        body: Body::State(sample(0.).state(&shape, 0)),
    };
    let decoded = Message::decode(
        &message
            .encode()
            .expect("valid ballistic test fixture or operation"),
    )
    .expect("valid ballistic test fixture or operation");
    assert_eq!(
        ingest(&mut table, &mut workspace, &models, &decoded, 0)
            .expect("valid ballistic test fixture or operation"),
        Heard::Kept
    );
    table.ping(42, 0);
    table.pong(
        42,
        Exchange {
            ping_sent_ns: 0,
            ping_received_ns: 0,
            pong_sent_ns: 0,
            pong_received_ns: 0,
        },
    );
    let snap = table.snapshot(0);
    let human = human();
    assert!(
        human
            .projected_gap(
                snap.seen[0]
                    .geometry
                    .as_deref()
                    .expect("valid ballistic test fixture or operation"),
                0.5,
                0.5
            )
            .expect("valid ballistic test fixture or operation")
            < 0.
    );
    message.seq = 2;
    message.body = Body::State(
        Sample {
            contact: true,
            ..sample(0.)
        }
        .state(&shape, 0),
    );
    assert_eq!(
        ingest(&mut table, &mut workspace, &models, &message, 0)
            .expect("valid ballistic test fixture or operation"),
        Heard::Kept
    );
    assert_eq!(
        ingest(&mut table, &mut workspace, &models, &decoded, 0)
            .expect("valid ballistic test fixture or operation"),
        Heard::Late
    );
    let snap = table.snapshot(100_000_000);
    assert!(
        snap.seen[0]
            .geometry
            .as_deref()
            .expect("valid ballistic test fixture or operation")
            .capsules(0.1)
            .expect("valid ballistic test fixture or operation")[0]
            .radius
            > 4.
    );
    message.seq = 3;
    if let Body::State(state) = &mut message.body {
        state.model_id[0] ^= 1;
    }
    assert_eq!(
        ingest(&mut table, &mut workspace, &models, &message, 100_000_000)
            .expect("valid ballistic test fixture or operation"),
        Heard::UnknownModel
    );
    assert!(matches!(
        table
            .snapshot(100_000_000)
            .robot_clearance(10, Some(&human)),
        Answer::Untrusted { .. }
    ));
}

#[test]
fn file_and_embedded_ball_identity_agree() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("valid ballistic test fixture or operation")
        .as_nanos();
    let path = std::env::temp_dir().join(format!("fore-ball-{}-{stamp}.urdf", std::process::id()));
    std::fs::write(&path, URDF).expect("valid ballistic test fixture or operation");
    let embedded = shape().expect("valid ballistic test fixture or operation");
    assert_eq!(
        fore::bounds::file_model_id(&path, Model::GolfBall)
            .expect("valid ballistic test fixture or operation"),
        embedded.id()
    );
    assert_eq!(
        Shape::load_urdf(Model::GolfBall, &path)
            .expect("valid ballistic test fixture or operation")
            .id(),
        embedded.id()
    );
    std::fs::remove_file(path).expect("valid ballistic test fixture or operation");
}

#[test]
fn projected_ipc_uses_absolute_time_and_refuses_invalid_paths() {
    use fore::local::Request;
    use fore::local::Waypoint;
    let shape = Shape::load_urdf(
        Model::Rpo,
        std::path::Path::new(fore::bounds::HUMANOID_URDF_PATH),
    )
    .expect("valid ballistic test fixture or operation");
    let joints = vec![0.; shape.tree().joint_count()];
    let pose = Pose {
        x: 0.,
        y: 0.,
        yaw: 0.,
    };
    let state = fore::wire::State {
        model: Model::Rpo,
        model_id: shape.id(),
        cell: 0,
        pose,
        joints: joints.clone(),
        plan: joints.clone(),
        horizon_ms: 0,
        ballistic: None,
        box_event: None,
    };
    let request = Request::new(7, 0, &state)
        .expect("valid ballistic test fixture or operation")
        .project(
            &(0..=60)
                .map(|i| {
                    Waypoint::new(i * 25_000_000, pose, &joints)
                        .expect("valid ballistic test fixture or operation")
                })
                .collect::<Vec<_>>(),
        )
        .expect("valid ballistic test fixture or operation");
    let mut snap = snapshot(sample(4.));
    snap.at_ns = 1_000_000;
    snap.seen[0].age_ns = Some(1_000_000);
    snap.seen.push(Seen {
        robot: 20,
        seq: 1,
        state: Some(1),
        age_ns: Some(1_000_000),
        delay_ns: Some(0),
        geometry: Some(Arc::new(
            shape
                .positioned(Pose { x: 30., ..pose }, &joints)
                .expect("valid ballistic test fixture or operation"),
        )),
    });
    let mut work = ProjectedWork::default();
    let answer = request.projected_clearance(10, &shape, &snap, &mut work);
    assert!(gap(answer) > 0.);
    assert_eq!(work.queries, 120);
    for bad in 0..9 {
        let mut request = request;
        match bad {
            0 => request.waypoint_count = 66,
            1 => request.waypoint_count = 1,
            2 => request.watch = 43,
            3 => request.waypoints[1].offset_ns = 1_000_000,
            4 => request.waypoints[1].pose[0] = 0.1,
            5 => request.waypoints[2].offset_ns = request.waypoints[1].offset_ns,
            6 => request.waypoints[60].offset_ns = 1_500_000_001,
            7 => request.waypoints[2].joints[0] = f32::NAN,
            _ => request.sampled_ns = 2_000_000,
        }
        assert!(
            matches!(
                request.projected_clearance(10, &shape, &snap, &mut work),
                Answer::Untrusted { .. }
            ),
            "case {bad}"
        );
    }

    // The same geometry through the actual transport, including reconstruction in the server.
    let name = format!("fore-projection-{}", std::process::id());
    let mut server =
        fore::local::Server::bind(&name).expect("valid ballistic test fixture or operation");
    let serving = std::thread::spawn(move || {
        for _ in 0..200 {
            server
                .serve_ready_one(|request, _| {
                    (
                        request.projected_clearance(
                            10,
                            &shape,
                            &snap,
                            &mut ProjectedWork::default(),
                        ),
                        true,
                    )
                })
                .expect("valid ballistic test fixture or operation");
        }
    });
    let mut client = fore::local::Client::connect(&name, fore::local::QUERY_TIMEOUT)
        .expect("valid ballistic test fixture or operation");
    let mut worst = std::time::Duration::ZERO;
    for _ in 0..200 {
        let start = std::time::Instant::now();
        let reply = client
            .query(request)
            .expect("valid ballistic test fixture or operation");
        worst = worst.max(start.elapsed());
        assert!(reply.ready);
        assert!(gap(reply.answer) > 0.);
        assert_eq!(reply.sample_seq, 7);
    }
    serving
        .join()
        .expect("valid ballistic test fixture or operation");
    assert!(worst < fore::local::QUERY_TIMEOUT);
    println!(
        "v9 projected IPC: 200 x 60 intervals x 2 neighbours including FK and transport, worst {worst:?}"
    );
}

/// A contact flag cannot retrospectively repair a flight promise already held by a peer.
/// The ordinary speed-cap fallback is deliberately too broad to certify these escapes.
#[test]
fn expired_flight_promise_blocks_chip_shot_escape_horizon() {
    let shape = Shape::load_urdf(
        Model::Rpo,
        std::path::Path::new(fore::bounds::HUMANOID_URDF_PATH),
    )
    .expect("valid ballistic test fixture or operation");
    let joints = vec![0.; shape.tree().joint_count()];
    let snap = snapshot(Sample {
        position: [0., 0., 0.05],
        velocity: [13., 0., 7.],
        // Before the target encounter at 16.5/13 = 1.269 s; also before ground contact.
        free_until: 1.2,
        contact: false,
    });
    for direction in [-1., 0., 1.] {
        let geometry = (0..=60)
            .map(|i| {
                let t = (i as f32 * 0.025 - 0.025).max(0.);
                shape
                    .positioned(
                        Pose {
                            x: 16.5,
                            y: direction * 0.5 * t,
                            yaw: std::f32::consts::PI,
                        },
                        &joints,
                    )
                    .expect("valid ballistic test fixture or operation")
            })
            .collect::<Vec<_>>();
        let poses = geometry
            .iter()
            .enumerate()
            .map(|(i, geometry)| TimedPose {
                offset_ns: i as u64 * 25_000_000,
                geometry,
            })
            .collect::<Vec<_>>();
        let answer = snap.projected_clearance(22, &poses, &mut ProjectedWork::default());
        let gap = gap(answer);
        println!("contact-expiry probe: direction={direction:+}, certified gap={gap:.3} m");
        assert!(gap < -40., "fallback must not grant a dodge: {answer:?}");
    }
}

#[test]
fn passive_ground_bounces_remain_contained_over_twenty_seeds() {
    for seed in 0..20 {
        let ball = Sample {
            position: [0., 0., 1.],
            velocity: [3. + seed as f32 * 0.1, 0., -1.],
            free_until: 0.,
            contact: false,
        }
        .with_passive_contacts_after(0.3)
        .expect("passive ground contract");
        let mut p = ball.position.map(f64::from);
        let mut v = ball.velocity.map(f64::from);
        let mut contacts = 0;
        for k in 1..=1500 {
            let dt = 0.001;
            truth_step(&mut p, &mut v, [-0.1, 0., 0.], dt);
            if p[2] < RADIUS {
                p[2] = RADIUS;
                v[2] = v[2].abs() * (0.4 + seed as f64 * 0.01);
                contacts += 1;
            }
            let t = k as f64 * dt;
            for (lo, hi) in [(t, t), ((t - 0.01).max(0.), t + 0.01), (0., t)] {
                let sphere = ball.sphere(lo, hi).expect("finite bounce envelope");
                assert!(
                    distance(p, sphere.centre) + RADIUS <= sphere.radius,
                    "seed {seed}, t={t}"
                );
            }
        }
        assert!(contacts > 0, "seed {seed} must exercise ground contact");
    }
}

#[cfg(feature = "bridge")]
#[test]
fn bridge_catches_energy_gain_at_contact_before_displacement() {
    let shape = shape().expect("ball geometry");
    // An elastic wall moving at the humanoid cap can launch a resting ball at 2u.
    for (before, after) in [(1., 30.), (0., 2. * fore::model::RPO_WALKING_SPEED as f32)] {
        let ball = Sample {
            position: [0., 0., 1.],
            velocity: [before, 0., 0.],
            free_until: 0.,
            contact: false,
        }
        .with_passive_contacts_after(0.)
        .expect("passive-only environment");
        let held = shape
            .positioned_state(&ball.state(&shape, 0))
            .expect("held ball");
        let truth = shape
            .positioned_state(
                &Sample {
                    velocity: [after, 0., 0.],
                    contact: true,
                    ..ball
                }
                .state(&shape, 0),
            )
            .expect("energy-adding contact");
        let claims = truth.claim(&held, 1_000_000, 0.001).expect("cap query");
        assert!(claims[0].cap.1.metres < 0.);
    }
}

#[test]
fn passive_contract_roundtrips_and_unknown_contact_retains_fallback() {
    let shape = shape().expect("ball geometry");
    for seconds in [0., 0.3, 1.2] {
        let ball = sample(0.)
            .with_passive_contacts_after(seconds)
            .expect("passive contract");
        let message = Message {
            robot: 21,
            seq: 1,
            sent_ns: 0,
            body: Body::State(ball.state(&shape, 0)),
        };
        let bytes = message.encode().expect("encode passive sample");
        assert_eq!(&bytes[100..104], &(-seconds).to_le_bytes());
        let decoded = Message::decode(&bytes).expect("decode passive sample");
        let Body::State(state) = decoded.body else {
            panic!("STATE expected")
        };
        assert!(state.ballistic.expect("ball sample").passive_contacts());
        let unknown = Sample {
            contact: true,
            ..ball
        }
        .sphere(0., 1.)
        .expect("fallback");
        assert!(unknown.radius >= RADIUS + SIGMA_P + SPEED_CAP);
    }
}

#[test]
fn resting_observation_covers_a_later_external_strike() {
    let ball = Sample::resting([0., 0., 0.05]);
    assert!(ball.is_resting());
    assert!(!ball.passive_contacts());
    let sphere = ball.sphere(0., 0.1).expect("resting fallback");
    assert!(sphere.radius >= RADIUS + SIGMA_P + SPEED_CAP * 0.1);
}

#[test]
fn passive_zero_duration_is_distinct_from_unknown_contact_expiry() {
    let unknown = Sample {
        free_until: 0.,
        ..sample(0.)
    };
    let passive = unknown
        .with_passive_contacts_after(0.)
        .expect("passive contract");
    assert_ne!(unknown, passive);
    assert!(
        passive.sphere(100., 100.).is_some(),
        "old passive envelopes need no long flight integration"
    );
    assert!(
        unknown
            .with_passive_contacts_after(-0.)
            .expect("signed zero duration")
            .passive_contacts()
    );
}

#[test]
fn bounded_drag_integration_contains_independent_solution() {
    for speed in [0., 14., 39.] {
        let ball = Sample {
            position: [1., 2., 10.],
            velocity: [speed, 0., 0.],
            free_until: 3.,
            contact: false,
        };
        for t in [0., 0.0099, 0.0101, 0.5, 1.5, 3.] {
            let (p, _, error) = flight(
                ball.position.map(f64::from),
                ball.velocity.map(f64::from),
                t,
            )
            .expect("integration");
            let mut exact = ball.position.map(f64::from);
            let mut v = ball.velocity.map(f64::from);
            let steps = (t / 0.0001_f64).ceil().max(1.) as usize;
            for _ in 0..steps {
                truth_step(&mut exact, &mut v, [0.; 3], t / steps as f64);
            }
            assert!(
                distance(exact, p) <= error,
                "speed={speed} t={t} error={error}"
            );
        }
    }
    assert!(flight([0.; 3], [0.; 3], 100.).is_none());
}

#[test]
fn two_moving_impacts_disprove_one_additive_speed_allowance() {
    let u = 0.5_f64;
    let first = 2. * -u - 10.;
    let second = 2. * u - first;
    let proposed = 10. + (9.80665 + A_MAX) * 0.002 + 2. * u;
    assert_eq!(second, 12.);
    assert!(second > proposed);
}

#[test]
fn receiver_exclusion_keeps_ground_other_bodies_history_and_unknown_contacts() {
    let own = human();
    let poses = (0..=20)
        .map(|i| TimedPose {
            offset_ns: i * 37_500_000,
            geometry: &own,
        })
        .collect::<Vec<_>>();
    let ball = sample(4.)
        .with_passive_contacts_after(0.1)
        .expect("passive");
    let snap = snapshot(ball);
    let mut work = ProjectedWork::default();
    assert!(gap(snap.projected_clearance(10, &poses, &mut work)) < 0.);
    assert!(gap(snap.projected_clearance_above_ground(10, &poses, -100., &mut work)) > 0.);
    assert!(work.queries <= fore::twin::PROJECTED_MAX_QUERIES);
    // Query must not mutate the held belief, even after a successful conditional proof.
    assert!(gap(snap.projected_clearance(10, &poses, &mut work)) < 0.);
    assert!(gap(snap.projected_clearance_above_ground(10, &poses, 2., &mut work)) < 0.);
    let mut expired = snap.clone();
    expired.seen[0].age_ns = Some(200_000_000);
    assert!(gap(expired.projected_clearance_above_ground(10, &poses, -100., &mut work)) < 0.);
    let unknown = snapshot(Sample {
        free_until: 0.1,
        ..ball
    });
    assert!(gap(unknown.projected_clearance_above_ground(10, &poses, -100., &mut work)) < 0.);
    let shape = Shape::load_urdf(
        Model::Rpo,
        std::path::Path::new(fore::bounds::HUMANOID_URDF_PATH),
    )
    .expect("human");
    let body = shape
        .positioned(
            Pose {
                x: -8.,
                y: 4.,
                yaw: 0.,
            },
            &vec![0.; shape.tree().joint_count()],
        )
        .expect("other body");
    let mut obstructed = snap;
    obstructed.seen.push(Seen {
        robot: 20,
        seq: 1,
        state: Some(1),
        age_ns: Some(0),
        delay_ns: Some(0),
        geometry: Some(Arc::new(body)),
    });
    assert!(gap(obstructed.projected_clearance_above_ground(10, &poses, -100., &mut work)) < 0.);
}

#[test]
fn receiver_exclusion_shares_budget_with_clearance_and_refuses_unknown_environment() {
    let own = human();
    let poses = (0..=60)
        .map(|i| TimedPose {
            offset_ns: i * 12_500_000,
            geometry: &own,
        })
        .collect::<Vec<_>>();
    let ball = sample(4.)
        .with_passive_contacts_after(0.1)
        .expect("passive");
    let mut snap = snapshot(ball);
    let shape = Shape::load_urdf(
        Model::Rpo,
        std::path::Path::new(fore::bounds::HUMANOID_URDF_PATH),
    )
    .expect("human");
    let body = shape
        .positioned(
            Pose {
                x: 100.,
                y: 0.,
                yaw: 0.,
            },
            &vec![0.; shape.tree().joint_count()],
        )
        .expect("distant body");
    snap.seen.push(Seen {
        robot: 20,
        seq: 1,
        state: Some(1),
        age_ns: Some(0),
        delay_ns: Some(0),
        geometry: Some(Arc::new(body)),
    });
    let mut work = ProjectedWork::default();
    assert!(matches!(
        snap.projected_clearance_above_ground(10, &poses, -100., &mut work),
        Answer::Untrusted { .. }
    ));
    assert!(work.exhausted);
    assert_eq!(work.queries, fore::twin::PROJECTED_MAX_QUERIES);
    assert!(work.elapsed > std::time::Duration::ZERO);
    for bad in 0..3 {
        let mut unknown = snap.clone();
        let ground = if bad == 0 { f64::NAN } else { -100. };
        if bad == 1 {
            unknown.unlisted = Some(99);
        }
        if bad == 2 {
            unknown.seen[1].age_ns = None;
        }
        assert!(matches!(
            unknown.projected_clearance_above_ground(10, &poses, ground, &mut work),
            Answer::Untrusted { .. }
        ));
    }
}
