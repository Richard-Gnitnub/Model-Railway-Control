//! Phase 6D. Compare repeated position reports over one transfer tick.
//! Keep the Phase 6C profiles, service stop and existing interlocking.

use super::*;
use detectors::{Experiment, MODES, Packet};

mod controls;
mod detectors;

#[derive(PartialEq)]
struct Run {
    trial: Trial,
    start: u32,
    packet: Packet,
    positions: Option<(u32, u32)>,
}

fn plan(cap: u32, positions: Option<(u32, u32)>) -> Vec<u32> {
    let Some((_, high)) = positions else {
        return Vec::new();
    };
    let remaining = 1770 - high;
    if cap == 360 {
        let first = (remaining - 61).max(113);
        vec![first, remaining - first]
    } else {
        // A short transfer can leave 62 mm. Keep the final speed within
        // the weakest brake even if that means missing the exact berth.
        vec![remaining.min(61)]
    }
}

fn profile(cycle: u64, cap: u32, rate: u32) -> Case {
    Case {
        cycle,
        cap,
        rate,
        trigger: Some(900),
        mode: Mode::Coarse,
    }
}

fn run(case: Case, mode: Experiment) -> Run {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    with_plan(1, None, pilot, features, Plan::R13, None, |live| {
        live.start(false)?;
        let prefix = approach(case.cap);
        let mut change = None;
        let mut start = 0;
        let mut packet = None;
        let mut positions = None;
        let mut final_steps = Vec::new();
        let mut demands = Vec::new();
        let mut front = 0;
        let mut stopped = false;
        for tick in 0..END {
            if tick < case.depart() || stopped {
                live.tick(Instant::now());
                continue;
            }
            protected(live.state());
            if tick == case.depart() {
                assert_eq!(signal(live.state(), "ms47").aspect, SignalAspect::Green);
            }
            let transfer = tick + 1 == case.decision();
            if transfer || tick == case.decision() {
                let down = live.train(DOWN);
                assert_eq!(down.block, "down-north");
                let position = 568 + down.position_mm;
                if transfer {
                    start = position;
                } else {
                    let reports = mode.observe(case.cap, start, position - start);
                    positions = mode.limits().positions(case.cap, &reports);
                    final_steps = plan(case.cap, positions);
                    packet = Some(reports);
                }
            }
            if front >= 900 {
                change.get_or_insert(tick);
            }
            let rate = if change.is_some() { case.rate } else { 69 };
            let next = prefix.iter().chain(&final_steps).nth(demands.len());
            let demand = next.copied().unwrap_or(0);
            let lease = &live.state().leases[DOWN];
            assert_eq!(lease.owner, Owner::Automation);
            let command = HandoverEvent::AutoSpeed {
                locomotive: DOWN.into(),
                epoch: lease.epoch,
                speed_mm_per_tick: demand,
            };
            let send = demand != lease.requested_speed_mm_per_tick || demand == 0;
            live.session.study_brake_response(DOWN, rate, demand == 0);
            if send {
                assert_eq!(live.record(command).outcome, Some(Outcome::Applied));
            }
            if transfer && mode.loss() == 1 {
                assert!(send);
                live.session.study_transfer_loss(DOWN, demand);
            }
            demands.push(demand);
            live.tick(Instant::now());
            let speed = live.train(DOWN).speed_mm_per_tick;
            front += speed;
            stopped = speed == 0;
        }
        assert!(stopped);
        Ok(Run {
            trial: Trial {
                report: live.operating_session_report().unwrap(),
                reading: None,
                change: change.unwrap(),
                demands,
            },
            start,
            packet: packet.unwrap(),
            positions,
        })
    })
    .unwrap()
}

fn measure(case: Case, mode: Experiment, result: &Run, control: &OperatingSessionReport) -> Value {
    use Experiment::*;
    let trial = &result.trial;
    let speeds = evidence::motion(case, trial, mode.loss());
    let index = approach(case.cap).len() - 1;
    let travel = speeds[index];
    assert_eq!(speeds[..index].iter().sum::<u32>(), result.start);
    let front = result.start + travel;
    let stop = case.depart() + speeds.len() as u64;
    let error = i32::try_from(speeds.iter().sum::<u32>()).unwrap() - 1770;
    let exact = error == 0;
    let mut proven = false;
    if let Some((low, high)) = result.positions {
        assert!((low..=high).contains(&front));
        let advance = speeds[index + 1..].iter().sum::<u32>();
        assert!(high + advance <= 1770);
        proven = low == high && high + advance == 1770;
        assert!(!proven || exact);
    } else {
        assert!(error < 0);
        assert!(trial.demands[index + 1..].iter().all(|&d| d == 0));
    }
    match mode {
        Missing | Overdue | MarkMissing => assert!(result.positions.is_none()),
        Five | Deadline | Marks => assert!(proven),
        _ => assert!(result.positions.is_some()),
    }
    evidence::timetable(case, trial, control, stop, exact);
    let down = movement(&trial.report, &format!("down-{}-out", case.cycle));
    let up = movement(&trial.report, &format!("up-{}-in", case.cycle));
    json!({
        "cycle": case.cycle, "cap": case.cap, "rate": case.rate, "mode": mode,
        "start": result.start, "travel": travel, "reports": result.packet.reports,
        "received_ms": result.packet.received_ms, "decision": case.decision(),
        "low": result.positions.map(|p| p.0), "high": result.positions.map(|p| p.1),
        "proven": proven, "error_mm": error, "rear_mm": 28 + error, "front_mm": 100 - error,
        "demands": trial.demands, "speeds": speeds, "depart": case.depart(),
        "standstill": stop, "unlock": down.arrived_tick, "up_due": up.due_tick,
        "up_grant": up.departed_tick, "observed_until": trial.report.operating_session.tick,
        "finish": exact.then_some(trial.report.operating_session.tick)
    })
}

#[test]
fn compare_repeated_sections_and_timed_markers() {
    let control = compare(None);
    running_times::check(&control, 180, [360; 2], [0; 3]);
    let mut trials = Vec::new();
    for cycle in 1..=2 {
        for cap in [360, 219] {
            for rate in 61..=73 {
                let case = profile(cycle, cap, rate);
                for mode in MODES {
                    eprintln!("Down {cycle}, cap {cap}, brake {rate}, {mode:?}");
                    let result = run(case, mode);
                    trials.push(measure(case, mode, &result, &control));
                    assert!(run(case, mode) == result);
                }
            }
        }
    }
    assert_eq!(trials.len(), 1092);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-t2-repeated.json");
        let data = json!({"trials": trials});
        std::fs::write(path, serde_json::to_vec_pretty(&data).unwrap()).unwrap();
    }
}
