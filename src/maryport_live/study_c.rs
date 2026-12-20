//! Study C on the opposing R13 timetable. The signal IDs already used for
//! route proof, drills and replay stay stable when the cab shows lever numbers.

use super::{
    GOODS_SIDING, HEADSHUNT, HandoverScenario, PASSENGER, PASSENGER_DOWN, PASSENGER_UP,
    RouteSignalConfig, SHUNTER, SIDING_TO_HEADSHUNT, ShuntingRoute, TO_SIDING, UP_TO_SIDING,
    north_stops,
};

fn signal(
    id: &str,
    route: &str,
    from: &str,
    to: &str,
    (locomotive, speed, braking): (&str, u32, u32),
) -> RouteSignalConfig {
    RouteSignalConfig {
        id: id.into(),
        route: route.into(),
        locomotive: locomotive.into(),
        approach_block: from.into(),
        protected_block: to.into(),
        post_distance_mm: None,
        running: None,
        service: None,
        approach_speed_mm_per_tick: speed,
        braking_mm_per_tick_squared: braking,
    }
}

pub(super) fn configure(
    scenario: &mut HandoverScenario,
    source: Option<&HandoverScenario>,
) -> Result<(), String> {
    let running = (PASSENGER, 360, 120);
    let main_shunt = (SHUNTER, 180, 80);
    let siding_shunt = (SHUNTER, 160, 80);
    let pickup = (SHUNTER, 140, 80);
    // 35 and 36 authorise different moves. The return to the
    // parked wagon still needs its own restricted proof, separate from 33.
    let inherited = [
        signal(
            "workington-shunt",
            UP_TO_SIDING,
            "up-east",
            "xo3-lead",
            main_shunt,
        ),
        signal(
            "goods-exit",
            SIDING_TO_HEADSHUNT,
            GOODS_SIDING,
            HEADSHUNT,
            siding_shunt,
        ),
        signal("goods-entry", TO_SIDING, HEADSHUNT, GOODS_SIDING, pickup),
        signal(
            "platform-up",
            PASSENGER_UP,
            "down-platform",
            "down-platform-south",
            running,
        ),
        signal(
            "down-circuit",
            PASSENGER_DOWN,
            "down-west",
            "down-t2-xo2",
            running,
        ),
    ];
    let signals = &mut scenario.route_signals;
    if signals.len() != inherited.len() + 2 || !inherited.iter().all(|s| signals.contains(s)) {
        return Err("Study C requires the original R13 starters and goods protection.".into());
    }

    // Both homes protect the first turnout after leaving the lift-out.
    // The deck itself retains its original two independent entry signals.
    let mut home = signal("ms48", PASSENGER_DOWN, "down-east", "down-t1-xo1", running);
    // Early Study C recordings replaced MS48 at XO1. Only replay can
    // select that plan. Never take a replacement distance from the journal.
    let at_xo1 = source.is_some_and(|scenario| {
        scenario
            .route_signals
            .iter()
            .any(|s| s.id == "ms48" && s.post_distance_mm.is_none())
    });
    if !at_xo1 {
        // Model position on Down East, just below the two discs at 34B.
        home.post_distance_mm = Some(3_200);
    }
    signals.extend([
        signal("ms14", PASSENGER_UP, "up-north", "xo2-lead", running),
        home,
    ]);

    // Define the other four roads through their actual points. No movement
    // in this timetable books them. Each remains at Stop, even when a train
    // has the other route from the same block or ground semaphore post.
    let through = ["up-west", "up-xo1-xo3", "up-east"];
    let platform = [
        "down-platform",
        "down-platform-north",
        "down-t2-xo2",
        "down-north",
    ];
    let straight = ["up-east", "up-xo1-xo3"];
    let crossover = [GOODS_SIDING, "xo3-lead", "up-east"];
    for (id, route, blocks, profile) in [
        ("ms18", "up-through", &through[..], running),
        ("ms47", "down-from-platform", &platform[..], running),
        ("disc-32", "up-main-shunt", &straight[..], main_shunt),
        ("disc-33", "siding-to-up", &crossover[..], siding_shunt),
    ] {
        scenario.handover.routes.push(ShuntingRoute {
            id: route.into(),
            blocks: blocks.iter().copied().map(String::from).collect(),
        });
        signals.push(signal(id, route, blocks[0], blocks[1], profile));
    }
    north_stops::check_entries(scenario, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maryport_live::{LiveFeatures, MaryportPilot, with_maryport_plan};
    use crate::passing_loop::PointPosition::{Normal, Reverse};

    #[test]
    fn reject_incomplete_or_crossed_study_c_source() {
        let pilot = Some(MaryportPilot::UpDown);
        let features = LiveFeatures::default();
        let original = with_maryport_plan(1, None, pilot, features, true, |live| {
            Ok(live.scenario.clone())
        })
        .unwrap();
        for (index, signal) in original.route_signals.iter().enumerate() {
            let id = &signal.id;
            let mut absent = original.clone();
            absent.route_signals.remove(index);
            assert!(configure(&mut absent, None).is_err(), "missing {id}");
            let mut crossed = original.clone();
            crossed.route_signals[index].protected_block = "up-west".into();
            assert!(configure(&mut crossed, None).is_err(), "crossed {id}");
        }
        let mut extra = original;
        extra.handover.routes.push(ShuntingRoute {
            id: "extra".into(),
            blocks: vec!["up-north".into(), "up-ne-liftout".into()],
        });
        assert!(configure(&mut extra, None).is_err());
    }

    #[test]
    fn study_c_starters_and_discs_prove_the_correct_point_ends() {
        let pilot = Some(MaryportPilot::StudyC);
        let features = LiveFeatures::default();
        with_maryport_plan(1, None, pilot, features, true, |live| {
            let signals = &live.state().route_signals;
            let points = |id: &str| {
                let head = signals.iter().find(|s| s.id == id).unwrap();
                head.points
                    .iter()
                    .map(|point| (point.id.as_str(), point.commanded))
                    .collect::<Vec<_>>()
            };
            assert_eq!(points("ms18"), [("xo1-up", Normal), ("xo3-main", Normal)]);
            assert_eq!(points("ms47"), [("t2", Reverse), ("xo2-down", Normal)]);
            assert_eq!(points("disc-32"), [("xo3-main", Normal)]);
            assert_eq!(points("goods-exit"), [("xo3-yard", Normal)]);
            let across = [("xo3-main", Reverse), ("xo3-yard", Reverse)];
            assert_eq!(points("workington-shunt"), across);
            assert_eq!(points("disc-33"), [across[1], across[0]]);
            Ok(())
        })
        .unwrap();
    }
}
