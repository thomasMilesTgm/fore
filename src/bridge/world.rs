//! What the bridge has heard, the claim check on each ground truth, and the frame for the viewer.
//!
//! Nothing here reads a clock or a socket: every time is an argument, on the bridge's clock.

use std::collections::BTreeMap;
use std::collections::VecDeque;

use crate::bounds;
use crate::bounds::Capsule;
use crate::bridge::Event;
use crate::bridge::check::Margin;
use crate::bridge::frame;
use crate::bridge::frame::MAX_DELAY_MS;
use crate::bridge::frame::millimetres;
use crate::bridge::frame::milliseconds;
use crate::bridge::scene::Scene;
use crate::bridge::scene::model_name;
use crate::clock::seconds_up;
use crate::time::NANOSECONDS_PER_SECOND;
#[cfg(test)]
use crate::wire::AGE_UNBOUNDED;
use crate::wire::DELAY_UNKNOWN;
use crate::wire::State;
use crate::wire::ViewEntry;

/// How many frames the viewer is sent each second.
pub const FRAME_RATE_HZ: u32 = 20;
/// How many of each robot's published states are kept for views to refer to. At 50 a second
/// that is over a second, where a view holds a state for at most the longest injected delay.
pub const KEPT_STATES: usize = 64;
/// A robot whose ground truth or twin is older than this is shown as stale.
pub const STALE_AFTER_NS: u64 = 500_000_000;
/// A view older than this is from a robot that has stopped: it is neither checked nor shown.
pub const VIEW_KEPT_NS: u64 = 1_000_000_000;
/// The largest radius sent to the viewer, in metres. A cone with no age bound has none.
pub const DISPLAY_RADIUS_CAP: f32 = 4.;
/// How many distinct violations are listed for the viewer: the most recent.
pub const KEPT_VIOLATIONS: usize = 12;

const RATE_WINDOW_NS: u64 = NANOSECONDS_PER_SECOND;
// Demo-network assumption, ten times the measured 0.2 ms one-way transit.
pub const TRANSIT_ALLOWANCE_NS: u64 = 2_000_000;
pub const MAX_BOUNDED_AGE_NS: u64 = 10 * NANOSECONDS_PER_SECOND;
const RESTART_DISTANCE: u32 = 50;

fn drift_span(ns: u64) -> u64 {
    let ppm = u128::from(crate::clock::MAX_DRIFT_PPM);
    let scale = 1_000_000_u128;
    (u128::from(ns) * scale)
        .div_ceil(scale - ppm)
        .min(u128::from(u64::MAX)) as u64
}
const NS_PER_MS: f64 = 1e6;
const MS_PER_SECOND: f64 = 1e3;

pub struct World {
    box_event: Option<crate::wire::BoxEvent>,
    scene: Scene,
    models: bounds::Models,
    start_ns: u64,
    /// One for each of the scene's robots, in their order.
    heard: Vec<Heard>,
    tally: Tally,
    coverage: BTreeMap<(u32, u32), PairCoverage>,
    /// At most [`KEPT_VIOLATIONS`].
    violations: Vec<Violated>,
    rate: Rate,
    envelopes: [BTreeMap<(u32, u32), Envelope>; 2],
    interval_start_ns: [u64; 2],
    recording: bool,
}

/// Observed view entries and completed per-link claim checks for (observer, neighbour).
#[derive(Clone, Copy, Debug, Default)]
pub struct PairCoverage {
    pub views: u64,
    pub last_view_ns: u64,
    pub checks: u64,
}

#[derive(Default)]
struct Envelope {
    seq: u32,
    age_ns: u64,
    capsules: Vec<frame::Capsule>,
}

impl Envelope {
    fn include(&mut self, seq: u32, age_ns: u64, capsules: &[frame::Capsule]) {
        if age_ns >= self.age_ns {
            self.seq = seq;
            self.age_ns = age_ns;
            self.capsules = capsules.to_vec();
        }
    }
}

#[derive(Default)]
struct Heard {
    members: std::collections::BTreeMap<u8, u32>,
    departed: std::collections::BTreeMap<u8, u32>,
    truth: Option<Arrived<State>>,
    /// The last [`KEPT_STATES`], oldest first.
    published: VecDeque<Published>,
    view: Option<Arrived<Vec<ViewEntry>>>,
}

struct Arrived<T> {
    at_ns: u64,
    what: T,
}

struct Published {
    seq: u32,
    /// On the robot's clock.
    sent_ns: u64,
    at_ns: u64,
    capsules: Vec<Capsule>,
    geometry: bounds::OwnedState,
}

#[derive(Default)]
struct Tally {
    cap_passed: u64,
    cap_uncertain: u64,
    leaves: u64,
    checked: u64,
    violations: u64,
    belief_violations: u64,
    belief_uncertain: u64,
    belief_passed: u64,
    unchecked: u64,
    /// The smallest margin of any link that can move, or of any link once one is outside, in
    /// metres.
    worst_margin: Option<f64>,
    invalid: u64,
    unknown_model: u64,
}

/// One link tested against one neighbor's cone.
struct Checked {
    viewer: u32,
    robot: u32,
    link: usize,
    /// Whether the link's capsule grows with age.
    moves: bool,
}

struct Violated {
    viewer: u32,
    robot: u32,
    link: usize,
    count: u64,
    /// How far outside, in metres.
    worst: f64,
    last_ns: u64,
}

#[derive(Default)]
struct Rate {
    window_start_ns: u64,
    in_window: u32,
    last_window: u32,
}

impl Rate {
    /// Closes every window that has ended by `now_ns`.
    fn roll(&mut self, now_ns: u64) {
        let ended = now_ns.saturating_sub(self.window_start_ns) / RATE_WINDOW_NS;
        if ended > 0 {
            self.last_window = match ended {
                1 => self.in_window,
                _ => 0,
            };
            self.in_window = 0;
            self.window_start_ns += ended * RATE_WINDOW_NS;
        }
    }
}

impl World {
    pub fn new(scene: Scene, start_ns: u64, recording: bool) -> Self {
        Self {
            heard: scene.robots.iter().map(|_| Heard::default()).collect(),
            models: bounds::Models::new(scene.models.clone()),
            scene,
            box_event: None,
            start_ns,
            tally: Tally::default(),
            coverage: BTreeMap::new(),
            envelopes: Default::default(),
            interval_start_ns: [start_ns; 2],
            recording,
            violations: Vec::new(),
            rate: Rate {
                window_start_ns: start_ns,
                ..Rate::default()
            },
        }
    }

    pub fn coverage(&self) -> &BTreeMap<(u32, u32), PairCoverage> {
        &self.coverage
    }

    pub fn unknown_model(&self) -> u64 {
        self.tally.unknown_model
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Takes in one event that arrived at `now_ns`. A ground truth is checked against every
    /// other robot's view of that robot.
    pub fn apply(&mut self, event: Event, now_ns: u64) {
        if let Event::View { viewer, .. } = &event {
            self.observe_view(*viewer, now_ns);
        }
        self.rate.roll(now_ns);
        self.rate.in_window += 1;
        if let Event::Truth { robot, state, .. } | Event::Published { robot, state, .. } = &event
            && self.models.get(&state.model_id).is_none()
        {
            self.tally.unknown_model += 1;
            if let Some(index) = self.scene.robot_index(*robot) {
                self.heard[index] = Heard::default();
            }
            return;
        }
        let failed_membership = match &event {
            Event::Published {
                robot, seq, state, ..
            } => Some((*robot, state.cell, *seq)),
            _ => None,
        };
        let state_robot = match &event {
            Event::Truth { robot, .. } | Event::Published { robot, .. } => Some(*robot),
            _ => None,
        };
        let accepted = match event {
            Event::Truth {
                robot,
                sent_ns,
                state,
            } => self.truth(robot, sent_ns, state, now_ns),
            Event::Published {
                robot,
                seq,
                sent_ns,
                state,
            } => self.published(robot, seq, sent_ns, state, now_ns),
            Event::View { viewer, entries } => self.scene.robot_index(viewer).map(|index| {
                for entry in &entries {
                    let pair = self.coverage.entry((viewer, entry.robot)).or_default();
                    pair.views += 1;
                    pair.last_view_ns = now_ns;
                }
                self.heard[index].view = Some(Arrived {
                    at_ns: now_ns,
                    what: entries,
                });
            }),
            Event::Leave { robot, cell, seq } => self.scene.robot_index(robot).map(|index| {
                self.tally.leaves += 1;
                let heard = &mut self.heard[index];
                heard
                    .departed
                    .entry(cell)
                    .and_modify(|last| *last = (*last).max(seq))
                    .or_insert(seq);
                let members = &mut heard.members;
                if members.get(&cell).is_some_and(|last| seq >= *last) {
                    members.remove(&cell);
                }
                // A view reports what its daemon actually received. Only that daemon's next
                // view can establish whether it received this LEAVE too.
            }),
            Event::Invalid => None,
        };
        if accepted.is_none() {
            if let Some(index) = state_robot.and_then(|robot| self.scene.robot_index(robot)) {
                self.heard[index].truth = None;
                self.heard[index].published.clear();
            }
            if let Some((robot, cell, seq)) = failed_membership
                && let Some(index) = self.scene.robot_index(robot)
            {
                self.heard[index].members.insert(cell, seq);
            }
            self.tally.invalid += 1;
        }
    }

    /// `None` for a truth that cannot be used: from a robot or of a model the scene does not
    /// have, or with joints its model cannot take.
    fn truth(&mut self, robot: u32, sent_ns: u64, state: State, now_ns: u64) -> Option<()> {
        let index = self.scene.robot_index(robot)?;
        let geometry = self.models.get(&state.model_id).filter(|geometry| {
            geometry.model == self.scene.robots[index].model && geometry.model == state.model
        })?;
        let positioned = geometry.positioned_state(&state).ok()?;

        let views = self.heard.iter().zip(&self.scene.robots);
        let checks = views
            .filter(|(_, viewer)| viewer.id != robot)
            .filter_map(|(heard, viewer)| {
                let view = heard
                    .view
                    .as_ref()
                    .filter(|view| now_ns.saturating_sub(view.at_ns) <= VIEW_KEPT_NS)?;
                let entry = view.what.iter().find(|entry| entry.robot == robot)?;
                // A truth sampled before the held state says nothing about where the robot
                // went after it.
                let held = self.heard[index]
                    .state(entry.seq)
                    .filter(|held| held.sent_ns <= sent_ns);
                let age_ns = entry
                    .age_ns
                    .saturating_add(drift_span(now_ns.saturating_sub(view.at_ns)));
                let margins = held.and_then(|held| {
                    let claims = positioned
                        .claim(&held.geometry, sent_ns - held.sent_ns, seconds_up(age_ns))
                        .ok()?;
                    Some(
                        claims
                            .into_iter()
                            .map(|claim| {
                                let allowance = claim.speed * TRANSIT_ALLOWANCE_NS as f64
                                    / NANOSECONDS_PER_SECOND as f64;
                                (
                                    claim.cap,
                                    claim.speed > 0.,
                                    (age_ns <= MAX_BOUNDED_AGE_NS)
                                        .then_some((claim.belief.metres, allowance)),
                                )
                            })
                            .collect::<Vec<_>>(),
                    )
                });
                Some((viewer.id, margins))
            })
            .collect::<Vec<_>>();
        checks.into_iter().for_each(|(viewer, margins)| {
            let Some(margins) = margins else {
                self.tally.unchecked += 1;
                return;
            };
            self.coverage.entry((viewer, robot)).or_default().checks += margins.len() as u64;
            margins
                .into_iter()
                .enumerate()
                .for_each(|(link, ((lower, upper), moves, belief))| {
                    let link = Checked {
                        viewer,
                        robot,
                        link,
                        moves,
                    };
                    if lower.metres >= 0. {
                        self.tally.cap_passed += 1;
                    } else if upper.metres >= 0. {
                        self.tally.cap_uncertain += 1;
                    }
                    self.count(link, upper, now_ns);
                    if let Some((margin, allowance)) = belief {
                        if margin < -allowance {
                            self.tally.belief_violations += 1;
                        } else if margin >= allowance {
                            self.tally.belief_passed += 1;
                        } else {
                            self.tally.belief_uncertain += 1;
                        }
                    }
                });
        });

        if let Some(event) = state.box_event
            && event.owner == robot
            && event.check().is_ok()
            && event.newer_than(self.box_event.as_ref())
        {
            self.box_event = Some(event);
        }
        self.heard[index].truth = Some(Arrived {
            at_ns: now_ns,
            what: state,
        });
        Some(())
    }

    fn count(&mut self, checked: Checked, margin: Margin, now_ns: u64) {
        let Checked {
            viewer,
            robot,
            link,
            moves,
        } = checked;
        let tally = &mut self.tally;
        tally.checked += 1;
        // A link that cannot move sits exactly in its capsule, which says nothing.
        if moves || margin.metres < 0. {
            tally.worst_margin = Some(
                tally
                    .worst_margin
                    .map_or(margin.metres, |worst| worst.min(margin.metres)),
            );
        }
        if margin.metres >= 0. {
            return;
        }
        tally.violations += 1;
        let same = self
            .violations
            .iter_mut()
            .find(|kept| (kept.viewer, kept.robot, kept.link) == (viewer, robot, link));
        match same {
            Some(kept) => {
                kept.count += 1;
                kept.worst = kept.worst.max(-margin.metres);
                kept.last_ns = now_ns;
            }
            None => {
                let oldest = (0..self.violations.len())
                    .min_by_key(|&at| self.violations[at].last_ns)
                    .filter(|_| self.violations.len() == KEPT_VIOLATIONS);
                if let Some(oldest) = oldest {
                    self.violations.swap_remove(oldest);
                }
                self.violations.push(Violated {
                    viewer,
                    robot,
                    link,
                    count: 1,
                    worst: -margin.metres,
                    last_ns: now_ns,
                });
            }
        }
    }

    fn published(
        &mut self,
        robot: u32,
        seq: u32,
        sent_ns: u64,
        state: State,
        now_ns: u64,
    ) -> Option<()> {
        let index = self.scene.robot_index(robot)?;
        if state.model != self.scene.robots[index].model {
            return None;
        }
        let geometry = self.models.get(&state.model_id)?;
        if geometry.model != state.model {
            return None;
        }
        let geometry = geometry.positioned_state(&state).ok()?;
        let capsules = geometry.capsules(0.).ok()?;
        let heard = &mut self.heard[index];
        if heard
            .published
            .back()
            .is_some_and(|last| last.seq.saturating_sub(seq) > RESTART_DISTANCE)
        {
            heard.members.clear();
            heard.departed.clear();
        }
        if heard
            .departed
            .get(&state.cell)
            .is_some_and(|last| seq <= *last)
        {
            return Some(());
        }
        heard
            .members
            .entry(state.cell)
            .and_modify(|last| *last = (*last).max(seq))
            .or_insert(seq);
        let published = &mut heard.published;
        if let Some(latest) = published.back()
            && seq <= latest.seq
        {
            if latest.seq - seq > RESTART_DISTANCE {
                published.clear();
            } else {
                return Some(());
            }
        }
        if published.len() == KEPT_STATES {
            published.pop_front();
        }
        published.push_back(Published {
            seq,
            sent_ns,
            at_ns: now_ns,
            capsules,
            geometry,
        });
        Some(())
    }

    /// What the viewer is told on connecting.
    pub fn hello(
        &self,
        simulated: bool,
        fault: Option<u32>,
    ) -> Result<frame::Hello, crate::environment::EnvironmentError> {
        let models = self.scene.models.iter().map(|geometry| {
            let tree = &geometry.tree;
            let names = frame::Model {
                joints: joint_names(tree),
                links: geometry.link_names(),
            };
            (model_name(geometry.model), names)
        });
        let robots = self.scene.robots.iter().map(|robot| frame::Robot {
            id: robot.id,
            name: robot.name.clone(),
            model: model_name(robot.model),
            cell: robot.cell,
        });
        Ok(frame::Hello {
            hello: frame::Scene {
                fixtures: if self
                    .scene
                    .geometry(crate::wire::Model::RebotArm)
                    .is_some_and(|g| g.base_height == crate::model::JOBS_PLATFORM_HEIGHT)
                {
                    crate::environment::fixtures()?
                } else {
                    Vec::new()
                },
                claim_check: "golf_displacement",
                models: models.collect(),
                robots: robots.collect(),
                cells: self.scene.cells.clone(),
                rate_hz: FRAME_RATE_HZ,
                max_delay_ms: MAX_DELAY_MS,
                simulated,
                fault,
            },
        })
    }

    fn observe_view(&mut self, viewer: u32, now_ns: u64) {
        let Some(index) = self.scene.robot_index(viewer) else {
            return;
        };
        let Some(view) = &self.heard[index].view else {
            return;
        };
        let elapsed = now_ns.saturating_sub(view.at_ns).min(VIEW_KEPT_NS);
        for entry in &view.what {
            let Some(index) = self.scene.robot_index(entry.robot) else {
                continue;
            };
            let age_ns = entry.age_ns.saturating_add(drift_span(elapsed));
            let age = if age_ns <= MAX_BOUNDED_AGE_NS {
                seconds_up(age_ns)
            } else {
                f32::INFINITY
            };
            let capsules = self.heard[index]
                .state(entry.seq)
                .and_then(|held| held.geometry.capsules(age).ok())
                .unwrap_or_default()
                .iter()
                .map(|capsule| frame::Capsule {
                    a: capsule.a,
                    b: capsule.b,
                    radius: capsule.radius.min(DISPLAY_RADIUS_CAP),
                    speed: None,
                })
                .collect::<Vec<_>>();
            self.envelopes
                .iter_mut()
                .take(if self.recording { 2 } else { 1 })
                .zip(self.interval_start_ns)
                .for_each(|(envelopes, start)| {
                    if view.at_ns.saturating_add(VIEW_KEPT_NS) < start {
                        return;
                    }
                    envelopes
                        .entry((viewer, entry.robot))
                        .or_default()
                        .include(entry.seq, age_ns, &capsules);
                });
        }
    }

    /// Replaces a live frame's display envelope with the interval since the previous recording.
    /// Pass the live frame just built at `now_ns`.
    pub fn recording_envelope(&mut self, now_ns: u64, frame: &mut frame::Frame) {
        let envelopes = std::mem::take(&mut self.envelopes[1]);
        self.interval_start_ns[1] = now_ns;
        frame.views.iter_mut().for_each(|view| {
            view.neighbors.iter_mut().for_each(|neighbor| {
                if let Some(envelope) = envelopes.get(&(view.viewer, neighbor.id)) {
                    neighbor.envelope_seq = envelope.seq;
                    neighbor.bounded = envelope.age_ns <= MAX_BOUNDED_AGE_NS;
                    neighbor.envelope_age_ms =
                        neighbor.bounded.then(|| milliseconds(envelope.age_ns));
                    if self
                        .scene
                        .robot_index(neighbor.id)
                        .is_some_and(|index| self.heard[index].state(neighbor.seq).is_some())
                    {
                        neighbor.capsules = envelope.capsules.clone();
                    }
                }
            });
        });
    }

    /// Closes the interval since the previous live frame.
    pub fn frame(&mut self, now_ns: u64) -> frame::Frame {
        for index in 0..self.scene.robots.len() {
            self.observe_view(self.scene.robots[index].id, now_ns);
        }
        let envelopes = std::mem::take(&mut self.envelopes[0]);
        self.interval_start_ns[0] = now_ns;
        self.rate.roll(now_ns);
        let seconds =
            |ns: u64| (ns.saturating_sub(self.start_ns) as f64 / NS_PER_MS).round() / MS_PER_SECOND;
        let robots = || self.scene.robots.iter().zip(&self.heard);
        let fresh = |at_ns: u64, limit_ns: u64| now_ns.saturating_sub(at_ns) <= limit_ns;

        let truth = robots().filter_map(|(robot, heard)| {
            let truth = heard.truth.as_ref()?;
            let geometry = self.scene.geometry(robot.model)?;
            let state = &truth.what;
            Some(frame::Truth {
                id: robot.id,
                name: robot.name.clone(),
                model: model_name(robot.model),
                cell: crate::cells::cell_at(&self.scene.cells, state.pose).unwrap_or(state.cell),
                members: heard.members.keys().copied().collect(),
                status: match fresh(truth.at_ns, STALE_AFTER_NS) {
                    true => frame::Status::Live,
                    false => frame::Status::Stale,
                },
                pose: frame::Pose {
                    x: state.pose.x,
                    y: state.pose.y,
                    z: state
                        .ballistic
                        .map_or(geometry.base_height, |ball| ball.position[2]),
                    yaw: state.pose.yaw,
                },
                joints: frame::Joints(
                    joint_names(&geometry.tree)
                        .into_iter()
                        .zip(state.joints.iter().copied())
                        .collect(),
                ),
            })
        });

        let twins = robots().filter_map(|(robot, heard)| {
            let latest = heard
                .published
                .back()
                .filter(|latest| fresh(latest.at_ns, STALE_AFTER_NS))?;
            Some(frame::Twin {
                id: robot.id,
                seq: latest.seq,
                capsules: latest
                    .capsules
                    .iter()
                    .map(|capsule| frame::Capsule {
                        a: capsule.a,
                        b: capsule.b,
                        radius: capsule.radius.min(DISPLAY_RADIUS_CAP),
                        speed: Some(capsule.speed),
                    })
                    .collect(),
            })
        });

        let views = robots().filter_map(|(viewer, heard)| {
            let view = heard
                .view
                .as_ref()
                .filter(|view| fresh(view.at_ns, VIEW_KEPT_NS))?;
            let own = heard.published.back();
            let since_ns = drift_span(now_ns.saturating_sub(view.at_ns));
            let neighbors = view.what.iter().filter_map(|entry| {
                let held = self.heard[self.scene.robot_index(entry.robot)?].state(entry.seq);
                let age_ns = entry.age_ns.saturating_add(since_ns);
                let bounded = age_ns <= MAX_BOUNDED_AGE_NS;
                let age = match bounded {
                    true => seconds_up(age_ns),
                    false => f32::INFINITY,
                };
                let gap = own
                    .zip(held)
                    .filter(|_| bounded)
                    .and_then(|(own, held)| own.geometry.gap(&held.geometry, age));
                let envelope = envelopes.get(&(viewer.id, entry.robot));
                let envelope_age = envelope.map_or(age_ns, |envelope| envelope.age_ns);
                let advisory_arc = if viewer.id == 22 && bounded {
                    held.and_then(|held| held.geometry.ballistic)
                        .filter(|ball| !ball.contact)
                        .map(|ball| {
                            (0..=60)
                                .filter_map(|i| {
                                    crate::ballistic::flight(
                                        ball.position.map(f64::from),
                                        ball.velocity.map(f64::from),
                                        i as f64 * 0.025,
                                    )
                                    .map(|(p, _, _)| p.map(|v| v as f32))
                                })
                                .take_while(|p| p[2] >= 0.)
                                .collect()
                        })
                } else {
                    None
                };
                Some(frame::Neighbor {
                    advisory_arc,
                    id: entry.robot,
                    seq: entry.seq,
                    bounded: envelope_age <= MAX_BOUNDED_AGE_NS,
                    envelope_seq: envelope.map_or(entry.seq, |envelope| envelope.seq),
                    envelope_age_ms: (envelope_age <= MAX_BOUNDED_AGE_NS)
                        .then(|| milliseconds(envelope_age)),
                    age_ms: bounded.then(|| milliseconds(age_ns)),
                    delay_ms: (entry.delay_ns != DELAY_UNKNOWN)
                        .then(|| milliseconds(u64::from(entry.delay_ns))),
                    injected_ms: milliseconds(u64::from(entry.injected_ns)),
                    gap_mm: gap.and_then(|gap| millimetres(f64::from(gap))),
                    capsules: held.map_or_else(Vec::new, |_| {
                        envelope.map_or_else(Vec::new, |envelope| envelope.capsules.clone())
                    }),
                })
            });
            Some(frame::View {
                viewer: viewer.id,
                neighbors: neighbors.collect(),
            })
        });

        let mut latest_first = self.violations.iter().collect::<Vec<_>>();
        latest_first.sort_by_key(|violated| std::cmp::Reverse(violated.last_ns));
        let violations = latest_first.into_iter().filter_map(|violated| {
            let robot = &self.scene.robots[self.scene.robot_index(violated.robot)?];
            let names = self.scene.geometry(robot.model)?.link_names();
            Some(frame::Violation {
                viewer: violated.viewer,
                robot: violated.robot,
                link: names.get(violated.link)?.clone(),
                count: violated.count,
                worst_mm: millimetres(violated.worst)?,
                last_t: seconds(violated.last_ns),
            })
        });

        frame::Frame {
            box_event: self.box_event,
            t: seconds(now_ns),
            truth: truth.collect(),
            twins: twins.collect(),
            views: views.collect(),
            metrics: frame::Metrics {
                cap_passed: self.tally.cap_passed,
                cap_uncertain: self.tally.cap_uncertain,
                leaves: self.tally.leaves,
                belief_violations: self.tally.belief_violations,
                belief_uncertain: self.tally.belief_uncertain,
                belief_passed: self.tally.belief_passed,
                dropped: 0,
                checked: self.tally.checked,
                violations: self.tally.violations,
                unchecked: self.tally.unchecked,
                worst_margin_mm: self
                    .tally
                    .worst_margin
                    .map(|metres| metres * frame::MM_PER_M)
                    .filter(|millimetres| millimetres.is_finite()),
                messages_per_s: self.rate.last_window,
                invalid: self.tally.invalid,
            },
            violations: violations.collect(),
        }
    }
}

impl Heard {
    /// The most recent published state with this `seq`, if it is still kept.
    fn state(&self, seq: u32) -> Option<&Published> {
        self.published.iter().rev().find(|kept| kept.seq == seq)
    }
}

fn joint_names(tree: &crate::joints::Tree) -> Vec<String> {
    tree.moving_joints()
        .into_iter()
        .map(|(joint, _)| joint.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::scene::fixtures::two_spinners;
    use crate::wire::Model;
    use crate::wire::Pose;

    #[test]
    fn cargo_comes_only_from_newest_authoritative_truth() {
        use crate::wire::BoxEvent;
        use crate::wire::BoxPhase;
        let mut world = World::new(two_spinners(), 0, false);
        let event = BoxEvent {
            seq: 2,
            owner: 1,
            phase: BoxPhase::Pick,
            cell: 0,
            position: [0., 0., 0.86],
        };
        let sample = |box_event| State {
            ballistic: None,
            box_event: Some(box_event),
            ..state(0., 0.)
        };
        world.apply(
            Event::Published {
                robot: 1,
                seq: 1,
                sent_ns: 0,
                state: sample(event),
            },
            0,
        );
        assert!(world.frame(0).box_event.is_none());
        world.apply(
            Event::Truth {
                robot: 1,
                sent_ns: 0,
                state: sample(event),
            },
            0,
        );
        assert_eq!(world.frame(0).box_event, Some(event));
        for invalid in [
            BoxEvent { seq: 1, ..event },
            BoxEvent {
                seq: 3,
                owner: 2,
                ..event
            },
        ] {
            world.apply(
                Event::Truth {
                    robot: 1,
                    sent_ns: 1,
                    state: sample(invalid),
                },
                1,
            );
            assert_eq!(world.frame(1).box_event, Some(event));
        }
        let next = BoxEvent {
            seq: 3,
            position: [0.1, 0., 0.86],
            ..event
        };
        world.apply(
            Event::Truth {
                robot: 1,
                sent_ns: 2,
                state: sample(next),
            },
            2,
        );
        assert_eq!(world.frame(2).box_event, Some(next));
    }

    const MS: u64 = 1_000_000;

    /// A spinner's state with its base at `x` and `y` and its arm along X.
    fn state(x: f32, y: f32) -> State {
        State {
            ballistic: None,
            box_event: None,
            model: Model::RebotArm,
            cell: 0,
            pose: Pose { x, y, yaw: 0. },
            horizon_ms: 0,
            joints: vec![0.],
            plan: vec![0.],
            model_id: two_spinners().models[0].model_id,
        }
    }

    fn published(robot: u32, seq: u32, sent_ns: u64) -> Event {
        let x = if robot == 1 { 0. } else { 3. };
        Event::Published {
            robot,
            seq,
            sent_ns,
            state: state(x, 0.),
        }
    }

    fn truth(robot: u32, sent_ns: u64, y: f32) -> Event {
        let x = if robot == 1 { 0. } else { 3. };
        Event::Truth {
            robot,
            sent_ns,
            state: state(x, y),
        }
    }

    /// Robot 1 holding robot 2's state `seq`, taking it to be `age_ns` old.
    fn view(seq: u32, age_ns: u64) -> Event {
        Event::View {
            viewer: 1,
            entries: vec![ViewEntry {
                robot: 2,
                seq,
                age_ns,
                delay_ns: 500_000,
                injected_ns: 0,
            }],
        }
    }

    /// Both robots published, and robot 1 holds robot 2's state 7 with an age that is 1/64 s
    /// at 30 ms and 1/32 s at 45.625 ms.
    fn synthetic_world() -> World {
        let mut world = World::new(two_spinners(), 0, false);
        world.apply(published(1, 3, 9 * MS), 10 * MS);
        world.apply(published(2, 7, 9 * MS), 10 * MS);
        world.apply(view(7, 5_625_000), 20 * MS);
        world
    }

    #[test]
    fn unknown_neighbors_do_not_accumulate_without_recording() {
        let mut world = World::new(two_spinners(), 0, false);
        world.apply(view(0, 2 * MS), 0);
        for robot in 3..100_003 {
            world.apply(
                Event::View {
                    viewer: 1,
                    entries: vec![ViewEntry {
                        robot,
                        seq: 0,
                        age_ns: 2 * MS,
                        delay_ns: 0,
                        injected_ns: 0,
                    }],
                },
                0,
            );
        }
        assert_eq!(world.envelopes[0].len(), 1);
        assert_eq!(world.envelopes[1].len(), 0);
        let frame = world.frame(0);
        assert_eq!(frame.views[0].neighbors.len(), 0);
        assert_eq!(world.envelopes[0].len(), 0);
        assert_eq!(world.envelopes[1].len(), 0);
    }

    #[test]
    fn both_envelopes_omit_departed_neighbors_and_restart_after_rejoin() {
        for recording in [false, true] {
            let mut world = World::new(two_spinners(), 0, recording);
            world.apply(published(2, 0, 0), 0);
            world.apply(view(0, 100 * MS), 0);
            world.apply(
                Event::View {
                    viewer: 1,
                    entries: vec![],
                },
                10 * MS,
            );
            let mut frame = world.frame(20 * MS);
            if recording {
                world.recording_envelope(20 * MS, &mut frame);
            }
            assert_eq!(frame.views[0].neighbors.len(), 0);
            assert_eq!(world.envelopes[0].len(), 0);
            assert_eq!(world.envelopes[1].len(), 0);
            world.apply(view(0, 2 * MS), 30 * MS);
            let mut frame = world.frame(40 * MS);
            if recording {
                world.recording_envelope(40 * MS, &mut frame);
            }
            let neighbor = &frame.views[0].neighbors[0];
            assert_eq!(neighbor.envelope_age_ms, Some(12.002));
            assert_eq!(neighbor.envelope_seq, 0);
            assert_eq!(neighbor.capsules.len(), 2);
        }
    }

    #[test]
    fn both_envelopes_follow_sequence_wrap_and_restart() {
        for recording in [false, true] {
            for previous in [u32::MAX, 100] {
                let mut world = World::new(two_spinners(), 0, recording);
                world.apply(published(2, previous, 0), 0);
                world.apply(view(previous, 100 * MS), 0);
                world.apply(view(0, 2 * MS), 10 * MS);
                world.apply(published(2, 0, 10 * MS), 10 * MS);
                let mut frame = world.frame(20 * MS);
                if recording {
                    world.recording_envelope(20 * MS, &mut frame);
                }
                let neighbor = &frame.views[0].neighbors[0];
                assert_eq!(neighbor.seq, 0);
                assert_eq!(neighbor.envelope_seq, previous);
                assert_eq!(neighbor.envelope_age_ms, Some(110.002));
                assert_eq!(neighbor.capsules.len(), 2);
                let mut frame = world.frame(30 * MS);
                if recording {
                    world.recording_envelope(30 * MS, &mut frame);
                }
                let neighbor = &frame.views[0].neighbors[0];
                assert_eq!(neighbor.envelope_seq, 0);
                assert_eq!(neighbor.envelope_age_ms, Some(22.004));
                assert_eq!(neighbor.capsules.len(), 2);
            }
        }
    }

    #[test]
    fn both_envelopes_recover_geometry_after_a_missing_peak_state() {
        for recording in [false, true] {
            let mut world = World::new(two_spinners(), 0, recording);
            world.apply(view(0, 100 * MS), 0);
            world.apply(view(1, 2 * MS), 10 * MS);
            world.apply(published(2, 1, 10 * MS), 10 * MS);
            let mut frame = world.frame(20 * MS);
            if recording {
                world.recording_envelope(20 * MS, &mut frame);
            }
            let neighbor = &frame.views[0].neighbors[0];
            assert_eq!(neighbor.seq, 1);
            assert_eq!(neighbor.envelope_seq, 0);
            assert_eq!(neighbor.envelope_age_ms, Some(110.002));
            assert_eq!(neighbor.capsules.len(), 0);
            let mut frame = world.frame(30 * MS);
            if recording {
                world.recording_envelope(30 * MS, &mut frame);
            }
            let neighbor = &frame.views[0].neighbors[0];
            assert_eq!(neighbor.envelope_seq, 1);
            assert_eq!(neighbor.envelope_age_ms, Some(22.004));
            assert_eq!(neighbor.capsules.len(), 2);
        }
    }

    #[test]
    fn sawtooth_envelope_is_exact_at_20_50_and_100_ms() {
        for period_ms in [20, 50, 100] {
            let mut world = World::new(two_spinners(), 0, false);
            world.apply(published(2, 0, 0), 0);
            world.apply(view(0, 2 * MS), 0);
            world.frame(5 * MS);
            let mut peaks = Vec::new();
            for ms in 6..=305 {
                if ms % 20 == 0 {
                    world.apply(view(0, 2 * MS), ms * MS);
                }
                if (ms - 5) % period_ms == 0 {
                    let frame = world.frame(ms * MS);
                    let neighbor = &frame.views[0].neighbors[0];
                    peaks.push(neighbor.envelope_age_ms);
                    let elapsed_ms = ms % 20;
                    assert_eq!(
                        neighbor.age_ms,
                        Some(milliseconds(2 * MS + drift_span(elapsed_ms * MS)))
                    );
                }
            }
            assert_eq!(peaks, vec![Some(22.004); (300 / period_ms) as usize]);
        }
    }

    #[test]
    fn live_and_recorded_intervals_reset_independently() {
        let mut world = World::new(two_spinners(), 0, true);
        world.apply(published(2, 0, 0), 0);
        world.apply(view(0, 100 * MS), 0);
        let mut frame = world.frame(0);
        world.recording_envelope(0, &mut frame);
        world.apply(view(0, 2 * MS), 10 * MS);
        assert_eq!(
            world.frame(20 * MS).views[0].neighbors[0].envelope_age_ms,
            Some(110.002)
        );
        world.apply(view(0, 2 * MS), 30 * MS);
        let mut frame = world.frame(40 * MS);
        assert_eq!(frame.views[0].neighbors[0].envelope_age_ms, Some(22.004));
        world.recording_envelope(40 * MS, &mut frame);
        assert_eq!(frame.views[0].neighbors[0].envelope_age_ms, Some(110.002));
        world.apply(view(0, 2 * MS), 50 * MS);
        let mut frame = world.frame(60 * MS);
        world.recording_envelope(60 * MS, &mut frame);
        assert_eq!(frame.views[0].neighbors[0].envelope_age_ms, Some(22.004));
    }

    #[test]
    fn expired_view_does_not_contaminate_a_later_interval() {
        let mut world = World::new(two_spinners(), 0, false);
        world.apply(published(2, 0, 0), 0);
        world.apply(view(0, 2 * MS), 0);
        assert_eq!(world.frame(1100 * MS).views, []);
        world.apply(published(2, 1, 1200 * MS), 1200 * MS);
        world.apply(view(1, 2 * MS), 1200 * MS);
        assert_eq!(
            world.frame(1205 * MS).views[0].neighbors[0].envelope_age_ms,
            Some(7.001)
        );
    }

    #[test]
    fn envelope_keeps_the_held_geometry_at_peak_age() {
        let capsule = |x, radius| frame::Capsule {
            a: [x, 0., 0.],
            b: [x, 0., 1.],
            radius,
            speed: None,
        };
        let mut envelope = Envelope::default();
        envelope.include(1, 20 * MS, &[capsule(0., 0.25)]);
        envelope.include(2, 2 * MS, &[capsule(1., 0.125)]);
        envelope.include(2, 2 * MS, &[capsule(1., 0.125)]);
        assert_eq!(envelope.age_ns, 20 * MS);
        assert_eq!(envelope.capsules, [capsule(0., 0.25)]);
        assert_eq!(envelope.seq, 1);
        envelope.include(3, 20 * MS, &[capsule(2., 0.25)]);
        assert_eq!(envelope.capsules, [capsule(2., 0.25)]);
        assert_eq!(envelope.seq, 3);
    }

    #[test]
    fn unbounded_interval_recovers_after_both_consumers_close_it() {
        let mut world = World::new(two_spinners(), 0, true);
        world.apply(published(2, 0, 0), 0);
        world.apply(view(0, AGE_UNBOUNDED), 0);
        world.apply(view(0, 2 * MS), 20 * MS);
        let mut frame = world.frame(25 * MS);
        let neighbor = &frame.views[0].neighbors[0];
        assert_eq!(neighbor.age_ms, Some(7.001));
        assert_eq!(neighbor.envelope_age_ms, None);
        assert!(!neighbor.bounded);
        world.recording_envelope(25 * MS, &mut frame);
        assert!(!frame.views[0].neighbors[0].bounded);
        let mut frame = world.frame(30 * MS);
        assert!(frame.views[0].neighbors[0].bounded);
        world.recording_envelope(30 * MS, &mut frame);
        assert!(frame.views[0].neighbors[0].bounded);
    }

    #[test]
    fn failed_reconstruction_discards_published_history_and_leaves_checks_unchecked() {
        let xml = crate::cells::ARM_URDF.replace(
            "</link>",
            "<collision><geometry><box size='0.01 0.01 0.01'/></geometry></collision></link>",
        );
        let shape = bounds::Shape::from_urdf(Model::RebotArm, &xml).expect("mimic arm");
        for existing in [false, true] {
            let mut scene = two_spinners();
            scene.models = vec![shape.clone()];
            let mut world = World::new(scene, 0, false);
            let mut sample = state(3., 0.);
            sample.model_id = shape.id();
            sample.joints = vec![0.; shape.tree().joint_count()];
            if existing {
                world.apply(
                    Event::Published {
                        robot: 2,
                        seq: 100,
                        sent_ns: 0,
                        state: sample.clone(),
                    },
                    0,
                );
            }
            world.apply(view(100, MS), MS);
            let mut invalid = sample.clone();
            invalid.pose.x = 0.;
            invalid.joints[6] = 0.01;
            world.apply(
                Event::Published {
                    robot: 2,
                    seq: 1,
                    sent_ns: 0,
                    state: invalid,
                },
                MS,
            );
            assert_eq!(world.heard[1].members.get(&0), Some(&1));
            assert!(world.heard[1].published.is_empty());
            world.apply(
                Event::Truth {
                    robot: 2,
                    sent_ns: MS,
                    state: sample,
                },
                MS,
            );
            assert_eq!(world.tally.checked, 0);
            assert_eq!(world.tally.unchecked, 1);
            assert_eq!(world.tally.invalid, 1);
        }
    }

    #[test]
    fn large_yaw_cannot_enter_the_bridge_displacement_check() {
        let mut world = synthetic_world();
        let mut invalid = state(3., 0.);
        invalid.pose.yaw = f32::from_bits(0x60d5d494);
        world.apply(
            Event::Truth {
                robot: 2,
                sent_ns: 29 * MS,
                state: invalid,
            },
            30 * MS,
        );
        assert_eq!(world.tally.checked, 0);
        assert_eq!(world.tally.invalid, 1);
        world.apply(truth(2, 29 * MS, 0.), 30 * MS);
        assert_eq!(world.tally.checked, 0);
        assert_eq!(world.tally.unchecked, 1);
    }

    #[test]
    fn worst_margin_reporting_preserves_sub_micrometre_sign_and_magnitude() {
        const MARGIN_M: f64 = 1e-9;
        for margin in [-MARGIN_M, MARGIN_M] {
            let mut world = synthetic_world();
            world.tally.worst_margin = Some(margin);
            assert_eq!(
                world.frame(0).metrics.worst_margin_mm,
                Some(margin * frame::MM_PER_M)
            );
        }
    }

    #[test]
    fn identical_zero_age_sample_has_an_exact_zero_margin() {
        let mut world = synthetic_world();
        world.apply(view(7, 0), 9 * MS);
        world.apply(truth(2, 9 * MS, 0.), 9 * MS);
        assert_eq!(world.tally.checked, 2);
        assert_eq!(world.tally.violations, 0);
        assert_eq!(world.tally.worst_margin, Some(0.));
    }

    #[test]
    fn unknown_model_is_counted_and_clears_truth_and_cached_states() {
        let mut world = synthetic_world();
        world.apply(truth(2, 29 * MS, 0.), 30 * MS);
        let mut state = state(3., 0.);
        state.model_id[0] ^= 1;
        world.apply(
            Event::Published {
                robot: 2,
                seq: 8,
                sent_ns: 30 * MS,
                state: state.clone(),
            },
            31 * MS,
        );
        world.apply(
            Event::Truth {
                robot: 2,
                sent_ns: 30 * MS,
                state,
            },
            31 * MS,
        );
        assert_eq!(world.unknown_model(), 2);
        let frame = world.frame(31 * MS);
        assert_eq!(frame.truth, []);
        assert_eq!(frame.twins.iter().map(|t| t.id).collect::<Vec<_>>(), [1]);
        assert_eq!(frame.views[0].neighbors[0].capsules, []);
    }

    #[test]
    fn departure_watermark_blocks_delayed_and_pre_discovery_states() {
        for hear_first in [false, true] {
            let mut world = World::new(two_spinners(), 0, false);
            world.apply(truth(2, 0, 0.), 0);
            if hear_first {
                world.apply(published(2, 10, 0), 1);
            }
            world.apply(
                Event::Leave {
                    robot: 2,
                    cell: 0,
                    seq: 11,
                },
                2,
            );
            for seq in [10, 11] {
                world.apply(published(2, seq, 0), 3);
                assert!(world.frame(3).truth[0].members.is_empty());
            }
            world.apply(published(2, 12, 0), 4);
            assert_eq!(world.frame(4).truth[0].members, [0]);
            world.apply(published(2, 100, 0), 5);
            world.apply(
                Event::Leave {
                    robot: 2,
                    cell: 0,
                    seq: 101,
                },
                6,
            );
            world.apply(published(2, 0, 0), 7);
            assert_eq!(world.frame(7).truth[0].members, [0]);
        }
    }

    #[test]
    fn leave_decodes_and_removes_only_the_named_membership_in_order() {
        let mut world = synthetic_world();
        world.apply(truth(2, 29 * MS, 0.), 30 * MS);
        let mut second_cell = state(3., 0.);
        second_cell.cell = 1;
        world.apply(
            Event::Published {
                robot: 2,
                seq: 7,
                sent_ns: 9 * MS,
                state: second_cell,
            },
            31 * MS,
        );
        let leave = |cell, seq| {
            Event::heard(
                crate::bridge::Channel::States,
                crate::wire::Message {
                    robot: 2,
                    seq,
                    sent_ns: 32 * MS,
                    body: crate::wire::Body::Leave { cell },
                },
            )
        };
        world.apply(leave(0, 8), 32 * MS);
        world.apply(leave(1, 6), 33 * MS);
        assert_eq!(world.frame(33 * MS).truth[0].members, [1]);
        world.apply(leave(1, 8), 34 * MS);
        let frame = world.frame(34 * MS);
        assert_eq!(frame.truth[0].members, Vec::<u8>::new());
        assert_eq!(frame.metrics.invalid, 0);
        assert_eq!(frame.metrics.leaves, 3);
    }

    #[test]
    fn frame_is_the_json_the_viewer_reads() {
        let mut world = synthetic_world();
        world.apply(truth(2, 29 * MS, 0.), 30 * MS);
        let frame = serde_json::to_value(world.frame(45_625_000)).expect("a frame is plain data");
        assert_eq!(frame["metrics"]["checked"], 2);
        assert_eq!(frame["metrics"].get("centre_line_violations"), None);
        assert_eq!(frame["views"][0]["neighbors"][0]["seq"], 7);
        assert_eq!(
            frame["twins"][1]["capsules"]
                .as_array()
                .expect("capsules")
                .len(),
            2
        );
    }

    #[test]
    fn hello_names_the_scene() {
        let hello = serde_json::to_string(&synthetic_world().hello(true, Some(2)).unwrap())
            .expect("a hello is plain data");
        const HELLO: &str = concat!(
            r#"{"hello":{"claim_check":"golf_displacement","#,
            r#""models":{"rebot_arm":{"joints":["turn"],"links":["base","arm"]}},"#,
            r#""robots":[{"id":1,"name":"left","model":"rebot_arm","cell":0},"#,
            r#"{"id":2,"name":"right","model":"rebot_arm","cell":0}],"#,
            r#""cells":[{"id":0,"name":"CELL","x":1.5,"y":0.0,"w":5.0,"d":3.0}],"#,
            r#""rate_hz":20,"max_delay_ms":200,"simulated":true,"fault":2}}"#,
        );
        assert_eq!(hello, HELLO);
    }

    #[test]
    fn robot_outside_its_cone_is_a_violation_of_each_link() {
        const EXPECTED_WORST_MARGIN_MM: f64 = -1000.0000000710425;
        let mut world = synthetic_world();
        // A metre to the side of where its state put it, 1/64 s on: the arm's capsule has
        // grown from 0.25 m to 0.28125 m.
        world.apply(truth(2, 29 * MS, 1.), 30 * MS);
        let frame = world.frame(30 * MS);
        assert_eq!(
            frame.metrics,
            frame::Metrics {
                cap_passed: 0,
                cap_uncertain: 0,
                leaves: 0,
                belief_violations: 2,
                belief_uncertain: 0,
                belief_passed: 0,
                dropped: 0,
                checked: 2,
                violations: 2,
                unchecked: 0,
                worst_margin_mm: Some(EXPECTED_WORST_MARGIN_MM),
                messages_per_s: 0,
                invalid: 0,
            }
        );
        let violation = |link: &str, worst_mm| frame::Violation {
            viewer: 1,
            robot: 2,
            link: link.to_owned(),
            count: 1,
            worst_mm,
            last_t: 0.03,
        };
        assert_eq!(
            frame.violations,
            [violation("base", 1000.), violation("arm", 959.681)]
        );
    }

    #[test]
    fn repeated_violation_is_one_entry_with_its_worst() {
        let mut world = synthetic_world();
        world.apply(truth(2, 29 * MS, 1.), 30 * MS);
        world.apply(truth(2, 39 * MS, 2.), 40 * MS);
        let frame = world.frame(40 * MS);
        assert_eq!(frame.metrics.violations, 4);
        let entries = frame
            .violations
            .iter()
            .map(|violation| (violation.link.as_str(), violation.count, violation.worst_mm))
            .collect::<Vec<_>>();
        // The base's capsule does not grow: 2 m off, less its 0.25 m, plus the meshes' 0.125 m.
        assert_eq!(entries[0], ("base", 2, 2000.));
        assert_eq!(entries[1].0, "arm");
        assert_eq!(entries[1].1, 2);
    }

    #[test]
    fn state_the_bridge_never_heard_is_unchecked() {
        let mut world = synthetic_world();
        world.apply(view(8, MS), 20 * MS);
        world.apply(truth(2, 29 * MS, 1.), 30 * MS);
        let metrics = world.frame(30 * MS).metrics;
        assert_eq!(
            (metrics.checked, metrics.violations, metrics.unchecked),
            (0, 0, 1)
        );
    }

    #[test]
    fn truth_sampled_before_the_held_state_is_unchecked() {
        let mut world = synthetic_world();
        world.apply(truth(2, 8 * MS, 1.), 30 * MS);
        let metrics = world.frame(30 * MS).metrics;
        assert_eq!(
            (metrics.checked, metrics.violations, metrics.unchecked),
            (0, 0, 1)
        );
    }

    #[test]
    fn only_the_latest_states_are_kept() {
        let mut world = World::new(two_spinners(), 0, false);
        (0..=KEPT_STATES as u32).for_each(|seq| world.apply(published(2, seq, 0), 0));
        // State 0 has been dropped and state 1 is the oldest kept.
        world.apply(view(0, MS), 0);
        world.apply(truth(2, 0, 0.), 0);
        world.apply(view(1, MS), 0);
        world.apply(truth(2, 0, 0.), 0);
        let metrics = world.frame(0).metrics;
        assert_eq!((metrics.checked, metrics.unchecked), (2, 1));
    }

    #[test]
    fn restarted_robot_is_found_by_its_new_states() {
        let mut world = synthetic_world();
        world.apply(published(2, 100, 40 * MS), 41 * MS);
        world.apply(published(2, 0, 50 * MS), 51 * MS);
        world.apply(view(0, MS), 52 * MS);
        world.apply(truth(2, 52 * MS, 0.), 53 * MS);
        let frame = world.frame(53 * MS);
        assert_eq!((frame.metrics.checked, frame.metrics.unchecked), (2, 0));
        assert_eq!(frame.twins[1].seq, 0);
    }

    #[test]
    fn view_ages_and_its_cone_grows_until_it_is_dropped() {
        let mut world = synthetic_world();
        let neighbor = |world: &mut World, now_ns| {
            let frame = world.frame(now_ns);
            frame.views.first().map(|view| {
                (
                    view.neighbors[0].age_ms,
                    view.neighbors[0].capsules[1].radius,
                )
            })
        };
        assert_eq!(
            neighbor(&mut world, 30 * MS),
            Some((Some(15.627), 0.20827393))
        );
        assert_eq!(
            neighbor(&mut world, 45_625_000),
            Some((Some(31.255), 0.23977344))
        );
        let last = neighbor(&mut world, 20 * MS + VIEW_KEPT_NS);
        assert_eq!(last.map(|(age_ms, _)| age_ms), Some(Some(1005.825)));
        assert_eq!(neighbor(&mut world, 20 * MS + VIEW_KEPT_NS + 1), None);
    }

    #[test]
    fn robot_is_stale_once_its_truth_stops() {
        let mut world = synthetic_world();
        world.apply(truth(2, 0, 0.), 30 * MS);
        let status = |world: &mut World, now_ns| world.frame(now_ns).truth[0].status;
        assert_eq!(
            status(&mut world, 30 * MS + STALE_AFTER_NS),
            frame::Status::Live
        );
        assert_eq!(
            status(&mut world, 30 * MS + STALE_AFTER_NS + 1),
            frame::Status::Stale
        );
        // Its twin stopped being published 20 ms earlier.
        assert_eq!(world.frame(10 * MS + STALE_AFTER_NS).twins.len(), 2);
        assert_eq!(world.frame(10 * MS + STALE_AFTER_NS + 1).twins.len(), 0);
    }

    #[test]
    fn cone_with_no_age_bound_is_sent_capped_and_never_as_infinity() {
        let mut world = synthetic_world();
        world.apply(
            Event::View {
                viewer: 1,
                entries: vec![ViewEntry {
                    robot: 2,
                    seq: 7,
                    age_ns: AGE_UNBOUNDED,
                    delay_ns: DELAY_UNKNOWN,
                    injected_ns: u32::MAX,
                }],
            },
            20 * MS,
        );
        world.apply(truth(2, 29 * MS, 1.), 30 * MS);
        let frame = world.frame(30 * MS);
        let neighbor = &frame.views[0].neighbors[0];
        assert!(!neighbor.bounded);
        assert_eq!(
            (neighbor.age_ms, neighbor.delay_ms, neighbor.gap_mm),
            (None, None, None)
        );
        assert_eq!(neighbor.capsules[1].radius, DISPLAY_RADIUS_CAP);
        assert_eq!(neighbor.capsules[0].radius, 0.1767767);
        // The cap check does not need a bounded belief age.
        assert_eq!((frame.metrics.checked, frame.metrics.unchecked), (2, 0));
        assert_eq!(frame.metrics.belief_passed, 0);
        let json = serde_json::to_string(&frame).expect("a frame is plain data");
        let numbers_only = |text: &str| !text.contains("inf") && !text.contains("NaN");
        assert!(numbers_only(&json), "{json}");
        assert_eq!(json.matches("null").count(), 4, "{json}");
    }

    #[test]
    fn what_cannot_be_used_is_counted_as_invalid() {
        let mut world = synthetic_world();
        world.apply(Event::Invalid, 0);
        world.apply(published(9, 0, 0), 0);
        world.apply(
            Event::View {
                viewer: 9,
                entries: Vec::new(),
            },
            0,
        );
        let wrong_model = State {
            ballistic: None,
            box_event: None,
            model: Model::Rpo,
            ..state(3., 0.)
        };
        let beyond_limits = State {
            joints: vec![3.5],
            ..state(3., 0.)
        };
        [wrong_model, beyond_limits].into_iter().for_each(|state| {
            world.apply(
                Event::Truth {
                    robot: 2,
                    sent_ns: 0,
                    state,
                },
                0,
            );
        });
        let frame = world.frame(0);
        assert_eq!(frame.metrics.invalid, 5);
        assert_eq!(frame.truth, []);
    }

    #[test]
    fn reused_sequence_cannot_resolve_to_a_state_before_restart() {
        let mut world = synthetic_world();
        world.apply(published(2, 100, 40 * MS), 41 * MS);
        world.apply(published(2, 0, 0), 42 * MS);
        // The old seq 7 would incorrectly certify this truth if it survived the restart.
        world.apply(view(7, MS), 43 * MS);
        world.apply(truth(2, 50 * MS, 0.), 51 * MS);
        let metrics = world.frame(51 * MS).metrics;
        assert_eq!((metrics.checked, metrics.unchecked), (0, 1));
        world.apply(published(2, 7, 52 * MS), 53 * MS);
        world.apply(truth(2, 54 * MS, 1.), 55 * MS);
        assert_eq!(world.frame(55 * MS).metrics.violations, 2);
    }

    #[test]
    fn late_state_does_not_replace_the_newest() {
        let mut world = synthetic_world();
        world.apply(published(2, 6, 30 * MS), 31 * MS);
        assert_eq!(world.frame(31 * MS).twins[1].seq, 7);
    }

    #[test]
    fn cap_result_is_independent_of_truth_transit() {
        let mut early = synthetic_world();
        let mut late = synthetic_world();
        early.apply(truth(2, 29 * MS, 1.), 30 * MS);
        late.apply(truth(2, 29 * MS, 1.), 400 * MS);
        let a = early.frame(400 * MS).metrics;
        let b = late.frame(400 * MS).metrics;
        assert_eq!(
            (a.checked, a.violations, a.worst_margin_mm),
            (b.checked, b.violations, b.worst_margin_mm)
        );
        assert_eq!(a.violations, 2);
    }

    #[test]
    fn near_edge_belief_is_uncertain_on_either_side() {
        for y in [0., 0.001] {
            let mut world = synthetic_world();
            world.apply(view(7, 0), 30 * MS);
            world.apply(truth(2, 29 * MS, y), 30 * MS);
            let metrics = world.frame(30 * MS).metrics;
            assert_eq!(metrics.belief_uncertain, 1);
        }
    }

    #[test]
    fn huge_finite_age_is_unbounded() {
        let mut world = synthetic_world();
        world.apply(view(7, u64::MAX - 1), 30 * MS);
        let frame = world.frame(30 * MS);
        assert!(!frame.views[0].neighbors[0].bounded);
        assert_eq!(frame.views[0].neighbors[0].age_ms, None);
    }

    #[test]
    fn far_from_origin_capsules_contain_their_true_links() {
        let mut world = World::new(two_spinners(), 0, false);
        let state = state(13.5, 0.);
        world.apply(
            Event::Published {
                robot: 2,
                seq: 1,
                sent_ns: 0,
                state: state.clone(),
            },
            0,
        );
        world.apply(view(1, 0), 0);
        world.apply(
            Event::Truth {
                robot: 2,
                sent_ns: 0,
                state,
            },
            0,
        );
        let metrics = world.frame(0).metrics;
        assert_eq!((metrics.checked, metrics.violations), (2, 0));
    }

    #[test]
    fn message_rate_is_the_count_over_the_last_whole_second() {
        const SECOND: u64 = 1_000_000_000;
        let mut world = World::new(two_spinners(), 0, false);
        (0..7).for_each(|at| world.apply(Event::Invalid, at * 100 * MS));
        let rate = |world: &mut World, now_ns| world.frame(now_ns).metrics.messages_per_s;
        assert_eq!(rate(&mut world, SECOND - 1), 0);
        assert_eq!(rate(&mut world, SECOND), 7);
        assert_eq!(rate(&mut world, 2 * SECOND), 0);
        world.apply(Event::Invalid, 5 * SECOND / 2);
        assert_eq!(rate(&mut world, 5 * SECOND), 0);
    }
}
