use super::*;
use crate::{
    handover::with_session,
    maryport_live::{LiveFeatures, MaryportPilot, with_maryport_plan},
    shunting::{
        BlockEnd, BrakingApproach, MotionProfile, ShuntingPoint, TrackEndpoint, TractionProfile,
        with_wagon_simulation,
    },
};

const ENTRY: &str = "down-lift-out";
const HOME: &str = "ms48";

// Test-only access. No cab command, replay event or route setting exposes this fault.
impl Session<'_> {
    pub(crate) fn offset_service_stop(&mut self, id: &str, error_mm: i32) {
        self.simulation.offset_service_stop(id, error_mm);
    }

    // Test only, after the MS47 grant. Keep the 360 mm/tick ceiling,
    // route, service acceleration and original destination margin.
    pub(crate) fn study_exit_braking(&mut self, id: &str, rate: u32) {
        assert!((30..=69).contains(&rate));
        self.simulation.restrict_signal_speed(id, 360, rate);
    }

    // Phase 6B, immediately before the recorded zero demand. The virtual
    // station would otherwise clip a weak brake to the exact service stop.
    // Inject only the excess coasting distance as a stopping fault. Never
    // move the booked berth, the end of authority or the release check.
    pub(crate) fn study_final_brake(&mut self, id: &str, rate: u32) {
        assert!((61..=73).contains(&rate));
        let train = self.simulation.control_observation(id).unwrap();
        assert!(train.route_locked && train.position_reconciled);
        let speed = train.observation.speed_mm_per_tick;
        let coast = |b| distance_to_stop(speed.saturating_sub(b), b);
        let excess = coast(rate).saturating_sub(coast(69));
        assert!(excess <= 87);
        if excess > 0 {
            self.offset_service_stop(id, i32::try_from(excess).unwrap());
        }
        // No automatic restart after a short stop, even with a clear link.
        self.simulation.restrict_signal_speed(id, 0, rate);
    }

    // Phase 6C. Vary only the station response. Keep the existing service
    // stop as well as the booked berth. Zero latches the final stop demand.
    pub(crate) fn study_brake_response(&mut self, id: &str, rate: u32, stop: bool) {
        assert!((61..=73).contains(&rate));
        let train = self.simulation.control_observation(id).unwrap();
        assert!(train.route_locked && train.position_reconciled);
        let limit = if stop { 0 } else { 360 };
        self.simulation.restrict_signal_speed(id, limit, rate);
    }

    // Phase 6D. Under-deliver one accepted speed request at the virtual
    // station. The recorded command and both stopping limits stay intact.
    pub(crate) fn study_transfer_loss(&mut self, id: &str, demand: u32) {
        let train = self.simulation.control_observation(id).unwrap();
        assert!(train.route_locked && train.position_reconciled);
        assert!(matches!(demand, 174 | 110 | 53));
        assert_eq!(train.requested_speed_mm_per_tick, demand);
        self.simulation
            .set_handover_speed(id, demand - 1)
            .expect("lower transfer speed within the existing authority");
    }
}

fn automatic() -> HandoverScenario {
    let pilot = Some(MaryportPilot::Automatic);
    let mut plan = with_maryport_plan(1, None, pilot, LiveFeatures::default(), true, |live| {
        Ok(live.report().scenario)
    })
    .unwrap();
    // Check the entry first so the corresponding diagnostic is independent
    // of the order in which other heads are registered by the timetable.
    let signals = &mut plan.route_signals;
    let entry = signals.iter().position(|s| s.id == ENTRY).unwrap();
    signals.swap(0, entry);
    plan
}

fn signal<'a>(plan: &'a mut HandoverScenario, id: &str) -> &'a mut RouteSignalConfig {
    plan.route_signals.iter_mut().find(|s| s.id == id).unwrap()
}

fn stop(plan: &mut HandoverScenario, distance: u32) {
    signal(plan, ENTRY).running = Some(RunningHead::Approach {
        home: HOME.into(),
        prefix: "down-approach".into(),
        stop_distance_mm: distance,
    });
}

// Isolate the running-head checks from the general route-signal validator,
// which can reject damaged adjacent blocks before the links are examined.
fn reject(expected: &str, change: impl FnOnce(&mut HandoverScenario)) {
    let mut plan = automatic();
    change(&mut plan);
    let result = with_wagon_simulation(
        &plan.handover,
        &plan.locomotives,
        plan.wagon.as_ref(),
        |simulation| validate(&plan, &simulation),
    )
    .unwrap();
    assert_eq!(result.unwrap_err(), expected);
}

#[test]
fn the_entry_and_home_must_belong_to_the_same_train_and_route() {
    let missing = "Missing next signal ms48 for down-lift-out";
    reject(missing, |s| s.route_signals.retain(|h| h.id != HOME));
    reject(missing, |s| {
        signal(s, HOME).locomotive = "passenger".into();
    });
    reject(missing, |s| {
        signal(s, HOME).running = None;
    });
    reject("Missing running route absent", |s| {
        signal(s, ENTRY).route = "absent".into();
    });
    let invalid = "Invalid entry to ms48";
    reject(invalid, |s| {
        signal(s, HOME).route = "down-through".into();
    });
    reject(invalid, |s| {
        signal(s, HOME).running = Some(RunningHead::Starter);
    });
    reject(invalid, |s| {
        signal(s, ENTRY).approach_block = "down-east".into();
    });
    reject(invalid, |s| {
        signal(s, HOME).approach_block = "down-north".into();
    });
    reject("ms48 must read up to ms47", |s| {
        signal(s, "ms47").approach_block = "down-west".into();
    });
}

#[test]
fn the_approach_must_match_the_fixed_joins_before_the_home() {
    reject("Missing running route down-approach", |s| {
        s.handover.routes.retain(|r| r.id != "down-approach");
    });
    reject("Unsafe approach to ms48", |s| {
        let approach = s
            .handover
            .routes
            .iter_mut()
            .find(|r| r.id == "down-approach")
            .unwrap();
        approach.blocks.pop();
    });
    reject("Unsafe approach to ms48", |s| {
        // Keep the same block sequence but replace a fixed join by a
        // turnout. An entry independent of the points can no longer apply.
        let track = &mut s.handover;
        let index = track
            .joins
            .iter()
            .position(|join| join.ends[0].block == "down-north")
            .unwrap();
        let [approach, normal] = track.joins.remove(index).ends;
        let reverse = TrackEndpoint {
            block: "spur".into(),
            end: BlockEnd::A,
        };
        let mut spur = track.blocks[0].clone();
        spur.id = reverse.block.clone();
        track.blocks.push(spur);
        track.points.push(ShuntingPoint {
            id: "branch".into(),
            approach,
            normal,
            reverse,
        });
    });
}

#[test]
fn an_approach_stop_needs_tail_clearance_braking_room_and_a_margin_to_the_post() {
    for distance in [1175, 3000, 3199] {
        let mut plan = automatic();
        stop(&mut plan, distance);
        with_session(&plan, |_| Ok(())).unwrap();
    }
    let unsafe_stop = "Unsafe approach to ms48";
    for distance in [0, 1174, 3200, 3201] {
        reject(unsafe_stop, |s| stop(s, distance));
    }
    reject(unsafe_stop, |s| {
        signal(s, HOME).post_distance_mm = None;
    });
    reject(unsafe_stop, |s| {
        // Thirty ticks at 300, 290, ... 10 mm require 4,650 mm.
        for id in [ENTRY, HOME] {
            signal(s, id).braking_mm_per_tick_squared = 10;
        }
    });
    reject(unsafe_stop, |s| {
        signal(s, ENTRY).approach_speed_mm_per_tick = 361;
    });
    reject(unsafe_stop, |s| {
        signal(s, HOME).braking_mm_per_tick_squared = 119;
    });
}

#[test]
fn a_changed_consist_or_motion_model_needs_a_new_approach_proof() {
    let invalid = "Unsafe approach to ms48";
    reject(invalid, |s| {
        s.wagon.as_mut().unwrap().locomotive = "passenger-down".into();
    });
    reject(invalid, |s| {
        let down = s.locomotives.iter_mut().find(|t| t.id == "passenger-down");
        down.unwrap().motion_profile = Some(MotionProfile {
            acceleration_mm_per_tick_squared: 100,
            braking_mm_per_tick_squared: 120,
            approach: BrakingApproach {
                route: "down-approach".into(),
                detector_block: "down-east".into(),
                observation_window_mm: 600,
            },
        });
    });
    reject(invalid, |s| {
        let down = s.locomotives.iter_mut().find(|t| t.id == "passenger-down");
        down.unwrap().traction_profile = Some(TractionProfile {
            locomotive_mass_kg: 80000,
            consist_mass_kg: 120000,
            tractive_effort_n: 52000,
            service_brake_force_n: 30000,
            adhesion_permille: 110,
            sanded_adhesion_permille: None,
            grades: vec![],
            distributed_power: None,
        });
    });
}

#[test]
fn reject_uncontained_staging_and_a_starter_beyond_a_junction() {
    use crate::shunting::ServiceMotion;
    let mut plan = automatic();
    for margin in [128, 135, u32::MAX] {
        signal(&mut plan, "ms47").service = Some(ServiceMotion::new(60, margin));
        assert!(
            with_session(&plan, |_| Ok(()))
                .unwrap_err()
                .contains("Insufficient tail clearance")
        );
    }
    signal(&mut plan, "ms47").service = Some(ServiceMotion::new(60, 127));
    with_session(&plan, |_| Ok(())).unwrap();
    for id in [HOME, "goods-exit"] {
        let mut plan = automatic();
        signal(&mut plan, id).service = Some(ServiceMotion::new(60, 135));
        if id == "goods-exit" {
            signal(&mut plan, id).running = Some(RunningHead::Starter);
        }
        assert!(
            with_session(&plan, |_| Ok(()))
                .unwrap_err()
                .contains("Invalid staging margin")
        );
    }
    reject("ms48 must read up to ms47", |s| {
        signal(s, "ms47").route = "down-through".into();
    });
    reject("ms48 must read up to ms47", |s| {
        signal(s, "ms47").post_distance_mm = None;
    });
}
