//! Directional R13 trial. The operator drives the four established goods legs.
//! Check actual train transitions on the two decks, independent of the display.

use std::path::Path;
use std::time::{Duration, Instant};

use model_railway_control::{
    handover::{HandoverEvent, HandoverState, Outcome, Owner, SignalAspect, replay_handover},
    maryport_live::{
        CabRequest, GoodsAction, LiveFeatures, LiveStatus, MaryportLive, MaryportPilot,
        OperatingSessionReport, replay_operating_session, with_maryport_plan,
    },
    passing_loop::PointPosition::{Normal, Reverse},
    shunting::{BlockEnd, ShuntingObservation, ShuntingResult},
    timetable::MovementStatus,
};

const PASSENGER: &str = "passenger";
const SHUNTER: &str = "shunter";

fn advance(live: &mut MaryportLive<'_, '_>, now: &mut Instant, ticks: u64) {
    for _ in 0..ticks {
        *now += Duration::from_millis(100);
        live.tick(*now);
    }
}

fn drive_goods(plan: MaryportPilot) -> OperatingSessionReport {
    use GoodsAction::*;

    let run_id = 13;
    let pilot = Some(plan);
    let features = LiveFeatures::default();
    with_maryport_plan(run_id, None, pilot, features, true, |live| {
        let initial = live.snapshot();
        assert!(initial.up_down && initial.north_stops.is_none());
        let mut now = Instant::now();
        let client = "goods-cab".to_owned();
        // Fixed Phase 3 cab inputs. Even the 53-tick drive takes less than
        // the six-second cab timeout at this test clock rate.
        for (dwell, orders, proof, speed_step, ticks) in [
            (0, &[Start, FaceSiding, SetOut][..], 0, 95, 34),
            (1, &[Uncouple, FaceHeadshunt, Withdraw][..], 0, 84, 20),
            (5, &[FaceWagon, Collect][..], 0, 32, 53),
            (0, &[Couple, RequestReturn][..], 2, 84, 20),
        ] {
            advance(live, &mut now, dwell);
            for &operation in orders {
                let order = CabRequest::ManualGoods {
                    run_id,
                    client: client.clone(),
                    operation,
                };
                assert_eq!(live.command(order, now)?, Outcome::Applied);
            }
            advance(live, &mut now, proof);
            let take = CabRequest::Acquire {
                run_id,
                client: client.clone(),
            };
            assert_eq!(live.command(take, now)?, Outcome::Acquired);
            let epoch = live.snapshot().state.leases[SHUNTER].epoch;
            let drive = CabRequest::Speed {
                run_id,
                client: client.clone(),
                epoch,
                speed_step,
            };
            assert_eq!(live.command(drive, now)?, Outcome::Applied);
            advance(live, &mut now, ticks);
            let release = CabRequest::Release {
                run_id,
                client: client.clone(),
                epoch,
            };
            assert_eq!(live.command(release, now)?, Outcome::Released);
        }
        advance(live, &mut now, 40);
        assert_eq!(live.snapshot().status, LiveStatus::Complete);
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap()
}

fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == id)
        .unwrap()
}

fn check_entry(state: &HandoverState, deck: &str) {
    let (approach, id, route) = match deck {
        "up-ne-liftout" => ("up-east", "up-lift-out", "passenger-via-up"),
        "down-ne-liftout" => ("down-north", "down-lift-out", "passenger-via-down"),
        _ => panic!("unexpected deck"),
    };
    assert_eq!(train(state, PASSENGER).block, approach);
    assert_eq!(state.railway.occupancy[deck], None);
    let entry = state.route_signals.iter().find(|s| s.id == id).unwrap();
    assert_eq!(entry.approach_block, approach);
    assert_eq!(entry.protected_block, deck);
    assert_eq!(entry.route, route);
    assert_eq!(entry.aspect, SignalAspect::Green);
    assert_eq!(entry.clear_sample_tick, Some(state.railway.tick));
    let lock = |key: &str| {
        assert_eq!(state.railway.locks[key].locomotive, PASSENGER);
        assert_eq!(state.railway.locks[key].route, route);
    };
    lock(&format!("block:{deck}"));
    let mut points = vec![("t1", Reverse), ("t2", Normal)];
    if approach == "down-north" {
        points.extend([("xo1-down", Normal), ("xo2-down", Normal)]);
    } else {
        points.extend([
            ("xo1-down", Reverse),
            ("xo1-up", Reverse),
            ("xo2-down", Reverse),
            ("xo2-up", Reverse),
            ("xo3-main", Normal),
        ]);
    }
    assert_eq!(entry.points.len(), points.len());
    for (id, position) in points {
        lock(&format!("point:{id}"));
        let point = entry.points.iter().find(|p| p.id == id).unwrap();
        assert_eq!(point.commanded, position);
        assert_eq!(point.observed, Some(position));
    }
}

#[test]
fn manual_goods_keeps_opposite_passenger_entries_under_lock() {
    let report = drive_goods(MaryportPilot::UpDown);
    assert!(!report.study_c);
    check_manual_run(report, 7, "r13-up-down.json");
}

#[test]
fn study_c_keeps_manual_goods_and_both_lift_out_locks() {
    let report = drive_goods(MaryportPilot::StudyC);
    assert!(report.study_c);
    check_manual_run(report, 13, "r13-study-c-manual.json");
}

#[test]
fn manual_goods_replaces_each_signal_at_the_leading_end() {
    let report = drive_goods(MaryportPilot::StudyC);
    let mut before = &report.handover.initial;
    let mut replaced = Vec::new();
    for step in &report.handover.steps {
        let after = &step.state;
        for old in &before.route_signals {
            if old.aspect == SignalAspect::Red && !old.restricted {
                continue;
            }
            assert_eq!(old.restricted, old.id == "goods-entry");
            if old.restricted {
                assert_eq!(old.aspect, SignalAspect::Red);
            }
            let new = after.route_signals.iter().find(|s| s.id == old.id).unwrap();
            let front = train(before, &old.locomotive);
            let next = train(after, &old.locomotive);
            let passed = front.block == old.approach_block
                && if old.id == "ms48" {
                    front.position_mm <= 3200 && next.position_mm > 3200
                } else {
                    next.block != front.block
                };
            let stop = new.aspect == SignalAspect::Red && !new.restricted;
            assert_eq!(stop, passed, "{} at tick {}", old.id, after.railway.tick);
            if passed {
                assert!(!new.holds_movement);
                let key = format!("block:{}", old.protected_block);
                assert_eq!(after.railway.locks[&key], before.railway.locks[&key]);
                replaced.push(old.id.as_str());
            }
        }
        before = after;
    }
    // The separate restricted pickup ends at the siding. It never shows green.
    assert_eq!(
        replaced,
        [
            "workington-shunt",
            "platform-up",
            "goods-exit",
            "up-lift-out",
            "ms14",
            "down-circuit",
            "down-lift-out",
            "goods-entry",
            "ms48",
            "platform-up",
            "up-lift-out",
            "ms14",
            "goods-exit",
            "down-circuit",
            "down-lift-out",
            "ms48",
        ]
    );
    assert!(replay_operating_session(&report).unwrap() == report);
}

fn check_manual_run(report: OperatingSessionReport, signals: usize, filename: &str) {
    assert!(report.up_down);
    let moves = &report.operating_session.movements;
    assert_eq!(moves.len(), 8);
    assert!(moves.iter().all(|m| m.status == MovementStatus::Completed));
    let journal = &report.handover;
    let mut entries = 0;
    for signal in &journal.scenario.route_signals {
        assert!(!signal.approach_block.ends_with("-ne-liftout"));
        if signal.protected_block.ends_with("-ne-liftout") {
            entries += 1;
        }
    }
    assert_eq!(entries, 2);
    let mut before = &journal.initial;
    let mut turns = Vec::new();
    let mut crossings = Vec::new();
    assert_eq!(journal.scenario.events.len(), journal.steps.len());
    for (event, step) in journal.scenario.events.iter().zip(&journal.steps) {
        let after = &step.state;
        assert_eq!(after.leases[PASSENGER].owner, Owner::Automation);
        assert_eq!(after.route_signals.len(), signals);
        let goods = train(after, SHUNTER);
        if goods.speed_mm_per_tick > 0 {
            assert_eq!(after.leases[SHUNTER].owner, Owner::Manual);
        }
        let prior = train(before, PASSENGER);
        let train = train(after, PASSENGER);
        if matches!(event, HandoverEvent::Reverse { locomotive } if locomotive == PASSENGER) {
            assert_eq!(step.route_decisions[0].result, ShuntingResult::Reversed);
            assert!(prior.active_route.is_none() && train.active_route.is_none());
            assert_eq!((prior.speed_mm_per_tick, train.speed_mm_per_tick), (0, 0));
            assert_eq!(prior.block, train.block);
            assert_ne!(prior.facing, train.facing);
            turns.push((train.block.as_str(), train.position_mm));
        }
        if prior.block != train.block {
            if train.block.ends_with("-ne-liftout") {
                check_entry(before, &train.block);
                crossings.push((train.block.as_str(), train.facing));
                let passed = after
                    .route_signals
                    .iter()
                    .find(|s| s.protected_block == train.block)
                    .unwrap();
                assert_eq!(passed.aspect, SignalAspect::Red);
                assert!(!passed.holds_movement);
            }
            if prior.block.ends_with("-ne-liftout") {
                let exit = if prior.facing == BlockEnd::A {
                    "up-north"
                } else {
                    "down-east"
                };
                assert_eq!(train.block, exit);
                // The 1,174 mm train still occupies the deck at this point.
                let occupant = after.railway.occupancy[&prior.block].as_deref();
                assert_eq!(occupant, Some(PASSENGER));
                let key = format!("block:{}", prior.block);
                assert_eq!(after.railway.locks[&key].locomotive, PASSENGER);
            }
        }
        before = after;
    }
    let up = ("up-ne-liftout", BlockEnd::A);
    let down = ("down-ne-liftout", BlockEnd::B);
    assert_eq!(crossings, [up, down, up, down]);
    let west = ("down-west", 1174);
    assert_eq!(turns, [west, ("down-platform", 76), west]);
    assert!(before.railway.locks.is_empty());
    assert_eq!(train(before, PASSENGER).block, "down-platform");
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
fn replay_rejects_a_missing_turnback_or_damaged_down_entry() {
    let mut report = drive_goods(MaryportPilot::UpDown);
    let mut missing = report.clone();
    let events = &mut missing.handover.scenario.events;
    let turn = HandoverEvent::Reverse {
        locomotive: PASSENGER.into(),
    };
    let index = events.iter().position(|event| *event == turn).unwrap();
    events.remove(index);
    assert!(replay_operating_session(&missing).is_err());
    let signals = &mut report.handover.scenario.route_signals;
    let entry = signals.iter_mut().find(|s| s.id == "down-lift-out");
    entry.unwrap().approach_block = "down-east".into();
    assert!(replay_handover(&report.handover).is_err());
    assert!(replay_operating_session(&report).is_err());
}
