//! Each passenger booking leaves and returns to the same platform. Split at
//! a contained stop before the lift-out so no authority repeats a block.

use super::{
    HandoverEvent, HandoverScenario, MaryportLive, Owner, PASSENGER, PASSENGER_DOWN, PASSENGER_UP,
    ShuntingRoute, north_stops, request,
};

const UP_START: &str = "platform-to-up-east";
const DOWN_START: &str = "down-from-platform";

pub(super) fn configure(scenario: &mut HandoverScenario) -> Result<(), String> {
    let source = include_str!("../../tests/fixtures/maryport-r13-platform.json");
    let sections: Vec<ShuntingRoute> = serde_json::from_str(source)
        .map_err(|error| format!("Invalid R13 platform routes: {error}"))?;
    let routes = &mut scenario.handover.routes;
    routes.retain(|old| !sections.iter().any(|new| old.id == new.id));
    routes.extend(sections);
    for signal in &mut scenario.route_signals {
        match signal.id.as_str() {
            "platform-up" => signal.route = UP_START.to_owned(),
            "down-circuit" => signal.route = "down-through".to_owned(),
            _ => {}
        }
    }
    north_stops::check_entries(scenario, true)
}

impl MaryportLive<'_, '_> {
    pub(super) fn departure_route(&self, route: &'static str) -> &'static str {
        match (self.platform_loop, route) {
            (true, PASSENGER_UP) => UP_START,
            (true, PASSENGER_DOWN) => DOWN_START,
            _ => route,
        }
    }

    // The running timetable row spans both authorities. Request the second
    // only after the first has released, without changing direction. A
    // refused request leaves the train at rest for the next dispatch tick.
    pub(super) fn continue_platform_run(&mut self, route: &str, owner: Owner) {
        let approach = match route {
            PASSENGER_UP => "up-east",
            PASSENGER_DOWN => "down-north",
            _ => return,
        };
        if owner == Owner::Automation && self.arrived(PASSENGER, approach) {
            self.record(HandoverEvent::ReserveRoutes {
                requests: vec![request(PASSENGER, route)],
            });
            // The lift-out entry now stands at the authority boundary.
            self.trigger_approach_drill();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::maryport_live::{
        CabRequest, LiveFeatures, LiveStatus, MaryportPilot, Outcome, PASSENGER,
        replay_operating_session, with_maryport_plan,
    };
    use std::time::Instant;

    #[test]
    fn lost_entry_proof_holds_the_second_authority_at_the_deck() {
        let pilot = Some(MaryportPilot::PlatformLoop);
        let features = LiveFeatures::default();
        with_maryport_plan(1, None, pilot, features, true, |live| {
            let now = Instant::now();
            let start = CabRequest::StartDrill {
                run_id: 1,
                client: "cab".into(),
            };
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            for _ in 0..100 {
                live.tick(now);
                if live.state().route_signals.iter().any(|s| s.holds_movement) {
                    break;
                }
            }
            for _ in 0..3 {
                live.tick(now);
                let train = live.train(PASSENGER);
                assert_eq!(train.block, "up-east");
                assert_eq!(train.speed_mm_per_tick, 0);
                let railway = &live.state().railway;
                assert_eq!(railway.occupancy["up-ne-liftout"], None);
                assert_eq!(railway.locks["point:t2"].locomotive, PASSENGER);
            }
            let restore = CabRequest::RestoreSignalProof {
                run_id: 1,
                client: "cab".into(),
            };
            assert_eq!(live.command(restore, now)?, Outcome::Applied);
            live.tick(now);
            let acknowledge = CabRequest::AcknowledgeSignalProof {
                run_id: 1,
                client: "cab".into(),
            };
            assert_eq!(live.command(acknowledge, now)?, Outcome::Applied);
            for _ in 0..200 {
                live.tick(now);
            }
            assert_eq!(live.snapshot().status, LiveStatus::Complete);
            let saved = live.operating_session_report().unwrap();
            assert!(replay_operating_session(&saved)? == saved);
            Ok(())
        })
        .unwrap();
    }
}
