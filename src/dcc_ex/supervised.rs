use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use serde::Deserialize;

use crate::passing_loop::PointPosition;

use super::{
    feedback::{FeedbackSnapshot, Occupancy, PointSensors, check_id},
    wire::StationEvent,
};

/// The monitor reports each block's clear and occupied assertions separately.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Bd4nBlockSensor {
    pub block: String,
    pub clear_sensor: u16,
    pub occupied_sensor: u16,
}

/// DCC-EX logical sensor IDs for the BD4N interface and its power proof.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Bd4nFeedback {
    pub validity_sensor: u16,
    pub heartbeat_sensor: u16,
    pub blocks: Vec<Bd4nBlockSensor>,
}

enum PollResponse {
    WaitingForHeader,
    Collecting(BTreeMap<u16, bool>),
    Discarded,
}

struct Poll {
    requested_at: Instant,
    response: PollResponse,
}

struct Sample {
    requested_at: Instant,
    sensors: BTreeMap<u16, bool>,
    heartbeat_changed_at: Option<Instant>,
}

pub(super) struct SupervisedFeedback {
    config: Bd4nFeedback,
    points: Vec<PointSensors>,
    sensor_ids: BTreeSet<u16>,
    max_age: Duration,
    pending: Option<Poll>,
    accepted: Option<Sample>,
    unsettled: bool,
    last_observed: Option<Instant>,
}

impl SupervisedFeedback {
    pub(super) fn new(
        config: Bd4nFeedback,
        points: &[PointSensors],
        max_age: Duration,
    ) -> Result<Self, String> {
        if config.blocks.is_empty() || points.is_empty() {
            return Err("DCC-EX feedback needs at least one block and one point".into());
        }
        if max_age.is_zero() {
            return Err("DCC-EX feedback maximum age must be positive".into());
        }

        let mut sensor_ids = BTreeSet::new();
        let mut insert_sensor = |id| {
            check_id("sensor", id)?;
            if !sensor_ids.insert(id) {
                return Err(format!(
                    "DCC-EX feedback sensor ID is mapped more than once: {id}"
                ));
            }
            Ok(())
        };
        insert_sensor(config.validity_sensor)?;
        insert_sensor(config.heartbeat_sensor)?;
        let mut block_names = BTreeSet::new();
        for block in &config.blocks {
            if block.block.trim().is_empty() || block.block.trim() != block.block {
                return Err(format!("invalid block ID: {:?}", block.block));
            }
            if !block_names.insert(&block.block) {
                return Err(format!("duplicate block ID: {:?}", block.block));
            }
            insert_sensor(block.clear_sensor)?;
            insert_sensor(block.occupied_sensor)?;
        }
        let mut point_ids = BTreeSet::new();
        for point in points {
            check_id("turnout", point.id)?;
            if !point_ids.insert(point.id) {
                return Err(format!("duplicate DCC-EX turnout ID: {}", point.id));
            }
            insert_sensor(point.normal)?;
            insert_sensor(point.reverse)?;
        }

        Ok(Self {
            config,
            points: points.to_vec(),
            sensor_ids,
            max_age,
            pending: None,
            accepted: None,
            unsettled: false,
            last_observed: None,
        })
    }

    pub(super) fn begin_poll(&mut self, now: Instant) {
        // A late terminator belongs to the earlier request until it has been drained.
        self.pending.get_or_insert(Poll {
            requested_at: now,
            response: PollResponse::WaitingForHeader,
        });
    }

    pub(super) fn poll_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn poll_timed_out(&self, now: Instant) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|poll| !self.is_fresh(poll.requested_at, now))
    }

    pub(super) fn observe(&mut self, event: &StationEvent, now: Instant) {
        if self.last_observed.is_some_and(|previous| now < previous)
            || self
                .pending
                .as_ref()
                .is_some_and(|poll| now < poll.requested_at)
        {
            return;
        }
        self.last_observed = Some(now);
        if self.poll_timed_out(now) {
            self.invalidate();
        }

        match *event {
            StationEvent::StatusHeader { .. } => {
                if let Some(poll) = self.pending.as_mut() {
                    match poll.response {
                        PollResponse::WaitingForHeader => {
                            poll.response = PollResponse::Collecting(BTreeMap::new());
                        }
                        PollResponse::Collecting(_) => self.invalidate(),
                        PollResponse::Discarded => {}
                    }
                }
            }
            StationEvent::SlotCount { .. } => self.finish_poll(),
            StationEvent::Sensor { id, active } if self.sensor_ids.contains(&id) => {
                if id == self.config.validity_sensor && !active {
                    self.invalidate();
                    return;
                }
                if id != self.config.heartbeat_sensor
                    && self
                        .accepted
                        .as_ref()
                        .is_some_and(|sample| sample.sensors.get(&id) != Some(&active))
                {
                    self.unsettled = true;
                    if let Some(point) = self
                        .points
                        .iter()
                        .find(|point| [point.normal, point.reverse].contains(&id))
                        && let Some(accepted) = &mut self.accepted
                    {
                        accepted.sensors.remove(&point.normal);
                        accepted.sensors.remove(&point.reverse);
                    }
                }
                if let Some(Poll {
                    response: PollResponse::Collecting(sensors),
                    ..
                }) = &mut self.pending
                    && sensors.insert(id, active).is_some()
                {
                    self.invalidate();
                }
            }
            _ => {}
        }
    }

    fn finish_poll(&mut self) {
        let Some(poll) = self.pending.take() else {
            return;
        };
        let sensors = match poll.response {
            PollResponse::Collecting(sensors) => sensors,
            PollResponse::Discarded => return,
            PollResponse::WaitingForHeader => {
                self.invalidate();
                return;
            }
        };
        if sensors.len() != self.sensor_ids.len()
            || sensors.get(&self.config.validity_sensor) != Some(&true)
        {
            self.invalidate();
            return;
        }

        let heartbeat_changed_at = self.accepted.as_ref().and_then(|previous| {
            if !self.is_fresh(previous.requested_at, poll.requested_at) {
                return None;
            }
            if previous.requested_at < poll.requested_at
                && previous.sensors[&self.config.heartbeat_sensor]
                    != sensors[&self.config.heartbeat_sensor]
            {
                Some(poll.requested_at)
            } else {
                previous.heartbeat_changed_at
            }
        });
        self.accepted = Some(Sample {
            requested_at: poll.requested_at,
            sensors,
            heartbeat_changed_at,
        });
        self.unsettled = false;
    }

    pub(super) fn snapshot(&self, now: Instant) -> FeedbackSnapshot {
        let sensors = self.current_sensors(now);
        let active = |id| sensors.and_then(|values| values.get(&id)).copied();
        let occupancy = self
            .config
            .blocks
            .iter()
            .map(|block| {
                let state = match (active(block.clear_sensor), active(block.occupied_sensor)) {
                    (Some(true), Some(false)) => Occupancy::Clear,
                    (Some(false), Some(true)) => Occupancy::Occupied,
                    _ => Occupancy::Unknown,
                };
                (block.block.clone(), state)
            })
            .collect();
        let points = self
            .points
            .iter()
            .map(|point| {
                let position = match (active(point.normal), active(point.reverse)) {
                    (Some(true), Some(false)) => Some(PointPosition::Normal),
                    (Some(false), Some(true)) => Some(PointPosition::Reverse),
                    _ => None,
                };
                (point.id, position)
            })
            .collect();
        FeedbackSnapshot { occupancy, points }
    }

    /// Allow new authority only from observations that have settled into a complete reply.
    pub(super) fn can_authorise(&self, now: Instant) -> bool {
        !self.unsettled && self.snapshot(now).all_known()
    }

    /// Map a positive occupancy report for protective use even between complete replies.
    pub(super) fn asserted_occupancy(&self, sensor: u16) -> Option<&str> {
        self.config
            .blocks
            .iter()
            .find(|block| block.occupied_sensor == sensor)
            .map(|block| block.block.as_str())
    }

    pub(super) fn has_point(&self, id: u16) -> bool {
        self.points.iter().any(|point| point.id == id)
    }

    pub(super) fn invalidate_point(&mut self, id: u16) {
        if let Some(point) = self.points.iter().find(|point| point.id == id) {
            if let Some(sample) = &mut self.accepted {
                sample.sensors.remove(&point.normal);
                sample.sensors.remove(&point.reverse);
            }
            if let Some(poll) = &mut self.pending {
                poll.response = PollResponse::Discarded;
            }
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.accepted = None;
        self.unsettled = false;
        if let Some(poll) = self.pending.as_mut() {
            poll.response = PollResponse::Discarded;
        }
    }

    fn current_sensors(&self, now: Instant) -> Option<&BTreeMap<u16, bool>> {
        let accepted = self.accepted.as_ref()?;
        let edge = accepted.heartbeat_changed_at?;
        (self.is_fresh(accepted.requested_at, now)
            && self.is_fresh(edge, now)
            && !self.poll_timed_out(now))
        .then_some(&accepted.sensors)
    }

    fn is_fresh(&self, observed: Instant, now: Instant) -> bool {
        now.checked_duration_since(observed)
            .is_some_and(|age| age < self.max_age)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX_AGE: Duration = Duration::from_millis(20);
    const CLEAR: u16 = 10;
    const OCCUPIED: u16 = 11;
    const NORMAL: u16 = 12;
    const REVERSE: u16 = 13;
    const VALID: u16 = 14;
    const HEARTBEAT: u16 = 15;

    fn config() -> Bd4nFeedback {
        Bd4nFeedback {
            validity_sensor: VALID,
            heartbeat_sensor: HEARTBEAT,
            blocks: vec![Bd4nBlockSensor {
                block: "approach".into(),
                clear_sensor: CLEAR,
                occupied_sensor: OCCUPIED,
            }],
        }
    }

    fn points() -> [PointSensors; 1] {
        [PointSensors {
            id: 20,
            normal: NORMAL,
            reverse: REVERSE,
        }]
    }

    fn sensor(feedback: &mut SupervisedFeedback, now: Instant, id: u16, active: bool) {
        feedback.observe(&StationEvent::Sensor { id, active }, now);
    }

    fn header(feedback: &mut SupervisedFeedback, now: Instant) {
        feedback.observe(
            &StationEvent::StatusHeader {
                body: "iDCC-EX V-test".into(),
            },
            now,
        );
    }

    fn reply(feedback: &mut SupervisedFeedback, now: Instant, samples: &[(u16, bool)]) {
        feedback.begin_poll(now);
        header(feedback, now);
        for &(id, active) in samples {
            sensor(feedback, now, id, active);
        }
        feedback.observe(&StationEvent::SlotCount { count: 50 }, now);
    }

    fn complete(clear: bool, occupied: bool, heartbeat: bool) -> [(u16, bool); 6] {
        [
            (CLEAR, clear),
            (OCCUPIED, occupied),
            (NORMAL, true),
            (REVERSE, false),
            (VALID, true),
            (HEARTBEAT, heartbeat),
        ]
    }

    fn ready(now: Instant) -> SupervisedFeedback {
        let mut feedback = SupervisedFeedback::new(config(), &points(), MAX_AGE).unwrap();
        reply(&mut feedback, now, &complete(true, false, false));
        assert!(!feedback.can_authorise(now));
        let next = now + Duration::from_millis(1);
        reply(&mut feedback, next, &complete(true, false, true));
        assert!(feedback.can_authorise(next));
        feedback
    }

    #[test]
    fn broken_and_contradictory_pairs_are_unknown_and_never_authorise() {
        let start = Instant::now();
        for active in [false, true] {
            let mut feedback = ready(start);
            let now = start + Duration::from_millis(2);
            reply(&mut feedback, now, &complete(active, active, true));
            assert_eq!(
                feedback.snapshot(now).occupancy["approach"],
                Occupancy::Unknown
            );
            assert!(!feedback.can_authorise(now));
        }
    }

    #[test]
    fn independent_power_loss_revokes_now_and_requires_two_new_heartbeat_polls() {
        let start = Instant::now();
        let mut feedback = ready(start);
        let fault = start + Duration::from_millis(2);
        feedback.begin_poll(fault);
        header(&mut feedback, fault);
        sensor(&mut feedback, fault, VALID, false);
        assert!(!feedback.snapshot(fault).all_known());
        for (id, active) in complete(true, false, false) {
            sensor(&mut feedback, fault, id, active);
        }
        feedback.observe(&StationEvent::SlotCount { count: 50 }, fault);
        assert!(!feedback.can_authorise(fault));

        let restored = fault + Duration::from_millis(1);
        reply(&mut feedback, restored, &complete(true, false, false));
        assert!(!feedback.can_authorise(restored));
        let next = restored + Duration::from_millis(1);
        reply(&mut feedback, next, &complete(true, false, true));
        assert!(feedback.can_authorise(next));
    }

    #[test]
    fn incomplete_duplicate_and_late_replies_cannot_refresh_heartbeat() {
        let start = Instant::now();
        let now = start + Duration::from_millis(2);
        let mut feedback = ready(start);
        let complete = complete(true, false, false);
        reply(&mut feedback, now, &complete[1..]);
        assert!(!feedback.snapshot(now).all_known());

        let mut feedback = ready(start);
        let duplicate = [complete.as_slice(), &[(HEARTBEAT, false)]].concat();
        reply(&mut feedback, now, &duplicate);
        assert!(!feedback.snapshot(now).all_known());

        let mut feedback = ready(start);
        feedback.begin_poll(now);
        let late = now + MAX_AGE;
        assert!(feedback.poll_timed_out(late));
        feedback.begin_poll(late);
        assert!(feedback.poll_pending());
        header(&mut feedback, late);
        for (id, active) in complete {
            sensor(&mut feedback, late, id, active);
        }
        feedback.observe(&StationEvent::SlotCount { count: 50 }, late);
        assert!(!feedback.poll_pending());
        assert!(!feedback.snapshot(late).all_known());
    }

    #[test]
    fn unchanged_and_unsolicited_heartbeat_reports_cannot_extend_edge_expiry() {
        let start = Instant::now();
        let mut feedback = ready(start);
        let expiry = start + Duration::from_millis(1) + MAX_AGE;
        let recent = expiry - Duration::from_millis(1);
        reply(&mut feedback, recent, &complete(true, false, true));
        assert!(feedback.can_authorise(recent));
        sensor(&mut feedback, recent, HEARTBEAT, false);
        feedback.observe(&StationEvent::SlotCount { count: 50 }, recent);
        assert!(!feedback.snapshot(expiry).all_known());
    }

    #[test]
    fn asynchronous_changes_block_new_authority_without_mixing_block_pairs() {
        let start = Instant::now();
        let mut feedback = ready(start);
        let now = start + Duration::from_millis(2);
        assert_eq!(feedback.asserted_occupancy(OCCUPIED), Some("approach"));
        assert_eq!(feedback.asserted_occupancy(CLEAR), None);
        sensor(&mut feedback, now, CLEAR, false);
        assert_eq!(
            feedback.snapshot(now).occupancy["approach"],
            Occupancy::Clear
        );
        assert!(!feedback.can_authorise(now));
        sensor(&mut feedback, now, OCCUPIED, true);
        assert!(!feedback.can_authorise(now));

        let next = now + Duration::from_millis(1);
        reply(&mut feedback, next, &complete(false, true, false));
        assert_eq!(
            feedback.snapshot(next).occupancy["approach"],
            Occupancy::Occupied
        );
        assert!(feedback.can_authorise(next));
        sensor(&mut feedback, next, NORMAL, false);
        assert_eq!(feedback.snapshot(next).points[&20], None);
        assert!(!feedback.can_authorise(next));
    }

    #[test]
    fn discarding_in_flight_turnout_proof_leaves_blocks_known() {
        let start = Instant::now();
        let mut feedback = ready(start);
        let now = start + Duration::from_millis(2);
        feedback.begin_poll(now);
        header(&mut feedback, now);
        feedback.invalidate_point(20);
        for (id, active) in complete(true, false, false) {
            sensor(&mut feedback, now, id, active);
        }
        feedback.observe(&StationEvent::SlotCount { count: 50 }, now);
        assert_eq!(
            feedback.snapshot(now).occupancy["approach"],
            Occupancy::Clear
        );
        assert_eq!(feedback.snapshot(now).points[&20], None);
        assert!(!feedback.can_authorise(now));

        let next = now + Duration::from_millis(1);
        let mut moved = complete(true, false, false);
        moved[2].1 = false;
        moved[3].1 = true;
        reply(&mut feedback, next, &moved);
        assert_eq!(
            feedback.snapshot(next).points[&20],
            Some(PointPosition::Reverse)
        );
        assert!(feedback.can_authorise(next));
    }

    #[test]
    fn configured_sensor_roles_must_be_distinct() {
        let mut bad = config();
        bad.heartbeat_sensor = bad.blocks[0].occupied_sensor;
        assert!(SupervisedFeedback::new(bad, &points(), MAX_AGE).is_err());
        let mut bad = config();
        bad.blocks[0].clear_sensor = NORMAL;
        assert!(SupervisedFeedback::new(bad, &points(), MAX_AGE).is_err());
    }
}
