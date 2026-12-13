use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::passing_loop::PointPosition;

const MAX_DCC_EX_ID: u16 = 32_767;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BlockSensor {
    pub block: String,
    pub sensor: u16,
    pub occupied_when_active: bool,
}

/// Two independent position sensors for a configured turnout.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PointSensors {
    pub id: u16,
    pub normal: u16,
    pub reverse: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedbackConfig {
    pub blocks: Vec<BlockSensor>,
    pub points: Vec<PointSensors>,
    /// Maximum time since host receipt. This cannot establish the age at the detector.
    pub max_age: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Occupancy {
    Unknown,
    Clear,
    Occupied,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FeedbackSnapshot {
    pub occupancy: BTreeMap<String, Occupancy>,
    pub points: BTreeMap<u16, Option<PointPosition>>,
}

impl FeedbackSnapshot {
    pub fn all_known(&self) -> bool {
        self.occupancy
            .values()
            .all(|state| *state != Occupancy::Unknown)
            && self.points.values().all(Option::is_some)
    }
}

#[derive(Clone, Copy)]
struct Sample {
    active: bool,
    received_at: Instant,
}

pub(super) struct Feedback {
    config: FeedbackConfig,
    samples: BTreeMap<u16, Option<Sample>>,
    last_receipt: Option<Instant>,
}

impl Feedback {
    pub(super) fn new(config: FeedbackConfig) -> Result<Self, String> {
        if config.blocks.is_empty() || config.points.is_empty() {
            return Err("DCC-EX feedback needs at least one block and one point".into());
        }
        if config.max_age.is_zero() {
            return Err("DCC-EX feedback maximum age must be positive".into());
        }

        let mut samples = BTreeMap::new();
        let mut block_ids = BTreeSet::new();
        for block in &config.blocks {
            if block.block.trim().is_empty() || block.block.trim() != block.block {
                return Err(format!("invalid block ID: {:?}", block.block));
            }
            if !block_ids.insert(&block.block) {
                return Err(format!("duplicate block ID: {:?}", block.block));
            }
            register_sensor(&mut samples, block.sensor)?;
        }

        let mut point_ids = BTreeSet::new();
        for point in &config.points {
            check_id("turnout", point.id)?;
            if !point_ids.insert(point.id) {
                return Err(format!("duplicate DCC-EX turnout ID: {}", point.id));
            }
            register_sensor(&mut samples, point.normal)?;
            register_sensor(&mut samples, point.reverse)?;
        }

        Ok(Self {
            config,
            samples,
            last_receipt: None,
        })
    }

    pub(super) fn observe(&mut self, id: u16, active: bool, observed: Instant) {
        let Some(sample) = self.samples.get_mut(&id) else {
            return;
        };
        if self.last_receipt.is_some_and(|last| observed < last) {
            return;
        }
        *sample = Some(Sample {
            active,
            received_at: observed,
        });
        self.last_receipt = Some(observed);
    }

    pub(super) fn snapshot(&self, now: Instant) -> FeedbackSnapshot {
        let occupancy = self
            .config
            .blocks
            .iter()
            .map(|block| {
                let state = match self.active(block.sensor, now) {
                    Some(active) if active == block.occupied_when_active => Occupancy::Occupied,
                    Some(_) => Occupancy::Clear,
                    None => Occupancy::Unknown,
                };
                (block.block.clone(), state)
            })
            .collect();
        let points = self
            .config
            .points
            .iter()
            .map(|point| {
                let position = match (
                    self.active(point.normal, now),
                    self.active(point.reverse, now),
                ) {
                    (Some(true), Some(false)) => Some(PointPosition::Normal),
                    (Some(false), Some(true)) => Some(PointPosition::Reverse),
                    _ => None,
                };
                (point.id, position)
            })
            .collect();
        FeedbackSnapshot { occupancy, points }
    }

    pub(super) fn has_point(&self, id: u16) -> bool {
        self.config.points.iter().any(|point| point.id == id)
    }

    pub(super) fn invalidate_point(&mut self, id: u16) {
        if let Some(point) = self.config.points.iter().find(|point| point.id == id) {
            for sensor in [point.normal, point.reverse] {
                *self
                    .samples
                    .get_mut(&sensor)
                    .expect("configured point sensor") = None;
            }
        }
    }

    pub(super) fn invalidate(&mut self) {
        for sample in self.samples.values_mut() {
            *sample = None;
        }
        self.last_receipt = None;
    }

    fn active(&self, sensor: u16, now: Instant) -> Option<bool> {
        let sample = self.samples.get(&sensor)?.as_ref()?;
        let age = now.checked_duration_since(sample.received_at)?;
        (age < self.config.max_age).then_some(sample.active)
    }
}

pub(super) fn check_id(device: &str, id: u16) -> Result<(), String> {
    if id > MAX_DCC_EX_ID {
        return Err(format!(
            "DCC-EX {device} ID outside 0..={MAX_DCC_EX_ID}: {id}"
        ));
    }
    Ok(())
}

fn register_sensor(samples: &mut BTreeMap<u16, Option<Sample>>, id: u16) -> Result<(), String> {
    check_id("sensor", id)?;
    if samples.insert(id, None).is_some() {
        return Err(format!(
            "DCC-EX feedback sensor ID is mapped more than once: {id}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> FeedbackConfig {
        FeedbackConfig {
            blocks: vec![
                BlockSensor {
                    block: "approach".into(),
                    sensor: 1,
                    occupied_when_active: true,
                },
                BlockSensor {
                    block: "holding".into(),
                    sensor: 2,
                    occupied_when_active: false,
                },
            ],
            points: vec![PointSensors {
                id: 10,
                normal: 3,
                reverse: 4,
            }],
            max_age: Duration::from_millis(20),
        }
    }

    #[test]
    fn point_confirmation_needs_fresh_complementary_end_positions() {
        let mut feedback = Feedback::new(config()).unwrap();
        let start = Instant::now();
        feedback.observe(3, true, start);
        assert_eq!(feedback.snapshot(start).points[&10], None);

        feedback.observe(4, true, start);
        assert_eq!(feedback.snapshot(start).points[&10], None);

        feedback.observe(4, false, start);
        assert_eq!(
            feedback.snapshot(start).points[&10],
            Some(PointPosition::Normal)
        );

        let later = start + Duration::from_millis(1);
        feedback.invalidate_point(10);
        assert_eq!(feedback.snapshot(later).points[&10], None);
        feedback.observe(3, false, later);
        assert_eq!(feedback.snapshot(later).points[&10], None);
        feedback.observe(4, true, later);
        assert_eq!(
            feedback.snapshot(later).points[&10],
            Some(PointPosition::Reverse)
        );
        assert_eq!(
            feedback.snapshot(later + config().max_age).points[&10],
            None
        );
    }

    #[test]
    fn occupancy_respects_polarity_age_and_receipt_order() {
        let mut feedback = Feedback::new(config()).unwrap();
        let start = Instant::now();
        assert_eq!(
            feedback.snapshot(start).occupancy["approach"],
            Occupancy::Unknown
        );

        feedback.observe(1, true, start);
        feedback.observe(2, true, start);
        feedback.observe(3, true, start);
        feedback.observe(4, false, start);
        let later = start + Duration::from_millis(2);
        feedback.observe(1, false, later);
        feedback.observe(1, true, start);
        feedback.observe(99, true, later + Duration::from_secs(1));
        feedback.observe(2, false, later);

        let snapshot = feedback.snapshot(later);
        assert!(snapshot.all_known());
        assert_eq!(snapshot.occupancy["approach"], Occupancy::Clear);
        assert_eq!(snapshot.occupancy["holding"], Occupancy::Occupied);
        assert_eq!(
            feedback.snapshot(start).occupancy["approach"],
            Occupancy::Unknown
        );
        assert!(!feedback.snapshot(start + config().max_age).all_known());

        assert!(feedback.has_point(10));
        assert!(!feedback.has_point(11));
        feedback.invalidate();
        let invalid = feedback.snapshot(later);
        assert_eq!(invalid.occupancy["approach"], Occupancy::Unknown);
        assert_eq!(invalid.points[&10], None);
    }

    #[test]
    fn configuration_rejects_reused_or_invalid_identifiers_and_zero_age() {
        let mut reused_sensor = config();
        reused_sensor.points[0].reverse = reused_sensor.blocks[0].sensor;
        assert!(Feedback::new(reused_sensor).is_err());

        let mut reused_block = config();
        reused_block.blocks[1].block = reused_block.blocks[0].block.clone();
        assert!(Feedback::new(reused_block).is_err());

        let mut invalid_point = config();
        invalid_point.points[0].id = MAX_DCC_EX_ID + 1;
        assert!(Feedback::new(invalid_point).is_err());

        let mut no_age = config();
        no_age.max_age = Duration::ZERO;
        assert!(Feedback::new(no_age).is_err());
    }
}
