//! Phase 6A. Read the protected run after the event. No virtual indication
//! enters the interlocking, the braking calculation or the dispatcher.

use super::*;

mod braking;

// Positive overlap with the 28 mm rear strip, central berth and 100 mm
// front strip. This is ideal body detection, not wheel pickup detection.
// The real T2 link still counts the tail ON its exit as occupied.
fn zones(front: i32, left: i32, right: i32) -> [bool; 3] {
    let rear = front - 1174;
    [(568, left), (left, right), (right, 1870)].map(|(a, b)| front > a && rear < b)
}

// A missing strip leaves the comparison unknown, never a clear reading.
fn pattern(bits: [Option<bool>; 3]) -> Option<bool> {
    let [rear, body, front] = bits;
    Some([rear?, body?, front?] == [false, true, false])
}

fn stop(cycle: u64, error: i32) -> Value {
    let depart = 93 + (cycle - 1) * 100;
    let report = run(depart, error);
    // Existing independent check integrates measured speeds and inspects
    // occupancy, all six locks, both entries and the conflicting Up.
    let result = measure(&report, cycle, error);
    let tick = result["standstill"].as_u64().unwrap();
    let steps = &report.handover.steps;
    let stopped = steps.iter().find(|s| s.state.railway.tick == tick).unwrap();
    let state = &stopped.state;
    let down = train(state, DOWN);
    let front = 568 + i32::try_from(down.position_mm).unwrap();
    assert_eq!(result["front_from_b2_mm"], front);
    let link = state.railway.occupancy["down-t2-xo2"].is_some();
    assert_eq!(link, error <= -28);
    let bits = zones(front, 596, 1770);
    assert_eq!(bits, [error < 0, true, error > 0]);

    // A displaced set can look perfectly centred if either inner edge
    // shifts by a millimetre. Never infer arrival from the three bits.
    assert_eq!(pattern(bits.map(Some)), Some(error == 0));
    let mut imitations = 0;
    for left in 595..=597 {
        for right in 1769..=1771 {
            let shifted = zones(front, left, right);
            if pattern(shifted.map(Some)) == Some(true) {
                imitations += 1;
            }
        }
    }
    let ambiguous = error != 0 && imitations > 0;
    assert_eq!(ambiguous, error.abs() == 1);
    json!({
        "cycle": cycle, "error_mm": error, "zones": bits, "link": link,
        "rear_mm": result["rear_clearance_mm"], "front_mm": result["to_c3_mm"],
        "ambiguous": ambiguous, "matching_patterns": imitations,
        "unlock": result["unlock"], "up_grant": result["up_grant"]
    })
}

#[test]
fn compare_virtual_sections_and_braking_on_both_exits() {
    let mut stops = Vec::new();
    let mut profiles = Vec::new();
    let control = compare(None);
    for cycle in 1..=2 {
        for error in -40..=100 {
            stops.push(stop(cycle, error));
        }
        for rate in 30..=69 {
            profiles.push(braking::profile(cycle, rate, &control));
        }
    }
    let projections = (61..=73).map(braking::projection).collect::<Vec<_>>();
    assert_eq!(stops.len(), 282);
    assert_eq!(profiles.len(), 80);
    assert_eq!(projections.len(), 13);
    let evidence = json!({"stops": stops, "profiles": profiles, "projections": projections});
    let directory = Path::new("target/evidence");
    if directory.is_dir() {
        let path = directory.join("r13-t2-sections.json");
        std::fs::write(path, serde_json::to_vec_pretty(&evidence).unwrap()).unwrap();
    }
}

#[test]
fn reject_missing_or_misplaced_sections_and_false_arrival() {
    // Nominal, 1 mm short and 1 mm long. No change in the existing link
    // indication. Each margin strip distinguishes just one of the misses.
    let centre = [false, true, false];
    for channel in 0..3 {
        let mut damaged = centre.map(Some);
        damaged[channel] = None;
        assert_eq!(pattern(damaged), None);
        damaged[channel] = Some(!centre[channel]);
        assert_eq!(pattern(damaged), Some(false));
    }
    assert_eq!(zones(1770, 596, 1770), centre);
    assert_ne!(zones(1769, 596, 1770), centre);
    assert_ne!(zones(1771, 596, 1770), centre);
    assert_eq!(zones(1769, 595, 1770), centre);
    assert_eq!(zones(1771, 596, 1771), centre);
    for (depart, error) in [(93, -1), (193, 1)] {
        let mut report = run(depart, error);
        assert!(reproduces(&report, depart, error));
        let held = &mut report.handover.steps.last_mut().unwrap().state;
        protected(held);
        assert!(held.railway.occupancy["down-t2-xo2"].is_none());
        held.railway.locks.remove("block:down-north").unwrap();
        assert!(!reproduces(&report, depart, error));
    }
}
