//! One virtual Maryport accessory site, clocked by the simulation writer.
//! Commands, linkage travel and observations are separate. No hardware I/O.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    handover::Owner,
    maryport_schedule::{OperatingTimetable, SHUNTER, UP_TO_SIDING},
    passing_loop::{RouteLock, RouteRequest},
    route_locking,
};

const TRAIN: &str = "08317";
const ROUTE: &str = "approach-to-reverse";
const RESOURCES: [&str; 3] = ["block:approach", "point:P01", "block:reverse-hold"];
const TRAVEL_LIMIT: u64 = 6;
const RECOVERY_TICKS: u64 = 3;

// Take one request from the operating session. The local three-resource
// route represents the drill site only, never an authority over the R13 plan.
fn opening_request(session: &OperatingTimetable, owner: Owner) -> Option<RouteRequest> {
    let (index, movement) = session.next_booked(SHUNTER)?;
    if movement.route != UP_TO_SIDING || !session.ready_for_request(index, 0, owner) {
        return None;
    }
    Some(RouteRequest {
        locomotive: movement.locomotive.to_owned(),
        route: movement.route.to_owned(),
    })
}

pub fn validate_sites(sites: &[(&str, &str)]) -> Result<(), String> {
    let mut exports = BTreeSet::new();
    for &(point, signal) in sites {
        for id in [point, signal] {
            if id.trim().is_empty() || !exports.insert(id.trim().to_ascii_uppercase()) {
                return Err(format!("missing or duplicate accessory export: {id}"));
            }
        }
    }
    if exports.is_empty() {
        return Err("no accessory site configured".into());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Reserve,
    Move,
    Conflict,
    JamPoint,
    JamSignal,
    BrokenPointLead,
    BrokenSignalLead,
    Contradiction,
    WifiLoss,
    NodeReset,
    PowerLoss,
    FeederLoss,
    StaleHeartbeat,
    DetachedWagon,
    Restore,
    Acknowledge,
    StaleSample,
    StaleCommand,
    Tick,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    SettingPoint,
    ClearingSignal,
    Ready,
    Moving,
    Returning,
    Held,
    Complete,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Indication {
    Normal,
    Reverse,
    Danger,
    Clear,
    Unknown,
    Conflict,
}

use Indication::{Clear, Danger, Normal, Reverse, Unknown};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Servo {
    pub commanded: Indication,
    pub observed: Indication,
    pub position: u8,
    pub contacts: [Option<bool>; 2],
}

impl Servo {
    pub(crate) fn new(home: Indication) -> Self {
        Self {
            commanded: home,
            observed: home,
            position: 0,
            contacts: [Some(true), Some(false)],
        }
    }

    pub(crate) fn travel(&mut self, jammed: bool) {
        if jammed && self.position == 50 {
            return;
        }
        if matches!(self.commanded, Reverse | Clear) {
            self.position = (self.position + 25).min(100);
        } else {
            self.position = self.position.saturating_sub(25);
        }
    }

    pub(crate) fn read(&mut self, contacts: [Option<bool>; 2], ends: [Indication; 2]) {
        self.contacts = contacts;
        self.observed = match contacts {
            [Some(true), Some(false)] => ends[0],
            [Some(false), Some(true)] => ends[1],
            [Some(true), Some(true)] => Indication::Conflict,
            _ => Unknown,
        };
    }

    pub(crate) fn switches(&self) -> [Option<bool>; 2] {
        [Some(self.position == 0), Some(self.position == 100)]
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub tick: u64,
    pub epoch: u64,
    pub phase: Phase,
    pub point: Servo,
    pub signal: Servo,
    pub request: Option<RouteRequest>,
    pub locks: BTreeMap<String, RouteLock>,
    pub position: u8,
    pub tail_position: u8,
    pub tail_clear: bool,
    pub detector_valid: bool,
    pub fault: Option<Action>,
    pub online: bool,
    pub power: bool,
    pub feeder: bool,
    pub heartbeat_fresh: bool,
    pub recovery_required: bool,
    pub can_acknowledge: bool,
    pub can_move: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            tick: 0,
            epoch: 1,
            phase: Phase::Idle,
            point: Servo::new(Normal),
            signal: Servo::new(Danger),
            request: None,
            locks: BTreeMap::new(),
            position: 0,
            tail_position: 0,
            tail_clear: false,
            detector_valid: true,
            fault: None,
            online: true,
            power: true,
            feeder: true,
            heartbeat_fresh: true,
            recovery_required: false,
            can_acknowledge: false,
            can_move: false,
        }
    }
}

impl State {
    fn owns_route(&self) -> bool {
        RESOURCES.iter().all(|key| {
            self.locks
                .get(*key)
                .is_some_and(|lock| lock.locomotive == TRAIN && lock.route == ROUTE)
        })
    }

    fn live(&self) -> bool {
        self.online && self.power && self.heartbeat_fresh
    }

    fn proved(&self) -> bool {
        self.live()
            && self.feeder
            && self.detector_valid
            && self.owns_route()
            && self.point.observed == Reverse
            && self.signal.observed == Clear
            && !self.recovery_required
            && self.fault.is_none()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub action: Action,
    pub applied: bool,
    pub state: State,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub accessory_node: u8,
    pub steps: Vec<Step>,
}

pub struct Node {
    state: State,
    started: u64,
    report: Report,
}

impl Default for Node {
    fn default() -> Self {
        Self {
            state: State::default(),
            started: 0,
            report: Report {
                accessory_node: 1,
                steps: Vec::new(),
            },
        }
    }
}

impl Node {
    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn report(&self) -> &Report {
        &self.report
    }

    // Hold the logical clock at operator decisions. Waiting in a browser
    // changes neither the proof age in simulation ticks nor the recording.
    pub fn ticking(&self) -> bool {
        match self.state.phase {
            Phase::Held => self.state.fault.is_none() && !self.state.can_acknowledge,
            Phase::Idle | Phase::Ready | Phase::Complete => false,
            _ => true,
        }
    }

    pub fn step(&mut self, action: Action) -> bool {
        if action == Action::Tick && !self.ticking() {
            return false;
        }
        let applied = self.apply(action);
        self.state.can_move = self.state.phase == Phase::Ready && self.state.proved();
        self.report.steps.push(Step {
            action,
            applied,
            state: self.state.clone(),
        });
        applied
    }

    fn enter(&mut self, phase: Phase) {
        self.started = self.state.tick;
        self.state.phase = phase;
    }

    fn apply(&mut self, action: Action) -> bool {
        use Action::*;

        let s = &mut self.state;
        let (phase, epoch, tick) = (s.phase, s.epoch, s.tick);
        match action {
            Tick => self.advance(),
            Reserve if phase == Phase::Idle => {
                let session = OperatingTimetable::new(false, false, true, false);
                let Some(request) = opening_request(&session, Owner::Automation) else {
                    return false;
                };
                let keys = RESOURCES.map(String::from);
                if route_locking::conflicts(&s.locks, &keys) {
                    return false;
                }
                s.request = Some(request);
                route_locking::acquire(&mut s.locks, &keys, TRAIN, ROUTE);
                s.point.commanded = Reverse;
                self.enter(Phase::SettingPoint);
            }
            Conflict => {
                let other = ["block:normal-hold", "point:P01", "block:approach"];
                return phase != Phase::Idle
                    && phase != Phase::Complete
                    && !route_locking::conflicts(&s.locks, &other.map(String::from));
            }
            Move if phase == Phase::Ready && s.proved() => self.enter(Phase::Moving),
            JamPoint | JamSignal if phase == Phase::Idle && s.fault.is_none() => {
                s.fault = Some(action);
            }
            Restore if phase == Phase::Held && s.fault.is_some() => {
                // Explicit simulated repair, including retrieval of detached
                // stock. Discard every reading from before the repair.
                s.fault = None;
                s.epoch += 1;
                s.online = true;
                s.power = true;
                s.feeder = true;
                s.heartbeat_fresh = false;
                s.detector_valid = false;
                s.point.read([None; 2], [Normal, Reverse]);
                s.signal.read([None; 2], [Danger, Clear]);
                self.enter(Phase::Held);
            }
            Acknowledge if phase == Phase::Held && s.can_acknowledge => {
                s.recovery_required = false;
                s.can_acknowledge = false;
                if s.position == 100 {
                    self.enter(Phase::Returning);
                } else {
                    s.signal.commanded = Clear;
                    self.enter(Phase::ClearingSignal);
                }
            }
            StaleSample if tick > 0 => return self.sample(epoch, tick - 1),
            StaleCommand => return self.drive(epoch - 1, tick),
            BrokenPointLead | BrokenSignalLead | Contradiction | WifiLoss | NodeReset
            | PowerLoss | FeederLoss | StaleHeartbeat | DetachedWagon
                if !matches!(phase, Phase::Idle | Phase::Complete)
                    && s.fault.is_none()
                    && (action != DetachedWagon
                        || matches!(phase, Phase::Ready | Phase::Moving | Phase::Returning)) =>
            {
                s.fault = Some(action);
                s.tail_clear = false;
                s.detector_valid = false;
                s.online = !matches!(action, WifiLoss | NodeReset);
                s.power = action != PowerLoss;
                s.feeder = action != FeederLoss;
                s.heartbeat_fresh = s.online && s.power && action != StaleHeartbeat;
                self.hold();
            }
            _ => return false,
        }
        true
    }

    fn hold(&mut self) {
        let s = &mut self.state;
        s.signal.commanded = Danger;
        s.recovery_required = true;
        s.can_acknowledge = false;
        let (epoch, tick) = (s.epoch, s.tick);
        self.sample(epoch, tick);
        self.enter(Phase::Held);
    }

    fn drive(&mut self, epoch: u64, tick: u64) -> bool {
        let s = &mut self.state;
        if epoch != s.epoch || tick != s.tick || !s.live() || !s.owns_route() {
            return false;
        }
        // The sole permitted point target remains Reverse throughout this
        // reservation. In particular, reboot never homes the turnout.
        if s.position == 0 {
            s.point.travel(s.fault == Some(Action::JamPoint));
        }
        s.signal.travel(s.fault == Some(Action::JamSignal));
        true
    }

    fn sample(&mut self, epoch: u64, tick: u64) -> bool {
        let s = &mut self.state;
        if epoch != s.epoch || tick != s.tick {
            return false;
        }
        let (mut point, mut signal) = (s.point.switches(), s.signal.switches());
        if !s.live() {
            point = [None; 2];
            signal = [None; 2];
        } else {
            match s.fault {
                Some(Action::BrokenPointLead) => point[1] = None,
                Some(Action::BrokenSignalLead) => signal[1] = None,
                Some(Action::Contradiction) => point = [Some(true); 2],
                _ => {}
            }
        }
        s.point.read(point, [Normal, Reverse]);
        s.signal.read(signal, [Danger, Clear]);
        true
    }

    fn advance(&mut self) {
        self.state.tick += 1;
        let (epoch, tick) = (self.state.epoch, self.state.tick);
        let elapsed = tick - self.started;
        if self.state.phase == Phase::Held {
            self.state.heartbeat_fresh = true;
        }
        self.drive(epoch, tick);
        self.sample(epoch, tick);
        let s = &mut self.state;
        match s.phase {
            Phase::SettingPoint if s.point.observed == Reverse && s.signal.observed == Danger => {
                s.signal.commanded = Clear;
                self.enter(Phase::ClearingSignal);
            }
            Phase::ClearingSignal if s.proved() => self.enter(Phase::Ready),
            Phase::SettingPoint | Phase::ClearingSignal if elapsed >= TRAVEL_LIMIT => self.hold(),
            Phase::Moving if s.proved() => {
                s.tail_position = s.position;
                s.position += 5;
                if s.position == 100 {
                    s.signal.commanded = Danger;
                    self.enter(Phase::Returning);
                }
            }
            Phase::Moving => self.hold(),
            Phase::Returning => {
                // The trailing vehicle reaches the detector one tick later.
                // A stopped head alone never qualifies as clearance.
                if s.fault.is_none() {
                    s.tail_position = (s.tail_position + 5).min(100);
                }
                s.tail_clear = s.tail_position == 100 && s.feeder && s.detector_valid;
                if s.tail_clear && s.owns_route() && s.signal.observed == Danger {
                    route_locking::release(&mut s.locks, &RESOURCES.map(String::from));
                    self.enter(Phase::Complete);
                }
            }
            Phase::Held => {
                // Suppress indications during simulated detector warm-up.
                s.detector_valid = s.live() && s.feeder && elapsed >= RECOVERY_TICKS;
                s.can_acknowledge = s.detector_valid
                    && s.owns_route()
                    && s.point.observed == Reverse
                    && s.signal.observed == Danger;
            }
            _ => {}
        }
    }
}

/// Reconstruct every actuator state and lock from inputs, including refusals.
pub fn replay_accessory(report: &Report) -> Result<Report, String> {
    let mut node = Node::default();
    if report.accessory_node != node.report.accessory_node {
        return Err("unsupported accessory node recording".into());
    }
    for (index, expected) in report.steps.iter().enumerate() {
        node.step(expected.action);
        if node.report.steps.get(index) != Some(expected) {
            return Err(format!("accessory replay differs at step {}", index + 1));
        }
    }
    Ok(node.report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_only_the_released_r13_goods_request() {
        let old = OperatingTimetable::new(false, false, false, false);
        let r13 = OperatingTimetable::new(false, false, true, false);
        assert!(opening_request(&old, Owner::Automation).is_none());
        assert!(opening_request(&r13, Owner::Manual).is_none());
        assert!(opening_request(&r13, Owner::Suspended).is_none());
        let request = opening_request(&r13, Owner::Automation).unwrap();
        assert_eq!(request.locomotive, "shunter");
        assert_eq!(request.route, "up-to-siding");
    }

    #[test]
    fn reject_readings_and_writes_with_either_stale_field() {
        let mut node = Node::default();
        assert!(node.step(Action::Reserve));
        assert!(node.step(Action::Tick));
        assert!(node.step(Action::NodeReset));
        assert!(node.step(Action::Restore));
        let before = node.state().clone();
        let (epoch, tick) = (before.epoch, before.tick);
        assert!(!node.sample(epoch - 1, tick));
        assert!(!node.sample(epoch, tick - 1));
        assert_eq!(node.state(), &before);
        assert!(node.step(Action::Tick));
        let current = node.state().clone();
        assert!(!node.drive(epoch, tick));
        assert!(!node.drive(epoch - 1, current.tick));
        assert_eq!(node.state(), &current);
        assert!(node.step(Action::Tick));
        assert!(node.state().point.position > current.point.position);
    }
}
