//! A passenger working is a circuit back to the platform. Its two route
//! authorities meet at a contained stop before the lift-out.

use std::path::Path;
use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{
        HandoverEvent, HandoverState, Outcome, Owner, RouteSignalObservation, SignalAspect,
        replay_handover,
    },
    maryport_live::{
        CabRequest, LiveFeatures, LiveStatus, MaryportPilot, OperatingSessionReport,
        replay_operating_session, with_maryport_plan,
    },
    passing_loop::PointPosition::{Normal, Reverse},
    shunting::{BlockEnd, ShuntingObservation},
    timetable::MovementStatus,
};

const PASSENGER: &str = "passenger";
const SHUNTER: &str = "shunter";
const PLATFORM: &str = "down-platform";

fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    let trains = &state.railway.locomotives;
    trains.iter().find(|t| t.id == id).unwrap()
}

fn signal<'a>(state: &'a HandoverState, id: &str) -> &'a RouteSignalObservation {
    state.route_signals.iter().find(|s| s.id == id).unwrap()
}

fn timetable(manual: bool) -> OperatingSessionReport {
    let run_id = 13;
    let pilot = Some(MaryportPilot::PlatformLoop);
    let features = LiveFeatures::default();
    with_maryport_plan(run_id, None, pilot, features, true, |live| {
        let mut now = Instant::now();
        let mut speeds = [95, 84, 32, 84].into_iter();
        let client = "loop-cab".to_owned();
        if !manual {
            let start = CabRequest::Start {
                run_id,
                client: client.clone(),
            };
            assert_eq!(live.command(start, now)?, Outcome::Applied);
        }
        for _ in 0..350 {
            let view = live.snapshot();
            if view.status == LiveStatus::Complete {
                break;
            }
            if manual {
                let desk = view.manual_goods.unwrap();
                let lease = &view.state.leases[SHUNTER];
                if let Some(operation) = desk.next {
                    let order = CabRequest::ManualGoods {
                        run_id,
                        client: client.clone(),
                        operation,
                    };
                    assert_eq!(live.command(order, now)?, Outcome::Applied);
                    continue;
                }
                if desk.can_take {
                    let take = CabRequest::Acquire {
                        run_id,
                        client: client.clone(),
                    };
                    assert_eq!(live.command(take, now)?, Outcome::Acquired);
                    let drive = CabRequest::Speed {
                        run_id,
                        client: client.clone(),
                        epoch: live.snapshot().state.leases[SHUNTER].epoch,
                        speed_step: speeds.next().unwrap(),
                    };
                    assert_eq!(live.command(drive, now)?, Outcome::Applied);
                } else if lease.owner == Owner::Manual
                    && train(&view.state, SHUNTER).speed_mm_per_tick == 0
                {
                    let release = CabRequest::Release {
                        run_id,
                        client: client.clone(),
                        epoch: lease.epoch,
                    };
                    assert_eq!(live.command(release, now)?, Outcome::Released);
                    continue;
                }
            }
            // Keep each cab turn inside the six-second lease.
            now += Duration::from_millis(50);
            live.tick(now);
        }
        assert_eq!(speeds.len(), if manual { 0 } else { 4 });
        assert_eq!(live.snapshot().status, LiveStatus::Complete);
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap()
}

fn check_passage(before: &HandoverState, after: &HandoverState, head: &RouteSignalObservation) {
    let front = train(before, PASSENGER);
    let next = train(after, PASSENGER);
    assert_eq!(front.active_route.as_ref(), Some(&head.route));
    assert_eq!(front.block, head.approach_block);
    if head.id == "ms48" {
        assert!(front.position_mm <= 3200 && next.position_mm > 3200);
    } else {
        assert_ne!(next.block, front.block);
    }
    assert_eq!(head.clear_sample_tick, Some(before.railway.tick));
    let key = format!("block:{}", head.protected_block);
    assert_eq!(before.railway.locks[&key].locomotive, PASSENGER);
    assert_eq!(after.railway.locks[&key], before.railway.locks[&key]);
    let proved = |id: &str, position| {
        let point = head.points.iter().find(|p| p.id == id).unwrap();
        assert_eq!(point.commanded, position);
        assert_eq!(point.observed, Some(position));
        let lock = &before.railway.locks[&format!("point:{id}")];
        assert_eq!(lock.route, head.route);
        assert_eq!(lock.locomotive, PASSENGER);
    };
    match head.id.as_str() {
        "ms14" => {
            assert_eq!(next.block, "xo2-lead");
            proved("xo2-up", Reverse);
            proved("xo2-down", Reverse);
            proved("t2", Reverse);
        }
        "ms47" => {
            proved("t2", Reverse);
            proved("xo2-down", Normal);
        }
        "ms48" => proved("t1", Reverse),
        _ => {}
    }
}

fn check_run(report: OperatingSessionReport, goods_owner: Owner, filename: &str) {
    use BlockEnd::{A, B};

    assert!(report.platform_loop && report.study_c && report.up_down && report.maryport_r13);
    let moves = &report.operating_session.movements;
    let ids: Vec<_> = moves.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "goods-set-out",
            "passenger-up",
            "goods-withdraw",
            "passenger-down",
            "goods-pickup",
            "passenger-onward-up",
            "passenger-onward-down",
            "goods-return",
        ]
    );
    assert!(moves.iter().all(|m| m.status == MovementStatus::Completed));
    let journal = &report.handover;
    let mut before = &journal.initial;
    let mut turns = Vec::new();
    let mut stops = Vec::new();
    let mut passages = Vec::new();
    let mut arrivals = Vec::new();
    assert_eq!(journal.scenario.events.len(), journal.steps.len());
    for (event, step) in journal.scenario.events.iter().zip(&journal.steps) {
        let after = &step.state;
        assert_eq!(after.leases[PASSENGER].owner, Owner::Automation);
        if train(after, SHUNTER).speed_mm_per_tick > 0 {
            assert_eq!(after.leases[SHUNTER].owner, goods_owner);
        }
        let prior = train(before, PASSENGER);
        let next = train(after, PASSENGER);
        for road in ["down-west", "up-west"] {
            assert_eq!(after.railway.occupancy[road], None);
        }
        if next.block == PLATFORM && prior.block != PLATFORM {
            let approach = match next.facing {
                A => "down-platform-north",
                B => "down-platform-south",
            };
            assert_eq!(prior.block, approach);
        }
        if matches!(event, HandoverEvent::Reverse { locomotive } if locomotive == PASSENGER) {
            assert_eq!(prior.block, PLATFORM);
            assert_eq!(next.block, PLATFORM);
            assert_eq!((prior.speed_mm_per_tick, next.speed_mm_per_tick), (0, 0));
            assert!(prior.active_route.is_none() && next.active_route.is_none());
            turns.push((prior.facing, next.facing));
        }
        if prior.active_route.is_some() && next.active_route.is_none() {
            assert_eq!(next.speed_mm_per_tick, 0);
            for (block, occupant) in &after.railway.occupancy {
                assert_eq!(occupant.as_deref() == Some(PASSENGER), block == &next.block);
            }
            stops.push((next.block.as_str(), next.facing));
            if next.block == PLATFORM {
                arrivals.push(Some(after.railway.tick));
            }
        }
        assert_eq!(signal(after, "down-circuit").route, "down-through");
        for id in ["ms18", "down-circuit"] {
            assert_eq!(signal(after, id).aspect, SignalAspect::Red);
        }
        for head in &before.route_signals {
            if head.locomotive == PASSENGER
                && head.aspect == SignalAspect::Green
                && signal(after, &head.id).aspect == SignalAspect::Red
            {
                check_passage(before, after, head);
                passages.push((head.id.as_str(), head.route.as_str()));
            }
        }
        before = after;
    }
    let circuit = [
        ("platform-up", "platform-to-up-east"),
        ("up-lift-out", "passenger-via-up"),
        ("ms14", "passenger-via-up"),
        ("ms47", "down-from-platform"),
        ("down-lift-out", "passenger-via-down"),
        ("ms48", "passenger-via-down"),
    ];
    assert_eq!(passages, circuit.repeat(2));
    let up = ("up-east", A);
    let down = ("down-north", B);
    let berths = [up, (PLATFORM, A), down, (PLATFORM, B)];
    assert_eq!(stops, berths.repeat(2));
    assert_eq!(turns, [(A, B), (B, A), (A, B)]);
    assert_eq!(arrivals, [1_usize, 3, 5, 6].map(|i| moves[i].arrived_tick));
    assert!(before.railway.locks.is_empty());
    assert!(replay_handover(journal).unwrap() == *journal);
    assert!(replay_operating_session(&report).unwrap() == report);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let mut bytes = serde_json::to_vec_pretty(&report).unwrap();
        bytes.push(b'\n');
        std::fs::write(directory.join(filename), bytes).unwrap();
    }
}

#[test]
fn platform_loop_uses_both_platform_starters_and_reverses_only_at_the_platform() {
    let report = timetable(false);
    check_run(report, Owner::Automation, "r13-platform-loop.json");
}

#[test]
fn platform_loop_keeps_passenger_automatic_with_manual_goods() {
    let report = timetable(true);
    check_run(report, Owner::Manual, "r13-platform-loop-manual.json");
}

#[test]
fn platform_loop_replay_rejects_through_road_and_false_clear() {
    let mut report = timetable(false);
    report.platform_loop = false;
    assert!(replay_operating_session(&report).is_err());
    report.platform_loop = true;

    // Restore the former arrival over T2 Normal onto the Down Through.
    let mut wrong_road = report.clone();
    let routes = &mut wrong_road.handover.scenario.handover.routes;
    let up = routes
        .iter_mut()
        .find(|route| route.id == "passenger-via-up")
        .unwrap();
    up.blocks.truncate(up.blocks.len() - 2);
    up.blocks.push("down-west".into());
    assert!(replay_operating_session(&wrong_road).is_err());

    let steps = &mut report.handover.steps;
    let departure = steps
        .iter_mut()
        .find(|s| signal(&s.state, "ms47").aspect == SignalAspect::Green)
        .unwrap();
    let heads = &mut departure.state.route_signals;
    let ms45 = heads.iter_mut().find(|s| s.id == "down-circuit").unwrap();
    ms45.aspect = SignalAspect::Green;
    assert!(replay_handover(&report.handover).is_err());
    assert!(replay_operating_session(&report).is_err());
}
