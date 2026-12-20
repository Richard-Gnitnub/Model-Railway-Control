//! Brake feedback for the R13 pickup. Only the virtual sensor or the dedicated
//! drill can submit a reading. The handover session owns the withdrawal gate.

use crate::handover::{BrakeFeedback, BrakeTestMode, BrakeTestStage, HandoverEvent, Outcome};

use super::{HEADSHUNT, LayoutCue, LayoutCueKind, MaryportLive, PASSENGER, SHUNTER};

impl MaryportLive<'_, '_> {
    pub(super) fn brake_test_input(&mut self, locomotive: &str, event: HandoverEvent) -> Outcome {
        let interactive = match self.scenario.brake_test {
            Some(BrakeTestMode::Drill) => true,
            Some(BrakeTestMode::Retest) => {
                self.state().brake_test.as_ref().is_some_and(|t| t.retest)
            }
            _ => false,
        };
        if locomotive != SHUNTER || !interactive {
            return Outcome::NoAuthority;
        }
        self.record_control(event)
            .outcome
            .expect("brake feedback has an outcome")
    }

    // The recording belongs to the recoupling event. Retrying the sensor
    // starts a new attempt without announcing another physical coupling.
    pub(super) fn retest_call(&self) -> Option<LayoutCue> {
        let test = self.state().brake_test.as_ref()?;
        if !test.retest
            || !matches!(
                test.stage,
                BrakeTestStage::AwaitingApplication | BrakeTestStage::AwaitingRelease
            )
            || !matches!(
                self.events.get(test.test_id.checked_sub(1)?),
                Some(HandoverEvent::RecoupleSeparatedWagon { locomotive }) if locomotive == SHUNTER
            )
        {
            return None;
        }
        Some(LayoutCue {
            id: test.test_id,
            sequence: test.test_id,
            tick: test.started_tick,
            kind: LayoutCueKind::BrakeTest,
            locomotive: SHUNTER.to_owned(),
            block: HEADSHUNT.to_owned(),
            signal: None,
        })
    }

    pub(super) fn brake_test_ready(&self) -> Result<(), &'static str> {
        if self.scenario.brake_test.is_none() {
            return Ok(());
        }
        match self.state().brake_test.as_ref().map(|test| test.stage) {
            Some(BrakeTestStage::Passed) => Ok(()),
            Some(BrakeTestStage::Failed) => Err("Brake test failed. Retest required"),
            Some(BrakeTestStage::Interrupted) => Err("Brake test interrupted. Retest required"),
            Some(BrakeTestStage::AwaitingRelease) => Err("Waiting for brake release"),
            _ => Err("Waiting for brake application"),
        }
    }

    pub(super) fn brake_test_activity(&self) -> Option<&'static str> {
        let state = self.state();
        let test = state.brake_test.as_ref()?;
        if test.withdrawn || state.recovery_required || state.emergency_stop.is_some() {
            return None;
        }
        if test.retest {
            return Some(match test.stage {
                BrakeTestStage::AwaitingApplication => "Brake retest required. Apply the brakes.",
                BrakeTestStage::AwaitingRelease => "Brake application proved. Awaiting release.",
                BrakeTestStage::Failed => "Brake retest failed. Route held until a fresh pass.",
                BrakeTestStage::Interrupted => "Brake retest interrupted. Start a new attempt.",
                BrakeTestStage::Passed => "Brake retest passed. Cab acknowledgement required.",
            });
        }
        Some(
            self.brake_test_ready()
                .err()
                .unwrap_or("Brake test passed. Awaiting withdrawal"),
        )
    }

    // Avoid filling the checkpoint with idle ticks while awaiting the operator.
    // Other booked traffic, emergency braking and recovery must keep advancing.
    pub(super) fn waiting_for_brake_feedback(&self) -> bool {
        let state = self.state();
        self.scenario.brake_test == Some(BrakeTestMode::Drill)
            && state.emergency_stop.is_none()
            && !state.recovery_required
            && state
                .brake_test
                .as_ref()
                .is_some_and(|test| !test.withdrawn && test.stage != BrakeTestStage::Passed)
            && self
                .operating_timetable
                .as_ref()
                .is_some_and(|table| table.next_booked(PASSENGER).is_none())
    }

    pub(super) fn automatic_brake_test_pending(&self) -> bool {
        matches!(
            self.scenario.brake_test,
            Some(BrakeTestMode::Automatic | BrakeTestMode::Retest)
        ) && self
            .state()
            .brake_test
            .as_ref()
            .is_some_and(|test| !test.retest && !test.withdrawn)
    }

    pub(super) fn sample_virtual_brakes(&mut self) {
        if !self.automatic_brake_test_pending() {
            return;
        }
        let state = self.state();
        let test = state.brake_test.as_ref().expect("pending test");
        if test.stage == BrakeTestStage::AwaitingApplication
            && let Some(table) = &self.operating_timetable
            && !table.brake_application_due(state.railway.tick)
        {
            return;
        }
        let test_id = test.test_id;
        // The automatic virtual wagon applies and releases on separate ticks.
        // A recovery requires a new test, never continuation of the old sample pair.
        let (sample_id, feedback) = match test.stage {
            BrakeTestStage::Interrupted => {
                self.record(HandoverEvent::RetryBrakeTest { test_id });
                return;
            }
            BrakeTestStage::AwaitingApplication => (1, BrakeFeedback::Applied),
            BrakeTestStage::AwaitingRelease => (2, BrakeFeedback::Released),
            BrakeTestStage::Passed | BrakeTestStage::Failed => return,
        };
        self.record(HandoverEvent::SampleBrakeTest {
            test_id,
            sample_id,
            feedback,
        });
    }
}
