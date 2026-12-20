//! Cross the speed profiles with selected response times from the two
//! earlier studies. Clearance depends on the speed of this particular run.

use super::super::running_times;
use super::*;

// XO3, first Down, second Down. All twelve profiles also have a
// fixed-speed counterpart in r13-detector-latency.json.
const RESPONSES: [[u64; 3]; 12] = [
    [0; 3],
    [100, 500, 1000],
    [42000, 3000, 3000],
    [42001, 3001, 3001],
    [45000, 6000, 6000],
    [45001, 6001, 6001],
    [48001, 9001, 9001],
    [66001, 15001, 15001],
    [0, 12001, 0],
    [0, 0, 12001],
    [45001, 9001, 3001],
    [48001, 6001, 12001],
];

// Independent of detector events and reported occupancy. Integrate the
// speed-only run from grant. The rear has to pass the boundary strictly.
// The shunt's rear starts at the start of Up East. The Down's head has
// 525 mm of platform and 43 mm of T2 section left, then its full length.
fn clearance_window(control: &OperatingSessionReport, p: &Passage) -> u64 {
    let boundary = if p.train == SHUNTER {
        3486 + 559
    } else {
        525 + 43 + 1174
    };
    let mut distance = 0;
    let clear = samples(control, p)
        .find(|state| {
            distance += train(state, p.train).speed_mm_per_tick;
            distance > boundary
        })
        .expect("rear never passed the section boundary");
    let stop = movement(control, p.movement).arrived_tick.unwrap();
    stop - clear.railway.tick
}

#[test]
fn combine_running_times_and_feedback_under_full_route_protection() {
    let mut cases = Vec::new();
    running_times::speed_cases(|shunt, exits| {
        let control = running_times::run(shunt, exits);
        check(&control, shunt, exits, [0; 3]);
        let windows = PASSAGES.each_ref().map(|p| clearance_window(&control, p));
        for delays in RESPONSES {
            eprintln!("shunt {shunt}, exits {exits:?}, responses {delays:?}");
            let report = run_at(shunt, exits, delays);
            let holds = std::array::from_fn(|i| {
                let ticks = delays[i].div_ceil(TICK_MS);
                ticks.saturating_sub(windows[i])
            });
            if holds == [0; 3] {
                assert!(report == control);
            }
            assert!(replay_handover(&report.handover).unwrap() == report.handover);
            let mut result = check(&report, shunt, exits, holds);
            let mut detectors = Vec::new();
            for (i, p) in PASSAGES.iter().enumerate() {
                let sample = measure(&control, &report, p, delays[i]);
                let release = movement(&report, p.movement).arrived_tick.unwrap();
                let stop = release - holds[i];
                assert_eq!(sample["standstill"], stop);
                assert_eq!(sample["rear_clear"], stop - windows[i]);
                detectors.push(sample);
            }
            result["detectors"] = Value::Array(detectors);
            cases.push(result);
        }
    });
    assert_eq!(cases.len(), 1032);
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-combined-delays.json");
        std::fs::write(path, serde_json::to_vec_pretty(&cases).unwrap()).unwrap();
    }
}

#[test]
fn reject_substituted_speed_or_early_proof_when_both_margins_are_used() {
    // Taken separately, a 174 mm/tick shunt and a 42.001 s response
    // both meet tick 40. Together they leave the lead clear at tick 26,
    // stop at 40 and unlock at 41. T2 at 240 clears two ticks before
    // standstill, so only a response over six seconds adds a hold.
    let delays = [42001, 6000, 6001];
    let trial = run_at(174, [240; 2], delays);
    let speed = running_times::run(174, [240; 2]);
    let feedback = run(delays);
    for report in [&speed, &feedback] {
        assert_eq!(movement(report, "up-open").departed_tick, Some(40));
    }
    assert_eq!(movement(&trial, "up-open").departed_tick, Some(41));
    assert_eq!(movement(&trial, "up-1-in").departed_tick, Some(105));
    assert_eq!(movement(&trial, "up-2-in").departed_tick, Some(206));
    assert!(trial == run_at(174, [240; 2], delays));
    assert!(replay_operating_session(&trial).is_err());
    assert!(replay_handover(&trial.handover).unwrap() == trial.handover);

    let mut changed = trial.handover.clone();
    let events = &mut changed.scenario.events;
    let demand = events.iter_mut().find_map(|event| match event {
        HandoverEvent::AutoSpeed {
            speed_mm_per_tick, ..
        } if *speed_mm_per_tick == 174 => Some(speed_mm_per_tick),
        _ => None,
    });
    *demand.unwrap() = 180;
    assert!(replay_handover(&changed).is_err());

    for p in [LEAD, EXIT] {
        let mut early = trial.handover.clone();
        let events = &mut early.scenario.events;
        let block = p.block.to_owned();
        let fresh = HandoverEvent::DetectorFresh { block };
        let index = events.iter().position(|event| *event == fresh).unwrap();
        let tick = events[..index]
            .iter()
            .rposition(|e| matches!(e, HandoverEvent::Tick {}))
            .unwrap();
        events[tick..=index].rotate_right(1);
        assert!(replay_handover(&early).is_err());
    }
}
