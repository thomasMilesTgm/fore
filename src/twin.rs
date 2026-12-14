//! One robot's twin: its own geometry, the neighbour states it holds, and what it answers.
//!
//! Nothing here reads a clock or a socket: every time is an argument.

use std::collections::VecDeque;

use crate::bounds;
use crate::clock;
use crate::clock::ClockError;
use crate::clock::ClockEstimate;
use crate::clock::Exchange;
use crate::local::Answer;
use crate::wire;
use crate::wire::ViewEntry;

/// How far below the last `seq` heard from a neighbour a state can be and still count as late.
/// One further back means the neighbour has restarted.
pub const REORDER_WINDOW: u32 = 50;
/// How many robots that publish states one robot holds.
pub const MAX_NEIGHBOURS: usize = wire::MAX_VIEW_ENTRIES;
/// The longest injected delay a robot accepts, in milliseconds.
pub const MAX_HOLD_MS: u32 = 2_000;
/// The oldest joint positions worth publishing, in nanoseconds: ten periods of the robot's bus.
pub const MAX_JOINT_AGE_NS: u64 = 100_000_000;

/// How many received states one neighbour can have waiting out the injected delay: more than
/// [`MAX_HOLD_MS`] of states at 50 Hz.
pub const MAX_WAITING: usize = 128;
/// How many pings can be waiting for their pongs, over all neighbours.
const MAX_OUTSTANDING_PINGS: usize = 4 * MAX_NEIGHBOURS;
/// How many robots the table holds anything of: [`MAX_NEIGHBOURS`] that publish, and room for
/// robots that have so far only answered pings.
const MAX_HELD: usize = MAX_NEIGHBOURS + MAX_OUTSTANDING_PINGS;
const NS_PER_MS: u64 = 1_000_000;
// One interval to consume the reply and one to execute it. Include the clock
// offset's possible drift during that span and conversion to the slower clock.
const RETREAT_FUTURE_NS: u64 =
    (2 * crate::control::MAX_STEP_NS * (1_000_000 + clock::MAX_DRIFT_PPM))
        .div_ceil(1_000_000 - clock::MAX_DRIFT_PPM);

pub use crate::bounds::Shape;
pub use crate::bounds::TwinError;

/// Whether joint positions sampled at `sent_ns` are unusable at `now_ns`: older than
/// [`MAX_JOINT_AGE_NS`], or stamped later than `now_ns`.
pub fn joints_are_stale(sent_ns: u64, now_ns: u64) -> bool {
    now_ns
        .checked_sub(sent_ns)
        .is_none_or(|age_ns| age_ns > MAX_JOINT_AGE_NS)
}

/// A state received from a cell's group.
#[derive(Clone, Debug)]
pub struct Received {
    pub cell: u8,
    pub robot: u32,
    pub seq: u32,
    /// When the sender sampled the state's joints, on the sender's clock.
    pub sent_ns: u64,
    /// When the state arrived, on this robot's clock.
    pub received_ns: u64,
    pub geometry: Option<std::sync::Arc<bounds::OwnedState>>,
}

/// What became of a state received from the cell's group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    /// Kept, to use once the injected delay has passed.
    Kept,
    UnknownModel,
    /// Kept, after forgetting everything known of a neighbour that has restarted.
    Restarted,
    /// This robot's own state.
    Own,
    /// Another copy of the latest sequence, possibly on another cell.
    Duplicate,
    /// Strictly older, within the reorder window.
    Late,
    /// Dropped: the neighbour has [`MAX_WAITING`] states waiting out the injected delay.
    Backlog,
    /// Dropped: [`MAX_NEIGHBOURS`] other robots are held already. Queries are untrusted from
    /// now on.
    TableFull,
}

/// What became of a pong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ponged {
    Recorded,
    /// It answers no ping this robot has waiting for that neighbour.
    Unmatched,
    Refused(ClockError),
    /// Dropped: the table holds as many robots as it can.
    TableFull,
}

#[derive(Clone, Debug)]
struct Held {
    seq: u32,
    sent_ns: u64,
    received_ns: u64,
    geometry: Option<std::sync::Arc<bounds::OwnedState>>,
}

#[derive(Clone, Debug)]
struct Neighbour {
    cells: [Option<u32>; 256],
    clock: ClockEstimate,
    /// `None` for a robot that has only answered pings.
    last_seq: Option<u32>,
    /// The newest state the injected delay has released.
    usable: Option<Held>,
    /// States still waiting out the injected delay, oldest first.
    waiting: VecDeque<Held>,
}

impl Default for Neighbour {
    fn default() -> Self {
        Self {
            cells: [None; 256],
            clock: ClockEstimate::default(),
            last_seq: None,
            usable: None,
            waiting: VecDeque::new(),
        }
    }
}

impl Neighbour {
    fn reset(&mut self) {
        self.cells.fill(None);
        self.clock = ClockEstimate::default();
        self.last_seq = None;
        self.usable = None;
        self.waiting.clear();
    }
}

/// One neighbour as its holder takes it to be at one instant.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub robot: u32,
    /// The state in use, or the last heard sequence while the first state is held.
    pub seq: u32,
    /// The sequence of the state in use. `None` until the neighbour's first state has
    /// waited out the injected delay.
    pub state: Option<u32>,
    pub geometry: Option<std::sync::Arc<bounds::OwnedState>>,
    /// An upper bound on that state's age. `None` where there is no bound.
    pub age_ns: Option<u64>,
    pub delay_ns: Option<u64>,
}

/// Everything a robot holds about its neighbours at one instant.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// The instant, on the holder's clock: the latest time the table had been given.
    pub at_ns: u64,
    /// In order of robot id.
    pub seen: arrayvec::ArrayVec<Seen, MAX_NEIGHBOURS>,
    /// A robot that published and could not be held.
    pub unlisted: Option<u32>,
    pub hold_ns: u64,
}

/// The neighbour states one robot holds, and its record of the pings it has sent.
#[derive(Clone, Debug)]
pub struct Neighbours {
    own: u32,
    hold_ns: u64,
    held: Vec<(u32, Neighbour)>,
    queues: Vec<VecDeque<Held>>,
    /// The neighbour and send time of each ping not yet answered, oldest first.
    pings: VecDeque<(u32, u64)>,
    unlisted: Option<u32>,
    /// The latest time on this robot's clock the table has been given.
    latest_ns: u64,
}

#[derive(Debug, PartialEq)]
pub struct Diagnostic {
    pub robot: u32,
    pub seq: Option<u32>,
    pub sent_ns: Option<u64>,
    pub received_ns: Option<u64>,
    pub waiting: usize,
    pub exchange: Option<Exchange>,
    pub lead_ns: Option<i128>,
}

impl Neighbours {
    /// An empty table for the robot with id `own`, with no injected delay.
    pub fn new(own: u32) -> Self {
        Self {
            own,
            hold_ns: 0,
            held: Vec::with_capacity(MAX_HELD),
            queues: (0..MAX_NEIGHBOURS)
                .map(|_| {
                    let mut queue = std::iter::repeat_n(
                        Held {
                            geometry: None,
                            seq: 0,
                            sent_ns: 0,
                            received_ns: 0,
                        },
                        MAX_WAITING,
                    )
                    .collect::<VecDeque<_>>();
                    queue.clear();
                    queue
                })
                .collect(),
            pings: VecDeque::with_capacity(MAX_OUTSTANDING_PINGS),
            unlisted: None,
            latest_ns: 0,
        }
    }

    /// Sets the injected delay: how long a state waits after it is received before it is used.
    /// A delay above [`MAX_HOLD_MS`] counts as that.
    pub fn set_hold(&mut self, hold_ms: u32) {
        self.hold_ns = u64::from(hold_ms.min(MAX_HOLD_MS)) * NS_PER_MS;
    }

    /// Whether the table can take in a state from `robot` where `publishing`, or else a pong.
    fn has_room_for(&self, robot: u32, publishing: bool) -> bool {
        let known = self
            .held
            .iter()
            .find(|(id, _)| *id == robot)
            .map(|(_, n)| n);
        let publishers = || {
            self.held
                .iter()
                .map(|(_, n)| n)
                .filter(|neighbour| neighbour.cells.iter().any(Option::is_some))
                .count()
        };
        let may_publish = !publishing
            || known.is_some_and(|neighbour| neighbour.cells.iter().any(Option::is_some))
            || publishers() < MAX_NEIGHBOURS;
        may_publish && (known.is_some() || self.held.len() < MAX_HELD)
    }

    fn neighbour(&mut self, robot: u32) -> Option<&mut Neighbour> {
        let index = match self.held.binary_search_by_key(&robot, |(id, _)| *id) {
            Ok(index) => index,
            Err(index) => {
                self.held.insert(index, (robot, Neighbour::default()));
                index
            }
        };
        Some(&mut self.held[index].1)
    }

    fn publisher(&mut self, robot: u32) {
        let needs_queue = self
            .neighbour(robot)
            .is_some_and(|n| n.waiting.capacity() == 0);
        if needs_queue
            && let Some(queue) = self.queues.pop()
            && let Some(neighbour) = self.neighbour(robot)
        {
            neighbour.waiting = queue;
        }
    }

    fn admission(&mut self, robot: u32, cell: u8, seq: u32) -> Result<(), Heard> {
        if robot == self.own {
            return Err(Heard::Own);
        }
        if !self.has_room_for(robot, true) {
            self.unlisted = Some(robot);
            return Err(Heard::TableFull);
        }
        if let Some((_, neighbour)) = self.held.iter_mut().find(|(id, _)| *id == robot)
            && let Some(behind) = neighbour.last_seq.and_then(|last| last.checked_sub(seq))
            && behind <= REORDER_WINDOW
        {
            let last = &mut neighbour.cells[usize::from(cell)];
            *last = Some(last.unwrap_or(seq).max(seq));
            return Err(if behind == 0 {
                Heard::Duplicate
            } else {
                Heard::Late
            });
        }
        self.publisher(robot);
        if self
            .neighbour(robot)
            .is_some_and(|n| n.last_seq.is_some_and(|last| seq < last))
        {
            self.invalidate(robot);
        }
        if let Some(neighbour) = self.neighbour(robot) {
            let last = &mut neighbour.cells[usize::from(cell)];
            *last = Some(last.unwrap_or(seq).max(seq));
        }
        Ok(())
    }

    fn invalidate(&mut self, robot: u32) {
        if let Some(neighbour) = self.neighbour(robot) {
            neighbour.usable = None;
            neighbour.waiting.clear();
            neighbour.clock = ClockEstimate::default();
        }
        self.pings.retain(|(id, _)| *id != robot);
    }

    fn commit(&mut self, received: Received, known: bool) -> Heard {
        let robot = received.robot;
        if !known && let Some(neighbour) = self.neighbour(robot) {
            neighbour.usable = None;
            neighbour.waiting.clear();
            neighbour.clock = ClockEstimate::default();
        }
        let result = self.state(received);
        if !known && matches!(result, Heard::Kept | Heard::Restarted) {
            if let Some(neighbour) = self.neighbour(robot) {
                neighbour.usable = None;
                neighbour.waiting.clear();
                neighbour.clock = ClockEstimate::default();
            }
            self.pings.retain(|(id, _)| *id != robot);
            return Heard::UnknownModel;
        }
        result
    }

    /// Takes in a state published by another robot.
    pub fn state(&mut self, received: Received) -> Heard {
        let Received {
            geometry,
            cell,
            robot,
            seq,
            sent_ns,
            received_ns,
        } = received;
        if let Err(heard) = self.admission(robot, cell, seq) {
            return heard;
        }
        self.latest_ns = self.latest_ns.max(received_ns);
        let Some(neighbour) = self.neighbour(robot) else {
            return Heard::TableFull;
        };
        let restarted = neighbour.last_seq.is_some_and(|last| seq < last);
        if restarted {
            neighbour.reset();
        } else if neighbour.waiting.len() >= MAX_WAITING {
            return Heard::Backlog;
        }
        neighbour.cells[usize::from(cell)] = Some(seq);
        neighbour.last_seq = Some(seq);
        neighbour.waiting.push_back(Held {
            geometry,
            seq,
            sent_ns,
            received_ns,
        });
        if restarted {
            // A pong from before the restart is on a clock that may have started again.
            self.pings.retain(|(to, _)| *to != robot);
            return Heard::Restarted;
        }
        Heard::Kept
    }

    pub fn forget(&mut self, robot: u32) {
        if let Ok(index) = self.held.binary_search_by_key(&robot, |(id, _)| *id) {
            let (_, mut neighbour) = self.held.remove(index);
            neighbour.reset();
            if neighbour.waiting.capacity() != 0 {
                self.queues.push(std::mem::take(&mut neighbour.waiting));
            }
        }
        self.pings.retain(|(to, _)| *to != robot);
        if self.unlisted == Some(robot) {
            self.unlisted = None;
        }
    }

    pub fn contains(&self, robot: u32) -> bool {
        self.held
            .iter()
            .find(|(id, _)| *id == robot)
            .map(|(_, n)| n)
            .is_some_and(|held| held.cells.iter().any(Option::is_some))
    }

    pub fn leave(&mut self, robot: u32, cell: u8, seq: u32) -> bool {
        let Some(neighbour) = self
            .held
            .iter_mut()
            .find(|(id, _)| *id == robot)
            .map(|(_, n)| n)
        else {
            return false;
        };
        if !neighbour.cells[usize::from(cell)].is_some_and(|last| seq >= last) {
            return false;
        }
        neighbour.cells[usize::from(cell)] = None;
        if neighbour.cells.iter().any(Option::is_some) {
            return false;
        }
        if let Ok(index) = self.held.binary_search_by_key(&robot, |(id, _)| *id) {
            let (_, mut neighbour) = self.held.remove(index);
            neighbour.reset();
            if neighbour.waiting.capacity() != 0 {
                self.queues.push(std::mem::take(&mut neighbour.waiting));
            }
        }
        self.pings.retain(|(to, _)| *to != robot);
        true
    }

    pub fn leave_cell(&mut self, cell: u8) {
        let robots = self
            .held
            .iter()
            .map(|(id, _)| *id)
            .collect::<arrayvec::ArrayVec<_, MAX_HELD>>();
        robots.into_iter().for_each(|robot| {
            self.leave(robot, cell, u32::MAX);
        });
    }

    /// Records a ping about to be sent to `robot`, stamped `sent_ns`. A ping to this robot
    /// itself is not recorded.
    pub fn ping(&mut self, robot: u32, sent_ns: u64) {
        if robot == self.own {
            return;
        }
        self.latest_ns = self.latest_ns.max(sent_ns);
        if self.pings.len() >= MAX_OUTSTANDING_PINGS {
            self.pings.pop_front();
        }
        self.pings.push_back((robot, sent_ns));
    }

    /// Takes in a pong from `robot`. `exchange.ping_sent_ns` is what the pong claims, and counts
    /// only if this robot has a ping to `robot` with that stamp waiting.
    pub fn pong(&mut self, robot: u32, exchange: Exchange) -> Ponged {
        if robot == self.own {
            return Ponged::Unmatched;
        }
        self.latest_ns = self.latest_ns.max(exchange.pong_received_ns);
        let asked = (robot, exchange.ping_sent_ns);
        let Some(at) = self.pings.iter().position(|ping| *ping == asked) else {
            return Ponged::Unmatched;
        };
        self.pings.remove(at);
        if !self.has_room_for(robot, false) {
            return Ponged::TableFull;
        }
        let Some(neighbour) = self.neighbour(robot) else {
            return Ponged::TableFull;
        };
        match neighbour.clock.record(exchange) {
            Ok(()) => Ponged::Recorded,
            Err(error) => Ponged::Refused(error),
        }
    }

    pub fn diagnostics(&self) -> arrayvec::ArrayVec<Diagnostic, MAX_NEIGHBOURS> {
        self.held
            .iter()
            .filter(|(_, n)| n.cells.iter().any(Option::is_some))
            .map(|(robot, n)| {
                let (exchange, lead_ns) = n.clock.diagnostics();
                Diagnostic {
                    robot: *robot,
                    seq: n.usable.as_ref().map(|held| held.seq),
                    sent_ns: n.usable.as_ref().map(|held| held.sent_ns),
                    received_ns: n.usable.as_ref().map(|held| held.received_ns),
                    waiting: n.waiting.len(),
                    exchange,
                    lead_ns,
                }
            })
            .collect()
    }

    /// What this robot holds at `now_ns`, with each age as of then. A `now_ns` earlier than a
    /// time the table has already been given counts as that time, so no age is ever smaller
    /// than it was.
    pub fn snapshot(&mut self, now_ns: u64) -> Snapshot {
        let now_ns = now_ns.max(self.latest_ns);
        self.latest_ns = now_ns;
        let hold_ns = self.hold_ns;
        let seen = self
            .held
            .iter_mut()
            // A robot that has answered a ping and published nothing here is not a neighbour.
            .filter(|(_, neighbour)| neighbour.cells.iter().any(Option::is_some))
            .map(|(robot, neighbour)| {
                let released = neighbour
                    .waiting
                    .iter()
                    .take_while(|held| held.received_ns.saturating_add(hold_ns) <= now_ns)
                    .count();
                if let Some(newest) = neighbour.waiting.drain(..released).next_back() {
                    neighbour.usable = Some(newest);
                }
                let usable = neighbour.usable.as_ref();
                Seen {
                    robot: *robot,
                    seq: usable.map_or(neighbour.last_seq.unwrap_or_default(), |held| held.seq),
                    geometry: usable.and_then(|held| held.geometry.clone()),
                    state: usable.map(|held| held.seq),
                    age_ns: usable
                        .and_then(|held| neighbour.clock.age_ns(now_ns, held.sent_ns).ok()),
                    delay_ns: neighbour.clock.latest_delay_ns(),
                }
            })
            .collect();
        Snapshot {
            at_ns: now_ns,
            seen,
            unlisted: self.unlisted,
            hold_ns,
        }
    }
}

pub trait NeighbourStore {
    fn with<R>(&mut self, f: impl FnOnce(&mut Neighbours) -> R) -> R;
}

impl NeighbourStore for Neighbours {
    fn with<R>(&mut self, f: impl FnOnce(&mut Neighbours) -> R) -> R {
        f(self)
    }
}

impl NeighbourStore for &std::sync::Mutex<Neighbours> {
    fn with<R>(&mut self, f: impl FnOnce(&mut Neighbours) -> R) -> R {
        f(&mut self
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

/// Calls sharing a table, including departures, must be serialized across each complete ingest.
pub fn ingest(
    table: &mut impl NeighbourStore,
    workspace: &mut bounds::Workspace,
    models: &bounds::Models,
    message: &wire::Message,
    received_ns: u64,
) -> Result<Heard, TwinError> {
    let wire::Body::State(state) = &message.body else {
        if let wire::Body::Leave { cell } = message.body {
            table.with(|table| table.leave(message.robot, cell, message.seq));
        }
        return Ok(Heard::Own);
    };
    if let Err(heard) = table.with(|table| table.admission(message.robot, state.cell, message.seq))
    {
        return Ok(heard);
    }
    let shape = models.get(&state.model_id);
    let geometry = (|| {
        if shape.is_some_and(|shape| shape.model() != state.model) {
            return Err(TwinError::ModelMismatch);
        }
        shape
            .map(|shape| workspace.received_state(shape, state))
            .transpose()
            .map(Option::flatten)
    })();
    let geometry = match geometry {
        Ok(geometry) => geometry,
        Err(error) => {
            table.with(|table| {
                table.invalidate(message.robot);
                if let Some(neighbour) = table.neighbour(message.robot) {
                    neighbour.last_seq = Some(message.seq);
                    neighbour.cells[usize::from(state.cell)] = Some(message.seq);
                }
            });
            return Err(error);
        }
    };
    let known = shape.is_some();
    Ok(table.with(|table| {
        table.commit(
            Received {
                cell: state.cell,
                robot: message.robot,
                seq: message.seq,
                sent_ns: message.sent_ns,
                received_ns,
                geometry,
            },
            known,
        )
    }))
}

impl Snapshot {
    pub fn missing_expected(&self, expected: impl IntoIterator<Item = u32>) -> Option<u32> {
        expected.into_iter().find(|robot| {
            !self
                .seen
                .iter()
                .any(|seen| seen.robot == *robot && seen.state.is_some() && seen.age_ns.is_some())
        })
    }

    /// Advisory gap to one robot; never substitutes for the all-neighbour motion answer.
    pub fn watched_clearance(
        &self,
        own_robot: u32,
        own: Option<&bounds::OwnedState>,
        watch: u64,
    ) -> Answer {
        if watch == 0 {
            return self.robot_clearance(own_robot, own);
        }
        let mut selected = self.clone();
        selected
            .seen
            .retain(|seen| u64::from(seen.robot) + 1 == watch);
        let mut answer = selected.robot_clearance(own_robot, own);
        if let Answer::Measured { watched_pose, .. } = &mut answer {
            *watched_pose = selected
                .seen
                .first()
                .and_then(|seen| seen.geometry.as_deref())
                .and_then(bounds::OwnedState::sampled_pose);
        }
        answer
    }

    pub fn motion_clearance(
        &self,
        own_robot: u32,
        current: Option<&bounds::OwnedState>,
        plan: Option<&bounds::OwnedState>,
    ) -> Answer {
        self.motion_clearance_with_work(
            own_robot,
            current,
            plan,
            &mut bounds::RetreatWork::default(),
        )
    }

    pub fn motion_clearance_with_work(
        &self,
        own_robot: u32,
        current: Option<&bounds::OwnedState>,
        plan: Option<&bounds::OwnedState>,
        work: &mut bounds::RetreatWork,
    ) -> Answer {
        let mut answer = self.robot_clearance(own_robot, plan);
        let (Some(current), Some(plan)) = (current, plan) else {
            return Answer::Untrusted {
                neighbour: own_robot,
            };
        };
        if let Answer::Measured { retreat_gain_m, .. } = &mut answer {
            let mut gain = f32::INFINITY;
            for seen in &self.seen {
                let Some((other, age)) = seen.geometry.as_deref().zip(seen.age_ns) else {
                    return Answer::Untrusted {
                        neighbour: seen.robot,
                    };
                };
                let age = clock::seconds_up(age.saturating_add(RETREAT_FUTURE_NS));
                let Some((before, after)) = current.gap(other, age).zip(plan.gap(other, age))
                else {
                    return Answer::Untrusted {
                        neighbour: seen.robot,
                    };
                };
                if !before.is_finite() || !after.is_finite() {
                    return Answer::Untrusted {
                        neighbour: seen.robot,
                    };
                }
                if before.min(after) <= crate::control::SLOW_DOWN_M {
                    gain = gain.min(after - before);
                }
            }
            if gain.is_finite() && gain > 0. {
                for seen in &self.seen {
                    let Some((other, age)) = seen.geometry.as_deref().zip(seen.age_ns) else {
                        return answer;
                    };
                    let age = clock::seconds_up(age.saturating_add(RETREAT_FUTURE_NS));
                    if current.retreat_path(plan, other, age, work).is_none() {
                        return answer;
                    }
                }
                *retreat_gain_m = gain;
            }
        }
        answer
    }

    pub fn robot_clearance(&self, own_robot: u32, own: Option<&bounds::OwnedState>) -> Answer {
        if let Some(neighbour) = self.unlisted {
            return Answer::Untrusted { neighbour };
        }
        let Some(own) = own else {
            return Answer::Untrusted {
                neighbour: own_robot,
            };
        };
        let gaps = self
            .seen
            .iter()
            .map(|seen| {
                let untrusted = Answer::Untrusted {
                    neighbour: seen.robot,
                };
                let (Some(_), Some(age_ns)) = (&seen.state, seen.age_ns) else {
                    return Err(untrusted);
                };
                seen.geometry
                    .as_deref()
                    .and_then(|other| own.gap(other, clock::seconds_up(age_ns)))
                    .filter(|gap| gap.is_finite())
                    .map(|gap| (gap, seen.robot, age_ns))
                    .ok_or(untrusted)
            })
            .collect::<Result<arrayvec::ArrayVec<_, MAX_NEIGHBOURS>, _>>();
        match gaps {
            Err(untrusted) => untrusted,
            Ok(gaps) => gaps
                .into_iter()
                .min_by(|left, right| left.0.total_cmp(&right.0))
                .map_or(
                    Answer::NoNeighbours,
                    |(gap_m, neighbour, neighbour_age_ns)| Answer::Measured {
                        gap_m,
                        neighbour,
                        neighbour_age_ns,
                        retreat_gain_m: 0.,
                        watched_pose: None,
                    },
                ),
        }
    }

    /// Includes neighbours waiting for their first usable state, with unbounded age.
    pub fn view(&self) -> Vec<ViewEntry> {
        // One below the values that mean "unknown".
        let saturated = |ns: u64| u32::try_from(ns).unwrap_or(u32::MAX - 1);
        self.seen
            .iter()
            .map(|seen| ViewEntry {
                robot: seen.robot,
                seq: seen.seq,
                age_ns: seen.age_ns.unwrap_or(wire::AGE_UNBOUNDED),
                delay_ns: seen.delay_ns.map_or(wire::DELAY_UNKNOWN, saturated),
                injected_ns: saturated(self.hold_ns),
            })
            .collect()
    }
}

/// A pose at an offset from the snapshot time. Between poses the controller must follow
/// linear base/joint interpolation; arbitrary motion through the same waypoints is not certified.
pub struct TimedPose<'a> {
    pub offset_ns: u64,
    pub geometry: &'a bounds::OwnedState,
}

pub const PROJECTED_MAX_QUERIES: usize = 128;
pub const PROJECTED_MAX_POSES: usize = 129;
/// Maximum controller lookahead, bounded to keep IPC and geometry work within budget.
pub const PROJECTED_HORIZON_NS: u64 = 1_500_000_000;
pub const PROJECTED_DEADLINE: std::time::Duration = std::time::Duration::from_millis(4);

#[derive(Debug, Default)]
pub struct ProjectedWork {
    pub queries: usize,
    pub exhausted: bool,
    pub elapsed: std::time::Duration,
}

impl Snapshot {
    /// Receiver-only first-contact proof in a cell whose sole unlisted obstacle is the
    /// horizontal ground plane. The caller must establish complete membership and this
    /// environment contract. Never use the conditional envelopes as published beliefs.
    /// Unknown/contact samples, an expired original promise, and all other bodies retain
    /// their ordinary semantics. Negative answers do not authorise a retreat.
    pub fn projected_clearance_above_ground(
        &self,
        own_robot: u32,
        poses: &[TimedPose<'_>],
        ground_z: f64,
        work: &mut ProjectedWork,
    ) -> Answer {
        let start = std::time::Instant::now();
        let answer =
            self.projected_clearance_above_ground_since(own_robot, poses, ground_z, work, start);
        work.elapsed = start.elapsed();
        answer
    }

    pub(crate) fn projected_clearance_above_ground_since(
        &self,
        own_robot: u32,
        poses: &[TimedPose<'_>],
        ground_z: f64,
        work: &mut ProjectedWork,
        start: std::time::Instant,
    ) -> Answer {
        *work = ProjectedWork::default();
        let refused = Answer::Untrusted {
            neighbour: own_robot,
        };
        if !ground_z.is_finite() || self.unlisted.is_some() || poses.len() < 2 {
            return refused;
        }
        let mut conditional = self.clone();
        let mut contact_queries = 0;
        for (index, seen) in self.seen.iter().enumerate() {
            let Some(other) = seen.geometry.as_deref() else {
                return refused;
            };
            let Some(ball) = other.ballistic else {
                continue;
            };
            let Some(age) = seen.age_ns else {
                return refused;
            };
            // The published promise must cover history up to the start of our planned path.
            if !ball.passive_contacts()
                || f64::from(clock::seconds_up(age)) > ball.contact_free_until()
            {
                continue;
            }
            let horizon = poses.last().map_or(0., |p| p.offset_ns as f64 / 1e9);
            if horizon > PROJECTED_HORIZON_NS as f64 / 1e9 {
                return refused;
            }
            let drift = crate::clock::MAX_DRIFT_PPM as f64 / 1e6;
            let end = (f64::from(clock::seconds_up(age)) + horizon * (1. + drift) / (1. - drift))
                .next_up();
            let flight = crate::ballistic::Sample {
                free_until: f32::MAX,
                ..ball
            };
            let mut until = 0.;
            // Quadratic subdivisions resolve a low tee without spending work uniformly.
            for k in 1..=32 {
                if start.elapsed() >= PROJECTED_DEADLINE {
                    work.exhausted = true;
                    return refused;
                }
                let hi = (end * (k as f64 / 32.).powi(2)).next_up();
                let Some(sphere) = flight.sphere(until, hi) else {
                    return refused;
                };
                if (sphere.centre[2] - sphere.radius).next_down() <= ground_z {
                    break;
                }
                let mut clear = true;
                for neighbour in &self.seen {
                    if neighbour.robot == own_robot || neighbour.robot == seen.robot {
                        continue;
                    }
                    let Some((body, body_age)) =
                        neighbour.geometry.as_deref().zip(neighbour.age_ns)
                    else {
                        return refused;
                    };
                    // Using the larger age also encloses the possible offset between samples.
                    if body.ballistic.is_some() {
                        clear = false;
                        break;
                    }
                    if contact_queries == PROJECTED_MAX_QUERIES
                        || start.elapsed() >= PROJECTED_DEADLINE
                    {
                        work.exhausted = true;
                        return refused;
                    }
                    contact_queries += 1;
                    work.queries = contact_queries;
                    let upper = (hi + f64::from(clock::seconds_up(body_age))).next_up();
                    // Grow the other body's speed-cap cone, then compare with the flight ball.
                    let Some(gap) = body.projected_ball_gap(flight, other, until, hi, upper) else {
                        return refused;
                    };
                    if gap <= 0. {
                        clear = false;
                        break;
                    }
                }
                if !clear {
                    break;
                }
                until = hi;
            }
            if until > ball.contact_free_until() {
                let Some(extended) = ball.with_passive_contacts_after((until as f32).next_down())
                else {
                    return refused;
                };
                let Some(geometry) = other.conditional_ball(extended) else {
                    return refused;
                };
                conditional.seen[index].geometry = Some(std::sync::Arc::new(geometry));
            }
        }
        conditional.projected_clearance_budget(own_robot, poses, work, start, contact_queries)
    }

    /// Certifies every continuous segment against every held neighbour. Any budget, clock,
    /// geometry or input failure returns Untrusted. A nonpositive gap refuses separation.
    pub fn projected_clearance(
        &self,
        own_robot: u32,
        poses: &[TimedPose<'_>],
        work: &mut ProjectedWork,
    ) -> Answer {
        self.projected_clearance_since(own_robot, poses, work, std::time::Instant::now())
    }

    pub(crate) fn projected_clearance_since(
        &self,
        own_robot: u32,
        poses: &[TimedPose<'_>],
        work: &mut ProjectedWork,
        start: std::time::Instant,
    ) -> Answer {
        self.projected_clearance_budget(own_robot, poses, work, start, 0)
    }

    fn projected_clearance_budget(
        &self,
        own_robot: u32,
        poses: &[TimedPose<'_>],
        work: &mut ProjectedWork,
        start: std::time::Instant,
        queries: usize,
    ) -> Answer {
        *work = ProjectedWork {
            queries,
            ..ProjectedWork::default()
        };
        let mut run = || {
            let refused = Answer::Untrusted {
                neighbour: own_robot,
            };
            if poses.len() < 2
                || poses.len() > PROJECTED_MAX_POSES
                || poses[0].offset_ns != 0
                || poses.windows(2).any(|p| p[0].offset_ns >= p[1].offset_ns)
                || poses
                    .last()
                    .is_none_or(|p| p.offset_ns > PROJECTED_HORIZON_NS)
            {
                return refused;
            }
            if let Some(neighbour) = self.unlisted {
                return Answer::Untrusted { neighbour };
            }
            let mut best = None;
            for segment in poses.windows(2) {
                let Some(travel) = segment[0].geometry.corridor_bound(segment[1].geometry) else {
                    return refused;
                };
                for seen in &self.seen {
                    let fail = Answer::Untrusted {
                        neighbour: seen.robot,
                    };
                    let Some((other, age)) = seen
                        .geometry
                        .as_deref()
                        .zip(seen.age_ns)
                        .filter(|_| seen.state.is_some())
                    else {
                        return fail;
                    };
                    if work.queries == PROJECTED_MAX_QUERIES
                        || start.elapsed() >= PROJECTED_DEADLINE
                    {
                        work.exhausted = true;
                        return fail;
                    }
                    work.queries += 1;
                    // Future physical time includes both clock-rate directions. Existing age
                    // is only an upper bound, so the lower age starts at the future offset.
                    let drift = crate::clock::MAX_DRIFT_PPM as f64 / 1e6;
                    let lo = (segment[0].offset_ns as f64 / 1e9 / (1. + drift))
                        .next_down()
                        .max(0.);
                    let hi = (f64::from(clock::seconds_up(age))
                        + segment[1].offset_ns as f64 / 1e9 * (1. + drift) / (1. - drift))
                        .next_up();
                    let Some(gap) = segment[0]
                        .geometry
                        .projected_gap(other, lo, hi)
                        .map(|gap| (gap - travel).next_down())
                        .filter(|gap| gap.is_finite())
                    else {
                        return fail;
                    };
                    if best.is_none_or(|(old, _, _)| gap < old) {
                        best = Some((gap, seen.robot, age));
                    }
                }
            }
            if start.elapsed() >= PROJECTED_DEADLINE {
                work.exhausted = true;
                return refused;
            }
            best.map_or(
                Answer::NoNeighbours,
                |(gap, neighbour, neighbour_age_ns)| {
                    let gap_m = (gap as f32).next_down();
                    if !gap_m.is_finite() {
                        return refused;
                    }
                    Answer::Measured {
                        gap_m,
                        neighbour,
                        neighbour_age_ns,
                        retreat_gain_m: 0.,
                        watched_pose: None,
                    }
                },
            )
        };
        let answer = run();
        work.elapsed = start.elapsed();
        answer
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::joints::KinematicsError;
    use crate::model::Limits;
    use crate::model::LinkSize;
    use crate::model::Sizes;
    use crate::wire::Message;
    use crate::wire::Model;
    use crate::wire::Pose;
    use crate::wire::State;

    const OWN: u32 = 1;
    const OTHER: u32 = 2;
    const THIRD: u32 = 3;
    /// When the tests' ping to a neighbour leaves, on a clock both robots share.
    const PING_NS: u64 = 1_000_000_000;

    fn ball(x: f32, radius: f32, speed: f32) -> std::sync::Arc<bounds::OwnedState> {
        const SIZES: &[LinkSize] = &[LinkSize::new("ball", 1., 1., None)];
        let urdf = format!(
            r#"<robot name="ball"><link name="ball"><collision><geometry>
            <sphere radius="{radius}"/></geometry></collision></link></robot>"#
        );
        let shape = Shape::new(
            Model::RebotArm,
            &urdf,
            &Sizes {
                base_height: 0.,
                links: SIZES,
            },
            &Limits {
                base_speed: f64::from(speed),
                base_turn_rate: 0.,
                joint_turn_rate: 0.,
            },
        )
        .expect("sphere model");
        std::sync::Arc::new(
            shape
                .positioned(Pose { x, y: 0., yaw: 0. }, &[])
                .expect("sphere pose"),
        )
    }

    /// An exchange with a neighbour on the same clock, over a network that takes no time.
    fn instant_exchange(at_ns: u64) -> Exchange {
        Exchange {
            ping_sent_ns: at_ns,
            ping_received_ns: at_ns,
            pong_sent_ns: at_ns,
            pong_received_ns: at_ns,
        }
    }

    /// A table whose ping to each of `robots` at [`PING_NS`] has been answered.
    fn synchronised(robots: &[u32]) -> Neighbours {
        let mut table = Neighbours::new(OWN);
        robots.iter().for_each(|robot| {
            table.ping(*robot, PING_NS);
            assert_eq!(
                table.pong(*robot, instant_exchange(PING_NS)),
                Ponged::Recorded
            );
        });
        table
    }

    #[test]
    fn watched_query_selects_one_robot_without_changing_safety_query() {
        let mut table = synchronised(&[OTHER, THIRD]);
        table.state(received(OTHER, 1, ball(4., 0.25, 2.)));
        table.state(received(THIRD, 1, ball(-8., 0.5, 0.)));
        let snapshot = table.snapshot(PING_NS);
        let own = ball(0., 0.5, 0.);
        assert!(matches!(
            snapshot.robot_clearance(OWN, Some(&own)),
            Answer::Measured {
                neighbour: OTHER,
                ..
            }
        ));
        assert!(matches!(
            snapshot.watched_clearance(OWN, Some(&own), u64::from(THIRD) + 1),
            Answer::Measured {
                neighbour: THIRD,
                ..
            }
        ));
        assert_eq!(
            snapshot.watched_clearance(OWN, Some(&own), u64::from(u32::MAX) + 1),
            Answer::NoNeighbours
        );
        assert_eq!(
            snapshot.watched_clearance(OWN, None, 11),
            Answer::Untrusted { neighbour: OWN }
        );
    }

    #[test]
    fn leave_before_new_state_starts_untrusted_and_old_leave_cannot_remove_it() {
        let mut table = Neighbours::new(1);
        assert_eq!(table.state(received(2, 10, ball(0., 1., 0.))), Heard::Kept);
        assert!(table.leave(2, 0, 11));
        assert_eq!(table.state(received(2, 12, ball(0., 1., 0.))), Heard::Kept);
        assert!(!table.leave(2, 0, 11));
        assert_eq!(table.snapshot(PING_NS).seen[0].age_ns, None);
    }

    #[test]
    fn later_arrival_on_a_second_cell_keeps_that_membership() {
        let mut table = Neighbours::new(1);
        let state = received(2, 10, ball(0., 1., 0.));
        assert_eq!(table.state(state.clone()), Heard::Kept);
        assert_eq!(
            table.state(Received {
                geometry: None,
                seq: 9,
                cell: 1,
                ..state
            }),
            Heard::Late
        );
        assert!(!table.leave(2, 0, 11));
        assert!(table.contains(2));
        assert!(table.leave(2, 1, 11));
    }

    #[test]
    fn leaves_preserve_other_cells_and_discard_clock_and_pending_states() {
        let mut table = Neighbours::new(1);
        table.set_hold(100);
        let state = received(2, 5, ball(0., 1., 0.));
        assert_eq!(table.state(state.clone()), Heard::Kept);
        assert_eq!(
            table.state(Received {
                geometry: None,
                cell: 1,
                ..state.clone()
            }),
            Heard::Duplicate
        );
        assert!(!table.leave(2, 0, 4));
        assert!(!table.leave(2, 0, 6));
        assert!(table.contains(2));
        table.ping(2, PING_NS);
        assert!(table.leave(2, 1, 6));
        assert_eq!(table.snapshot(PING_NS).seen.as_slice(), []);
        assert!(table.pings.is_empty());
        assert_eq!(
            table.state(Received {
                geometry: None,
                seq: 7,
                ..state
            }),
            Heard::Kept
        );
        assert_eq!(table.snapshot(PING_NS).seen[0].age_ns, None);
        table.leave_cell(0);
        assert!(!table.contains(2));
    }

    /// A state from `robot`, sent and received at [`PING_NS`].
    fn received(robot: u32, seq: u32, geometry: std::sync::Arc<bounds::OwnedState>) -> Received {
        Received {
            geometry: Some(geometry),
            cell: 0,
            robot,
            seq,
            sent_ns: PING_NS,
            received_ns: PING_NS,
        }
    }

    fn seqs(snapshot: &Snapshot) -> Vec<Option<u32>> {
        snapshot.seen.iter().map(|seen| seen.state).collect()
    }

    #[test]
    fn joints_are_stale_past_the_limit_or_stamped_ahead_of_now() {
        assert!(!joints_are_stale(PING_NS, PING_NS));
        assert!(!joints_are_stale(PING_NS, PING_NS + MAX_JOINT_AGE_NS));
        assert!(joints_are_stale(PING_NS, PING_NS + MAX_JOINT_AGE_NS + 1));
        assert!(joints_are_stale(PING_NS + 1, PING_NS));
    }

    #[test]
    fn own_states_are_not_held() {
        let mut table = Neighbours::new(OWN);
        assert_eq!(table.state(received(OWN, 1, ball(0., 1., 0.))), Heard::Own);
        assert_eq!(table.snapshot(PING_NS).seen.as_slice(), []);
    }

    #[test]
    fn age_counts_from_when_the_state_was_stamped() {
        let mut table = synchronised(&[OTHER]);
        let geometry = ball(0., 1., 0.);
        assert_eq!(
            table.state(Received {
                geometry: None,
                received_ns: PING_NS + 300,
                ..received(OTHER, 7, geometry)
            }),
            Heard::Kept
        );
        // 1 ms after the ping, drift adds 200 ns to the bound, and dividing by one less the
        // drift 201 ns more.
        assert_eq!(
            table.snapshot(PING_NS + 1_000_000).seen.as_slice(),
            [Seen {
                geometry: None,
                robot: OTHER,
                seq: 7,
                state: Some(7),
                age_ns: Some(1_000_401),
                delay_ns: Some(0),
            }]
        );
    }

    #[test]
    fn a_time_earlier_than_one_already_given_counts_as_that_time() {
        const US: u64 = 1_000;
        let mut table = synchronised(&[OTHER]);
        table.state(Received {
            geometry: None,
            sent_ns: PING_NS + 500 * US,
            received_ns: PING_NS + 600 * US,
            ..received(OTHER, 1, ball(0., 1., 0.))
        });
        let first = table.snapshot(PING_NS + 700 * US);
        let earlier = table.snapshot(PING_NS + 100 * US);
        assert_eq!(earlier, first);
        assert_eq!(earlier.at_ns, PING_NS + 700 * US);
        // Neither discarded the clock estimate.
        assert_eq!(table.snapshot(PING_NS + 700 * US), first);
    }

    #[test]
    fn a_state_taken_in_after_a_later_snapshot_is_aged_from_that_snapshot() {
        const LATER_NS: u64 = PING_NS + 1_000;
        let mut table = synchronised(&[OTHER]);
        table.snapshot(LATER_NS);
        table.state(received(OTHER, 1, ball(0., 1., 0.)));
        let mut at_once = synchronised(&[OTHER]);
        at_once.state(received(OTHER, 1, ball(0., 1., 0.)));
        assert_eq!(table.snapshot(PING_NS), at_once.snapshot(LATER_NS));
    }

    #[test]
    fn the_age_is_of_the_state_in_use_while_a_newer_one_waits() {
        const HOLD_MS: u32 = 80;
        const NEWER_NS: u64 = PING_NS + 20_000_000;
        const AT_NS: u64 = PING_NS + 90_000_000;
        let mut table = synchronised(&[OTHER]);
        table.set_hold(HOLD_MS);
        table.state(received(OTHER, 1, ball(0., 1., 0.)));
        table.state(Received {
            geometry: None,
            sent_ns: NEWER_NS,
            received_ns: NEWER_NS,
            ..received(OTHER, 2, ball(0., 1., 0.))
        });
        let mut only_older = synchronised(&[OTHER]);
        only_older.set_hold(HOLD_MS);
        only_older.state(received(OTHER, 1, ball(0., 1., 0.)));
        assert_eq!(table.snapshot(AT_NS), only_older.snapshot(AT_NS));
    }

    #[test]
    fn raising_the_injected_delay_keeps_the_state_in_use_until_a_newer_one_has_waited() {
        const HOLD_MS: u32 = 80;
        const HOLD_NS: u64 = 80_000_000;
        const NEWER_NS: u64 = PING_NS + 10_000_000;
        let mut table = synchronised(&[OTHER]);
        table.state(received(OTHER, 1, ball(0., 1., 0.)));
        assert_eq!(seqs(&table.snapshot(PING_NS)), [Some(1)]);
        table.set_hold(HOLD_MS);
        table.state(Received {
            geometry: None,
            sent_ns: NEWER_NS,
            received_ns: NEWER_NS,
            ..received(OTHER, 2, ball(0., 1., 0.))
        });
        assert_eq!(seqs(&table.snapshot(NEWER_NS + HOLD_NS - 1)), [Some(1)]);
        assert_eq!(seqs(&table.snapshot(NEWER_NS + HOLD_NS)), [Some(2)]);
    }

    #[test]
    fn a_seq_that_wraps_counts_as_a_restart_and_a_jump_forward_as_lost_states() {
        let mut table = synchronised(&[OTHER]);
        let heard = [5, 5 + 1_000_000, u32::MAX, 0]
            .map(|seq| table.state(received(OTHER, seq, ball(0., 1., 0.))));
        assert_eq!(
            heard,
            [Heard::Kept, Heard::Kept, Heard::Kept, Heard::Restarted]
        );
        assert_eq!(table.snapshot(PING_NS).seen[0].age_ns, None);
    }

    #[test]
    fn state_is_used_only_once_it_has_been_held_for_the_injected_delay() {
        const HOLD_MS: u32 = 80;
        const HOLD_NS: u64 = 80_000_000;
        const FIRST_NS: u64 = PING_NS + 1_000;
        const SECOND_NS: u64 = FIRST_NS + 20_000_000;
        let mut table = synchronised(&[OTHER]);
        table.set_hold(HOLD_MS);
        table.state(Received {
            geometry: None,
            sent_ns: FIRST_NS,
            received_ns: FIRST_NS,
            ..received(OTHER, 1, ball(0., 1., 0.))
        });
        table.state(Received {
            geometry: None,
            sent_ns: SECOND_NS,
            received_ns: SECOND_NS,
            ..received(OTHER, 2, ball(0., 1., 0.))
        });

        let before = table.snapshot(FIRST_NS + HOLD_NS - 1);
        assert_eq!(seqs(&before), [None]);
        assert_eq!(before.seen[0].age_ns, None);
        assert_eq!(before.hold_ns, HOLD_NS);

        assert_eq!(seqs(&table.snapshot(FIRST_NS + HOLD_NS)), [Some(1)]);
        assert_eq!(seqs(&table.snapshot(SECOND_NS + HOLD_NS - 1)), [Some(1)]);
        assert_eq!(seqs(&table.snapshot(SECOND_NS + HOLD_NS)), [Some(2)]);
    }

    #[test]
    fn shortening_the_injected_delay_releases_what_was_waiting() {
        let mut table = synchronised(&[OTHER]);
        table.set_hold(80);
        table.state(received(OTHER, 1, ball(0., 1., 0.)));
        table.state(Received {
            geometry: None,
            sent_ns: PING_NS + 10,
            received_ns: PING_NS + 10,
            ..received(OTHER, 2, ball(0., 1., 0.))
        });
        assert_eq!(seqs(&table.snapshot(PING_NS + 20)), [None]);
        table.set_hold(0);
        assert_eq!(seqs(&table.snapshot(PING_NS + 20)), [Some(2)]);
    }

    #[test]
    fn injected_delay_is_capped() {
        let mut table = Neighbours::new(OWN);
        table.set_hold(MAX_HOLD_MS + 1);
        assert_eq!(table.snapshot(0).hold_ns, 2_000_000_000);
    }

    #[test]
    fn states_no_newer_than_the_last_are_dropped_within_the_reorder_window() {
        let mut table = synchronised(&[OTHER]);
        let heard = [100, 100, 99, 100 - REORDER_WINDOW, 101]
            .map(|seq| table.state(received(OTHER, seq, ball(0., 1., 0.))));
        assert_eq!(
            heard,
            [
                Heard::Kept,
                Heard::Duplicate,
                Heard::Late,
                Heard::Late,
                Heard::Kept
            ]
        );
        assert_eq!(seqs(&table.snapshot(PING_NS)), [Some(101)]);
    }

    #[test]
    fn neighbour_whose_seq_falls_past_the_window_has_restarted_and_loses_its_clock() {
        const RESTART_SEQ: u32 = 100 - REORDER_WINDOW - 1;
        let mut table = synchronised(&[OTHER]);
        table.state(received(OTHER, 100, ball(0., 1., 0.)));
        assert_eq!(table.snapshot(PING_NS).seen[0].age_ns, Some(0));
        // A ping still waiting when the restart shows.
        table.ping(OTHER, PING_NS + 1);

        assert_eq!(
            table.state(Received {
                geometry: None,
                received_ns: PING_NS + 2,
                ..received(OTHER, RESTART_SEQ, ball(0., 1., 0.))
            }),
            Heard::Restarted
        );
        let after = table.snapshot(PING_NS + 2);
        assert_eq!(seqs(&after), [Some(RESTART_SEQ)]);
        assert_eq!(after.seen[0].age_ns, None);
        assert_eq!(after.seen[0].delay_ns, None);
        assert_eq!(
            table.pong(OTHER, instant_exchange(PING_NS + 1)),
            Ponged::Unmatched
        );
    }

    #[test]
    fn pong_counts_once_and_only_for_a_ping_sent_to_that_robot() {
        let mut table = Neighbours::new(OWN);
        table.ping(OTHER, PING_NS);
        assert_eq!(
            table.pong(THIRD, instant_exchange(PING_NS)),
            Ponged::Unmatched
        );
        assert_eq!(
            table.pong(OTHER, instant_exchange(PING_NS + 1)),
            Ponged::Unmatched
        );
        assert_eq!(
            table.pong(OTHER, instant_exchange(PING_NS)),
            Ponged::Recorded
        );
        assert_eq!(
            table.pong(OTHER, instant_exchange(PING_NS)),
            Ponged::Unmatched
        );
    }

    #[test]
    fn robot_that_only_answers_pings_is_not_a_neighbour_and_its_clock_is_ready_when_it_is() {
        let mut table = synchronised(&[OTHER]);
        let before = table.snapshot(PING_NS);
        assert_eq!(before.seen.as_slice(), []);
        assert_eq!(
            before.robot_clearance(OWN, Some(&ball(0., 1., 0.))),
            Answer::NoNeighbours
        );
        table.state(received(OTHER, 1, ball(0., 1., 0.)));
        assert_eq!(table.snapshot(PING_NS).seen[0].age_ns, Some(0));
    }

    #[test]
    fn pong_no_network_could_produce_is_refused_and_uses_up_its_ping() {
        let mut table = Neighbours::new(OWN);
        table.ping(OTHER, PING_NS);
        let impossible = Exchange {
            pong_received_ns: PING_NS - 1,
            ..instant_exchange(PING_NS)
        };
        assert_eq!(
            table.pong(OTHER, impossible),
            Ponged::Refused(ClockError::TimesRunBackwards)
        );
        assert_eq!(
            table.pong(OTHER, instant_exchange(PING_NS)),
            Ponged::Unmatched
        );
    }

    #[test]
    fn oldest_ping_is_forgotten_when_too_many_wait() {
        let mut table = Neighbours::new(OWN);
        (0..=MAX_OUTSTANDING_PINGS as u64).for_each(|sent| table.ping(OTHER, PING_NS + sent));
        assert_eq!(
            table.pong(OTHER, instant_exchange(PING_NS)),
            Ponged::Unmatched
        );
        assert_eq!(
            table.pong(OTHER, instant_exchange(PING_NS + 1)),
            Ponged::Recorded
        );
    }

    #[test]
    fn states_past_the_backlog_are_dropped_until_the_delay_releases_some() {
        let mut table = synchronised(&[OTHER]);
        table.set_hold(MAX_HOLD_MS);
        let mut hear = |seq: u32| table.state(received(OTHER, seq, ball(0., 1., 0.)));
        assert!((0..MAX_WAITING as u32).all(|seq| hear(seq) == Heard::Kept));
        assert_eq!(hear(MAX_WAITING as u32), Heard::Backlog);
        let released_ns = PING_NS + u64::from(MAX_HOLD_MS) * NS_PER_MS;
        assert_eq!(
            seqs(&table.snapshot(released_ns)),
            [Some(MAX_WAITING as u32 - 1)]
        );
    }

    #[test]
    fn robot_past_the_table_size_is_not_held_and_makes_clearance_untrusted() {
        let first_ids = 2..2 + MAX_NEIGHBOURS as u32;
        let one_more = first_ids.end;
        let mut table = synchronised(&first_ids.clone().collect::<Vec<_>>());
        first_ids.for_each(|robot| {
            table.state(received(robot, 1, ball(10., 1., 0.)));
        });
        assert_eq!(
            table.state(received(one_more, 1, ball(10., 1., 0.))),
            Heard::TableFull
        );
        let snapshot = table.snapshot(PING_NS);
        assert_eq!(snapshot.seen.len(), MAX_NEIGHBOURS);
        assert_eq!(
            snapshot.robot_clearance(OWN, Some(&ball(0., 1., 0.))),
            Answer::Untrusted {
                neighbour: one_more
            }
        );
    }

    #[test]
    fn robots_that_have_only_answered_pings_take_no_neighbour_place() {
        let ids = (2..2 + 2 * MAX_NEIGHBOURS as u32).collect::<Vec<_>>();
        let mut table = synchronised(&ids);
        let (publishing, too_many) = ids.split_at(MAX_NEIGHBOURS);
        assert!(
            publishing
                .iter()
                .all(|robot| table.state(received(*robot, 1, ball(10., 1., 0.))) == Heard::Kept)
        );
        assert_eq!(
            table.state(received(too_many[0], 1, ball(10., 1., 0.))),
            Heard::TableFull
        );
        // Its clock is still kept.
        table.ping(too_many[0], PING_NS + 1);
        assert_eq!(
            table.pong(too_many[0], instant_exchange(PING_NS + 1)),
            Ponged::Recorded
        );
    }

    #[test]
    fn pings_to_and_pongs_from_this_robot_are_ignored() {
        let mut table = Neighbours::new(OWN);
        table.ping(OWN, PING_NS);
        assert_eq!(
            table.pong(OWN, instant_exchange(PING_NS)),
            Ponged::Unmatched
        );
        assert_eq!(table.snapshot(PING_NS).seen.as_slice(), []);
    }

    #[test]
    fn clearance_with_nothing_heard_is_no_neighbours() {
        let snapshot = Neighbours::new(OWN).snapshot(PING_NS);
        assert_eq!(
            snapshot.robot_clearance(OWN, Some(&ball(0., 1., 0.))),
            Answer::NoNeighbours
        );
        assert_eq!(snapshot.view(), []);
    }

    fn slider() -> Shape {
        const LINKS: &[LinkSize] = &[
            LinkSize::new("base", 0., 0., None),
            LinkSize::new("ball", 0.005, 0.005, None),
        ];
        Shape::new(
            Model::RebotArm,
            r#"<robot name="slider"><link name="base"/><link name="ball">
            <collision><geometry><sphere radius="0.005"/></geometry></collision></link>
            <joint name="slide" type="prismatic"><parent link="base"/><child link="ball"/>
            <axis xyz="1 0 0"/><limit lower="-1" upper="1" effort="1" velocity="1"/>
            </joint></robot>"#,
            &Sizes {
                base_height: 0.,
                links: LINKS,
            },
            &Limits::of(Model::RebotArm),
        )
        .expect("prismatic sphere model")
    }

    #[test]
    fn crossing_endpoint_gain_does_not_authorize_the_real_limiter() {
        let shape = slider();
        let pose = Pose {
            x: 0.,
            y: 0.,
            yaw: 0.,
        };
        let mut motion =
            crate::motion::Motion::new(Model::RebotArm, shape.tree(), pose, "still", 0, 1.)
                .expect("slider controller");
        motion.target(pose, &[0.05]);
        let mut table = synchronised(&[OTHER]);
        table.state(received(OTHER, 1, ball(0.02, 0.005, 0.)));
        let snapshot = table.snapshot(PING_NS);
        let current = shape
            .positioned(pose, motion.joints())
            .expect("current sphere");
        let plan = shape
            .positioned(pose, &motion.plan())
            .expect("endpoint sphere");
        let other = ball(0.02, 0.005, 0.);
        let gain = plan.gap(&other, 0.).expect("endpoint gap")
            - current.gap(&other, 0.).expect("current gap");
        assert!((gain - 0.01).abs() < 1e-6);
        let mut unsafe_motion = motion.clone();
        unsafe_motion.step(10_000_000, f64::from(gain / crate::motion::MARGIN_M));
        assert!((unsafe_motion.joints()[0] - 0.002).abs() < 1e-6);
        for _ in 1..4 {
            unsafe_motion.step(10_000_000, f64::from(gain / crate::motion::MARGIN_M));
        }
        assert!(
            shape
                .positioned(pose, unsafe_motion.joints())
                .expect("unsafe fourth step")
                .gap(&other, 0.)
                .expect("crossing gap")
                < 0.
        );
        for _ in 0..20 {
            let answer = snapshot.motion_clearance(OWN, Some(&current), Some(&plan));
            assert_eq!(crate::motion::speed_scale(answer), 0.);
            let scale = motion.speed_scale(answer);
            motion.step(10_000_000, scale);
            assert_eq!(motion.joints(), &[0.]);
        }
    }

    #[test]
    fn retreat_cannot_cross_a_cone_distant_at_both_endpoints() {
        let current = ball(0., 0.005, 0.);
        let plan = ball(1., 0.005, 0.);
        let mut table = synchronised(&[OTHER, THIRD]);
        table.state(received(OTHER, 1, ball(-0.03, 0.005, 0.)));
        table.state(received(THIRD, 1, ball(0.5, 0.005, 0.)));
        let answer = table
            .snapshot(PING_NS)
            .motion_clearance(OWN, Some(&current), Some(&plan));
        assert!(matches!(
            answer,
            Answer::Measured {
                retreat_gain_m: 0.,
                ..
            }
        ));
    }

    #[test]
    fn retreat_permission_locks_the_queried_corridor_and_expires() {
        let shape = slider();
        let pose = Pose {
            x: 0.,
            y: 0.,
            yaw: 0.,
        };
        let mut motion =
            crate::motion::Motion::new(Model::RebotArm, shape.tree(), pose, "still", 0, 1.)
                .expect("slider controller");
        motion.target(pose, &[-0.05]);
        let mut table = synchronised(&[OTHER]);
        table.state(received(OTHER, 1, ball(0.03, 0.005, 0.)));
        let snapshot = table.snapshot(PING_NS);
        let current = shape
            .positioned(pose, motion.joints())
            .expect("current sphere");
        let plan = shape
            .positioned(pose, &motion.plan())
            .expect("planned sphere");
        let answer = snapshot.motion_clearance(OWN, Some(&current), Some(&plan));
        let scale = motion.speed_scale(answer);
        assert!(scale > 0.);
        motion.target(pose, &[0.05]);
        motion.step(10_000_000, scale);
        assert!(
            motion.joints()[0] < 0.,
            "a changed target cannot reuse permission"
        );
        assert!(!motion.expire_retreat(crate::motion::MAX_STEP_NS));
        assert!(motion.expire_retreat(crate::motion::MAX_STEP_NS + 1));
    }

    #[test]
    fn simultaneous_limited_retreats_do_not_enter_each_other() {
        let shape = slider();
        let mut motions = [0., 0.03].map(|x| {
            crate::motion::Motion::new(
                Model::RebotArm,
                shape.tree(),
                Pose { x, y: 0., yaw: 0. },
                "still",
                0,
                1.,
            )
            .expect("slider controller")
        });
        for (motion, target) in motions.iter_mut().zip([-0.05, 0.05]) {
            motion.target(motion.pose(), &[target]);
        }
        for _ in 0..5 {
            let states = motions.each_ref().map(|m| {
                std::sync::Arc::new(
                    shape
                        .positioned(m.pose(), m.joints())
                        .expect("sphere state"),
                )
            });
            let before = states[0].gap(&states[1], 0.).expect("pair gap");
            assert!(before > 0.);
            let answers = std::array::from_fn::<_, 2, _>(|i| {
                let mut table = synchronised(&[OTHER]);
                table.state(received(OTHER, 1, states[1 - i].clone()));
                let plan = shape
                    .positioned(motions[i].pose(), &motions[i].plan())
                    .expect("plan");
                table
                    .snapshot(PING_NS)
                    .motion_clearance(OWN, Some(&states[i]), Some(&plan))
            });
            for (motion, answer) in motions.iter_mut().zip(answers) {
                let scale = motion.speed_scale(answer);
                assert!(scale > 0.);
                motion.step(10_000_000, scale);
            }
            let after = motions.each_ref().map(|m| {
                shape
                    .positioned(m.pose(), m.joints())
                    .expect("executed sphere state")
            });
            assert!(after[0].gap(&after[1], 0.).expect("executed gap") >= before);
        }
    }

    #[test]
    fn overlap_refuses_then_fresh_separated_cone_allows_retreat_below_margin() {
        // Reproduce H's 49.5 mm plan and an arm retreat whose plan is only 24 mm
        // clear of the aged cone (current gap -57 mm). Refuse that certificate;
        // a fresh separated cone is required before granting retreat.
        let boundary = 4.
            - ball(0., 0.5, 0.)
                .gap(&ball(4., 0.5, 0.), 0.)
                .expect("sphere gap");
        let mut human_view = synchronised(&[OTHER]);
        human_view.state(received(OTHER, 1, ball(boundary + 0.0495, 0.5, 0.)));
        let human = ball(0., 0.5, 0.);
        let held = human_view
            .snapshot(PING_NS)
            .motion_clearance(OWN, Some(&human), Some(&human));
        assert_eq!(crate::motion::speed_scale(held), 0.);
        let mut arm_view = synchronised(&[OTHER]);
        arm_view.state(received(OTHER, 1, ball(boundary - 0.057, 0.5, 0.)));
        let snapshot = arm_view.snapshot(PING_NS);
        let current = ball(0., 0.5, 0.);
        let retreat = ball(-0.081, 0.5, 0.);
        assert_eq!(
            crate::motion::speed_scale(snapshot.robot_clearance(OWN, Some(&retreat))),
            0.
        );
        let refused = snapshot.motion_clearance(OWN, Some(&current), Some(&retreat));
        assert_eq!(crate::motion::speed_scale(refused), 0.);
        assert!(matches!(held, Answer::Measured { gap_m, .. } if (gap_m - 0.0495).abs() < 1e-5));
        // Refresh the deliberately conservative fixture: the current cone now
        // has 7 mm separation, while a 17 mm retreat still ends below margin.
        arm_view.state(received(OTHER, 2, ball(boundary + 0.007, 0.5, 0.)));
        let snapshot = arm_view.snapshot(PING_NS);
        let retreat = ball(-0.017, 0.5, 0.);
        let allowed = snapshot.motion_clearance(OWN, Some(&current), Some(&retreat));
        assert!(crate::motion::speed_scale(allowed) > 0.);
        assert!(
            matches!(allowed, Answer::Measured { gap_m, retreat_gain_m, .. }
            if (gap_m - 0.024).abs() < 1e-5 && retreat_gain_m > 0.016)
        );
        // Advance the retreat under the controller's permission, then publish each
        // actual step to H. Without the gain rule the first step is zero forever.
        let mut x = 0.;
        let mut resumed = false;
        for seq in 2..=1502 {
            let current = ball(x, 0.5, 0.);
            let plan = ball(x - 0.081, 0.5, 0.);
            let permission = snapshot.motion_clearance(OWN, Some(&current), Some(&plan));
            x -= 0.005 * crate::motion::speed_scale(permission) as f32;
            human_view.state(received(OTHER, seq, ball(boundary + 0.0495 - x, 0.5, 0.)));
            let answer =
                human_view
                    .snapshot(PING_NS)
                    .motion_clearance(OWN, Some(&human), Some(&human));
            if matches!(answer, Answer::Measured { gap_m, .. } if gap_m >= crate::motion::SLOW_DOWN_M)
            {
                resumed = true;
                break;
            }
        }
        assert!(
            resumed,
            "retreat must open H's restart clearance within 15 s"
        );
    }

    #[test]
    fn retreat_must_improve_every_close_neighbour_and_have_bounded_ages() {
        let boundary = 4.
            - ball(0., 0.5, 0.)
                .gap(&ball(4., 0.5, 0.), 0.)
                .expect("sphere gap");
        let mut table = synchronised(&[OTHER, THIRD]);
        table.state(received(OTHER, 1, ball(boundary + 0.02, 0.5, 0.)));
        table.state(received(THIRD, 1, ball(-boundary - 0.10, 0.5, 0.)));
        let current = ball(0., 0.5, 0.);
        let retreat = ball(-0.01, 0.5, 0.);
        let mut snapshot = table.snapshot(PING_NS);
        let answer = snapshot.motion_clearance(OWN, Some(&current), Some(&retreat));
        assert!(matches!(
            answer,
            Answer::Measured {
                retreat_gain_m: 0.,
                ..
            }
        ));
        assert_eq!(crate::motion::speed_scale(answer), 0.);
        snapshot.seen[1].age_ns = None;
        assert!(matches!(
            snapshot.motion_clearance(OWN, Some(&current), Some(&retreat)),
            Answer::Untrusted { .. }
        ));
    }

    #[test]
    fn clearance_is_the_gap_to_the_nearest_cone_at_its_age() {
        const AGE_NS: u64 = 250_000_000;
        let mut table = synchronised(&[OTHER, THIRD]);
        // Surfaces 4 − 0.5 − 0.25 = 3.25 apart, and the neighbour's grows by 2 × 0.25.
        table.state(received(OTHER, 1, ball(4., 0.25, 2.)));
        table.state(received(THIRD, 1, ball(-8., 0.5, 0.)));
        let mut snapshot = table.snapshot(PING_NS);
        snapshot.seen[0].age_ns = Some(AGE_NS);
        assert_eq!(
            snapshot.robot_clearance(OWN, Some(&ball(0., 0.5, 0.))),
            Answer::Measured {
                gap_m: ball(0., 0.5, 0.)
                    .gap(&ball(4., 0.25, 2.), 0.25)
                    .expect("gap"),
                neighbour: OTHER,
                neighbour_age_ns: AGE_NS,
                retreat_gain_m: 0.,
                watched_pose: None,
            }
        );
    }

    #[test]
    fn clearance_is_untrusted_until_a_ping_is_answered() {
        // Surfaces 3.25 apart, less 2 m/s for 3 ns, which rounds to the next `f32` below.
        let gap_after_3_ns = ball(0., 0.5, 0.)
            .gap(&ball(4., 0.25, 2.), clock::seconds_up(3))
            .expect("gap");
        let mut table = Neighbours::new(OWN);
        table.state(received(OTHER, 1, ball(4., 0.25, 2.)));
        let unsynchronised = table.snapshot(PING_NS + 1);
        assert_eq!(unsynchronised.seen[0].age_ns, None);
        assert_eq!(
            unsynchronised.robot_clearance(OWN, Some(&ball(0., 0.5, 0.))),
            Answer::Untrusted { neighbour: OTHER }
        );

        table.ping(OTHER, PING_NS + 2);
        table.pong(OTHER, instant_exchange(PING_NS + 2));
        assert_eq!(
            table
                .snapshot(PING_NS + 2)
                .robot_clearance(OWN, Some(&ball(0., 0.5, 0.))),
            Answer::Measured {
                gap_m: gap_after_3_ns,
                neighbour: OTHER,
                neighbour_age_ns: 3,
                retreat_gain_m: 0.,
                watched_pose: None,
            }
        );
    }

    #[test]
    fn clearance_is_untrusted_for_a_state_stamped_ahead_of_the_clock_estimate() {
        let mut table = synchronised(&[OTHER]);
        table.state(Received {
            geometry: None,
            sent_ns: PING_NS + 10,
            ..received(OTHER, 1, ball(4., 0.25, 2.))
        });
        assert_eq!(
            table
                .snapshot(PING_NS)
                .robot_clearance(OWN, Some(&ball(0., 0.5, 0.))),
            Answer::Untrusted { neighbour: OTHER }
        );
    }

    #[test]
    fn clearance_is_untrusted_for_what_gives_no_finite_gap() {
        let own = ball(0., 0.5, 0.);
        let mut waiting = synchronised(&[OTHER]);
        waiting.set_hold(1);
        waiting.state(received(OTHER, 1, ball(4., 0.25, 2.)));

        let mut shapeless = synchronised(&[OTHER]);
        shapeless.state(Received {
            geometry: None,
            ..received(OTHER, 1, ball(0., 1., 0.))
        });

        for (case, mut table) in [("waiting", waiting), ("shapeless", shapeless)] {
            assert_eq!(
                table
                    .snapshot(PING_NS + 1_000)
                    .robot_clearance(OWN, Some(&own)),
                Answer::Untrusted { neighbour: OTHER },
                "{case}"
            );
        }

        let mut everywhere = synchronised(&[OTHER]);
        everywhere.state(received(OTHER, 1, ball(4., 0.25, 2.)));
        let mut snapshot = everywhere.snapshot(PING_NS);
        // This speed and age produce a gap beyond finite f32 metres.
        snapshot.seen[0].age_ns = Some(u64::MAX);
        snapshot.seen[0].geometry = Some(ball(4., 0.25, f32::MAX));
        assert_eq!(
            snapshot.robot_clearance(OWN, Some(&own)),
            Answer::Untrusted { neighbour: OTHER }
        );

        assert_eq!(
            synchronised(&[])
                .snapshot(PING_NS)
                .robot_clearance(OWN, None),
            Answer::Untrusted { neighbour: OWN }
        );
    }

    #[test]
    fn view_lists_each_state_in_use_with_its_age_delay_and_the_injected_delay() {
        let mut table = Neighbours::new(OWN);
        table.ping(OTHER, PING_NS);
        table.pong(
            OTHER,
            Exchange {
                ping_sent_ns: PING_NS,
                ping_received_ns: PING_NS + 300,
                pong_sent_ns: PING_NS + 300,
                pong_received_ns: PING_NS + 500,
            },
        );
        table.set_hold(1);
        table.state(received(OTHER, 9, ball(0., 1., 0.)));
        table.state(received(THIRD, 4, ball(0., 1., 0.)));
        table.state(Received {
            geometry: None,
            received_ns: PING_NS + 1,
            ..received(4, 1, ball(0., 1., 0.))
        });
        // 1 ms after the ping: the ping's 300 ns out, 200 ns of drift, and 201 ns for dividing
        // by one less the drift.
        assert_eq!(
            table.snapshot(PING_NS + 1_000_000).view(),
            [
                ViewEntry {
                    robot: OTHER,
                    seq: 9,
                    age_ns: 1_000_701,
                    delay_ns: 500,
                    injected_ns: 1_000_000,
                },
                ViewEntry {
                    robot: THIRD,
                    seq: 4,
                    age_ns: wire::AGE_UNBOUNDED,
                    delay_ns: wire::DELAY_UNKNOWN,
                    injected_ns: 1_000_000,
                },
                ViewEntry {
                    robot: 4,
                    seq: 1,
                    age_ns: wire::AGE_UNBOUNDED,
                    delay_ns: wire::DELAY_UNKNOWN,
                    injected_ns: 1_000_000,
                },
            ]
        );
    }

    #[test]
    fn a_round_trip_too_long_for_a_view_is_not_taken_for_unknown() {
        const LONG_NS: u64 = 5_000_000_000;
        let mut table = Neighbours::new(OWN);
        table.ping(OTHER, PING_NS);
        let slow = Exchange {
            pong_received_ns: PING_NS + LONG_NS,
            ..instant_exchange(PING_NS)
        };
        assert_eq!(table.pong(OTHER, slow), Ponged::Recorded);
        table.state(Received {
            geometry: None,
            received_ns: PING_NS + LONG_NS,
            ..received(OTHER, 1, ball(0., 1., 0.))
        });
        let view = table.snapshot(PING_NS + LONG_NS).view();
        assert_eq!(view[0].delay_ns, wire::DELAY_UNKNOWN - 1);
    }

    /// A shoulder turning about Z between −1 and 1, with an arm 1 m long along X.
    const ONE_JOINT_ARM: &str = r#"
        <robot name="one">
          <link name="base"><collision><geometry>
            <box size="0.25 0.25 0.25"/>
          </geometry></collision></link>
          <link name="arm"><collision><geometry>
            <box size="1 0.25 0.25"/>
          </geometry></collision></link>
          <joint name="shoulder" type="revolute">
            <parent link="base"/> <child link="arm"/>
            <axis xyz="0 0 1"/>
            <limit lower="-1" upper="1" velocity="2"/>
          </joint>
        </robot>"#;

    const ONE_JOINT_SIZES: Sizes = Sizes {
        base_height: 0.5,
        links: &[
            LinkSize::new("base", 0.125, 0.125, None),
            LinkSize::new("arm", 0.125, 1.125, Some([1., 0., 0.])),
        ],
    };

    fn shape() -> Shape {
        let limits = Limits {
            base_speed: 0.,
            base_turn_rate: 0.,
            joint_turn_rate: 1.,
        };
        Shape::new(Model::RebotArm, ONE_JOINT_ARM, &ONE_JOINT_SIZES, &limits)
            .expect("the test's sizes name every link")
    }

    const JOINT_STATE_NS: u64 = 5_000_000;

    fn joint_state(model: Model, joint: f32) -> Message {
        Message {
            robot: OWN,
            seq: 9,
            sent_ns: JOINT_STATE_NS,
            body: wire::Body::State(State {
                ballistic: None,
                box_event: None,
                model,
                cell: 0,
                pose: Pose {
                    x: 2.,
                    y: 0.,
                    yaw: 0.,
                },
                horizon_ms: 200,
                joints: vec![joint],
                plan: vec![0.5],
                model_id: shape().id(),
            }),
        }
    }

    fn ingest(
        table: &mut Neighbours,
        models: &bounds::Models,
        message: &wire::Message,
        received_ns: u64,
    ) -> Heard {
        super::ingest(
            table,
            &mut bounds::Workspace::default(),
            models,
            message,
            received_ns,
        )
        .expect("valid state")
    }

    #[test]
    fn reconstruction_failure_drops_geometry_queue_and_clock_but_keeps_membership() {
        let xml = crate::cells::ARM_URDF.replace(
            "</link>",
            "<collision><geometry><box size='0.01 0.01 0.01'/></geometry></collision></link>",
        );
        let shape = Shape::from_urdf(Model::RebotArm, &xml).expect("arm with mimic fingers");
        let models = bounds::Models::new([shape.clone()]);
        for existing in [false, true] {
            for restart in [false, true] {
                let mut table = synchronised(&[OTHER]);
                let mut message = joint_state(Model::RebotArm, 0.);
                message.robot = OTHER;
                message.sent_ns = PING_NS;
                message.seq = 100;
                if let wire::Body::State(state) = &mut message.body {
                    state.model_id = shape.id();
                    state.joints = vec![0.; shape.tree().joint_count()];
                    state.pose.x = 3.;
                }
                if existing {
                    assert_eq!(ingest(&mut table, &models, &message, PING_NS), Heard::Kept);
                    assert!(table.snapshot(PING_NS).seen[0].geometry.is_some());
                    table.set_hold(100);
                    message.seq = 101;
                    assert_eq!(ingest(&mut table, &models, &message, PING_NS), Heard::Kept);
                }
                message.seq = if restart { 1 } else { 102 };
                if let wire::Body::State(state) = &mut message.body {
                    state.pose.x = 0.;
                    state.joints[6] = 0.01;
                }
                assert!(matches!(
                    super::ingest(
                        &mut table,
                        &mut bounds::Workspace::default(),
                        &models,
                        &message,
                        PING_NS
                    ),
                    Err(TwinError::MimicMismatch)
                ));
                assert!(table.contains(OTHER));
                let snapshot = table.snapshot(PING_NS);
                assert_eq!(snapshot.seen[0].geometry, None);
                assert_eq!(snapshot.seen[0].age_ns, None);
                assert_eq!(table.diagnostics()[0].waiting, 0);
                assert_eq!(table.diagnostics()[0].exchange, None);
                let own = bounds::Workspace::default()
                    .robot_state(
                        &shape,
                        Pose {
                            x: 0.,
                            y: 0.,
                            yaw: 0.,
                        },
                        &vec![0.; shape.tree().joint_count()],
                    )
                    .expect("own state")
                    .expect("known model");
                assert_eq!(
                    snapshot.robot_clearance(OWN, Some(&own)),
                    Answer::Untrusted { neighbour: OTHER }
                );
                message.seq += 1;
                if let wire::Body::State(state) = &mut message.body {
                    state.joints[6] = 0.;
                }
                table.set_hold(0);
                assert_eq!(ingest(&mut table, &models, &message, PING_NS), Heard::Kept);
                assert_eq!(
                    table.snapshot(PING_NS).robot_clearance(OWN, Some(&own)),
                    Answer::Untrusted { neighbour: OTHER }
                );
                table.ping(OTHER, PING_NS);
                assert_eq!(
                    table.pong(OTHER, instant_exchange(PING_NS)),
                    Ponged::Recorded
                );
                assert!(matches!(
                    table.snapshot(PING_NS).robot_clearance(OWN, Some(&own)),
                    Answer::Measured { .. }
                ));
            }
        }
    }

    #[test]
    fn wire_preparation_has_independent_sample_time_bounds() {
        let shape = shape();
        let models = bounds::Models::new([shape.clone()]);
        let mut workspace = bounds::Workspace::default();
        let message = wire::Message::decode(
            &joint_state(Model::RebotArm, 0.)
                .encode()
                .expect("state encodes"),
        )
        .expect("state decodes");
        let wire::Body::State(mut state) = message.body else {
            panic!("state fixture");
        };
        for joint in [-1., 1.] {
            state.joints[0] = joint;
            assert_eq!(
                workspace
                    .prepare(&models, &state)
                    .expect("boundary pose")
                    .expect("known identity")
                    .as_slice(),
                shape
                    .capsules(state.pose, &state.joints)
                    .expect("independent allocating path")
            );
        }
        state.model = Model::Rpo;
        assert!(matches!(
            workspace.prepare(&models, &state),
            Err(TwinError::WrongModel { .. })
        ));
        state.model = Model::RebotArm;
        state.joints[0] = 2.;
        assert!(matches!(
            workspace.prepare(&models, &state),
            Err(TwinError::Kinematics(_))
        ));
        state.model_id[0] ^= 1;
        assert_eq!(
            workspace
                .prepare(&models, &state)
                .expect("unknown identity"),
            None
        );
    }

    #[test]
    fn unknown_identity_holds_controller_until_known_state_and_clock_recover() {
        let own_shape = shape();
        let own = own_shape
            .positioned(
                Pose {
                    x: 0.,
                    y: 0.,
                    yaw: 0.,
                },
                &[0.],
            )
            .expect("own pose");
        let models = bounds::Models::new([own_shape]);
        for previously_known in [false, true] {
            let mut table = synchronised(&[OTHER]);
            let mut message = joint_state(Model::RebotArm, 0.);
            message.robot = OTHER;
            message.sent_ns = PING_NS;
            if previously_known {
                assert_eq!(ingest(&mut table, &models, &message, PING_NS), Heard::Kept);
                table.snapshot(PING_NS);
            }
            message.seq += 1;
            if let wire::Body::State(state) = &mut message.body {
                state.model_id[0] ^= 1;
            }
            assert_eq!(
                ingest(&mut table, &models, &message, PING_NS),
                Heard::UnknownModel
            );
            assert_eq!(
                table.snapshot(PING_NS).robot_clearance(OWN, Some(&own)),
                Answer::Untrusted { neighbour: OTHER }
            );
            assert!(table.contains(OTHER));
            message.seq += 1;
            if let wire::Body::State(state) = &mut message.body {
                state.model_id = shape().id();
            }
            assert_eq!(ingest(&mut table, &models, &message, PING_NS), Heard::Kept);
            assert_eq!(
                table.snapshot(PING_NS).robot_clearance(OWN, Some(&own)),
                Answer::Untrusted { neighbour: OTHER }
            );
            table.ping(OTHER, PING_NS);
            assert_eq!(
                table.pong(OTHER, instant_exchange(PING_NS)),
                Ponged::Recorded
            );
            assert!(matches!(
                table.snapshot(PING_NS).robot_clearance(OWN, Some(&own)),
                Answer::Measured {
                    neighbour: OTHER,
                    ..
                }
            ));
        }
    }

    #[test]
    fn fresh_state_replaces_held_sample_and_duplicate_only_adds_membership() {
        let mut table = synchronised(&[OTHER]);
        table.state(received(OTHER, 1, ball(0., 1., 0.)));
        table.snapshot(PING_NS);
        table.admission(OTHER, 0, 2).expect("new sample");
        let mut fresh = received(OTHER, 2, ball(1., 1., 0.));
        fresh.sent_ns = PING_NS + 10;
        fresh.received_ns = PING_NS + 20;
        assert_eq!(table.commit(fresh, true), Heard::Kept);
        assert_eq!(table.admission(OTHER, 1, 2), Err(Heard::Duplicate));
        table.snapshot(PING_NS + 30);
        assert_eq!(
            table.diagnostics().as_slice(),
            [Diagnostic {
                robot: OTHER,
                seq: Some(2),
                sent_ns: Some(PING_NS + 10),
                received_ns: Some(PING_NS + 20),
                waiting: 0,
                exchange: Some(instant_exchange(PING_NS)),
                lead_ns: Some(0),
            }]
        );
        assert!(!table.leave(OTHER, 0, 2));
        assert!(table.contains(OTHER));
        assert!(table.leave(OTHER, 1, 2));
    }

    #[test]
    fn serial_ingest_preserves_discovery_cells_sequences_and_departures() {
        let models = bounds::Models::new([shape()]);
        let mut table = Neighbours::new(OWN);
        let mut message = joint_state(Model::RebotArm, 0.);
        message.robot = OTHER;
        message.seq = 2;
        assert_eq!(ingest(&mut table, &models, &message, 0), Heard::Kept);
        if let wire::Body::State(state) = &mut message.body {
            state.cell = 1;
        }
        assert_eq!(ingest(&mut table, &models, &message, 0), Heard::Duplicate);
        assert!(!table.leave(OTHER, 0, 3));
        assert!(table.contains(OTHER));
        message.seq = 3;
        assert_eq!(ingest(&mut table, &models, &message, 0), Heard::Kept);
        message.seq = 2;
        assert_eq!(ingest(&mut table, &models, &message, 0), Heard::Late);
        assert_eq!(table.snapshot(0).seen[0].seq, 3);
        assert!(table.leave(OTHER, 1, 3));
        assert_eq!(table.snapshot(0).seen.len(), 0);
        // First discovery and the first additional cell both commit before a queued LEAVE.
        for unknown in [false, true] {
            message.seq = 4;
            if let wire::Body::State(state) = &mut message.body {
                state.cell = 0;
                state.model_id = if unknown { [0; 32] } else { shape().id() };
            }
            let expected = if unknown {
                Heard::UnknownModel
            } else {
                Heard::Kept
            };
            assert_eq!(ingest(&mut table, &models, &message, 0), expected);
            if let wire::Body::State(state) = &mut message.body {
                state.cell = 1;
            }
            message.seq = 5;
            assert_eq!(ingest(&mut table, &models, &message, 0), expected);
            assert!(!table.leave(OTHER, 1, 6));
            assert!(table.leave(OTHER, 0, 6));
            assert_eq!(table.snapshot(0).seen.len(), 0);
        }
    }

    #[test]
    fn discovery_is_untrusted_during_preparation_and_unrelated_commits_cannot_erase_it() {
        let mut table = Neighbours::new(OWN);
        table.admission(OTHER, 0, 1).expect("admission");
        assert_eq!(
            table
                .snapshot(0)
                .robot_clearance(OWN, Some(&ball(0., 1., 0.))),
            Answer::Untrusted { neighbour: OTHER }
        );
        table.state(received(OTHER + 1, 1, ball(3., 1., 0.)));
        assert_eq!(
            table.commit(received(OTHER, 1, ball(0., 1., 0.)), true),
            Heard::Kept
        );
        assert_eq!(table.snapshot(PING_NS).seen.len(), 2);
    }

    #[test]
    fn missing_controller_and_partial_fleet_cannot_pass_readiness() {
        let mut table = synchronised(&[OTHER, OTHER + 1]);
        assert_eq!(
            table.snapshot(PING_NS).missing_expected([OTHER, OTHER + 1]),
            Some(OTHER)
        );
        table.state(received(OTHER, 1, ball(0., 1., 0.)));
        assert_eq!(
            table.snapshot(PING_NS).missing_expected([OTHER, OTHER + 1]),
            Some(OTHER + 1)
        );
        table.state(received(OTHER + 1, 1, ball(3., 1., 0.)));
        assert_eq!(
            table.snapshot(PING_NS).missing_expected([OTHER, OTHER + 1]),
            None
        );
    }

    #[test]
    fn local_model_hash_mismatch_is_refused() {
        let mut message = joint_state(Model::RebotArm, 0.);
        if let wire::Body::State(state) = &mut message.body {
            state.model_id[0] ^= 1;
        }
        assert!(matches!(
            shape().checked(&message),
            Err(TwinError::ModelMismatch)
        ));
    }

    #[test]
    fn published_state_keeps_the_joints_model_and_sample_time() {
        let published = shape()
            .published(&joint_state(Model::RebotArm, 0.), 3, 4)
            .expect("the joint is within its limits");
        let wire::Body::State(state) = published.body else {
            panic!("a state is published: {published:?}");
        };
        let wire::Body::State(sampled) = joint_state(Model::RebotArm, 0.).body else {
            panic!("the test's joint state is a state");
        };
        assert_eq!(
            (published.robot, published.seq, published.sent_ns),
            (OWN, 4, JOINT_STATE_NS)
        );
        assert_eq!(state, State { cell: 3, ..sampled });
    }

    #[test]
    fn joint_states_outside_the_limits_for_another_model_or_not_states_are_refused() {
        let outside = shape().published(&joint_state(Model::RebotArm, 1.5), 0, 0);
        assert!(
            matches!(
                outside,
                Err(TwinError::Kinematics(KinematicsError::OutOfLimits { .. }))
            ),
            "{outside:?}"
        );
        let other_model = shape().published(&joint_state(Model::Rpo, 0.), 0, 0);
        assert!(
            matches!(
                other_model,
                Err(TwinError::WrongModel {
                    expected: Model::RebotArm,
                    got: Model::Rpo
                })
            ),
            "{other_model:?}"
        );
        let ping = Message {
            body: wire::Body::Ping,
            ..joint_state(Model::RebotArm, 0.)
        };
        assert!(matches!(
            shape().published(&ping, 0, 0),
            Err(TwinError::NotAState)
        ));
    }
}
