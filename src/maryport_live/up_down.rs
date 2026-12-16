//! Alternate R13 booking. Keep the Up route and all existing joins. The
//! passenger changes ends at Down West and returns over the Down line.

use super::{
    BlockEnd, HandoverEvent, HandoverScenario, LiveFeatures, MaryportLive, Owner, PASSENGER,
    PASSENGER_DOWN, PASSENGER_UP, Plan, ShuntingResult, ShuntingRoute, north_stops,
};

pub(super) fn check_options(plan: Plan, features: LiveFeatures) -> Result<(), String> {
    if plan != Plan::R13 || features.session_recovery || features.live_language {
        return Err("Opposing routes require the local R13 timetable.".to_owned());
    }
    Ok(())
}

pub(super) fn configure(scenario: &mut HandoverScenario) -> Result<(), String> {
    // Validate both the source and the selected timetable. Replacing the
    // Down route must never silently repair a missing or crossed entry.
    north_stops::check_entries(scenario, false)?;
    let source = include_str!("../../tests/fixtures/maryport-r13-down.json");
    let down: ShuntingRoute =
        serde_json::from_str(source).map_err(|error| format!("Invalid R13 Down route: {error}"))?;
    let route = scenario
        .handover
        .routes
        .iter_mut()
        .find(|r| r.id == PASSENGER_DOWN)
        .ok_or("Missing R13 Down route")?;
    *route = down;
    let departure = scenario
        .route_signals
        .iter_mut()
        .find(|s| s.id == "down-circuit")
        .ok_or("Missing R13 Down departure signal")?;
    if departure.route != PASSENGER_DOWN
        || departure.locomotive != PASSENGER
        || departure.approach_block != "down-west"
        || departure.protected_block != "down-t1-xo1"
        || departure.approach_speed_mm_per_tick != 360
        || departure.braking_mm_per_tick_squared != 120
    {
        return Err("Invalid R13 Down departure protection.".to_owned());
    }
    departure.protected_block = "down-t2-xo2".to_owned();
    let entry = scenario
        .route_signals
        .iter_mut()
        .find(|s| s.id == "down-lift-out")
        .ok_or("Missing R13 Down lift-out signal")?;
    entry.approach_block = "down-north".to_owned();
    north_stops::check_entries(scenario, true)
}

impl MaryportLive<'_, '_> {
    // The timetable retries an unavailable route. Once facing the required
    // end, a retry must never reverse the train again.
    pub(super) fn face_passenger_route(&mut self, route: &str) -> Result<(), &'static str> {
        let (origin, facing) = match route {
            PASSENGER_UP => ("down-platform", BlockEnd::A),
            PASSENGER_DOWN if self.platform_loop => ("down-platform", BlockEnd::B),
            PASSENGER_DOWN => ("down-west", BlockEnd::B),
            _ => return Err("Unknown passenger route"),
        };
        let lease = &self.state().leases[PASSENGER];
        if lease.owner != Owner::Automation
            || lease.requested_speed_mm_per_tick != 0
            || !self.arrived(PASSENGER, origin)
        {
            return Err("Awaiting stopped passenger at departure");
        }
        if self.train(PASSENGER).facing != facing {
            let step = self.record(HandoverEvent::Reverse {
                locomotive: PASSENGER.to_owned(),
            });
            if step.route_decisions[0].result != ShuntingResult::Reversed {
                return Err("Passenger reversal refused");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handover::SignalAspect;
    use crate::maryport_live::{
        LiveStatus, MaryportPilot, OperatingSessionReport, replay_operating_session,
        with_maryport_plan,
    };

    fn trial<T>(run: impl FnOnce(&mut MaryportLive<'_, '_>) -> T) -> T {
        let pilot = Some(MaryportPilot::UpDown);
        let features = LiveFeatures::default();
        with_maryport_plan(1, None, pilot, features, true, |live| {
            assert_eq!(live.status, LiveStatus::Ready);
            Ok(run(live))
        })
        .unwrap()
    }

    fn run_timetable() -> OperatingSessionReport {
        trial(|live| {
            let view = live.snapshot();
            assert!(view.up_down && view.signalled_timetable);
            assert!(view.north_stops.is_none());
            assert!(view.manual_goods.is_some());
            live.start(false).unwrap();
            for _ in 0..200 {
                if live.status == LiveStatus::Complete {
                    break;
                }
                live.tick_session();
            }
            assert_eq!(live.status, LiveStatus::Complete);
            assert!(live.state().railway.locks.is_empty());
            live.operating_session_report().unwrap()
        })
    }

    #[test]
    fn both_roads_use_one_entry_and_reverse_at_standstill() {
        let run = run_timetable();
        let mut approaches = Vec::new();
        let mut reversals = Vec::new();
        let mut previous = &run.handover.initial;
        for step in &run.handover.steps {
            let state = &step.state;
            assert_eq!(state.route_signals.len(), 7);
            for signal in &state.route_signals {
                assert!(!signal.approach_block.ends_with("-ne-liftout"));
                if signal.aspect == SignalAspect::Green
                    && signal.protected_block.ends_with("-ne-liftout")
                {
                    let approach = signal.approach_block.as_str();
                    let entry = (approach, signal.protected_block.as_str());
                    if approaches.last() != Some(&entry) {
                        approaches.push(entry);
                    }
                }
            }
            for decision in &step.route_decisions {
                let reversed = decision.result == ShuntingResult::Reversed;
                if decision.locomotive == PASSENGER && reversed {
                    let trains = &previous.railway.locomotives;
                    let before = trains.iter().find(|t| t.id == PASSENGER).unwrap();
                    assert!(before.active_route.is_none());
                    assert_eq!(before.speed_mm_per_tick, 0);
                    reversals.push(before.block.as_str());
                }
            }
            previous = state;
        }
        let up = ("up-east", "up-ne-liftout");
        let down = ("down-north", "down-ne-liftout");
        assert_eq!(approaches, [up, down, up, down]);
        assert_eq!(reversals, ["down-west", "down-platform", "down-west"]);
    }

    #[test]
    fn reject_missing_crossed_or_extra_lift_out_protection() {
        let valid = trial(|live| live.scenario.clone());
        let check = |scenario: &HandoverScenario| north_stops::check_entries(scenario, true);
        assert!(check(&valid).is_ok());
        for id in ["up-lift-out", "down-lift-out"] {
            let mut missing = valid.clone();
            missing.route_signals.retain(|s| s.id != id);
            assert!(check(&missing).is_err());
        }
        let mut crossed = valid.clone();
        let signals = &mut crossed.route_signals;
        let down = signals.iter_mut().find(|s| s.id == "down-lift-out");
        down.unwrap().approach_block = "down-east".to_owned();
        assert!(check(&crossed).is_err());
        let mut extra = valid.clone();
        let mut exit = extra.route_signals[0].clone();
        exit.id = "extra-exit".to_owned();
        exit.approach_block = "down-ne-liftout".to_owned();
        exit.protected_block = "down-east".to_owned();
        extra.route_signals.push(exit);
        assert!(check(&extra).is_err());
        let mut damaged = valid.clone();
        damaged.handover.joins.clear();
        assert!(check(&damaged).is_err());
        let mut unbooked = valid;
        unbooked.handover.routes.push(ShuntingRoute {
            id: "shortcut".to_owned(),
            blocks: vec!["down-east".to_owned(), "down-ne-liftout".to_owned()],
        });
        assert!(check(&unbooked).is_err());
    }

    #[test]
    fn replay_requires_the_opposed_routes_and_reversals() {
        let mut run = run_timetable();
        assert!(replay_operating_session(&run).unwrap() == run);
        run.up_down = false;
        assert!(replay_operating_session(&run).is_err());
        run.up_down = true;
        let handover = &mut run.handover;
        let turn = HandoverEvent::Reverse {
            locomotive: PASSENGER.to_owned(),
        };
        let events = &mut handover.scenario.events;
        let index = events.iter().position(|e| *e == turn).unwrap();
        handover.steps[index].route_decisions[0].result = ShuntingResult::Granted;
        assert!(replay_operating_session(&run).is_err());
    }

    #[test]
    fn require_r13_and_reject_dispatch_from_wrong_end_or_under_stop() {
        let pilot = Some(MaryportPilot::UpDown);
        let features = LiveFeatures::default();
        let r12 = with_maryport_plan(1, None, pilot, features, false, |_| Ok(()));
        assert!(r12.is_err());
        let recovery = LiveFeatures {
            session_recovery: true,
            ..features
        };
        let language = LiveFeatures {
            live_language: true,
            ..features
        };
        assert!(check_options(Plan::R13, recovery).is_err());
        assert!(check_options(Plan::R13, language).is_err());
        trial(|live| {
            let moves = live.operating_timetable.as_ref().unwrap().movements();
            let down = *moves.iter().find(|m| m.route == PASSENGER_DOWN).unwrap();
            let up = *moves.iter().find(|m| m.route == PASSENGER_UP).unwrap();
            assert!(live.dispatch_operating_move(&down).is_err());
            assert!(live.steps.is_empty());
            live.record(HandoverEvent::Reverse {
                locomotive: PASSENGER.to_owned(),
            });
            live.record(HandoverEvent::EmergencyStop {});
            assert!(live.dispatch_operating_move(&up).is_err());
            assert!(live.train(PASSENGER).active_route.is_none());
        });
    }
}
