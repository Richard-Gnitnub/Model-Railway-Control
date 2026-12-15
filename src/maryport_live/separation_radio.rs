//! Read-only projection of the separation drills' existing handover journal.

use super::{
    GOODS_SIDING, HEADSHUNT, HandoverEvent, HandoverState, HandoverStep, LayoutCue, LayoutCueKind,
    Outcome, SHUNTER, SIDING_TO_HEADSHUNT, SidingDetectorOccupancy,
};

#[derive(Default)]
pub(super) enum SeparationRadio {
    #[default]
    Idle,
    Stopping(u64),
    Reported(LayoutCue),
}

impl SeparationRadio {
    pub(super) fn cue(&self) -> Option<&LayoutCue> {
        match self {
            Self::Reported(cue) => Some(cue),
            _ => None,
        }
    }

    pub(super) fn observe(&mut self, event: &HandoverEvent, step: &HandoverStep) {
        let state = &step.state;
        let tick = state.railway.tick;
        if matches!(self, Self::Idle) {
            if let HandoverEvent::TrainSeparated { locomotive } = event
                && locomotive == SHUNTER
                && step.outcome == Some(Outcome::Applied)
                && held_separation(state)
            {
                *self = Self::Stopping(tick);
            }
            return;
        }

        // A stop command and its acknowledgement are not a speed observation.
        // Never re-arm a withdrawn report from a later sample of the same incident.
        if !held_separation(state) {
            *self = Self::Idle;
        } else if let Self::Stopping(split_tick) = self
            && matches!(event, HandoverEvent::Tick {})
            && tick > *split_tick
            && stopped(state)
        {
            *self = Self::Reported(LayoutCue {
                id: step.sequence,
                sequence: step.sequence,
                tick,
                kind: LayoutCueKind::TrainSeparation,
                locomotive: SHUNTER.to_owned(),
                block: HEADSHUNT.to_owned(),
                signal: None,
            });
        } else if matches!(self, Self::Reported(_)) && !stopped(state) {
            *self = Self::Idle;
        }
    }
}

fn stopped(state: &HandoverState) -> bool {
    state.railway.locomotives.iter().any(|train| {
        train.id == SHUNTER
            && train.block == HEADSHUNT
            && train.active_route.as_deref() == Some(SIDING_TO_HEADSHUNT)
            && train.speed_mm_per_tick == 0
    }) && state
        .leases
        .get(SHUNTER)
        .is_some_and(|lease| lease.requested_speed_mm_per_tick == 0)
        && state.separation_recovery.as_ref().is_none_or(|proof| {
            proof.locomotive == SHUNTER && proof.standstill_verified && !proof.recoupled
        })
}

fn held_separation(state: &HandoverState) -> bool {
    let railway = &state.railway;
    let held = railway.train_separation.as_ref().is_some_and(|split| {
        split.locomotive == SHUNTER
            && split.block == GOODS_SIDING
            && split.route == SIDING_TO_HEADSHUNT
    });
    let locked = ["block:goods-siding", "point:xo3-yard", "block:headshunt"]
        .iter()
        .all(|key| {
            railway
                .locks
                .get(*key)
                .is_some_and(|lock| lock.locomotive == SHUNTER && lock.route == SIDING_TO_HEADSHUNT)
        });
    let detached = railway.wagon.as_ref().is_some_and(|wagon| {
        wagon.attached_to.is_none()
            && wagon.block.as_deref() == Some(GOODS_SIDING)
            && railway.occupancy.get(GOODS_SIDING).and_then(Option::as_ref) == Some(&wagon.id)
    });
    held && locked
        && detached
        && railway.occupancy.get(HEADSHUNT).and_then(Option::as_deref) == Some(SHUNTER)
        && state.siding_detector.as_ref().is_some_and(|sample| {
            sample.block == GOODS_SIDING
                && sample.reported == SidingDetectorOccupancy::Occupied
                && !sample.disagreement
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handover::{HandoverReport, replay_handover};
    use crate::maryport_live::{MaryportPilot, with_maryport_live_pilot};

    fn drill(pilot: MaryportPilot) -> HandoverReport {
        with_maryport_live_pilot(1, None, Some(pilot), |live| {
            live.start(true)?;
            for _ in 0..120 {
                live.tick_session();
            }
            Ok(live.report())
        })
        .unwrap()
    }

    #[test]
    fn both_drills_replay_one_call_on_the_observed_stop() {
        for pilot in [
            MaryportPilot::TrainSeparation,
            MaryportPilot::SeparationRecovery,
        ] {
            let replay = replay_handover(&drill(pilot)).unwrap();
            let mut radio = SeparationRadio::default();
            // Pre-radio R12 recordings split at tick 97 and stop at 98.
            let expected = LayoutCue {
                id: 111,
                sequence: 111,
                tick: 98,
                kind: LayoutCueKind::TrainSeparation,
                locomotive: "shunter".to_owned(),
                block: "headshunt".to_owned(),
                signal: None,
            };
            for (event, step) in replay.scenario.events.iter().zip(&replay.steps) {
                radio.observe(event, step);
                assert_eq!(radio.cue(), (step.sequence >= 111).then_some(&expected));
            }
            assert_eq!(radio.cue(), Some(&expected));
        }
    }

    #[test]
    fn separation_call_requires_complete_proof_and_never_rearms_on_feedback() {
        let report = drill(MaryportPilot::SeparationRecovery);
        let split = &report.steps[109];
        let stop = &report.steps[110];
        let tick = HandoverEvent::Tick {};
        let arm = |radio: &mut SeparationRadio| {
            radio.observe(&report.scenario.events[109], split);
            assert!(radio.cue().is_none());
        };
        let reject = |bad: &HandoverStep| {
            let mut radio = SeparationRadio::default();
            radio.observe(&tick, stop);
            assert!(radio.cue().is_none());
            arm(&mut radio);
            radio.observe(&tick, bad);
            assert!(radio.cue().is_none());
            arm(&mut radio);
            radio.observe(&tick, stop);
            assert!(radio.cue().is_some());
            radio.observe(&tick, bad);
            assert!(radio.cue().is_none());
            radio.observe(&tick, stop);
            assert!(radio.cue().is_none());
        };
        for resource in ["block:goods-siding", "point:xo3-yard", "block:headshunt"] {
            let mut bad = stop.clone();
            let lock = bad.state.railway.locks.get_mut(resource).unwrap();
            lock.locomotive = "passenger".to_owned();
            reject(&bad);
            bad.state.railway.locks.remove(resource);
            reject(&bad);
        }
        let mut moving = stop.clone();
        let trains = &mut moving.state.railway.locomotives;
        let train = trains.iter_mut().find(|train| train.id == SHUNTER).unwrap();
        train.speed_mm_per_tick = 1;
        reject(&moving);
        let mut commanded = stop.clone();
        let lease = commanded.state.leases.get_mut(SHUNTER).unwrap();
        lease.requested_speed_mm_per_tick = 1;
        reject(&commanded);
        let mut unverified = stop.clone();
        let proof = unverified.state.separation_recovery.as_mut().unwrap();
        proof.standstill_verified = false;
        reject(&unverified);
        let mut clear = stop.clone();
        clear.state.siding_detector.as_mut().unwrap().reported = SidingDetectorOccupancy::Clear;
        reject(&clear);
        let mut coupled = stop.clone();
        let wagon = coupled.state.railway.wagon.as_mut().unwrap();
        wagon.attached_to = Some(SHUNTER.to_owned());
        reject(&coupled);
    }
}
