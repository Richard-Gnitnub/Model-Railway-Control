//! Phase 6B. Compare final approaches with a change in realised braking
//! after the last speed choice. Only the test station receives the fault.
//! Read the virtual detectors later, from the measured tick displacements.

use super::*;

mod sampling;

// Independent controls in mm per tick from MS47. End each prefix at the
// first step below free acceleration subject to the requested speed cap.
// The rest of each nominal run is an exact 69 mm/tick² run-down to rest.
const APPROACHES: [(u32, &[u32]); 5] = [
    (360, &[60, 120, 180, 240, 300, 312]),
    (260, &[60, 120, 180, 240, 260, 260, 260, 199]),
    (240, &[60, 120, 180, 240, 240, 240, 240, 216]),
    (219, &[60, 120, 180, 219, 219, 219, 219, 219, 174]),
    (200, &[60, 120, 180, 200, 200, 200, 200, 200, 200, 139]),
];

fn trial(depart: u64, cap: u32, commit: u64, rate: u32) -> OperatingSessionReport {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    with_plan(1, None, pilot, features, Plan::R13, None, |live| {
        live.start(false)?;
        for tick in 0..END {
            assert_eq!(live.state().railway.tick, tick);
            if tick == depart {
                protected(live.state());
                assert_eq!(signal(live.state(), "ms47").aspect, SignalAspect::Green);
                if cap < 360 {
                    running_times::demand(live, DOWN, cap);
                }
            }
            if tick == commit {
                protected(live.state());
                let lease = &live.state().leases[DOWN];
                assert_eq!(lease.owner, Owner::Automation);
                let brake = HandoverEvent::AutoSpeed {
                    locomotive: DOWN.into(),
                    epoch: lease.epoch,
                    speed_mm_per_tick: 0,
                };
                live.session.study_final_brake(DOWN, rate);
                assert_eq!(live.record(brake).outcome, Some(Outcome::Applied));
            }
            live.tick(Instant::now());
        }
        assert_eq!(live.state().railway.tick, END);
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap()
}

// Supply the external station setting independently. No recorded speed,
// final position or purported release is used to reconstruct the fault.
fn reproduce(report: &OperatingSessionReport, commit: u64, rate: u32) -> bool {
    let h = &report.handover;
    with_session(&h.scenario, |session| {
        let mut tick = 0;
        let mut applied = false;
        assert_eq!(h.scenario.events.len(), h.steps.len());
        for (event, step) in h.scenario.events.iter().zip(&h.steps) {
            if tick == commit
                && let HandoverEvent::AutoSpeed {
                    locomotive,
                    speed_mm_per_tick: 0,
                    ..
                } = event
                && locomotive == DOWN
            {
                if applied {
                    return Ok(false);
                }
                session.study_final_brake(DOWN, rate);
                applied = true;
            }
            if session.apply(event) != *step {
                return Ok(false);
            }
            if matches!(event, HandoverEvent::Tick {}) {
                tick += 1;
            }
        }
        Ok(applied && tick == END)
    })
    .unwrap()
}

// Check the actual trajectory independently of the station's distance
// formula. A clipped step or hidden restart must fail even for a 1 mm miss.
fn observe(report: &OperatingSessionReport, depart: u64, prefix: &[u32], rate: u32) -> Vec<u32> {
    let h = &report.handover;
    let mut speeds = Vec::new();
    let mut front = 0;
    let mut previous = 0_u32;
    for (event, step) in h.scenario.events.iter().zip(&h.steps) {
        let state = &step.state;
        if state.railway.tick <= depart {
            continue;
        }
        let down = train(state, DOWN);
        let speed = down.speed_mm_per_tick;
        if matches!(event, HandoverEvent::Tick {}) {
            let expected = prefix.get(speeds.len()).copied();
            assert_eq!(speed, expected.unwrap_or(previous.saturating_sub(rate)));
            front += speed;
            if speeds.last() != Some(&0) {
                speeds.push(speed);
            }
            previous = speed;
        }
        let origin = match down.block.as_str() {
            "down-platform-north" => 0,
            "down-t2-xo2" => 525,
            "down-north" => 568,
            other => panic!("unexpected block {other}"),
        };
        assert_eq!(origin + down.position_mm, front);
        assert!(front < 1870);
        let link = state.railway.occupancy["down-t2-xo2"].as_deref();
        assert_eq!(link, (front > 525 && front <= 1742).then_some(DOWN));
        if front > 135 {
            assert_eq!(signal(state, "ms47").aspect, SignalAspect::Red);
        }
        if speed == 0 && front == 1770 {
            assert!(down.active_route.is_none());
            assert!(state.railway.locks.values().all(|l| l.locomotive != DOWN));
            break;
        }
        protected(state);
        if speeds.len() > prefix.len() {
            let lease = &state.leases[DOWN];
            assert_eq!(lease.requested_speed_mm_per_tick, 0);
            assert_eq!(lease.speed_limit_mm_per_tick, Some(0));
        }
    }
    assert_eq!(speeds.last(), Some(&0));
    speeds
}

fn record(cycle: usize, cap: u32, prefix: &[u32], rate: u32) -> Value {
    let depart = [93, 193][cycle - 1];
    let commit = depart + prefix.len() as u64;
    let report = trial(depart, cap, commit, rate);
    assert!(reproduce(&report, commit, rate));
    let speeds = observe(&report, depart, prefix, rate);
    let standstill = depart + speeds.len() as u64;
    let error = i32::try_from(speeds.iter().sum::<u32>()).unwrap() - 1770;
    let down = movement(&report, &format!("down-{cycle}-out"));
    let up = movement(&report, &format!("up-{cycle}-in"));
    assert_eq!(down.departed_tick, Some(depart));
    assert_eq!(up.due_tick, depart + 12);
    assert_eq!(error.cmp(&0), 69.cmp(&rate));
    let rear = 28 + error;
    let front = 100 - error;
    assert_eq!(rear >= 28 && front >= 100, error == 0);
    let table = &report.operating_session;
    let finish = if error == 0 {
        let mut exits = [360; 2];
        exits[cycle - 1] = cap;
        running_times::check(&report, 180, exits, [0; 3]);
        assert_eq!(down.arrived_tick, Some(standstill));
        assert_eq!(up.departed_tick, Some(standstill.max(up.due_tick)));
        let end = &report.handover.steps.last().unwrap().state;
        assert!(end.railway.locks.is_empty());
        Some(table.tick)
    } else {
        assert_eq!(down.status, MovementStatus::Running);
        assert!(down.arrived_tick.is_none());
        assert_eq!(up.status, MovementStatus::Waiting);
        assert!(up.departed_tick.is_none() && up.wait_reason.is_some());
        None
    };
    json!({
        "cycle": cycle, "cap": cap, "rate": rate, "depart": depart,
        "decision": commit - 1, "commit": commit, "standstill": standstill,
        "error_mm": error, "rear_mm": rear, "front_mm": front,
        "unlock": down.arrived_tick, "up_due": up.due_tick, "up_grant": up.departed_tick,
        "finish": finish, "observed_until": table.tick, "speeds": speeds,
        "marks": sampling::marks(&speeds)
    })
}

#[test]
fn compare_final_approaches_with_unannounced_braking_changes() {
    let mut trials = Vec::new();
    for cycle in 1..=2 {
        for (cap, prefix) in APPROACHES {
            for rate in 61..=73 {
                eprintln!("Down {cycle}, cap {cap}, brake {rate}");
                trials.push(record(cycle, cap, prefix, rate));
            }
        }
    }
    assert_eq!(trials.len(), 130);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-t2-final-approach.json");
        let evidence = json!({"periods_ms": sampling::PERIODS, "trials": trials});
        std::fs::write(path, serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
    }
}

#[test]
fn match_the_unmodified_timetable_and_each_clean_speed_control() {
    let control = compare(None);
    for cycle in 1..=2 {
        let depart = [93, 193][cycle - 1];
        for (cap, prefix) in APPROACHES {
            let mut exits = [360; 2];
            exits[cycle - 1] = cap;
            let clean = running_times::run(180, exits);
            if cap == 360 {
                assert!(clean == control);
            }
            let nominal = record(cycle, cap, prefix, 69);
            let speeds = clean_speed_trace(&clean, depart);
            assert_eq!(nominal["speeds"], json!(speeds));
            assert_eq!(nominal["finish"], clean.operating_session.tick);
            assert!(replay_handover(&clean.handover).unwrap() == clean.handover);
        }
    }
}

fn clean_speed_trace(report: &OperatingSessionReport, depart: u64) -> Vec<u32> {
    let h = &report.handover;
    let mut speeds = Vec::new();
    for (event, step) in h.scenario.events.iter().zip(&h.steps) {
        if step.state.railway.tick > depart && matches!(event, HandoverEvent::Tick {}) {
            let speed = train(&step.state, DOWN).speed_mm_per_tick;
            speeds.push(speed);
            if speed == 0 {
                break;
            }
        }
    }
    speeds
}

#[test]
fn reject_clipped_braking_and_a_fabricated_unlock() {
    for (cycle, depart) in [(1, 93), (2, 193)] {
        let commit = depart + 6;
        let mut report = trial(depart, 360, commit, 68);
        let speeds = observe(&report, depart, APPROACHES[0].1, 68);
        assert_eq!(&speeds[6..], &[244, 176, 108, 40, 0]);
        assert!(reproduce(&report, commit, 68));
        assert!(!reproduce(&report, commit, 69));
        assert!(replay_handover(&report.handover).is_err());
        assert!(replay_operating_session(&report).is_err());
        let mut clipped = report.clone();
        let step = clipped
            .handover
            .steps
            .iter_mut()
            .find(|step| step.state.railway.tick == commit + 1)
            .unwrap();
        let trains = &mut step.state.railway.locomotives;
        let down = trains.iter_mut().find(|t| t.id == DOWN).unwrap();
        assert_eq!(down.speed_mm_per_tick, 244);
        down.speed_mm_per_tick = 243;
        assert!(!reproduce(&clipped, commit, 68));

        let held = &mut report.handover.steps.last_mut().unwrap().state;
        protected(held);
        held.railway.locks.remove("point:t2").unwrap();
        assert!(!reproduce(&report, commit, 68));

        // Independently summed tails at 68 and 70. At 200 the final
        // 1 mm nominal step disappears when the brake is stronger.
        for ((cap, prefix), (long, short)) in
            APPROACHES
                .into_iter()
                .zip([(10, -10), (3, -3), (6, -6), (3, -3), (3, -2)])
        {
            assert_eq!(record(cycle, cap, prefix, 68)["error_mm"], long);
            assert_eq!(record(cycle, cap, prefix, 70)["error_mm"], short);
        }
    }
}
