//! Phase 6E. Use the spare 360 tick for a slower approach, then seek an
//! independent position report before the final positive demand.

use super::*;
use estimate::{Estimate, estimate, last_demand, starts};
use instruments::{Condition, FIRST, Pair, Section, markers, scenarios};

mod calibration;
mod controls;
mod estimate;
mod instruments;

#[derive(Clone, Copy, Debug)]
struct Setup {
    case: Case,
    mode: Condition,
    pitch: u32,
}

impl Setup {
    fn new(cycle: u64, cap: u32, rate: u32, mode: Condition, pitch: u32) -> Self {
        let case = Case {
            cycle,
            cap,
            rate,
            trigger: Some(900),
            mode: Mode::Coarse,
        };
        Self { case, mode, pitch }
    }
}

#[derive(Default, PartialEq)]
struct Observations {
    prior: Option<Pair>,
    start: Option<u32>,
    travel: Option<u32>,
    pair: Option<Pair>,
    section: Option<Section>,
    estimate: Estimate,
}

#[derive(PartialEq)]
struct Run {
    trial: Trial,
    data: Observations,
}

fn run(setup: Setup) -> Run {
    let Setup { case, mode, pitch } = setup;
    let limits = mode.bounds(pitch);
    let [early, late] = mode.losses();
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    with_plan(1, None, pilot, features, Plan::R13, None, |live| {
        live.start(false)?;
        let mut prefix = approach(case.cap).to_vec();
        if case.cap == 360 {
            prefix.extend([113, 53]);
        }
        let mut data = Observations::default();
        let mut possible = starts(case.cap, limits, None);
        let mut demands = Vec::new();
        let mut change = None;
        let mut front = 0;
        let mut early_start = 0;
        let mut held = false;
        let mut stopped = false;
        for tick in 0..END {
            assert_eq!(live.state().railway.tick, tick);
            if tick < case.depart() || stopped {
                live.tick(Instant::now());
                continue;
            }
            protected(live.state());
            let index = demands.len();
            if index == 0 {
                assert_eq!(signal(live.state(), "ms47").aspect, SignalAspect::Green);
            }
            if front >= 900 {
                change.get_or_insert(tick);
            }
            if !held && (7..=10).contains(&index) {
                let train = live.train(DOWN);
                assert_eq!(train.block, "down-north");
                let position = 568 + train.position_mm;
                match index {
                    7 if case.cap == 360 => early_start = position,
                    8 if case.cap == 360 => {
                        data.prior = Some(mode.observe(FIRST, early_start, position - early_start));
                        possible = starts(case.cap, limits, data.prior);
                        held = possible.is_empty();
                    }
                    9 => data.start = Some(position),
                    10 => {
                        let start = data.start.unwrap();
                        let travel = position - start;
                        let pair = mode.observe(markers(case.cap), start, travel);
                        data.travel = Some(travel);
                        data.pair = Some(pair);
                        data.section = mode.read(pitch, start, travel);
                        data.estimate = estimate(case.cap, limits, &possible, pair, data.section);
                        held = data.estimate.decision.is_none();
                    }
                    _ => {}
                }
            }
            let demand = if held || index > 10 {
                0
            } else if index == 10 {
                last_demand(data.estimate)
            } else {
                prefix[index]
            };
            let lease = &live.state().leases[DOWN];
            assert_eq!(lease.owner, Owner::Automation);
            let command = HandoverEvent::AutoSpeed {
                locomotive: DOWN.into(),
                epoch: lease.epoch,
                speed_mm_per_tick: demand,
            };
            let send = demand != lease.requested_speed_mm_per_tick || demand == 0;
            let rate = if change.is_some() { case.rate } else { 69 };
            live.session.study_brake_response(DOWN, rate, demand == 0);
            if send {
                assert_eq!(live.record(command).outcome, Some(Outcome::Applied));
            }
            if (index == 9 && late == 1) || (index == 7 && case.cap == 360 && early == 1) {
                assert!(send && !held);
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
            data,
        })
    })
    .unwrap()
}

fn measure(setup: Setup, run: &Run, control: &OperatingSessionReport) -> Value {
    let Setup { case, mode, pitch } = setup;
    let trial = &run.trial;
    let data = &run.data;
    let [early, late] = mode.losses();
    let speeds = if case.cap == 360 {
        evidence::check_motion(case, trial, early, late)
    } else {
        evidence::motion(case, trial, late)
    };
    let stop = case.depart() + speeds.len() as u64;
    let error = i32::try_from(speeds.iter().sum::<u32>()).unwrap() - 1770;
    let exact = error == 0;
    let early_hold = case.cap == 360 && mode == Condition::NoMarkers;
    let decision = case.depart() + if early_hold { 8 } else { 10 };
    let bounds = data.estimate.decision;
    let marked = data.estimate.markers;
    if !early_hold {
        assert_eq!(data.start, Some(speeds[..9].iter().sum()));
        assert_eq!(data.travel, Some(speeds[9]));
    }
    let proven = if let Some(range) = bounds {
        let prior = marked.unwrap();
        assert!(prior.low <= range.low && range.high <= prior.high);
        let front = speeds[..10].iter().sum::<u32>();
        assert!((range.low..=range.high).contains(&front));
        let demand = trial.demands[10];
        assert!((1..=61).contains(&demand));
        assert!(range.high + demand <= 1770);
        assert_eq!(stop, case.depart() + 12);
        range.low == range.high && range.high + demand == 1770
    } else {
        let from = usize::try_from(decision - case.depart()).unwrap();
        assert!(trial.demands[from..].iter().all(|&d| d == 0));
        assert!(error < 0);
        false
    };
    use Condition::*;
    match mode {
        Calibration(probe) => probe.check_delivery(bounds.is_some()),
        Missing | NoMarkers | Overdue => assert!(bounds.is_none()),
        Clean | Deadline => assert!(proven),
        _ => assert!(bounds.is_some()),
    }
    assert!(!proven || exact);
    evidence::check_bookings(case, trial, control, stop, exact, 12);
    let down = movement(&trial.report, &format!("down-{}-out", case.cycle));
    let up = movement(&trial.report, &format!("up-{}-in", case.cycle));
    json!({
        "cycle": case.cycle, "cap": case.cap, "rate": case.rate, "mode": mode, "pitch": pitch,
        "prior": data.prior.map(|p| p.times), "prior_ms": data.prior.and_then(|p| p.delivered),
        "start": data.start, "travel": data.travel, "markers": data.pair.map(|p| p.times),
        "markers_ms": data.pair.and_then(|p| p.delivered), "edge": data.section.map(|s| s.edge),
        "received_ms": data.section.map(|s| s.received), "decision": decision,
        "marker_low": marked.map(|p| p.low), "marker_high": marked.map(|p| p.high),
        "low": bounds.map(|p| p.low), "high": bounds.map(|p| p.high), "proven": proven,
        "error_mm": error, "rear_mm": 28 + error, "front_mm": 100 - error,
        "demands": trial.demands, "speeds": speeds, "depart": case.depart(),
        "standstill": stop, "unlock": down.arrived_tick, "up_due": up.due_tick,
        "up_grant": up.departed_tick, "observed_until": trial.report.operating_session.tick,
        "finish": exact.then_some(trial.report.operating_session.tick)
    })
}

#[test]
fn compare_late_confirmation_on_both_departures() {
    let control = compare(None);
    running_times::check(&control, 180, [360; 2], [0; 3]);
    let mut trials = Vec::new();
    for cycle in 1..=2 {
        for cap in [360, 219] {
            for rate in 61..=73 {
                for (mode, pitch) in scenarios() {
                    let setup = Setup::new(cycle, cap, rate, mode, pitch);
                    eprintln!("{setup:?}");
                    let result = run(setup);
                    trials.push(measure(setup, &result, &control));
                    assert!(run(setup) == result);
                }
            }
        }
    }
    assert_eq!(trials.len(), 1560);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-t2-confirmation.json");
        let data = json!({"trials": trials});
        std::fs::write(path, serde_json::to_vec_pretty(&data).unwrap()).unwrap();
    }
}
