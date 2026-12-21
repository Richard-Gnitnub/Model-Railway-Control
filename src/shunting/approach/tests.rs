use super::*;
use crate::{
    Block,
    passing_loop::{PointPosition, RouteLock},
    shunting::{
        BlockEnd, BrakingApproach, MotionProfile, ParkedWagon, ShuntingJoin, ShuntingLocomotive,
        ShuntingPoint, ShuntingRoute, ShuntingTrack, TrackEndpoint, WagonConfig, WagonPickup,
        with_wagon_simulation,
    },
};

// Inject a signed error into the braking target after authority. Keep the
// original booked berth for the independent arrival and release decision.
impl Simulation<'_> {
    pub(crate) fn offset_service_stop(&mut self, id: &str, error_mm: i32) {
        let movement = self.signalled_movement(id);
        let booked = movement.berth_mm();
        assert_eq!(movement.service_stop_mm, Some(booked));
        let target = booked.checked_add_signed(i64::from(error_mm)).unwrap();
        assert!(target > movement.station.position_mm && target <= movement.endpoint());
        movement.service_stop_mm = Some(target);
    }
}

fn request(route: &str) -> RouteRequest {
    RouteRequest {
        locomotive: "train".into(),
        route: route.into(),
    }
}

enum Traffic {
    Clear,
    Occupied,
    Profiled,
}

// The leading end starts at 1,000. The span ends at 1,900, the holding
// block at 3,900 and the main berth at 4,900. A short spur cannot fit
// the train. Both branches require a point beyond the first authority.
fn trial(traffic: Traffic, run: impl FnOnce(Simulation<'_>)) {
    let end = |id: &str, end| TrackEndpoint {
        block: id.into(),
        end,
    };
    let route = |id: &str, blocks: &[&str]| ShuntingRoute {
        id: id.into(),
        blocks: blocks.iter().copied().map(String::from).collect(),
    };
    let track = ShuntingTrack {
        blocks: [
            ("start", 1000),
            ("span", 900),
            ("hold", 2000),
            ("berth", 1000),
            ("spur", 400),
        ]
        .into_iter()
        .map(|(id, length_mm)| Block {
            id: id.into(),
            length_mm,
            speed_limit_mm_per_tick: 300,
        })
        .collect(),
        joins: [("start", "span"), ("span", "hold")]
            .map(|(a, b)| ShuntingJoin {
                ends: [end(a, BlockEnd::B), end(b, BlockEnd::A)],
            })
            .into(),
        points: vec![ShuntingPoint {
            id: "fork".into(),
            approach: end("hold", BlockEnd::B),
            normal: end("spur", BlockEnd::A),
            reverse: end("berth", BlockEnd::A),
        }],
        routes: vec![
            route("first", &["start", "span", "hold"]),
            route("full", &["start", "span", "hold", "berth"]),
            route("short", &["start", "span", "hold", "spur"]),
            route("back", &["berth", "hold", "span", "start"]),
        ],
    };
    let mut trains = vec![ShuntingLocomotive {
        id: "train".into(),
        start_block: "start".into(),
        start_facing: BlockEnd::B,
        length_mm: 600,
        cruise_speed_mm_per_tick: 300,
        motion_profile: matches!(traffic, Traffic::Profiled).then(|| MotionProfile {
            acceleration_mm_per_tick_squared: 80,
            braking_mm_per_tick_squared: 120,
            approach: BrakingApproach {
                route: "full".into(),
                detector_block: "hold".into(),
                observation_window_mm: 600,
            },
        }),
        traction_profile: None,
    }];
    if matches!(traffic, Traffic::Occupied) {
        trains.push(ShuntingLocomotive {
            id: "other".into(),
            start_block: "berth".into(),
            ..trains[0].clone()
        });
    }
    let wagon = WagonConfig {
        id: "wagon".into(),
        locomotive: "train".into(),
        length_mm: 80,
        set_out_block: "berth".into(),
    };
    with_wagon_simulation(&track, &trains, Some(&wagon), |mut sim| {
        sim.reserve(&request("first")).unwrap();
        sim.restrict_signal_speed("train", 300, 120);
        sim.set_approach_stop("train", 3400);
        run(sim);
    })
    .unwrap();
}

#[test]
fn moving_extension_keeps_the_entire_train_locked_until_berth_standstill() {
    trial(Traffic::Clear, |mut sim| {
        for _ in 0..4 {
            sim.advance_tick();
        }
        let before = sim.state();
        assert_eq!(before.occupancy["span"].as_deref(), Some("train"));
        assert_eq!(before.occupancy["hold"].as_deref(), Some("train"));
        assert_eq!(before.locks.len(), 3);
        sim.extend_approach(&request("full"), "first").unwrap();
        sim.brake_at_destination("train");
        let extended = sim.state();
        assert_eq!(extended.occupancy, before.occupancy);
        assert_eq!(extended.locomotives[0].position_mm, 300);
        assert_eq!(extended.locomotives[0].speed_mm_per_tick, 300);
        assert_eq!(extended.points["fork"], PointPosition::Reverse);
        assert_eq!(extended.locks.len(), 5);
        // An extension cannot itself be treated as a plain approach.
        assert_eq!(
            sim.extend_approach(&request("full"), "full"),
            Err(ShuntingResult::WrongOrigin)
        );
        for lock in extended.locks.values() {
            assert_eq!(lock.locomotive, "train");
            assert_eq!(lock.route, "full");
        }
        // 2,700 mm remaining. Eight full ticks, then 210 + 90 mm.
        for speed in [300, 300, 300, 300, 300, 300, 300, 300, 210, 90] {
            sim.advance_tick();
            assert_eq!(sim.trains[0].speed_mm_per_tick, speed);
            assert_eq!(sim.locks, extended.locks);
        }
        assert_eq!(sim.trains[0].position_mm, 1000);
        sim.advance_tick();
        assert_eq!(sim.trains[0].speed_mm_per_tick, 0);
        assert!(sim.locks.is_empty());
    });
}

#[test]
fn a_short_stop_keeps_the_approach_locked_until_a_new_authority() {
    trial(Traffic::Clear, |mut sim| {
        // A destination braking command alone must never lift this limit.
        sim.brake_at_destination("train");
        let locks = sim.locks.clone();
        for speed in [300, 300, 300, 300, 300, 300, 300, 210, 90, 0, 0] {
            sim.advance_tick();
            assert_eq!(sim.trains[0].speed_mm_per_tick, speed);
            assert_eq!(sim.locks, locks);
        }
        assert_eq!(sim.trains[0].position_mm, 1500);
        assert_eq!(sim.signal_speed_limit("train"), Some(0));
        assert!(sim.set_handover_speed("train", 1).is_none());
        sim.extend_approach(&request("full"), "first").unwrap();
        sim.brake_at_destination("train");
        sim.advance_tick();
        assert_eq!(sim.trains[0].position_mm, 1500);
        sim.set_handover_speed("train", 300).unwrap();
        sim.advance_tick();
        assert_eq!(sim.trains[0].position_mm, 1800);
    });
}

#[test]
fn a_damaged_prefix_or_blocked_extension_cannot_take_any_locks() {
    let refuse = |sim: &mut Simulation<'_>, route, expected| {
        let before = sim.state();
        assert_eq!(sim.extend_approach(&request(route), "first"), Err(expected));
        assert_eq!(sim.state(), before);
    };
    trial(Traffic::Occupied, |mut sim| {
        refuse(&mut sim, "full", ShuntingResult::BlockOccupied);
        for _ in 0..12 {
            sim.advance_tick();
        }
        assert_eq!(sim.trains[0].position_mm, 1500);
        assert_eq!(sim.locks.len(), 3);
    });
    trial(Traffic::Clear, |mut sim| {
        assert_eq!(
            sim.extend_approach(&request("full"), "back"),
            Err(ShuntingResult::WrongOrigin)
        );
        refuse(&mut sim, "first", ShuntingResult::WrongOrigin);
        refuse(&mut sim, "back", ShuntingResult::WrongOrigin);
        refuse(&mut sim, "short", ShuntingResult::DestinationTooShort);
        let lock = RouteLock {
            locomotive: "other".into(),
            route: "back".into(),
        };
        sim.locks.insert("point:fork".into(), lock.clone());
        refuse(&mut sim, "full", ShuntingResult::RouteConflict);
        sim.locks.remove("point:fork");
        sim.trains[0].position_mm -= 1;
        refuse(&mut sim, "full", ShuntingResult::RouteConflict);
        sim.trains[0].position_mm += 1;
        sim.locks.insert("block:span".into(), lock);
        refuse(&mut sim, "full", ShuntingResult::RouteConflict);
        sim.locks.remove("block:span");
        refuse(&mut sim, "full", ShuntingResult::RouteConflict);
    });
}

#[test]
fn a_nearer_detector_hold_still_protects_the_boundary() {
    trial(Traffic::Clear, |mut sim| {
        for _ in 0..8 {
            sim.advance_movements(true, &[], Some("hold"));
        }
        assert_eq!(sim.trains[0].block.id, "span");
        assert_eq!(sim.trains[0].position_mm, 899);
        assert_eq!(sim.trains[0].speed_mm_per_tick, 0);
        assert_eq!(sim.locks.len(), 3);
    });
}

#[test]
fn an_extension_requires_a_valid_stopping_plan_and_a_compatible_speed() {
    trial(Traffic::Clear, |mut sim| {
        let held = |sim: &mut Simulation<'_>| {
            let before = sim.state();
            assert_eq!(
                sim.extend_approach(&request("full"), "first"),
                Err(ShuntingResult::SignalHeld)
            );
            assert_eq!(sim.state(), before);
        };

        // A missing plan, a destination stop, or a limit behind the train
        // cannot establish that this movement is waiting at the junction.
        sim.signalled_movement("train").service_stop_mm = None;
        held(&mut sim);
        sim.brake_at_destination("train");
        held(&mut sim);
        sim.signalled_movement("train").service_stop_mm = Some(999);
        held(&mut sim);
        sim.set_approach_stop("train", 3400);

        // Check actual speed, pending demand and the route limit separately.
        sim.trains[0].speed_mm_per_tick = 301;
        held(&mut sim);
        sim.trains[0].speed_mm_per_tick = 0;
        sim.restrict_signal_speed("train", 200, 120);
        held(&mut sim);
        sim.signalled_movement("train").speed_limit_mm_per_tick = 301;
        held(&mut sim);
        sim.restrict_signal_speed("train", 300, 120);
        sim.signalled_movement("train").signal_braking = None;
        held(&mut sim);
    });
}

#[test]
fn an_extension_cannot_substitute_for_wagon_or_profile_authority() {
    let busy = |sim: &mut Simulation<'_>| {
        assert_eq!(
            sim.extend_approach(&request("full"), "first"),
            Err(ShuntingResult::LocomotiveBusy)
        );
    };
    trial(Traffic::Profiled, |mut sim| busy(&mut sim));
    trial(Traffic::Clear, |mut sim| {
        sim.signalled_movement("train").train_separated = true;
        busy(&mut sim);
        assert!(sim.set_handover_speed("train", 1).is_none());
        sim.signalled_movement("train").train_separated = false;
        sim.signalled_movement("train").pickup = Some(WagonPickup {
            stop_mm: 1500,
            stop_progress_mm: 3400,
            coupled: false,
        });
        busy(&mut sim);
        sim.signalled_movement("train").pickup = None;
        // A parked wagon occupies the destination even without a route lock.
        sim.trains[0].length_mm = 600;
        sim.wagon.as_mut().unwrap().parked = Some(ParkedWagon {
            start_mm: 920,
            end_mm: 1000,
        });
        assert_eq!(sim.occupant("berth"), Some("wagon"));
        assert_eq!(
            sim.extend_approach(&request("full"), "first"),
            Err(ShuntingResult::BlockOccupied)
        );
        assert_eq!(sim.locks.len(), 3);
    });
}
