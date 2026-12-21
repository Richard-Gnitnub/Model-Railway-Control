//! Independently integrate recorded commands and check actual timetable,
//! signal, occupancy and route states. No assumed exact stop or clipping.

use super::*;

pub(super) fn motion(case: Case, trial: &Trial, transfer_loss: u32) -> Vec<u32> {
    check_motion(case, trial, transfer_loss, 0)
}

pub(super) fn check_motion(
    case: Case,
    trial: &Trial,
    transfer_loss: u32,
    later_loss: u32,
) -> Vec<u32> {
    let h = &trial.report.handover;
    let mut speeds = Vec::new();
    let mut front = 0;
    let mut previous = 0_u32;
    let mut change = None;
    let mut stopped = false;
    let last_choice = case.depart() + if case.cap == 360 { 9 } else { 10 };
    for (event, step) in h.scenario.events.iter().zip(&h.steps) {
        let state = &step.state;
        let tick = state.railway.tick;
        if tick <= case.depart() {
            continue;
        }
        let down = train(state, DOWN);
        let speed = down.speed_mm_per_tick;
        if !stopped && matches!(event, HandoverEvent::Tick {}) {
            if case
                .trigger
                .map_or(tick > last_choice, |mark| front >= mark)
            {
                change.get_or_insert(tick - 1);
            }
            let rate = if change.is_some() { case.rate } else { 69 };
            let mut demand = trial.demands[speeds.len()];
            if tick == case.decision() {
                demand -= transfer_loss;
            }
            if tick == case.depart() + 10 && later_loss != 0 {
                assert_eq!((case.cap, demand, later_loss), (360, 53, 1));
                demand -= later_loss;
            }
            let target = demand.min(previous + 60);
            assert_eq!(speed, target.max(previous.saturating_sub(rate)));
            assert!(speed <= case.cap);
            if tick > case.decision() && demand > 0 {
                assert_eq!(speed, demand);
            }
            speeds.push(speed);
            previous = speed;
            front += speed;
            stopped = speed == 0;
            if tick + 1 == case.decision()
                && let Some(r) = trial.reading
            {
                assert!((r.low..=r.high).contains(&front));
            }
            if tick == case.decision() {
                assert_eq!(speed + transfer_loss, *approach(case.cap).last().unwrap());
            }
        }
        let origin = match down.block.as_str() {
            "down-platform-north" => 0,
            "down-t2-xo2" => 525,
            "down-north" => 568,
            other => panic!("unexpected block {other}"),
        };
        assert_eq!(front, origin + down.position_mm);
        assert!(front <= 1770);
        let link = state.railway.occupancy["down-t2-xo2"].as_deref();
        assert_eq!(link, (front > 525 && front <= 1742).then_some(DOWN));
        if front > 135 {
            assert_eq!(signal(state, "ms47").aspect, SignalAspect::Red);
        }
        if stopped {
            assert_eq!(speed, 0);
            assert_eq!(state.leases[DOWN].requested_speed_mm_per_tick, 0);
            if front == 1770 {
                assert!(down.active_route.is_none());
                assert!(state.railway.locks.values().all(|l| l.locomotive != DOWN));
                break;
            }
            assert_eq!(state.leases[DOWN].speed_limit_mm_per_tick, Some(0));
        }
        protected(state);
    }
    assert_eq!(change, Some(trial.change));
    assert_eq!(speeds.len(), trial.demands.len());
    assert_eq!(speeds.last(), Some(&0));
    speeds
}

pub(super) fn timetable(
    case: Case,
    trial: &Trial,
    control: &OperatingSessionReport,
    stop: u64,
    exact: bool,
) {
    let duration = if case.cap == 360 { 11 } else { 12 };
    check_bookings(case, trial, control, stop, exact, duration);
}

pub(super) fn check_bookings(
    case: Case,
    trial: &Trial,
    control: &OperatingSessionReport,
    stop: u64,
    exact: bool,
    duration: u64,
) {
    let table = &trial.report.operating_session;
    let exit = format!("down-{}-out", case.cycle);
    let down = movement(&trial.report, &exit);
    let up = movement(&trial.report, &format!("up-{}-in", case.cycle));
    assert_eq!(table.tick, END);
    assert_eq!(table.movements.len(), 13);
    assert_eq!(down.departed_tick, Some(case.depart()));
    assert_eq!(up.due_tick, case.depart() + 12);
    for row in &table.movements {
        let booked = movement(control, &row.id);
        assert_eq!(row.due_tick, booked.due_tick);
        assert_eq!(row.due_arrival_tick, booked.due_arrival_tick);
        if exact {
            assert_eq!(row.status, MovementStatus::Completed);
            assert_eq!(row.departed_tick, booked.departed_tick);
            if row.id != exit {
                assert_eq!(row.arrived_tick, booked.arrived_tick);
            }
        }
    }
    if exact {
        assert_eq!(stop, case.depart() + duration);
        assert_eq!(down.arrived_tick, Some(stop));
        assert_eq!(up.departed_tick, Some(up.due_tick));
        let last = &trial.report.handover.steps.last().unwrap().state;
        assert!(last.railway.locks.is_empty());
    } else {
        assert_eq!(down.status, MovementStatus::Running);
        assert!(down.arrived_tick.is_none());
        assert_eq!(up.status, MovementStatus::Waiting);
        assert!(up.departed_tick.is_none() && up.wait_reason.is_some());
    }
}

pub(super) fn measure(case: Case, trial: &Trial, control: &OperatingSessionReport) -> Value {
    let speeds = motion(case, trial, 0);
    let stop = case.depart() + speeds.len() as u64;
    let error = i32::try_from(speeds.iter().sum::<u32>()).unwrap() - 1770;
    let decision = case.decision();
    let exact = error == 0;
    match case.mode {
        Mode::Fine | Mode::Deadline | Mode::Plus => assert!(exact),
        Mode::Late | Mode::Missing => assert!(error < 0),
        Mode::Minus => assert_eq!(error, -2),
        Mode::Centre => assert_eq!(error, -1),
        Mode::Coarse => assert!((-4..=0).contains(&error)),
        Mode::Fixed => assert_eq!(exact, case.rate == 61),
    }
    timetable(case, trial, control, stop, exact);
    let down = movement(&trial.report, &format!("down-{}-out", case.cycle));
    let up = movement(&trial.report, &format!("up-{}-in", case.cycle));
    json!({
        "cycle": case.cycle, "cap": case.cap, "rate": case.rate, "mode": case.mode,
        "trigger": case.trigger, "change": trial.change, "depart": case.depart(),
        "sample": decision - 1, "decision": decision, "reading": trial.reading,
        "standstill": stop, "error_mm": error, "rear_mm": 28 + error, "front_mm": 100 - error,
        "speeds": speeds, "demands": trial.demands, "unlock": down.arrived_tick,
        "up_due": up.due_tick, "up_grant": up.departed_tick,
        "observed_until": trial.report.operating_session.tick,
        "finish": exact.then_some(trial.report.operating_session.tick)
    })
}
