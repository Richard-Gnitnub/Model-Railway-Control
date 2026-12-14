use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{BlockEnd, Layout, braking_speed_limit};

// One simulation tick is one second for the force calculation. The live clock
// may play those ticks at a different wall-clock rate.
const GRAVITY_MM_PER_TICK_SQUARED: u64 = 9_810;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TractionProfile {
    pub locomotive_mass_kg: u32,
    /// Total mass on the rails, including the locomotive.
    pub consist_mass_kg: u32,
    pub tractive_effort_n: u32,
    pub service_brake_force_n: u32,
    pub adhesion_permille: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sanded_adhesion_permille: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grades: Vec<TrackGrade>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TrackGrade {
    pub block: String,
    pub uphill_towards: BlockEnd,
    pub gradient_permille: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TractionObservation {
    pub consist_mass_kg: u32,
    pub grade_block: String,
    /// Positive is uphill in the direction of travel.
    pub grade_permille: i32,
    pub route_progress_mm: Option<u64>,
    pub acceleration_mm_per_tick_squared: i64,
    pub requested_tractive_effort_n: u32,
    pub applied_tractive_effort_n: u32,
    pub wheel_slip: bool,
    pub sanding_supported: bool,
    pub sanding: bool,
}

impl TractionObservation {
    fn sample_grade(&mut self, block: &str, grade: i32) {
        if self.grade_block != block {
            self.grade_block.clear();
            self.grade_block.push_str(block);
        }
        self.grade_permille = grade;
    }

    pub(super) fn rest(&mut self, block: &str, grade: i32) {
        self.sample_grade(block, grade);
        self.acceleration_mm_per_tick_squared = 0;
        self.requested_tractive_effort_n = 0;
        self.applied_tractive_effort_n = 0;
        self.wheel_slip = false;
        self.sanding = false;
    }
}

pub(super) struct MovementSample<'a> {
    pub block: &'a str,
    pub facing: BlockEnd,
    pub observed_speed: u32,
    pub requested_speed: u32,
    pub cruise_speed: u32,
    pub maximum_speed: u32,
    pub remaining_mm: u64,
}

impl TractionProfile {
    pub(super) fn validate(&self, layout: &Layout<'_>) -> Result<(), &'static str> {
        if self.locomotive_mass_kg == 0 || self.consist_mass_kg < self.locomotive_mass_kg {
            return Err("consist mass must include a positive locomotive mass");
        }
        if self.tractive_effort_n == 0 || self.service_brake_force_n == 0 {
            return Err("tractive effort and service brake force must both be positive");
        }
        if !(1..=1_000).contains(&self.adhesion_permille)
            || self
                .sanded_adhesion_permille
                .is_some_and(|value| value < self.adhesion_permille || value > 1_000)
        {
            return Err("adhesion must be in 1–1000 per mille and sanding must not reduce it");
        }
        let mut blocks = BTreeSet::new();
        for grade in &self.grades {
            if grade.gradient_permille > 1_000 {
                return Err("grade must be at most 1000 per mille");
            }
            if !blocks.insert(grade.block.as_str()) {
                return Err("duplicate grade block");
            }
            if !layout.blocks.contains_key(grade.block.as_str()) {
                return Err("unknown grade block");
            }
        }
        if self.guaranteed_braking() <= 0 {
            return Err("unsanded service brake must stop the consist on its steepest descent");
        }
        Ok(())
    }

    pub(super) fn observation(&self, block: &str, facing: BlockEnd) -> TractionObservation {
        TractionObservation {
            consist_mass_kg: self.consist_mass_kg,
            grade_block: block.to_owned(),
            grade_permille: self.signed_grade(block, facing),
            route_progress_mm: None,
            acceleration_mm_per_tick_squared: 0,
            requested_tractive_effort_n: 0,
            applied_tractive_effort_n: 0,
            wheel_slip: false,
            sanding_supported: self.sanded_adhesion_permille.is_some(),
            sanding: false,
        }
    }

    pub(super) fn signed_grade(&self, block: &str, facing: BlockEnd) -> i32 {
        self.grades
            .iter()
            .find(|grade| grade.block == block)
            .map_or(0, |grade| {
                let magnitude = i32::try_from(grade.gradient_permille).expect("validated grade");
                if grade.uphill_towards == facing {
                    magnitude
                } else {
                    -magnitude
                }
            })
    }

    fn service_braking(&self, adhesion_permille: u32) -> i64 {
        // Service braking is distributed over the consist. The locomotive's
        // driven axles alone determine the available tractive effort.
        let commanded =
            u64::from(self.service_brake_force_n) * 1_000 / u64::from(self.consist_mass_kg);
        let grip = GRAVITY_MM_PER_TICK_SQUARED * u64::from(adhesion_permille) / 1_000;
        i64::try_from(commanded.min(grip)).expect("bounded by adhesion")
    }

    fn guaranteed_braking(&self) -> i64 {
        let steepest = self
            .grades
            .iter()
            .map(|grade| grade.gradient_permille)
            .max()
            .unwrap_or(0);
        self.service_braking(self.adhesion_permille)
            - grade_acceleration(i32::try_from(steepest).expect("validated grade"))
    }

    pub(super) fn advance(
        &self,
        sample: MovementSample<'_>,
        observation: &mut TractionObservation,
    ) -> u32 {
        let grade = self.signed_grade(sample.block, sample.facing);
        let gravity = grade_acceleration(grade);
        let adhesion = if observation.sanding {
            self.sanded_adhesion_permille
                .unwrap_or(self.adhesion_permille)
        } else {
            self.adhesion_permille
        };
        let brake_floor = u32::try_from(self.guaranteed_braking()).expect("validated braking");
        let ceiling = braking_speed_limit(sample.remaining_mm, sample.maximum_speed, brake_floor);
        let target = sample.requested_speed.min(ceiling);
        let mut requested_force = 0;
        let mut applied_force = 0;
        let speed = if sample.observed_speed > target {
            let braking = self.service_braking(adhesion) + gravity;
            let braking = u32::try_from(braking).expect("validated braking");
            sample
                .observed_speed
                .saturating_sub(braking)
                .max(target)
                .min(ceiling)
        } else if target > 0 {
            let available_demand = u64::from(self.tractive_effort_n)
                * u64::from(sample.requested_speed.min(sample.cruise_speed))
                / u64::from(sample.cruise_speed);
            let commanded = if target > sample.observed_speed {
                available_demand
            } else {
                // A speed governor needs only enough effort to balance grade
                // once the requested speed is reached.
                let holding_force = gravity.max(0) as u64 * u64::from(self.consist_mass_kg);
                available_demand.min(holding_force.div_ceil(1_000))
            };
            let grip = u64::from(self.locomotive_mass_kg)
                * GRAVITY_MM_PER_TICK_SQUARED
                * u64::from(adhesion)
                / 1_000_000;
            let transmitted = commanded.min(grip);
            requested_force = u32::try_from(commanded).expect("bounded by configured effort");
            applied_force = u32::try_from(transmitted).expect("bounded by demand");
            let acceleration = transmitted * 1_000 / u64::from(self.consist_mass_kg);
            let acceleration = i64::try_from(acceleration).expect("bounded by configured effort");
            (i64::from(sample.observed_speed) + acceleration - gravity).clamp(0, i64::from(target))
                as u32
        } else {
            0
        };
        observation.sample_grade(sample.block, grade);
        observation.acceleration_mm_per_tick_squared =
            i64::from(speed) - i64::from(sample.observed_speed);
        observation.requested_tractive_effort_n = requested_force;
        observation.applied_tractive_effort_n = applied_force;
        observation.wheel_slip = requested_force > applied_force;
        speed
    }
}

fn grade_acceleration(grade_permille: i32) -> i64 {
    i64::try_from(GRAVITY_MM_PER_TICK_SQUARED).expect("constant fits i64")
        * i64::from(grade_permille)
        / 1_000
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(consist_mass_kg: u32, adhesion_permille: u32) -> TractionProfile {
        TractionProfile {
            locomotive_mass_kg: 80_000,
            consist_mass_kg,
            tractive_effort_n: 52_000,
            service_brake_force_n: 30_000,
            adhesion_permille,
            sanded_adhesion_permille: Some(adhesion_permille.max(50)),
            grades: vec![TrackGrade {
                block: "test-grade".to_owned(),
                uphill_towards: BlockEnd::A,
                gradient_permille: 8,
            }],
        }
    }

    fn tick(
        profile: &TractionProfile,
        observation: &mut TractionObservation,
        facing: BlockEnd,
        observed_speed: u32,
        requested_speed: u32,
        remaining_mm: u64,
    ) -> u32 {
        profile.advance(
            MovementSample {
                block: "test-grade",
                facing,
                observed_speed,
                requested_speed,
                cruise_speed: 600,
                maximum_speed: 300,
                remaining_mm,
            },
            observation,
        )
    }

    #[test]
    fn same_uphill_effort_accelerates_the_lighter_consist_faster() {
        for (mass, expected) in [(120_000, 138), (240_000, 30)] {
            let profile = profile(mass, 110);
            let mut observation = profile.observation("test-grade", BlockEnd::A);
            let speed = tick(&profile, &mut observation, BlockEnd::A, 0, 300, 2_000);
            assert_eq!(speed, expected);
            assert_eq!(observation.grade_permille, 8);
            assert_eq!(observation.requested_tractive_effort_n, 26_000);
            assert_eq!(observation.applied_tractive_effort_n, 26_000);
            assert!(!observation.wheel_slip);
        }
    }

    #[test]
    fn the_same_downhill_stop_takes_longer_with_a_heavy_consist() {
        for (mass, expected_distance) in [(120_000, 128), (240_000, 813)] {
            let profile = profile(mass, 110);
            let mut observation = profile.observation("test-grade", BlockEnd::B);
            let mut speed = 300;
            let mut distance = 0;
            for _ in 0..10 {
                speed = tick(
                    &profile,
                    &mut observation,
                    BlockEnd::B,
                    speed,
                    0,
                    2_000 - distance,
                );
                distance += u64::from(speed);
            }
            assert_eq!(speed, 0);
            assert_eq!(observation.grade_permille, -8);
            assert_eq!(distance, expected_distance);
        }
    }

    #[test]
    fn wet_rails_limit_transmitted_effort_and_sand_restores_grip() {
        let profile = profile(120_000, 20);
        let mut observation = profile.observation("test-grade", BlockEnd::A);
        assert_eq!(
            tick(&profile, &mut observation, BlockEnd::A, 0, 300, 2_000),
            52
        );
        assert!(observation.wheel_slip);
        assert_eq!(observation.applied_tractive_effort_n, 15_696);
        observation.sanding = true;
        assert_eq!(
            tick(&profile, &mut observation, BlockEnd::A, 0, 200, 2_000),
            66
        );
        assert!(!observation.wheel_slip);
        assert_eq!(observation.applied_tractive_effort_n, 17_333);
    }

    #[test]
    fn late_zero_demand_respects_the_protected_stop_limit() {
        let profile = profile(240_000, 110);
        let mut observation = profile.observation("test-grade", BlockEnd::B);
        let speed = tick(&profile, &mut observation, BlockEnd::B, 300, 0, 7);
        assert_eq!(speed, 7);
        assert_eq!(
            tick(&profile, &mut observation, BlockEnd::B, speed, 0, 0),
            0
        );
    }

    #[test]
    fn a_stalled_uphill_start_never_rolls_back() {
        let profile = profile(240_000, 110);
        let mut observation = profile.observation("test-grade", BlockEnd::A);
        let speed = tick(&profile, &mut observation, BlockEnd::A, 0, 60, 2_000);
        assert_eq!(speed, 0);
        assert_eq!(observation.acceleration_mm_per_tick_squared, 0);
        assert_eq!(observation.applied_tractive_effort_n, 5_200);
    }

    #[test]
    fn cannot_depend_on_sand_to_stop_on_the_steepest_descent() {
        let block = crate::Block {
            id: "test-grade".to_owned(),
            length_mm: 2_000,
            speed_limit_mm_per_tick: 300,
        };
        let layout = Layout {
            blocks: [(block.id.as_str(), &block)].into(),
            routes: Default::default(),
        };
        let profile = profile(120_000, 5);
        assert_eq!(
            profile.validate(&layout),
            Err("unsanded service brake must stop the consist on its steepest descent")
        );
    }
}
