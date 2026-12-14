use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{BlockEnd, Layout, braking_speed_limit};

// One simulation tick is one second for the force calculation. The live clock
// may play those ticks at a different wall-clock rate.
const GRAVITY_MM_PER_TICK_SQUARED: u64 = 9_810;
const ROLLING_RESISTANCE_MM_PER_TICK_SQUARED: i64 = 5;
const FULL_DYNAMIC_BRAKE_SPEED_MM_PER_TICK: u32 = 60;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CabDriveDemand {
    pub power: u8,
    pub train_brake: u8,
    pub locomotive_brake: u8,
    pub remote_power: u8,
    pub dynamic_brake: u8,
}

impl CabDriveDemand {
    pub fn has_power(&self) -> bool {
        self.power != 0 || self.remote_power != 0
    }

    pub fn is_valid_for(&self, distributed_power: bool) -> bool {
        [
            self.power,
            self.train_brake,
            self.locomotive_brake,
            self.remote_power,
            self.dynamic_brake,
        ]
        .into_iter()
        .all(|demand| demand <= 100)
            && (distributed_power || (self.remote_power == 0 && self.dynamic_brake == 0))
    }

    fn braking(&self) -> bool {
        self.train_brake != 0 || self.locomotive_brake != 0 || self.dynamic_brake != 0
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DistributedPowerProfile {
    pub remote_locomotive_mass_kg: u32,
    pub remote_tractive_effort_n: u32,
    pub dynamic_brake_force_n: u32,
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distributed_power: Option<DistributedPowerProfile>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cab_force: Option<CabForceObservation>,
}

#[derive(Clone, Default, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CabForceObservation {
    pub lead_tractive_effort_n: u64,
    pub remote_tractive_effort_n: u64,
    pub train_brake_force_n: u64,
    pub locomotive_brake_force_n: u64,
    pub dynamic_brake_force_n: u64,
    pub protection_braking: bool,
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
        self.cab_force = None;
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
        if let Some(remote) = &self.distributed_power {
            let powered_mass =
                u64::from(self.locomotive_mass_kg) + u64::from(remote.remote_locomotive_mass_kg);
            if remote.remote_locomotive_mass_kg == 0
                || remote.remote_tractive_effort_n == 0
                || remote.dynamic_brake_force_n == 0
                || powered_mass > u64::from(self.consist_mass_kg)
                || self
                    .tractive_effort_n
                    .checked_add(remote.remote_tractive_effort_n)
                    .is_none()
            {
                return Err("invalid distributed power mass, tractive effort or dynamic brake");
            }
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
            cab_force: None,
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

    fn adhesion(&self, observation: &TractionObservation) -> u32 {
        if observation.sanding {
            self.sanded_adhesion_permille
                .unwrap_or(self.adhesion_permille)
        } else {
            self.adhesion_permille
        }
    }

    fn route_ceiling(&self, sample: &MovementSample<'_>) -> u32 {
        let brake_floor = u32::try_from(self.guaranteed_braking()).expect("validated braking");
        braking_speed_limit(sample.remaining_mm, sample.maximum_speed, brake_floor)
    }

    pub(super) fn advance(
        &self,
        sample: MovementSample<'_>,
        observation: &mut TractionObservation,
    ) -> u32 {
        let grade = self.signed_grade(sample.block, sample.facing);
        let gravity = grade_acceleration(grade);
        let adhesion = self.adhesion(observation);
        let ceiling = self.route_ceiling(&sample);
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
        observation.cab_force = None;
        speed
    }

    pub(super) fn advance_cab(
        &self,
        sample: MovementSample<'_>,
        observation: &mut TractionObservation,
        demand: CabDriveDemand,
    ) -> u32 {
        let grade = self.signed_grade(sample.block, sample.facing);
        let adhesion = self.adhesion(observation);
        let ceiling = self.route_ceiling(&sample);
        let target = sample.requested_speed.min(ceiling);
        let protected = target == 0 || sample.observed_speed > target;
        let mut force = CabForceObservation::default();
        let mut requested_effort = 0;
        if protected || demand.braking() {
            force = self.cab_braking(demand, adhesion, sample.observed_speed, protected);
        } else {
            let lead = percentage(self.tractive_effort_n, demand.power);
            force.lead_tractive_effort_n =
                lead.min(adhesion_force(self.locomotive_mass_kg, adhesion));
            requested_effort = lead;
            if let Some(remote) = &self.distributed_power {
                let commanded = percentage(remote.remote_tractive_effort_n, demand.remote_power);
                force.remote_tractive_effort_n =
                    commanded.min(adhesion_force(remote.remote_locomotive_mass_kg, adhesion));
                requested_effort += commanded;
            }
        }
        let applied_effort = force.lead_tractive_effort_n + force.remote_tractive_effort_n;
        let brake_force = force.train_brake_force_n
            + force.locomotive_brake_force_n
            + force.dynamic_brake_force_n;
        let speed = i64::from(sample.observed_speed)
            + force_acceleration(applied_effort, self.consist_mass_kg)
            - force_acceleration(brake_force, self.consist_mass_kg)
            - grade_acceleration(grade)
            - if sample.observed_speed > 0 {
                ROLLING_RESISTANCE_MM_PER_TICK_SQUARED
            } else {
                0
            };
        // Keep the hard movement boundary even when proof is lost late.
        let bounded_speed = if sample.observed_speed == 0 && applied_effort == 0 {
            0
        } else if protected {
            speed.clamp(0, i64::from(ceiling))
        } else {
            speed.clamp(0, i64::from(target))
        };
        observation.sample_grade(sample.block, grade);
        observation.acceleration_mm_per_tick_squared =
            bounded_speed - i64::from(sample.observed_speed);
        observation.requested_tractive_effort_n =
            u32::try_from(requested_effort).expect("validated combined tractive effort");
        observation.applied_tractive_effort_n =
            u32::try_from(applied_effort).expect("bounded by requested tractive effort");
        observation.wheel_slip = requested_effort > applied_effort;
        observation.cab_force = Some(force);
        bounded_speed as u32
    }

    fn cab_braking(
        &self,
        demand: CabDriveDemand,
        adhesion: u32,
        observed_speed: u32,
        protected: bool,
    ) -> CabForceObservation {
        let train_setting = if protected { 100 } else { demand.train_brake };
        let train = percentage(self.service_brake_force_n, train_setting)
            .min(adhesion_force(self.consist_mass_kg, adhesion));
        let train_share =
            |mass: u32| (train * u64::from(mass)).div_ceil(u64::from(self.consist_mass_kg));
        let available = |mass| adhesion_force(mass, adhesion).saturating_sub(train_share(mass));
        // The independent brake acts on the lead locomotive. Account for the
        // share of its grip already used by the distributed train brake.
        let locomotive = percentage(self.service_brake_force_n / 2, demand.locomotive_brake)
            .min(available(self.locomotive_mass_kg));
        let dynamic = self.distributed_power.as_ref().map_or(0, |remote| {
            let powered_grip =
                available(self.locomotive_mass_kg) + available(remote.remote_locomotive_mass_kg);
            let fade = u64::from(observed_speed.min(FULL_DYNAMIC_BRAKE_SPEED_MM_PER_TICK));
            (percentage(remote.dynamic_brake_force_n, demand.dynamic_brake) * fade
                / u64::from(FULL_DYNAMIC_BRAKE_SPEED_MM_PER_TICK))
            .min(powered_grip.saturating_sub(locomotive))
        });
        CabForceObservation {
            train_brake_force_n: train,
            locomotive_brake_force_n: locomotive,
            dynamic_brake_force_n: dynamic,
            protection_braking: protected,
            ..CabForceObservation::default()
        }
    }
}

fn percentage(force: u32, demand: u8) -> u64 {
    u64::from(force) * u64::from(demand) / 100
}

fn adhesion_force(mass: u32, adhesion: u32) -> u64 {
    u64::from(mass) * GRAVITY_MM_PER_TICK_SQUARED * u64::from(adhesion) / 1_000_000
}

fn force_acceleration(force: u64, mass: u32) -> i64 {
    i64::try_from(force * 1_000 / u64::from(mass)).expect("bounded by configured effort")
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
            distributed_power: None,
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

    fn freight_profile() -> TractionProfile {
        let mut profile = profile(240_000, 110);
        profile.distributed_power = Some(DistributedPowerProfile {
            remote_locomotive_mass_kg: 65_000,
            remote_tractive_effort_n: 40_000,
            dynamic_brake_force_n: 25_000,
        });
        profile
    }

    #[test]
    fn freight_helper_adds_tractive_effort_on_the_same_grade() {
        let profile = freight_profile();
        let sample = || MovementSample {
            block: "test-grade",
            facing: BlockEnd::A,
            observed_speed: 0,
            requested_speed: 300,
            cruise_speed: 600,
            maximum_speed: 300,
            remaining_mm: 2_000,
        };
        let mut observation = profile.observation("test-grade", BlockEnd::A);
        let mut demand = CabDriveDemand {
            power: 100,
            ..CabDriveDemand::default()
        };
        let solo = profile.advance_cab(sample(), &mut observation, demand);
        let force = observation.cab_force.as_ref().unwrap();
        assert_eq!(force.lead_tractive_effort_n, 52_000);
        assert_eq!(force.remote_tractive_effort_n, 0);
        demand.remote_power = 50;
        let assisted = profile.advance_cab(sample(), &mut observation, demand);
        let force = observation.cab_force.as_ref().unwrap();
        assert_eq!(force.lead_tractive_effort_n, 52_000);
        assert_eq!(force.remote_tractive_effort_n, 20_000);
        assert_eq!(observation.applied_tractive_effort_n, 72_000);
        assert_eq!(solo, 138);
        assert_eq!(assisted, 222);
    }

    #[test]
    fn freight_brakes_have_distinct_effects_and_each_cuts_power() {
        let profile = freight_profile();
        let sample = || MovementSample {
            block: "level",
            facing: BlockEnd::B,
            observed_speed: 220,
            requested_speed: 300,
            cruise_speed: 600,
            maximum_speed: 300,
            remaining_mm: 2_000,
        };
        let mut observation = profile.observation("level", BlockEnd::B);
        for (train_brake, locomotive_brake, dynamic_brake, expected_forces, expected_speed) in [
            (100, 0, 0, (30_000, 0, 0), 90),
            (0, 100, 0, (0, 15_000, 0), 153),
            (0, 0, 100, (0, 0, 25_000), 111),
        ] {
            let demand = CabDriveDemand {
                power: 100,
                remote_power: 100,
                train_brake,
                locomotive_brake,
                dynamic_brake,
            };
            assert_eq!(
                profile.advance_cab(sample(), &mut observation, demand),
                expected_speed
            );
            let force = observation.cab_force.as_ref().unwrap();
            assert_eq!(
                (
                    force.train_brake_force_n,
                    force.locomotive_brake_force_n,
                    force.dynamic_brake_force_n
                ),
                expected_forces
            );
            assert_eq!(observation.applied_tractive_effort_n, 0);
            assert_eq!(observation.requested_tractive_effort_n, 0);
        }
    }

    #[test]
    fn coasting_changes_speed_but_a_stopped_cab_does_not_roll_downhill() {
        let profile = freight_profile();
        let sample = |observed_speed| MovementSample {
            block: "test-grade",
            facing: BlockEnd::B,
            observed_speed,
            requested_speed: 300,
            cruise_speed: 600,
            maximum_speed: 300,
            remaining_mm: 2_000,
        };
        let demand = CabDriveDemand::default();
        let mut observation = profile.observation("test-grade", BlockEnd::B);
        assert_eq!(profile.advance_cab(sample(0), &mut observation, demand), 0);
        assert_eq!(
            profile.advance_cab(sample(200), &mut observation, demand),
            273
        );
        assert_eq!(observation.applied_tractive_effort_n, 0);
    }

    #[test]
    fn red_boundary_cuts_both_power_units_and_applies_train_brake() {
        let profile = freight_profile();
        let mut observation = profile.observation("test-grade", BlockEnd::B);
        let demand = CabDriveDemand {
            power: 100,
            remote_power: 100,
            ..CabDriveDemand::default()
        };
        for (remaining_mm, expected_speed) in [(2_000, 248), (7, 7)] {
            let speed = profile.advance_cab(
                MovementSample {
                    block: "test-grade",
                    facing: BlockEnd::B,
                    observed_speed: 300,
                    requested_speed: 0,
                    cruise_speed: 600,
                    maximum_speed: 300,
                    remaining_mm,
                },
                &mut observation,
                demand,
            );
            let force = observation.cab_force.as_ref().unwrap();
            assert_eq!(speed, expected_speed);
            assert!(force.protection_braking);
            assert_eq!(force.train_brake_force_n, 30_000);
            assert_eq!(observation.applied_tractive_effort_n, 0);
        }
    }

    #[test]
    fn unsupported_brake_or_power_controls_and_percentages_are_rejected() {
        let mut demand = CabDriveDemand {
            remote_power: 50,
            ..CabDriveDemand::default()
        };
        assert!(demand.has_power());
        assert!(demand.is_valid_for(true));
        assert!(!demand.is_valid_for(false));
        demand.remote_power = 0;
        demand.dynamic_brake = 101;
        assert!(!demand.has_power());
        assert!(!demand.is_valid_for(true));
        demand.dynamic_brake = 50;
        assert!(!demand.is_valid_for(false));
    }
}
