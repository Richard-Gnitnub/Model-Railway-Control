//! Delay the clear indication from the measured falling edge of occupancy.
//! Only missing proof at the normal release check needs a detector hold.

use super::running_times::{check, movement, train};
use super::*;
use crate::maryport_schedule::SHUNTER;
use serde_json::{Value, json};

mod combined;

const TICK_MS: u64 = 3000;
const XO3: [u64; 9] = [0, 250, 42000, 42001, 45000, 45001, 48001, 63001, 66001];
const T2: [u64; 9] = [0, 250, 3000, 3001, 6000, 6001, 9001, 12001, 15001];

struct Passage {
    movement: &'static str,
    train: &'static str,
    block: &'static str,
    point: &'static str,
    berth: (&'static str, u32),
}

const LEAD: Passage = Passage {
    movement: "goods-set-out",
    train: SHUNTER,
    block: "xo3-lead",
    point: "point:xo3-main",
    berth: ("goods-siding", 0),
};

const EXIT: Passage = Passage {
    movement: "down-1-out",
    train: DOWN,
    block: "down-t2-xo2",
    point: "point:t2",
    berth: ("down-north", 1202),
};

const PASSAGES: [Passage; 3] = [
    LEAD,
    EXIT,
    Passage {
        movement: "down-2-out",
        ..EXIT
    },
];

fn tick(live: &mut MaryportLive<'_, '_>) {
    let before = live.state().railway.tick;
    assert!(before < 400);
    live.tick(Instant::now());
    assert_eq!(live.state().railway.tick, before + 1);
}

fn feedback(live: &mut MaryportLive<'_, '_>, event: HandoverEvent) {
    let step = live.record(event);
    assert_eq!(step.outcome, Some(Outcome::Applied));
    assert!(step.commands.is_empty());
}

fn pass(live: &mut MaryportLive<'_, '_>, p: &Passage, ms: u64) {
    let mut occupied = false;
    loop {
        match &live.state().railway.occupancy[p.block] {
            Some(id) if id == p.train => occupied = true,
            None if occupied => break,
            _ => {}
        }
        tick(live);
    }

    // Due at the boundary counts as delivered before that tick's check.
    // Until the last moving sample the route is already held by motion.
    // Never withdraw a speed demand to simulate slow feedback.
    let due = live.state().railway.tick * TICK_MS + ms;
    while (live.state().railway.tick + 1) * TICK_MS < due {
        let train = live.train(p.train);
        if (train.block.as_str(), train.position_mm) == p.berth {
            assert!(train.speed_mm_per_tick > 0);
            assert_eq!(live.state().leases[p.train].requested_speed_mm_per_tick, 0);
            let block = p.block.to_owned();
            feedback(live, HandoverEvent::DetectorLost { block });
            while (live.state().railway.tick + 1) * TICK_MS < due {
                tick(live);
                assert_eq!(live.train(p.train).speed_mm_per_tick, 0);
            }
            let block = p.block.to_owned();
            feedback(live, HandoverEvent::DetectorFresh { block });
            let block = p.block.to_owned();
            feedback(live, HandoverEvent::AcknowledgeDetector { block });
            return;
        }
        tick(live);
    }
}

fn run(delays: [u64; 3]) -> OperatingSessionReport {
    run_at(180, [360; 2], delays)
}

fn run_at(shunt: u32, exits: [u32; 2], delays: [u64; 3]) -> OperatingSessionReport {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    with_plan(1, None, pilot, features, Plan::R13, None, |live| {
        live.start(false)?;
        let speeds = [shunt, exits[0], exits[1]];
        for (i, p) in PASSAGES.iter().enumerate() {
            let (route, limit) = if p.train == SHUNTER {
                ("up-to-siding", 180)
            } else {
                ("down-from-platform", 360)
            };
            while live.train(p.train).active_route.as_deref() != Some(route) {
                tick(live);
            }
            if speeds[i] < limit {
                super::running_times::demand(live, p.train, speeds[i]);
            }
            pass(live, p, delays[i]);
            // Feedback may arrive before the train stops. Wait for release
            // so the second Down demand cannot change the first exit.
            while live.train(p.train).active_route.as_deref() == Some(route) {
                tick(live);
            }
        }
        while live.status != LiveStatus::Complete {
            tick(live);
        }
        assert!(live.state().railway.locks.is_empty());
        assert!(live.state().detector_hold.is_none());
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap()
}

fn samples<'a>(
    run: &'a OperatingSessionReport,
    p: &Passage,
) -> impl Iterator<Item = &'a HandoverState> {
    let row = movement(run, p.movement);
    let range = row.departed_tick.unwrap() + 1..=row.arrived_tick.unwrap();
    let h = &run.handover;
    h.scenario
        .events
        .iter()
        .zip(&h.steps)
        .filter_map(move |(event, step)| {
            let state = &step.state;
            (matches!(event, HandoverEvent::Tick {}) && range.contains(&state.railway.tick))
                .then_some(state)
        })
}

fn still_locked(p: &Passage, before: &HandoverState, current: &HandoverState) {
    assert_eq!(before.railway.locks[p.point].locomotive, p.train);
    let t = train(current, p.train);
    assert_eq!(t.speed_mm_per_tick, 0);
    assert_eq!((t.block.as_str(), t.position_mm), p.berth);
    assert!(t.active_route.is_some());
    for (key, lock) in &before.railway.locks {
        if lock.locomotive == p.train {
            assert_eq!(&current.railway.locks[key], lock);
        }
    }
}

fn measure(
    control: &OperatingSessionReport,
    trial: &OperatingSessionReport,
    p: &Passage,
    ms: u64,
) -> Value {
    let states: Vec<_> = samples(trial, p).collect();
    let mut moving = states.iter();
    let mut stop = 0;
    for expected in samples(control, p) {
        let state = moving.next().unwrap();
        let actual = train(state, p.train);
        let reference = train(expected, p.train);
        if reference.speed_mm_per_tick == 0 {
            stop = state.railway.tick;
            assert_eq!(actual.speed_mm_per_tick, 0);
        } else {
            assert_eq!(state.leases[p.train], expected.leases[p.train]);
            assert_eq!(actual, reference);
        }
    }
    assert_ne!(stop, 0);
    let edge = states.windows(2).find(|pair| {
        pair[0].railway.occupancy[p.block].as_deref() == Some(p.train)
            && pair[1].railway.occupancy[p.block].is_none()
    });
    let clear = edge.unwrap()[1].railway.tick;
    let due = clear + ms.div_ceil(TICK_MS);
    let release = states.last().unwrap().railway.tick;
    assert_eq!(release, stop.max(due));

    // Include the intermediate fresh sample and acknowledgement. The
    // entire route must survive both, even for a same-tick transfer.
    let last_moving = states.iter().find(|s| s.railway.tick == stop - 1).unwrap();
    for state in &states {
        if (stop..release).contains(&state.railway.tick) {
            let hold = state.detector_hold.as_ref().unwrap();
            assert_eq!(hold.block, p.block);
            assert_eq!(hold.status, crate::handover::DetectorStatus::Unknown);
        }
    }
    for step in &trial.handover.steps {
        if (stop..release).contains(&step.state.railway.tick) {
            still_locked(p, last_moving, &step.state);
        }
    }
    let released = states.last().unwrap();
    assert!(released.detector_hold.is_none());
    assert!(!released.railway.locks.contains_key(p.point));
    assert!(train(released, p.train).active_route.is_none());
    json!({
        "section": p.block, "response_ms": ms, "rear_clear": clear,
        "proof_due": due, "standstill": stop, "unlock": release,
    })
}

#[test]
fn vary_clear_feedback_at_fixed_speeds_with_whole_route_locking() {
    let control = compare(None);
    let mut cases = Vec::new();
    let mut trial = |delays: [u64; 3]| {
        eprintln!("XO3 and two T2 response times in ms {delays:?}");
        let report = run(delays);
        assert!(replay_handover(&report.handover).unwrap() == report.handover);
        // PR #74 tail clear to stop: ticks 25..39 and 103..104.
        let holds = std::array::from_fn(|i| {
            let spare = if i == 0 { 42000 } else { 3000 };
            delays[i].saturating_sub(spare).div_ceil(TICK_MS)
        });
        if holds == [0; 3] {
            assert!(report == control);
        }
        let mut result = check(&report, 180, [360; 2], holds);
        let measurements: Vec<_> = PASSAGES
            .iter()
            .zip(delays)
            .map(|(p, ms)| measure(&control, &report, p, ms))
            .collect();
        result["detectors"] = Value::Array(measurements);
        cases.push(result);
    };
    for xo3 in XO3 {
        for exit in T2 {
            trial([xo3, exit, exit]);
        }
    }
    for exit in &T2[1..] {
        trial([0, *exit, 0]);
        trial([0, 0, *exit]);
    }
    trial([100, 500, 1000]);
    trial([45001, 9001, 3001]);
    trial([48001, 6001, 12001]);
    assert_eq!(cases.len(), 100);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-detector-latency.json");
        std::fs::write(path, serde_json::to_vec_pretty(&cases).unwrap()).unwrap();
    }
}

#[test]
fn reject_missing_feedback_and_premature_unlock_at_both_sites() {
    let control = run([0; 3]);
    assert!(control == compare(None));
    assert!(replay_operating_session(&control).unwrap() == control);
    let trial = run([48001, 9001, 0]);
    assert!(trial == run([48001, 9001, 0]));
    assert!(replay_operating_session(&trial).is_err());
    for p in [LEAD, EXIT] {
        let mut h = trial.handover.clone();
        let fresh = HandoverEvent::DetectorFresh {
            block: p.block.to_owned(),
        };
        let events = &h.scenario.events;
        let index = events.iter().position(|event| *event == fresh).unwrap();
        let scenario = &h.scenario;
        with_session(scenario, |s| {
            for event in &scenario.events[..index] {
                s.apply(event);
            }
            let block = p.block.to_owned();
            let ack = HandoverEvent::AcknowledgeDetector { block };
            let before = s.state();
            let rejected = s.apply(&ack);
            assert_eq!(rejected.outcome, Some(Outcome::Unreconciled));
            still_locked(&p, &before, &rejected.state);
            for _ in 0..4 {
                let state = s.apply(&HandoverEvent::Tick {}).state;
                still_locked(&p, &before, &state);
                assert!(state.detector_hold.is_some());
            }
            Ok(())
        })
        .unwrap();
        h.scenario.events[index] = HandoverEvent::AcknowledgeDetector {
            block: p.block.to_owned(),
        };
        assert!(replay_handover(&h).is_err());

        let mut h = trial.handover.clone();
        let locks = &mut h.steps[index].state.railway.locks;
        assert_eq!(locks.remove(p.point).unwrap().locomotive, p.train);
        assert!(replay_handover(&h).is_err());
    }
}
