//! Coupled pickup brake proof. Both the simulator and the cab drill submit
//! samples through this gate. Radio playback never supplies brake evidence.

use serde::{Deserialize, Serialize};

use super::{Outcome, Session};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrakeTestMode {
    Automatic,
    Drill,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrakeFeedback {
    Applied,
    Released,
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrakeTestStage {
    AwaitingApplication,
    AwaitingRelease,
    Passed,
    Failed,
    Interrupted,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BrakeTestObservation {
    pub locomotive: String,
    /// Sequence of the successful coupling or retry in this session.
    pub test_id: usize,
    pub started_tick: u64,
    pub stage: BrakeTestStage,
    /// Last accepted feedback number in this attempt, starting at zero.
    pub sample_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passed_tick: Option<u64>,
    /// A successful route transfer consumes the pass, retaining its history.
    pub withdrawn: bool,
}

impl BrakeTestObservation {
    fn fresh_pass(&self, tick: u64) -> bool {
        // A cab sample can arrive between two scheduler ticks.
        self.stage == BrakeTestStage::Passed
            && self
                .passed_tick
                .and_then(|passed| tick.checked_sub(passed))
                .is_some_and(|age| age <= 1)
    }
}

impl Session<'_> {
    pub(super) fn begin_brake_test(&mut self, locomotive: &str) {
        self.brake_test = Some(BrakeTestObservation {
            locomotive: locomotive.to_owned(),
            test_id: self.sequence,
            started_tick: self.simulation.tick(),
            stage: BrakeTestStage::AwaitingApplication,
            sample_id: 0,
            passed_tick: None,
            withdrawn: false,
        });
    }

    pub(super) fn brake_test_holds(&self, locomotive: &str) -> bool {
        self.brake_test
            .as_ref()
            .is_some_and(|test| !test.withdrawn && test.locomotive == locomotive)
    }

    fn pickup_still_proved(&self, locomotive: &str) -> bool {
        let Some(train) = self.simulation.control_observation(locomotive) else {
            return false;
        };
        // Only a successful coupling can start a test. The pickup route stays
        // active at the buffer until its locks transfer to the withdrawal.
        train.restricted_pickup
            && !train.train_separated
            && train.route_locked
            && train.position_reconciled
            && train.observation.speed_mm_per_tick == 0
            && train.requested_speed_mm_per_tick == 0
            && train.speed_limit_mm_per_tick == Some(0)
            && train
                .observation
                .active_route
                .as_deref()
                .is_some_and(|route| !self.detector_holds_route(route))
            && !self.held_by_operator(locomotive)
            && self.emergency_stop.is_none()
            && !self.recovery_required()
            && !self.point_holds_movement(locomotive)
            && !self.signal_holds_movement(locomotive)
            && !self.route_signal_holds(locomotive)
    }

    pub(super) fn sample_brake_test(
        &mut self,
        test_id: usize,
        sample_id: u64,
        feedback: BrakeFeedback,
    ) -> Outcome {
        use BrakeTestStage::{AwaitingApplication, AwaitingRelease, Failed, Passed};

        let Some(test) = self
            .brake_test
            .as_ref()
            .filter(|test| test.test_id == test_id && !test.withdrawn)
        else {
            return Outcome::NoAuthority;
        };
        if test.sample_id.checked_add(1) != Some(sample_id)
            || !self.pickup_still_proved(&test.locomotive)
        {
            return Outcome::Unreconciled;
        }
        let stage = match (test.stage, feedback) {
            (AwaitingApplication, BrakeFeedback::Applied) => AwaitingRelease,
            (AwaitingRelease, BrakeFeedback::Released) => Passed,
            (AwaitingApplication | AwaitingRelease | Passed, BrakeFeedback::Failed)
            | (Passed, BrakeFeedback::Applied) => Failed,
            _ => return Outcome::Unreconciled,
        };
        let test = self.brake_test.as_mut().expect("matching test");
        test.stage = stage;
        test.sample_id = sample_id;
        test.passed_tick = (stage == Passed).then(|| self.simulation.tick());
        Outcome::Applied
    }

    pub(super) fn retry_brake_test(&mut self, test_id: usize) -> Outcome {
        use BrakeTestStage::{Failed, Interrupted};

        let Some(test) = self.brake_test.as_ref().filter(|t| t.test_id == test_id) else {
            return Outcome::NoAuthority;
        };
        let retryable = matches!(test.stage, Failed | Interrupted);
        if !retryable || !self.pickup_still_proved(&test.locomotive) {
            return Outcome::Unreconciled;
        }
        let locomotive = test.locomotive.clone();
        self.begin_brake_test(&locomotive);
        Outcome::Applied
    }

    pub(super) fn reconcile_brake_test(&mut self) {
        let Some(test) = &self.brake_test else {
            return;
        };
        if test.withdrawn || test.stage == BrakeTestStage::Interrupted {
            return;
        }
        if !self.pickup_still_proved(&test.locomotive)
            || (test.stage == BrakeTestStage::Passed && !test.fresh_pass(self.simulation.tick()))
        {
            let test = self.brake_test.as_mut().expect("pending test");
            test.stage = BrakeTestStage::Interrupted;
            test.passed_tick = None;
        }
    }

    pub(super) fn brake_test_permits_withdrawal(&self, locomotive: &str) -> bool {
        !self.brake_test_required
            || self.brake_test.as_ref().is_some_and(|test| {
                !test.withdrawn
                    && test.locomotive == locomotive
                    && test.fresh_pass(self.simulation.tick())
                    && self.pickup_still_proved(locomotive)
            })
    }
}
