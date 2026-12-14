//! Golf scene with delayed samples and the same absolute-timeline controller as IPC v9.
use std::sync::Arc;

use fore::ballistic::Sample;
use fore::ballistic::{self};
use fore::bounds::OwnedState;
use fore::bridge::Event;
use fore::bridge::scene::Scene;
use fore::dodge::Portion;
use fore::local::Answer;
use fore::local::Request;
use fore::twin::ProjectedWork;
use fore::twin::Seen;
use fore::twin::Snapshot;
use fore::wire::State;
const STEP: u64 = 10_000_000;
#[derive(Clone)]
struct Held {
    seq: u32,
    at: u64,
    state: State,
    geometry: Arc<OwnedState>,
}
struct Delivery {
    to: usize,
    from: usize,
    at: u64,
    held: Held,
}
#[derive(Default, Debug)]
pub struct Report {
    pub struck: Option<u64>,
    pub first_sample: Option<u64>,
    pub moved: Option<u64>,
    pub contact: Option<u64>,
    pub fallen: bool,
    pub miss: f64,
    pub mesh_miss: f64,
    pub queries: u64,
    pub worst: std::time::Duration,
    pub late: u64,
    pub minimum_gap: f32,
}
type Query = Box<dyn FnMut(Request, Snapshot) -> anyhow::Result<(Answer, bool)>>;
pub struct ForeSimulation {
    query: Option<Query>,
    contact_meshes: crate::scene::ContactMeshes,
    pub scene: Scene,
    pub report: Report,
    tick: u64,
    random: u64,
    residual: f64,
    deaf: bool,
    held: [[Option<Held>; 3]; 3],
    deliveries: Vec<Delivery>,
    pose: fore::wire::Pose,
    portion: Option<Portion>,
    ball: Sample,
    fall: Option<f64>,
    hold: [u64; 3],
}
impl ForeSimulation {
    pub fn new(scene: Scene, seed: u64, deaf: bool) -> Self {
        Self {
            query: None,
            contact_meshes: crate::scene::ContactMeshes::new(&scene.models[2], &scene.models[1])
                .expect("scene collision meshes"),
            scene,
            report: Report {
                miss: f64::INFINITY,
                mesh_miss: f64::INFINITY,
                minimum_gap: f32::INFINITY,
                ..Report::default()
            },
            tick: 0,
            random: seed,
            residual: 0.04 * ((seed.wrapping_mul(17) % 41) as f64 / 20. - 1.),
            deaf,
            held: std::array::from_fn(|_| std::array::from_fn(|_| None)),
            deliveries: Vec::new(),
            pose: crate::scene::base(22),
            portion: None,
            ball: Sample::resting(crate::scene::TEE.map(|v| v as f32)),
            fall: None,
            hold: [0; 3],
        }
    }
    pub fn query_with(
        &mut self,
        query: impl FnMut(Request, Snapshot) -> anyhow::Result<(Answer, bool)> + 'static,
    ) {
        self.query = Some(Box::new(query));
    }
    fn random(&mut self) -> u64 {
        self.random = self.random.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.random;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    pub fn next_tick_ns(&self) -> u64 {
        self.tick * STEP
    }
    pub fn set_delay(&mut self, robot: u32, ms: u32) -> bool {
        if !(20..=22).contains(&robot) {
            return false;
        }
        self.hold[(robot - 20) as usize] = u64::from(ms) * 1_000_000;
        true
    }
    fn snapshot(&self, who: usize, now: u64) -> Snapshot {
        Snapshot {
            at_ns: now,
            hold_ns: self.hold[who],
            unlisted: None,
            seen: self.held[who]
                .iter()
                .enumerate()
                .filter_map(|(i, h)| {
                    h.as_ref().map(|h| Seen {
                        robot: 20 + i as u32,
                        seq: h.seq,
                        state: Some(h.seq),
                        age_ns: Some(now - h.at + 2_000_000),
                        delay_ns: Some(20_000_000),
                        geometry: Some(h.geometry.clone()),
                    })
                })
                .collect(),
        }
    }
    pub fn advance(&mut self, now: u64, mut emit: impl FnMut(Event, u64)) -> anyhow::Result<()> {
        while self.next_tick_ns() <= now {
            self.step(&mut emit)?;
            self.tick += 1;
        }
        Ok(())
    }
    fn step(&mut self, emit: &mut impl FnMut(Event, u64)) -> anyhow::Result<()> {
        let now = self.next_tick_ns();
        let t = now as f64 / 1e9;
        if let Some(p) = self.portion.and_then(|p| p.pose(now, 1)) {
            self.pose = p;
        }
        if self.pose.y != 0. {
            self.report.moved.get_or_insert(now);
        }
        let golfer =
            crate::scene::state(&self.scene.models[0], 20, t, crate::scene::base(20), None);
        let target = crate::scene::state(&self.scene.models[2], 22, t, self.pose, self.fall);
        let golfer_geometry = self.scene.models[0].positioned_state(&golfer)?;
        let target_geometry = self.scene.models[2].positioned_state(&target)?;
        if self.report.struck.is_some() && now > self.report.struck.unwrap() {
            // Midpoint truth, with a bounded lateral residual; no cone calculation supplies truth.
            let h = STEP as f64 / 1e9;
            let v = self.ball.velocity.map(f64::from);
            let p = self.ball.position.map(f64::from);
            let residual = self.residual;
            let mut a = ballistic::acceleration(v);
            a[1] += residual;
            let mid = std::array::from_fn(|i| v[i] + a[i] * h / 2.);
            let mut b = ballistic::acceleration(mid);
            b[1] += residual;
            self.ball.position = std::array::from_fn(|i| (p[i] + mid[i] * h) as f32);
            self.ball.velocity = std::array::from_fn(|i| (v[i] + b[i] * h) as f32);
            self.ball.contact = false;
            if f64::from(self.ball.position[2]) <= ballistic::RADIUS {
                self.ball.position[2] = ballistic::RADIUS as f32;
                self.ball.velocity[2] = self.ball.velocity[2].abs() * 0.45;
                self.ball.velocity[0] *= 0.8;
                self.ball.velocity[1] *= 0.8;
                self.ball.contact = true;
            }
        }
        let ball_shape = &self.scene.models[1];
        let mut ball_geometry = ball_shape.positioned_state(&self.ball.state(ball_shape, 0))?;
        ball_geometry = ball_geometry.physical_only();
        if self.report.struck.is_none()
            && t > 0.5
            && crate::scene::head_contact(&self.scene.models[0], &golfer, self.ball)?
            && golfer_geometry
                .gap(&ball_geometry, 0.)
                .is_some_and(|g| g <= 0.)
        {
            self.report.struck = Some(now);
            self.ball.contact = false;
            self.ball.velocity = crate::scene::LAUNCH.map(|v| v as f32);
        }
        if self.report.struck.is_some() {
            let gap = target_geometry
                .projected_gap(&ball_geometry, 0., 0.)
                .ok_or_else(|| anyhow::anyhow!("contact query failed"))?;
            self.report.miss = self.report.miss.min(gap);
            if self.report.mesh_miss > 0. && (self.ball.position[0] - self.pose.x).abs() < 1. {
                self.report.mesh_miss = self
                    .report
                    .mesh_miss
                    .min(self.contact_meshes.gap(&target_geometry, &ball_geometry)?);
            }
            if gap <= 0.
                && self.report.contact.is_none()
                && self
                    .contact_meshes
                    .touches(&target_geometry, &ball_geometry)?
            {
                self.report.contact = Some(now);
                self.fall = Some(t);
                self.ball.contact = true;
                self.ball.velocity = [
                    -self.ball.velocity[0].abs() * 0.2,
                    self.ball.velocity[1] * 0.2,
                    -self.ball.velocity[2].abs() * 0.2,
                ];
            }
        }
        self.report.fallen = self
            .fall
            .is_some_and(|at| t - at >= std::f64::consts::FRAC_PI_2 / 1.5);
        // The IMU publisher makes no contact-free promise from other robots' truth.
        // This matches the distributed plant. Receiver-only exclusion remains available
        // when a future sensor/environment contract supplies a history-covering promise.
        if !self.ball.contact {
            self.ball = self
                .ball
                .with_passive_contacts_after(0.)
                .expect("passive scene");
        }
        ball_geometry = ball_shape.positioned_state(&self.ball.state(ball_shape, 0))?;
        let states = [golfer, self.ball.state(ball_shape, 0), target];
        let geometry = [
            Arc::new(golfer_geometry),
            Arc::new(ball_geometry),
            Arc::new(target_geometry),
        ];
        for (i, state) in states.iter().enumerate() {
            emit(
                Event::Truth {
                    robot: 20 + i as u32,
                    sent_ns: now,
                    state: state.clone(),
                },
                now,
            );
        }
        if self.tick.is_multiple_of(2) {
            for i in 0..3 {
                let seq = (self.tick / 2) as u32;
                emit(
                    Event::Published {
                        robot: 20 + i as u32,
                        seq,
                        sent_ns: now,
                        state: states[i].clone(),
                    },
                    now,
                );
                for j in 0..3 {
                    if i == j || (self.deaf && j == 2 && i == 1) {
                        continue;
                    }
                    let delay = self.random() % 20_000_001
                        + if self.random().is_multiple_of(100) {
                            60_000_000
                        } else {
                            0
                        };
                    self.deliveries.push(Delivery {
                        to: j,
                        from: i,
                        at: now + delay + self.hold[j],
                        held: Held {
                            seq,
                            at: now,
                            state: states[i].clone(),
                            geometry: geometry[i].clone(),
                        },
                    });
                }
            }
        }
        for delivery in self.deliveries.extract_if(.., |d| d.at <= now) {
            let held = &mut self.held[delivery.to][delivery.from];
            if held.as_ref().is_none_or(|h| h.seq < delivery.held.seq) {
                *held = Some(delivery.held);
            }
        }
        if self.tick.is_multiple_of(2) {
            if let Some(ball) = self.held[2][1]
                .as_ref()
                .and_then(|h| h.state.ballistic)
                .filter(|b| !b.contact)
            {
                self.report.first_sample.get_or_insert(now);
                if let Some(direction) = crate::advisory::direction(ball, self.pose) {
                    let request = crate::advisory::request(
                        Request::new(self.tick as u32, now, &states[2])?,
                        direction,
                    )?;
                    let snapshot = self.snapshot(2, now);
                    let mut work = ProjectedWork::default();
                    let started = std::time::Instant::now();
                    let (answer, ready) = if let Some(query) = &mut self.query {
                        query(request, snapshot)?
                    } else {
                        let ready = snapshot.seen.len() == 2;
                        let answer = if ready {
                            request.projected_clearance_in_environment(
                                22,
                                &self.scene.models[2],
                                &snapshot,
                                Some(0.),
                                &mut work,
                            )
                        } else {
                            Answer::Untrusted { neighbour: 20 }
                        };
                        (answer, ready)
                    };
                    let elapsed = started.elapsed();
                    self.report.queries += 1;
                    self.report.worst = self.report.worst.max(elapsed);
                    self.report.late += u64::from(elapsed > fore::local::QUERY_TIMEOUT);
                    if let Answer::Measured { gap_m, .. } = answer {
                        self.report.minimum_gap = self.report.minimum_gap.min(gap_m);
                    }
                    self.portion = Portion::accept(
                        &request,
                        answer,
                        ready,
                        now + elapsed.as_nanos() as u64,
                        1,
                    );
                }
            }
            for i in 0..3 {
                emit(
                    Event::View {
                        viewer: 20 + i as u32,
                        entries: self.snapshot(i, now).view(),
                    },
                    now,
                );
            }
        }
        Ok(())
    }
}

impl fore::bridge::Simulation for ForeSimulation {
    fn advance(
        &mut self,
        now: u64,
        emit: &mut dyn FnMut(fore::bridge::Event, u64),
    ) -> anyhow::Result<()> {
        self.advance(now, emit)
    }
    fn next_tick_ns(&self) -> u64 {
        self.next_tick_ns()
    }
    fn set_delay(&mut self, robot: u32, hold_ms: u32) -> bool {
        self.set_delay(robot, hold_ms)
    }
}
