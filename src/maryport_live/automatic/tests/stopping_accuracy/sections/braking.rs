//! Compare a braking rate known at the grant with an unanticipated change
//! after the nominal speed commitment. Only the former drives a simulation.

use super::*;

fn trial(depart: u64, rate: u32) -> OperatingSessionReport {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    with_plan(1, None, pilot, features, Plan::R13, None, |live| {
        live.start(false)?;
        while live.status != LiveStatus::Complete {
            let tick = live.state().railway.tick;
            assert!(tick < 400);
            if tick == depart {
                protected(live.state());
                assert_eq!(signal(live.state(), "ms47").aspect, SignalAspect::Green);
                live.session.study_exit_braking(DOWN, rate);
            }
            live.tick(Instant::now());
        }
        Ok(live.operating_session_report().unwrap())
    })
    .unwrap()
}

// Replay the external perturbation at the same grant. Do not infer it
// from the recorded speeds or change the journal's signal configuration.
fn matches_rate(report: &OperatingSessionReport, depart: u64, rate: u32) -> bool {
    let h = &report.handover;
    with_session(&h.scenario, |session| {
        let mut tick = 0;
        let mut applied = false;
        assert_eq!(h.scenario.events.len(), h.steps.len());
        for (event, step) in h.scenario.events.iter().zip(&h.steps) {
            if matches!(event, HandoverEvent::Tick {}) {
                if tick == depart {
                    session.study_exit_braking(DOWN, rate);
                    applied = true;
                }
                tick += 1;
            }
            if session.apply(event) != *step {
                return Ok(false);
            }
        }
        Ok(applied && tick == report.operating_session.tick)
    })
    .unwrap()
}

// First whole-tick sample at or beyond the mark. This is a front
// observation, distinct from strict tail clearance of a locked block.
fn passage(speeds: &[u32], mm: u32) -> Option<usize> {
    let mut front = 0;
    let index = speeds.iter().position(|speed| {
        front += speed;
        front >= mm
    })?;
    Some(index + 1)
}

fn lead(seen: Option<u64>, decision: u64, delay: u64) -> Option<i64> {
    let received = seen? + delay;
    Some(i64::try_from(decision).unwrap() - i64::try_from(received).unwrap())
}

const MARKS: [u32; 5] = [525, 568, 600, 900, 1025];

fn marks(speeds: &[u32], depart: u64, decision: u64) -> [Value; 5] {
    MARKS.map(|mm| {
        let seen = |edge| passage(speeds, edge).map(|i| depart + i as u64);
        let first = seen(mm).unwrap();
        let leads = [0, 1, 2].map(|delay| lead(Some(first), decision, delay).unwrap());
        json!({
            "mm": mm, "seen": first, "lead": leads,
            "seen_minus_1mm": seen(mm - 1), "seen_plus_1mm": seen(mm + 1)
        })
    })
}

pub(super) fn profile(cycle: u64, rate: u32, control: &OperatingSessionReport) -> Value {
    let depart = 93 + 100 * (cycle - 1);
    let report = trial(depart, rate);
    assert!(matches_rate(&report, depart, rate));
    let down = movement(&report, &format!("down-{cycle}-out"));
    let up = movement(&report, &format!("up-{cycle}-in"));
    assert_eq!(down.departed_tick, Some(depart));
    let stop = down.arrived_tick.unwrap();
    // Independent capacity envelope from the speed sensitivity study.
    assert_eq!(stop - depart, running_times::duration(1770, 360, 60, rate));
    assert_eq!(up.due_tick, depart + 12);
    assert_eq!(up.departed_tick, Some(up.due_tick.max(stop)));
    let table = &report.operating_session;
    assert_eq!(table.movements.len(), 13);
    for row in &table.movements {
        assert_eq!(row.status, MovementStatus::Completed);
    }
    let h = &report.handover;
    assert!(h.steps.last().unwrap().state.railway.locks.is_empty());

    let mut speeds = Vec::new();
    let mut first = [None; 5];
    let mut front = 0;
    let mut prev = 0_u32;
    let mut decision = None;
    for (event, step) in h.scenario.events.iter().zip(&h.steps) {
        let state = &step.state;
        let tick = state.railway.tick;
        if tick <= depart || tick > stop {
            continue;
        }
        if tick < stop {
            protected(state);
        }
        if !matches!(event, HandoverEvent::Tick {}) {
            continue;
        }
        let t = train(state, DOWN);
        let speed = t.speed_mm_per_tick;
        let free = (prev + 60).min(360);
        assert!(speed <= free && prev <= speed + rate);
        if speed < free {
            decision.get_or_insert(tick - 1);
        }
        prev = speed;
        speeds.push(speed);
        front += speed;
        let route_mm = match t.block.as_str() {
            "down-platform-north" => 0,
            "down-t2-xo2" => 525,
            "down-north" => 568,
            other => panic!("unexpected block {other}"),
        } + t.position_mm;
        assert_eq!(front, route_mm);
        for (at, mark) in first.iter_mut().zip(MARKS) {
            if route_mm >= mark {
                at.get_or_insert(tick);
            }
        }
        assert!(front <= 1770);
        let link = state.railway.occupancy["down-t2-xo2"].as_deref();
        assert_eq!(link, (front > 525 && front <= 1742).then_some(DOWN));
        if front > 135 {
            assert_eq!(signal(state, "ms47").aspect, SignalAspect::Red);
        }
        assert_eq!(speed == 0, tick == stop);
        if tick == stop {
            assert_eq!((front, t.position_mm), (1770, 1202));
            assert!(t.active_route.is_none());
            assert!(state.railway.locks.values().all(|l| l.locomotive != DOWN));
        }
    }
    assert_eq!(speeds.len() as u64, stop - depart);
    let decision = decision.unwrap();
    let samples = marks(&speeds, depart, decision);
    for (sample, at) in samples.iter().zip(first) {
        assert_eq!(sample["seen"], at.unwrap());
    }
    if rate == 69 {
        assert!(report == *control);
        assert_eq!(speeds, [60, 120, 180, 240, 300, 312, 243, 174, 105, 36, 0]);
        assert_eq!(decision, depart + 5);
        for (sample, offset) in samples.iter().zip([4_u64, 4, 4, 5, 6]) {
            assert_eq!(sample["seen"], depart + offset);
        }
    }
    json!({
        "cycle": cycle, "braking": rate, "depart": depart, "speeds": speeds,
        "decision": decision, "marks": samples, "stop": stop, "up_due": up.due_tick,
        "up_grant": up.departed_tick, "finish": table.tick
    })
}

// Analytical run-out only. Commit to 312 at 900 mm, then subtract the
// assumed deceleration each tick without replanning or clipping position.
pub(super) fn projection(rate: i32) -> Value {
    let mut front = 900;
    let mut speed = 312;
    while speed > 0 {
        front += speed;
        speed -= rate;
    }
    let error = front - 1770;
    let rear = front - 568 - 1174;
    let gap = 1870 - front;
    assert_eq!(rear + gap, 128);
    assert_eq!(rear >= 28 && gap >= 100, rate == 69);
    json!({"braking": rate, "error_mm": error, "rear_mm": rear, "front_mm": gap})
}

#[test]
fn distinguish_planned_braking_from_a_change_after_commitment() {
    let control = compare(None);
    let known = profile(1, 68, &control);
    assert_eq!(known["stop"], 104);
    assert_eq!(known["up_grant"], 105);
    assert_eq!(projection(68)["error_mm"], 10);
    assert_eq!(projection(69)["error_mm"], 0);
    assert_eq!(projection(70)["error_mm"], -10);

    // At 30 the first twelve moving ticks can cover at most 1680 mm.
    // The train needs tick 13 for travel and tick 14 to confirm rest.
    let weak = profile(2, 30, &control);
    assert_eq!(weak["stop"], 207);
    assert_eq!(weak["up_grant"], 207);
}

#[test]
fn reject_late_or_absent_marks_and_substituted_braking() {
    let speeds = [60, 120, 180, 240, 300, 312];
    assert_eq!(passage(&speeds, 600), Some(4));
    assert_eq!(passage(&speeds, 601), Some(5));
    assert_eq!(passage(&speeds, 901), Some(6));
    assert_eq!(passage(&speeds[..4], 900), None);
    assert_eq!(lead(None, 5, 0), None);
    assert_eq!(lead(Some(4), 5, 1), Some(0));
    assert_eq!(lead(Some(4), 5, 2), Some(-1));
    let report = trial(193, 45);
    assert!(matches_rate(&report, 193, 45));
    assert!(!matches_rate(&report, 193, 69));
    assert!(replay_handover(&report.handover).is_err());
    assert!(replay_operating_session(&report).is_err());
}
