//! Phase 6C. Closed-loop experiments on one MS47 departure at a time.
//! All motion still uses automation commands under the original locks.

use super::*;
use feedback::{Mode, Reading, approach, choose, fixed, sample};

mod confirmation;
mod controls;
mod evidence;
mod feedback;
mod repeated;

#[derive(Clone, Copy, Debug)]
struct Case {
    cycle: u64,
    cap: u32,
    rate: u32,
    // Change on the first boundary at or beyond the mark. None changes
    // the brake just after the last nonzero demand has been selected.
    trigger: Option<u32>,
    mode: Mode,
}

impl Case {
    fn depart(self) -> u64 {
        93 + (self.cycle - 1) * 100
    }

    fn decision(self) -> u64 {
        self.depart() + approach(self.cap).len() as u64
    }
}

#[derive(PartialEq)]
struct Trial {
    report: OperatingSessionReport,
    reading: Option<Reading>,
    change: u64,
    demands: Vec<u32>,
}

fn run_case(case: Case) -> Trial {
    let pilot = Some(MaryportPilot::Automatic);
    let features = LiveFeatures::default();
    with_plan(1, None, pilot, features, Plan::R13, None, |live| {
        live.start(false)?;
        let prefix = approach(case.cap);
        let mut final_steps = Vec::new();
        let mut demands = Vec::new();
        let mut reading = None;
        let mut change = None;
        let mut front = 0;
        let mut stopped = false;
        for tick in 0..END {
            assert_eq!(live.state().railway.tick, tick);
            if tick < case.depart() || stopped {
                live.tick(Instant::now());
                continue;
            }
            protected(live.state());
            if tick == case.depart() {
                assert_eq!(signal(live.state(), "ms47").aspect, SignalAspect::Green);
            }
            if tick + 1 == case.decision() {
                let down = live.train(DOWN);
                assert_eq!(down.block, "down-north");
                reading = sample(568 + down.position_mm, case.mode);
            }
            if tick == case.decision() {
                final_steps = if case.mode == Mode::Fixed {
                    fixed(case.cap)
                } else {
                    choose(case.cap, reading)
                };
            }
            let next = prefix.iter().chain(&final_steps).nth(demands.len());
            let demand = next.copied().unwrap_or(0);
            let planned = prefix.len() + final_steps.len();
            let last = !final_steps.is_empty() && demands.len() + 1 == planned;
            let change_now = case.trigger.map_or(last, |mm| front >= mm);
            if change_now {
                change.get_or_insert(tick);
            }
            let rate = if change.is_some() { case.rate } else { 69 };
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
            demands.push(demand);
            live.tick(Instant::now());
            let speed = live.train(DOWN).speed_mm_per_tick;
            front += speed;
            stopped = speed == 0;
        }
        assert!(stopped);
        Ok(Trial {
            report: live.operating_session_report().unwrap(),
            reading,
            change: change.unwrap(),
            demands,
        })
    })
    .unwrap()
}

// Recompute the detector, decision, station and full operating session
// from the independent case. Replaying recorded demands alone would trust
// the very choice under investigation.
fn reproduces_case(case: Case, original: &Trial) -> bool {
    run_case(case) == *original
}

#[test]
fn compare_staged_braking_on_both_departures() {
    use Mode::*;
    let control = compare(None);
    running_times::check(&control, 180, [360; 2], [0; 3]);
    let mut trials = Vec::new();
    for cycle in 1..=2 {
        for cap in [260, 219, 360] {
            for rate in 61..=73 {
                for (trigger, mode) in [
                    (Some(900), Fine),
                    (Some(1300), Fine),
                    (Some(1600), Fine),
                    (None, Fine),
                    (Some(900), Deadline),
                    (Some(900), Late),
                    (Some(900), Missing),
                    (Some(900), Minus),
                    (Some(900), Centre),
                    (Some(900), Plus),
                    (Some(900), Coarse),
                    (Some(900), Fixed),
                ] {
                    let case = Case {
                        cycle,
                        cap,
                        rate,
                        trigger,
                        mode,
                    };
                    eprintln!("{case:?}");
                    let trial = run_case(case);
                    let row = evidence::measure(case, &trial, &control);
                    assert!(reproduces_case(case, &trial));
                    trials.push(row);
                }
            }
        }
    }
    assert_eq!(trials.len(), 936);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-t2-staged.json");
        let data = json!({"trials": trials});
        std::fs::write(path, serde_json::to_vec_pretty(&data).unwrap()).unwrap();
    }
}
