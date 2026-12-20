//! Check both lift-out roads against the selected R13 timetable. Only the
//! original two-East-entry plan displays the extra fixed North stops.

use serde::Serialize;

use super::{BlockEnd, PASSENGER, PASSENGER_DOWN, PASSENGER_UP};
use crate::handover::{HandoverScenario, RouteSignalConfig, SignalAspect};

/// A fixed stop has no clear command or feedback state. Its indication is
/// independent of the signal controlling the other end of the same span.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct NorthStop {
    pub id: &'static str,
    pub approach_block: &'static str,
    pub protected_block: &'static str,
    pub aspect: SignalAspect,
}

const UP: NorthStop = NorthStop {
    id: "up-north-stop",
    approach_block: "up-north",
    protected_block: "up-ne-liftout",
    aspect: SignalAspect::Red,
};
const DOWN: NorthStop = NorthStop {
    id: "down-north-stop",
    approach_block: "down-north",
    protected_block: "down-ne-liftout",
    aspect: SignalAspect::Red,
};

pub(super) fn configure(scenario: &HandoverScenario) -> Result<[NorthStop; 2], String> {
    check_entries(scenario, false)?;
    Ok([UP, DOWN])
}

pub(super) fn check_entries(scenario: &HandoverScenario, up_down: bool) -> Result<(), String> {
    UP.check(scenario, "up-east", PASSENGER_UP, "up-lift-out", false)?;
    DOWN.check(
        scenario,
        "down-east",
        PASSENGER_DOWN,
        "down-lift-out",
        up_down,
    )
}

impl NorthStop {
    fn check(
        self,
        scenario: &HandoverScenario,
        east: &str,
        booked: &str,
        signal_id: &str,
        from_north: bool,
    ) -> Result<(), String> {
        let north = self.approach_block;
        let deck = self.protected_block;
        let track = &scenario.handover;
        // Fixed joins are bidirectional. The actual A and B ends must match
        // the plan regardless of the order of endpoints in the JSON pair.
        for (left, right) in [(north, deck), (deck, east)] {
            let joined = track.joins.iter().any(|join| {
                let ends = join.ends.each_ref().map(|e| (e.block.as_str(), e.end));
                let a = (left, BlockEnd::B);
                let b = (right, BlockEnd::A);
                ends == [a, b] || ends == [b, a]
            });
            if !joined {
                return Err(format!("Missing R13 join between {left} and {right}"));
            }
        }
        if scenario.locomotives.iter().any(|t| t.start_block == deck) {
            return Err(format!("A train cannot start on {deck}"));
        }

        // Inspect every route, including routes outside the timetable.
        // Only the booked route may cross, in its own direction.
        let mut crossings = track
            .routes
            .iter()
            .filter(|r| r.blocks.iter().any(|id| id == deck));
        let Some(route) = crossings.next() else {
            return Err(format!("Missing R13 crossing of {deck}"));
        };
        let (approach, exit) = if from_north {
            (north, east)
        } else {
            (east, north)
        };
        let passage = [approach, deck, exit];
        if route.id != booked
            || !route.blocks.windows(3).any(|path| path == passage)
            || crossings.next().is_some()
        {
            return Err(format!("Unprotected R13 route across {deck}"));
        }

        let entry = RouteSignalConfig {
            id: signal_id.to_owned(),
            route: booked.to_owned(),
            locomotive: PASSENGER.to_owned(),
            approach_block: approach.to_owned(),
            protected_block: deck.to_owned(),
            post_distance_mm: None,
            running: None,
            service: None,
            approach_speed_mm_per_tick: 300,
            braking_mm_per_tick_squared: 120,
        };
        let signals = scenario.route_signals.iter().filter(|s| {
            s.protected_block == deck
                || s.approach_block == deck
                || s.id == signal_id
                || s.id == self.id
        });
        if !signals.eq([&entry]) {
            return Err(format!("Invalid R13 lift-out protection for {deck}"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maryport_live::{
        LiveFeatures, LiveStatus, MaryportLive, MaryportPilot, replay_operating_session,
        with_maryport_plan,
    };
    use crate::shunting::ShuntingRoute;

    fn trial<T>(run: impl FnOnce(&mut MaryportLive<'_, '_>) -> T) -> T {
        let pilot = Some(MaryportPilot::SignalledTimetable);
        let features = LiveFeatures::default();
        with_maryport_plan(1, None, pilot, features, true, |live| {
            assert_eq!(live.status, LiveStatus::Ready);
            Ok(run(live))
        })
        .unwrap()
    }

    #[test]
    fn north_stops_only_appear_on_signalled_r13() {
        let expected = serde_json::json!([
            {
                "id": "up-north-stop", "approach_block": "up-north",
                "protected_block": "up-ne-liftout", "aspect": "red"
            },
            {
                "id": "down-north-stop", "approach_block": "down-north",
                "protected_block": "down-ne-liftout", "aspect": "red"
            }
        ]);
        let initial = trial(|live| live.snapshot());
        let view = serde_json::to_value(initial).unwrap();
        assert_eq!(view["north_stops"], expected);
        for (r13, pilot) in [
            (false, MaryportPilot::SignalledTimetable),
            (true, MaryportPilot::OperatingSession),
        ] {
            let features = LiveFeatures::default();
            with_maryport_plan(1, None, Some(pilot), features, r13, |live| {
                let view = serde_json::to_value(live.snapshot()).unwrap();
                assert!(view.get("north_stops").is_none());
                Ok(())
            })
            .unwrap();
        }
    }

    #[test]
    fn north_stops_remain_red_on_both_east_passages() {
        trial(|live| {
            let mut green = [false; 2];
            let stops = live.snapshot().north_stops.unwrap();
            assert!(stops.iter().all(|s| s.aspect == SignalAspect::Red));
            live.start(false).unwrap();
            for _ in 0..161 {
                live.tick_session();
                let view = live.snapshot();
                assert_eq!(view.north_stops, Some(stops));
                assert_eq!(view.state.route_signals.len(), 7);
                for s in &view.state.route_signals {
                    if s.aspect == SignalAspect::Green {
                        match s.id.as_str() {
                            "up-lift-out" => green[0] = true,
                            "down-lift-out" => green[1] = true,
                            _ => {}
                        }
                    }
                }
            }
            assert_eq!(green, [true, true]);
            assert_eq!(live.status, LiveStatus::Complete);
            assert!(live.state().railway.locks.is_empty());
        });
    }

    #[test]
    fn north_stops_reject_missing_or_damaged_protection() {
        let original = trial(|live| live.scenario.clone());
        let reject = |damage: fn(&mut HandoverScenario)| {
            let mut scenario = original.clone();
            damage(&mut scenario);
            assert!(configure(&scenario).is_err());
        };
        reject(|s| s.route_signals.retain(|x| x.id != "down-lift-out"));
        reject(|s| s.route_signals.retain(|x| x.id != "up-lift-out"));
        reject(|s| {
            let east = s.route_signals.iter_mut().find(|x| x.id == "up-lift-out");
            east.unwrap().approach_block = "up-north".into();
        });
        reject(|s| {
            let east = s.route_signals.iter_mut().find(|x| x.id == "down-lift-out");
            east.unwrap().approach_speed_mm_per_tick = 301;
        });
        reject(|s| s.route_signals[0].id = "up-north-stop".into());
        reject(|s| s.route_signals[0].id = "down-lift-out".into());
        reject(|s| {
            let mut duplicate = s.route_signals[0].clone();
            duplicate.protected_block = "up-ne-liftout".into();
            s.route_signals.push(duplicate);
        });
        reject(|s| s.handover.joins.clear());
        reject(|s| s.handover.joins[0].ends[0].end = BlockEnd::A);
        reject(|s| s.handover.joins[3].ends[1].end = BlockEnd::B);
        let mut swapped = original;
        for join in &mut swapped.handover.joins {
            join.ends.swap(0, 1);
        }
        assert!(configure(&swapped).is_ok());
    }

    #[test]
    fn north_stops_reject_reverse_or_unprotected_routes() {
        let original = trial(|live| live.scenario.clone());
        for (deck, north) in [
            ("up-ne-liftout", "up-north"),
            ("down-ne-liftout", "down-north"),
        ] {
            let mut scenario = original.clone();
            scenario.locomotives[0].start_block = deck.into();
            assert!(configure(&scenario).is_err());
            let mut scenario = original.clone();
            let routes = &scenario.handover.routes;
            let index = routes
                .iter()
                .position(|r| r.blocks.iter().any(|id| id == deck))
                .unwrap();
            let route = routes[index].clone();
            for blocks in [[north, deck], [deck, north]] {
                let mut extra = scenario.clone();
                extra.handover.routes.push(ShuntingRoute {
                    id: "unbooked".into(),
                    blocks: blocks.map(String::from).into(),
                });
                assert!(configure(&extra).is_err());
            }
            scenario.handover.routes[index].blocks.reverse();
            assert!(configure(&scenario).is_err());
            scenario.handover.routes[index] = route;
            scenario.handover.routes[index].id = "unbooked".into();
            assert!(configure(&scenario).is_err());
            scenario.handover.routes.remove(index);
            assert!(configure(&scenario).is_err());
        }
    }

    #[test]
    fn north_stops_replay_preserves_original_authority() {
        let mut report = trial(|live| {
            live.start(false).unwrap();
            for _ in 0..34 {
                live.tick_session();
            }
            live.operating_session_report().unwrap()
        });
        assert_eq!(report.handover.scenario.route_signals.len(), 7);
        assert_eq!(replay_operating_session(&report).unwrap(), report);
        trial(|live| {
            live.replay_operating_inputs(&report).unwrap();
            let view = live.snapshot();
            assert_eq!(view.state.railway.tick, 34);
            let signals = &view.state.route_signals;
            let east = signals.iter().find(|x| x.id == "up-lift-out");
            assert_eq!(east.unwrap().aspect, SignalAspect::Green);
            assert_eq!(view.north_stops.unwrap()[0].aspect, SignalAspect::Red);
        });
        let signals = &mut report.handover.scenario.route_signals;
        signals.retain(|s| s.id != "up-lift-out");
        assert!(replay_operating_session(&report).is_err());
    }
}
