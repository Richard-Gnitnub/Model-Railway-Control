//! Project the pickup conversation from the journal without issuing commands.

use super::{
    BlockEnd, GOODS_SIDING, HEADSHUNT, HandoverEvent, HandoverState, HandoverStep, LayoutCue,
    LayoutCueKind, Outcome, SHUNTER, SIDING_TO_HEADSHUNT, ShuntingResult, TO_SIDING,
};

pub(super) struct PickupRadio {
    shunter_mm: u32,
    stage: Stage,
}

enum Stage {
    Idle,
    Coupled,
    Withdrawing(u64),
    Reported(LayoutCue),
}

impl PickupRadio {
    pub(super) fn new(shunter_mm: u32) -> Self {
        Self {
            shunter_mm,
            stage: Stage::Idle,
        }
    }

    pub(super) fn cue(&self) -> Option<&LayoutCue> {
        match &self.stage {
            Stage::Reported(cue) => Some(cue),
            _ => None,
        }
    }

    pub(super) fn observe(&mut self, event: &HandoverEvent, step: &HandoverStep) {
        let state = &step.state;
        let railway = &state.railway;
        let tick = railway.tick;
        let Some(train) = railway.locomotives.iter().find(|train| train.id == SHUNTER) else {
            self.stage = Stage::Idle;
            return;
        };
        let Some(wagon) = railway.wagon.as_ref() else {
            self.stage = Stage::Idle;
            return;
        };
        if wagon.attached_to.as_deref() != Some(SHUNTER)
            || wagon.block.is_some()
            || railway.train_separation.is_some()
        {
            self.stage = Stage::Idle;
            return;
        }
        let stopped = train.speed_mm_per_tick == 0
            && state
                .leases
                .get(SHUNTER)
                .is_some_and(|lease| lease.requested_speed_mm_per_tick == 0);
        let coupled = railway
            .wagon_pickup
            .as_ref()
            .is_some_and(|pickup| pickup.locomotive == SHUNTER && pickup.coupled)
            && stopped
            && wagon.leading
            && train.block == GOODS_SIDING
            && train.active_route.as_deref() == Some(TO_SIDING)
            && locked(state, TO_SIDING);
        let drawing_out = !wagon.leading
            && train.active_route.as_deref() == Some(SIDING_TO_HEADSHUNT)
            && locked(state, SIDING_TO_HEADSHUNT);
        // The parked-wagon sample belongs to the earlier set-out. A new movement
        // tick must prove the whole footprint clear, including the trailing wagon.
        let clear = stopped
            && train.active_route.is_none()
            && train.block == HEADSHUNT
            && train.facing == BlockEnd::B
            && !wagon.leading
            && train.position_mm > self.shunter_mm.saturating_add(wagon.length_mm)
            && railway.wagon_pickup.is_none()
            && railway.occupancy.get(GOODS_SIDING) == Some(&None)
            && railway.occupancy.get(HEADSHUNT).and_then(Option::as_deref) == Some(SHUNTER)
            && !state.recovery_required
            && state.session_recovery.is_none()
            && state.emergency_stop.is_none()
            && !state
                .siding_detector
                .as_ref()
                .is_some_and(|d| d.disagreement)
            && !state
                .detector_hold
                .as_ref()
                .is_some_and(|hold| hold.block == GOODS_SIDING || hold.block == HEADSHUNT);
        match (&self.stage, event) {
            (Stage::Idle, HandoverEvent::CoupleWagon { locomotive })
                if locomotive == SHUNTER && step.outcome == Some(Outcome::Applied) && coupled =>
            {
                self.stage = Stage::Coupled;
            }
            (Stage::Coupled, HandoverEvent::WithdrawWagonPickup { request })
                if request.locomotive == SHUNTER
                    && request.route == SIDING_TO_HEADSHUNT
                    && drawing_out
                    && step.route_decisions.iter().any(|decision| {
                        decision.result == ShuntingResult::Granted
                            && decision.locomotive == SHUNTER
                            && decision.route.as_deref() == Some(SIDING_TO_HEADSHUNT)
                    }) =>
            {
                self.stage = Stage::Withdrawing(tick);
            }
            (Stage::Withdrawing(previous), HandoverEvent::Tick {}) if clear && tick > *previous => {
                self.stage = Stage::Reported(LayoutCue {
                    id: step.sequence,
                    sequence: step.sequence,
                    tick,
                    kind: LayoutCueKind::WagonPickup,
                    locomotive: SHUNTER.to_owned(),
                    block: HEADSHUNT.to_owned(),
                    signal: None,
                });
            }
            (Stage::Coupled, _) if coupled => {}
            (Stage::Withdrawing(previous), _) if drawing_out && tick >= *previous => {
                self.stage = Stage::Withdrawing(tick);
            }
            (Stage::Reported(_), _) if clear => {}
            _ => self.stage = Stage::Idle,
        }
    }
}

fn locked(state: &HandoverState, route: &str) -> bool {
    ["block:goods-siding", "point:xo3-yard", "block:headshunt"]
        .iter()
        .all(|key| {
            state
                .railway
                .locks
                .get(*key)
                .is_some_and(|lock| lock.locomotive == SHUNTER && lock.route == route)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handover::{HandoverReport, replay_handover};
    use crate::maryport_live::{
        LiveFeatures, LiveStatus, MaryportPilot, replay_operating_session,
        with_maryport_live_pilot, with_maryport_plan,
    };

    fn pickup() -> HandoverReport {
        with_maryport_live_pilot(1, None, Some(MaryportPilot::WagonPickup), |live| {
            live.start(false)?;
            for _ in 0..180 {
                if live.status == LiveStatus::Complete {
                    break;
                }
                assert!(live.pickup_radio.cue().is_none());
                live.tick_session();
            }
            assert_eq!(live.status, LiveStatus::Complete);
            assert!(live.pickup_radio.cue().is_some());
            Ok(live.report())
        })
        .unwrap()
    }

    fn project(report: &HandoverReport) -> Option<LayoutCue> {
        let mut radio = PickupRadio::new(180);
        for (event, step) in report.scenario.events.iter().zip(&report.steps) {
            radio.observe(event, step);
        }
        radio.cue().cloned()
    }

    #[test]
    fn only_the_replayed_coupled_arrival_proves_clearance() {
        let report = replay_handover(&pickup()).unwrap();
        let arrival = report.steps.last().unwrap();
        let cue = project(&report).unwrap();
        assert_eq!(cue.kind, LayoutCueKind::WagonPickup);
        assert_eq!(cue.sequence, arrival.sequence);
        assert_eq!(cue.tick, arrival.state.railway.tick);
        let mut damaged = report.clone();
        let withdrawal = damaged
            .steps
            .iter_mut()
            .rev()
            .find(|step| locked(&step.state, SIDING_TO_HEADSHUNT))
            .unwrap();
        withdrawal.state.railway.locks.remove("point:xo3-yard");
        assert!(project(&damaged).is_none());
        assert!(replay_handover(&damaged).is_err());

        let mut damaged = report.clone();
        let contact = damaged
            .scenario
            .events
            .iter()
            .position(|event| matches!(event, HandoverEvent::CoupleWagon { .. }))
            .unwrap();
        damaged.steps[contact].outcome = None;
        assert!(project(&damaged).is_none());

        let reject = |change: fn(&mut HandoverState)| {
            let mut damaged = report.clone();
            change(&mut damaged.steps.last_mut().unwrap().state);
            assert!(project(&damaged).is_none());
        };
        reject(|state| state.railway.tick -= 1);
        reject(|state| state.railway.locomotives[0].speed_mm_per_tick = 1);
        reject(|state| state.railway.locomotives[0].position_mm = 260);
        reject(|state| {
            state
                .leases
                .get_mut(SHUNTER)
                .unwrap()
                .requested_speed_mm_per_tick = 1
        });
        reject(|state| state.railway.wagon.as_mut().unwrap().attached_to = None);
        reject(|state| {
            state.railway.occupancy.remove(GOODS_SIDING);
        });
        reject(|state| {
            state
                .railway
                .occupancy
                .insert(GOODS_SIDING.to_owned(), Some("wagon".to_owned()));
        });
        reject(|state| state.recovery_required = true);
    }

    #[test]
    fn timetable_replays_the_same_call_and_rejects_a_plan_swap() {
        let features = LiveFeatures {
            layout_effects: true,
            ..LiveFeatures::default()
        };
        for r13 in [false, true] {
            with_maryport_plan(1, None, None, features, r13, |live| {
                live.start(false)?;
                for _ in 0..260 {
                    if live.status == LiveStatus::Complete {
                        break;
                    }
                    live.tick_session();
                }
                assert_eq!(live.status, LiveStatus::Complete);
                let mut report = live.operating_session_report().unwrap();
                let replay = replay_operating_session(&report)?;
                let cue = live.snapshot().pickup_call.unwrap();
                assert_eq!(project(&replay.handover), Some(cue));
                let mut inconsistent = replay.handover;
                let last = inconsistent.steps.last_mut().unwrap();
                last.state.siding_detector.as_mut().unwrap().disagreement = true;
                assert!(project(&inconsistent).is_none());
                report.maryport_r13 = !r13;
                assert!(replay_operating_session(&report).is_err());
                Ok(())
            })
            .unwrap();
        }
    }
}
