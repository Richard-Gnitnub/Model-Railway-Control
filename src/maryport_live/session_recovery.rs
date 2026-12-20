//! Save and reconcile the entire virtual operating session.

use serde::Serialize;

use crate::{
    handover::{HandoverEvent, Outcome, SessionRecoveryHold, SessionRecoveryReason, Xo3Phase},
    maryport_schedule::{OperatingMovementSnapshot, OperatingTimetableSnapshot},
    timetable::MovementStatus,
};

use super::{
    LayoutRadioPolicy, LiveStatus, MaryportLive, OperatingSessionInput, OperatingSessionReport,
    verify_operating_session,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SessionRecoverySnapshot {
    pub hold: Option<SessionRecoveryHold>,
}

impl MaryportLive<'_, '_> {
    pub(super) fn session_recovery_snapshot(&self) -> Option<SessionRecoverySnapshot> {
        self.session_recovery.then(|| SessionRecoverySnapshot {
            hold: self.state().session_recovery.clone(),
        })
    }

    pub(super) fn operating_timetable_snapshot(&self) -> Option<OperatingTimetableSnapshot> {
        let timetable = self.operating_timetable.as_ref()?;
        let mut snapshot = timetable.snapshot(self.state().railway.tick);
        if let Some(reason) = self.brake_test_activity()
            && let Some(movement) = snapshot.movements.iter_mut().find(|movement| {
                movement.route == super::SIDING_TO_HEADSHUNT
                    && movement.status == MovementStatus::Waiting
            })
        {
            movement.wait_reason = Some(reason.to_owned());
        }
        if self.session_recovery {
            let blocked = snapshot
                .movements
                .iter()
                .enumerate()
                .filter_map(|(i, movement)| {
                    let (block, other) = self.booked_route_blocker(movement)?;
                    Some((i, block, other))
                })
                .collect::<Vec<_>>();
            // Maryport has two rostered trains. A cycle requires a refused
            // booked route in each direction, with both trains at standstill
            // and no active movement that could clear the contested block.
            let both_idle = self
                .state()
                .railway
                .locomotives
                .iter()
                .all(|train| train.speed_mm_per_tick == 0 && train.active_route.is_none());
            for (i, block, other) in blocked.iter().copied() {
                let movement = &snapshot.movements[i];
                let cycle = both_idle
                    && blocked.iter().any(|(j, _, blocker)| {
                        snapshot.movements[*j].locomotive == other
                            && *blocker == movement.locomotive
                    });
                let refusal = movement
                    .wait_reason
                    .as_deref()
                    .expect("refused booked route");
                let reason = if cycle {
                    format!("Timetable deadlock. {other} blocks {block} on this booked route.")
                } else {
                    format!("{refusal}. {other} blocks {block}.")
                };
                snapshot.movements[i].wait_reason = Some(reason);
            }
        }
        Some(snapshot)
    }

    fn booked_route_blocker(&self, movement: &OperatingMovementSnapshot) -> Option<(&str, &str)> {
        if movement.status != MovementStatus::Waiting {
            return None;
        }
        let railway = &self.state().railway;
        let route = self
            .scenario
            .handover
            .routes
            .iter()
            .find(|route| route.id == movement.route)?;
        match movement.wait_reason.as_deref()? {
            "Block occupied" => route.blocks.iter().skip(1).find_map(|block| {
                let occupant = railway.occupancy.get(block)?.as_deref()?;
                (occupant != movement.locomotive).then_some((block.as_str(), occupant))
            }),
            "Route conflict" => route.blocks.iter().find_map(|block| {
                let lock = railway.locks.get(&format!("block:{block}"))?;
                (lock.locomotive != movement.locomotive)
                    .then_some((block.as_str(), lock.locomotive.as_str()))
            }),
            _ => None,
        }
    }

    pub(super) fn session_recovery_needs_tick(&self) -> bool {
        let state = self.state();
        state.session_recovery.as_ref().is_some_and(|hold| {
            state.railway.tick == hold.started_tick
                || state.xo3.as_ref().is_some_and(|pair| {
                    pair.phase == Xo3Phase::Checking
                        || (pair.phase == Xo3Phase::Released
                            && [&pair.main, &pair.yard].iter().any(|node| {
                                node.online && node.servo.commanded != node.servo.observed
                            }))
                })
                || state
                    .railway
                    .locomotives
                    .iter()
                    .any(|train| train.speed_mm_per_tick != 0)
                || state
                    .leases
                    .values()
                    .any(|lease| lease.requested_speed_mm_per_tick != 0)
        })
    }

    /// Checkpoint identity advances with every recorded operating input.
    /// Retain completed runs so their reports can be downloaded after a restart.
    pub fn operating_checkpoint_revision(&self) -> Option<(u64, usize)> {
        (self.session_recovery && self.status != LiveStatus::Ready)
            .then_some((self.run_id, self.operating_inputs.len()))
    }

    /// Restore the authoritative state by verifying and replaying the journal.
    pub fn restore_operating_checkpoint(
        &mut self,
        recorded: &OperatingSessionReport,
    ) -> Result<(), String> {
        if !self.session_recovery
            || !recorded.session_recovery
            || self.status != LiveStatus::Ready
            || !self.operating_inputs.is_empty()
        {
            return Err(
                "Whole-session checkpoints require a fresh recovery-enabled timetable.".to_owned(),
            );
        }
        let current = self
            .operating_session_report()
            .expect("recovery-enabled timetable");
        let mut saved_scenario = recorded.handover.scenario.clone();
        saved_scenario.events.clear();
        let current_radio = current
            .layout_effects
            .as_ref()
            .map(|effects| effects.radio_policy);
        let recorded_radio = recorded
            .layout_effects
            .as_ref()
            .map(|effects| effects.radio_policy);
        let compatible_radio = current_radio == recorded_radio
            || matches!(
                (current_radio, recorded_radio),
                (
                    Some(LayoutRadioPolicy::DriverAtDangerAndSetOut),
                    Some(LayoutRadioPolicy::DriverAtDanger)
                ) | (Some(LayoutRadioPolicy::WeatherOnly), None)
            );
        if current.handover.scenario != saved_scenario
            || current.operating_session.edition != recorded.operating_session.edition
            || current.handover.initial != recorded.handover.initial
            || current.engine_driver_demo != recorded.engine_driver_demo
            || current.driving_physics != recorded.driving_physics
            || current.locomotive_cab != recorded.locomotive_cab
            || current.live_language != recorded.live_language
            || !compatible_radio
        {
            return Err(
                "Checkpoint does not match the configured Maryport operating session.".to_owned(),
            );
        }
        // Verify the original mode first. A pre-ribbon R13 journal gains only
        // the default calendar at its retained tick, with no extra radio events.
        let (_, status) = verify_operating_session(recorded)?;
        if status == LiveStatus::Ready {
            return Err("Checkpoint contains an unstarted timetable.".to_owned());
        }
        if let (Some(effects), Some(radio_policy)) = (&mut self.layout_effects, recorded_radio) {
            effects.set_radio_policy(radio_policy);
        }
        self.replay_operating_inputs(recorded)?;
        if self.status == LiveStatus::Running {
            self.restart_operating_session();
        }
        Ok(())
    }

    pub(super) fn inject_session_fault(&mut self, fault: SessionRecoveryReason) -> Outcome {
        if !self.session_recovery
            || !matches!(
                fault,
                SessionRecoveryReason::Detector
                    | SessionRecoveryReason::Point
                    | SessionRecoveryReason::CommandStation
            )
        {
            return Outcome::NoAuthority;
        }
        self.operating_inputs
            .push(OperatingSessionInput::InjectSessionFault { fault });
        self.start_session_hold(fault)
    }

    pub(super) fn restart_operating_session(&mut self) {
        self.operating_inputs
            .push(OperatingSessionInput::RestartSession);
        self.start_session_hold(SessionRecoveryReason::Restart);
    }

    fn start_session_hold(&mut self, reason: SessionRecoveryReason) -> Outcome {
        let outcome = self
            .record(HandoverEvent::HoldSession { reason })
            .outcome
            .expect("session hold has an outcome");
        if outcome == Outcome::Applied {
            self.cab_contacts.clear();
            self.activity = "Recovery required. Route locks retained and cab leases revoked.";
        }
        outcome
    }

    pub(super) fn sample_operating_session(&mut self, hold_id: usize, sample_id: u64) -> Outcome {
        if !self.session_recovery {
            return Outcome::NoAuthority;
        }
        self.operating_inputs
            .push(OperatingSessionInput::SampleSessionRecovery { hold_id, sample_id });
        let outcome = self
            .record(HandoverEvent::SampleSessionRecovery { hold_id, sample_id })
            .outcome
            .expect("session evidence has an outcome");
        if outcome == Outcome::Applied {
            self.activity = "Fresh station, detector and point feedback verified. Cab acknowledgement required.";
        }
        outcome
    }

    pub(super) fn acknowledge_operating_session(&mut self, hold_id: usize) -> Outcome {
        if !self.session_recovery {
            return Outcome::NoAuthority;
        }
        self.operating_inputs
            .push(OperatingSessionInput::AcknowledgeSessionRecovery { hold_id });
        let outcome = self
            .record(HandoverEvent::AcknowledgeSessionRecovery { hold_id })
            .outcome
            .expect("session acknowledgement has an outcome");
        if outcome == Outcome::Applied {
            self.activity = "Session recovery acknowledged. Movement may resume under authority.";
        }
        outcome
    }
}

#[cfg(test)]
mod safeguards;

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::handover::{Owner, replay_handover};
    use crate::maryport_live::replay_operating_session;
    use crate::maryport_schedule::{PASSENGER, SHUNTER};

    use super::super::{CAB_TIMEOUT, CabRequest, LiveFeatures, with_maryport_live_features};
    use super::*;

    #[test]
    fn pre_ribbon_xo3_checkpoint_keeps_its_history_and_locks() -> Result<(), String> {
        use super::super::{MaryportPilot, Plan, with_maryport_plan, with_plan};

        let features = LiveFeatures {
            session_recovery: true,
            ..LiveFeatures::default()
        };
        let pilot = Some(MaryportPilot::SignalledTimetable);
        // Recreate the old launch with no clock or layout audio.
        let saved = with_plan(1, None, pilot, features, Plan::R13, None, |live| {
            assert_eq!(live.start_xo3_drill(), Outcome::Applied);
            for _ in 0..10 {
                live.tick(Instant::now());
            }
            let report = live.operating_session_report().unwrap();
            assert!(report.layout_effects.is_none());
            assert_eq!(live.state().xo3.as_ref().unwrap().phase, Xo3Phase::Held);
            Ok(report)
        })?;
        assert_eq!(replay_operating_session(&saved)?, saved);

        with_maryport_plan(2, None, pilot, features, true, |live| {
            live.restore_operating_checkpoint(&saved)?;
            let state = live.state();
            assert!(state.recovery_required);
            assert_eq!(state.railway.locks.len(), 5);
            let held = &saved.handover.steps.last().unwrap().state;
            assert_eq!(state.railway.locks, held.railway.locks);
            let restored = live.operating_session_report().unwrap();
            assert!(restored.handover.steps.starts_with(&saved.handover.steps));
            let effects = restored.layout_effects.as_ref().unwrap();
            assert_eq!(effects.radio_policy, LayoutRadioPolicy::WeatherOnly);
            assert!(effects.cues.is_empty());
            assert_eq!(effects.operating_date.as_deref(), Some("2026-03-21"));
            assert_eq!(replay_operating_session(&restored)?, restored);
            Ok(())
        })
    }

    #[test]
    fn earlier_layout_radio_checkpoint_restores_without_a_new_set_out_call() -> Result<(), String> {
        let features = LiveFeatures {
            layout_effects: true,
            session_recovery: true,
            ..LiveFeatures::default()
        };
        let recorded = with_maryport_live_features(1, None, None, features, |live| {
            live.layout_effects
                .as_mut()
                .unwrap()
                .set_radio_policy(LayoutRadioPolicy::DriverAtDanger);
            live.start(false)?;
            let mut now = Instant::now();
            for _ in 0..40 {
                now += Duration::from_millis(100);
                live.tick(now);
            }
            assert_eq!(live.status, LiveStatus::Running);
            assert!(live.wagon_parked_in_siding());
            assert!(live.state().siding_detector.is_none());
            Ok(live.operating_session_report().unwrap())
        })?;
        assert_eq!(replay_operating_session(&recorded)?, recorded);

        with_maryport_live_features(2, None, None, features, |live| {
            let ready = live.operating_session_report().unwrap();
            assert_eq!(
                ready.layout_effects.unwrap().radio_policy,
                LayoutRadioPolicy::DriverAtDangerAndSetOut
            );
            live.restore_operating_checkpoint(&recorded)?;
            assert_eq!(
                live.state().session_recovery.as_ref().unwrap().reason,
                SessionRecoveryReason::Restart
            );
            let restarted = live.operating_session_report().unwrap();
            assert_eq!(restarted.layout_effects, recorded.layout_effects);
            assert_eq!(replay_operating_session(&restarted)?, restarted);
            Ok(())
        })
    }

    #[test]
    fn another_fault_invalidates_proof_before_acknowledgement() -> Result<(), String> {
        let features = LiveFeatures {
            session_recovery: true,
            ..LiveFeatures::default()
        };
        with_maryport_live_features(1, None, None, features, |live| {
            live.start(false)?;
            let locks = live.state().railway.locks.clone();
            assert!(!locks.is_empty());
            let mut previous = None;
            for (floor, reason) in [
                SessionRecoveryReason::Detector,
                SessionRecoveryReason::Detector,
                SessionRecoveryReason::Point,
                SessionRecoveryReason::CommandStation,
            ]
            .into_iter()
            .enumerate()
            {
                let outcome = live.inject_session_fault(reason);
                if let Some(id) = previous {
                    assert_eq!(live.acknowledge_operating_session(id), Outcome::NoAuthority);
                }
                assert_eq!(outcome, Outcome::Applied);
                let hold = live.state().session_recovery.clone().unwrap();
                assert_eq!(hold.reason, reason);
                assert_eq!(hold.feedback_floor, floor as u64);
                assert!(!hold.ready());
                assert_eq!(
                    live.acknowledge_operating_session(hold.id),
                    Outcome::Unreconciled
                );
                live.tick_session();
                assert_eq!(live.state().railway.locks, locks);
                assert_eq!(
                    live.sample_operating_session(hold.id, hold.feedback_floor),
                    Outcome::Unreconciled
                );
                assert_eq!(
                    live.sample_operating_session(hold.id, hold.feedback_floor + 1),
                    Outcome::Applied
                );
                previous = Some(hold.id);
            }
            assert_eq!(
                live.acknowledge_operating_session(previous.unwrap()),
                Outcome::Applied
            );
            for _ in 0..300 {
                if live.status == LiveStatus::Complete {
                    break;
                }
                live.tick_session();
            }
            assert_eq!(live.status, LiveStatus::Complete);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            assert_eq!(replay_handover(&report.handover)?, report.handover);
            Ok(())
        })
    }

    #[test]
    fn cab_timeout_stops_both_trains_and_replays_the_recovered_session() -> Result<(), String> {
        const RUN: u64 = 17;
        const CAB: &str = "browser-recovery-test";
        let interval = Duration::from_millis(100);
        let mut now = Instant::now();
        with_maryport_live_features(
            RUN,
            None,
            None,
            LiveFeatures {
                session_recovery: true,
                ..LiveFeatures::default()
            },
            |live| {
                live.start(false)?;
                let opening = live.operating_timetable_snapshot().unwrap();
                let waiting = opening
                    .movements
                    .iter()
                    .find(|movement| movement.locomotive == PASSENGER)
                    .unwrap();
                assert!(
                    waiting
                        .wait_reason
                        .as_deref()
                        .unwrap()
                        .contains("shunter blocks")
                );
                for _ in 0..30 {
                    now += interval;
                    live.tick(now);
                    if [PASSENGER, SHUNTER]
                        .iter()
                        .all(|id| live.train(id).speed_mm_per_tick > 0)
                    {
                        break;
                    }
                }
                assert!(live.train(PASSENGER).speed_mm_per_tick > 0);
                assert!(live.train(SHUNTER).speed_mm_per_tick > 0);
                let locks = live.state().railway.locks.clone();
                assert_eq!(
                    live.command(
                        CabRequest::Acquire {
                            run_id: RUN,
                            client: CAB.to_owned()
                        },
                        now
                    )?,
                    Outcome::Acquired
                );
                let old_epoch = live.state().leases[SHUNTER].epoch;
                now += CAB_TIMEOUT;
                live.tick(now);
                let hold = live
                    .state()
                    .session_recovery
                    .clone()
                    .expect("cab timeout hold");
                assert_eq!(hold.reason, SessionRecoveryReason::CabDisconnected);
                assert_eq!(live.state().railway.locks, locks);
                assert_eq!(live.state().leases[SHUNTER].owner, Owner::Automation);
                assert_ne!(
                    live.command(
                        CabRequest::Speed {
                            run_id: RUN,
                            client: CAB.to_owned(),
                            epoch: old_epoch,
                            speed_step: 1,
                        },
                        now
                    )?,
                    Outcome::Applied
                );
                assert_ne!(
                    live.acknowledge_operating_session(hold.id),
                    Outcome::Applied
                );
                for _ in 0..40 {
                    now += interval;
                    live.tick(now);
                }
                assert_eq!(live.state().railway.locks, locks);
                assert_eq!(
                    live.sample_operating_session(hold.id, hold.feedback_floor + 1),
                    Outcome::Applied
                );
                assert_eq!(
                    live.acknowledge_operating_session(hold.id),
                    Outcome::Applied
                );
                for _ in 0..300 {
                    now += interval;
                    live.tick(now);
                    if live.status == LiveStatus::Complete {
                        break;
                    }
                }
                assert_eq!(live.status, LiveStatus::Complete);
                let report = live.operating_session_report().unwrap();
                assert_eq!(replay_operating_session(&report)?, report);
                assert_eq!(replay_handover(&report.handover)?, report.handover);
                Ok(())
            },
        )
    }
}
