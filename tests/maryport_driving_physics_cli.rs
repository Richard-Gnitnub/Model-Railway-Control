use std::{
    io::Write,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

use model_railway_control::{
    handover::{
        HandoverState, Outcome, Owner, RouteSignalObservation, RouteSignalProof, SignalAspect,
    },
    maryport_live::{
        CabRequest, LiveSnapshot, LiveStatus, MaryportLive, MaryportPilot, OperatingSessionReport,
        PhysicsPreset, with_maryport_live_pilot,
    },
    shunting::{BlockEnd, ShuntingObservation},
    timetable::MovementStatus,
};

const RUN_ID: u64 = 28;
const CAB: &str = "traction-desk";
const PASSENGER: &str = "passenger";
const GRADE: &str = "up-east";
const LIFT_OUT: &str = "up-ne-liftout";
const SIGNAL: &str = "up-lift-out";
const PROTECTED_DEMAND: u8 = 63;

fn passenger(state: &HandoverState) -> &ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == PASSENGER)
        .expect("passenger on the Maryport roster")
}

fn signal(state: &HandoverState) -> &RouteSignalObservation {
    state
        .route_signals
        .iter()
        .find(|signal| signal.id == SIGNAL)
        .expect("configured Up lift-out signal")
}

fn start(live: &mut MaryportLive<'_, '_>, clock: Instant, drill: bool) -> Result<(), String> {
    let request = if drill {
        CabRequest::StartDrill {
            run_id: RUN_ID,
            client: CAB.into(),
        }
    } else {
        CabRequest::Start {
            run_id: RUN_ID,
            client: CAB.into(),
        }
    };
    assert_eq!(live.command(request, clock)?, Outcome::Applied);
    Ok(())
}

fn tick_until(
    live: &mut MaryportLive<'_, '_>,
    clock: &mut Instant,
    mut predicate: impl FnMut(&LiveSnapshot) -> bool,
) -> LiveSnapshot {
    for _ in 0..900 {
        let current = live.snapshot();
        if predicate(&current) {
            return current;
        }
        assert_ne!(current.status, LiveStatus::Complete, "condition missed");
        let lease = &current.state.leases[PASSENGER];
        if lease.owner == Owner::Manual && current.state.railway.tick.is_multiple_of(30) {
            assert_eq!(
                live.command(
                    CabRequest::Heartbeat {
                        run_id: RUN_ID,
                        client: CAB.into(),
                        epoch: lease.epoch,
                    },
                    *clock,
                ),
                Ok(Outcome::Applied),
            );
        }
        *clock += Duration::from_millis(100);
        live.tick(*clock);
    }
    let current = live.snapshot();
    panic!(
        "condition missed after tick {}: {:?}",
        current.state.railway.tick,
        passenger(&current.state),
    );
}

fn acquire(live: &mut MaryportLive<'_, '_>, clock: Instant) -> Result<u64, String> {
    let before = live.snapshot().state;
    assert!(passenger(&before).speed_mm_per_tick > 0);
    assert_eq!(
        live.command(
            CabRequest::Acquire {
                run_id: RUN_ID,
                client: CAB.into(),
            },
            clock,
        )?,
        Outcome::Acquired,
    );
    let after = live.snapshot().state;
    assert_eq!(before.railway, after.railway);
    assert_eq!(after.leases[PASSENGER].owner, Owner::Manual);
    assert_eq!(after.leases["shunter"].owner, Owner::Automation);
    Ok(after.leases[PASSENGER].epoch)
}

fn speed(
    live: &mut MaryportLive<'_, '_>,
    clock: Instant,
    epoch: u64,
    speed_step: u8,
) -> Result<Outcome, String> {
    live.command(
        CabRequest::Speed {
            run_id: RUN_ID,
            client: CAB.into(),
            epoch,
            speed_step,
        },
        clock,
    )
}

fn sand(
    live: &mut MaryportLive<'_, '_>,
    clock: Instant,
    epoch: u64,
    enabled: bool,
) -> Result<Outcome, String> {
    live.command(
        CabRequest::Sand {
            run_id: RUN_ID,
            client: CAB.into(),
            epoch,
            enabled,
        },
        clock,
    )
}

fn release(live: &mut MaryportLive<'_, '_>, clock: Instant, epoch: u64) -> Result<(), String> {
    assert_eq!(
        live.command(
            CabRequest::Release {
                run_id: RUN_ID,
                client: CAB.into(),
                epoch,
            },
            clock,
        )?,
        Outcome::Released,
    );
    assert_eq!(
        live.snapshot().state.leases[PASSENGER].owner,
        Owner::Automation
    );
    Ok(())
}

fn enter_grade(live: &mut MaryportLive<'_, '_>, clock: &mut Instant) -> LiveSnapshot {
    tick_until(live, clock, |snapshot| {
        let train = passenger(&snapshot.state);
        train.block == GRADE
            && train.facing == BlockEnd::A
            && train.position_mm >= 1_800
            && train.speed_mm_per_tick == 300
    })
}

fn standstill(live: &mut MaryportLive<'_, '_>, clock: &mut Instant) -> LiveSnapshot {
    tick_until(live, clock, |snapshot| {
        passenger(&snapshot.state).speed_mm_per_tick == 0
            && snapshot.state.leases[PASSENGER].requested_speed_mm_per_tick == 0
    })
}

fn finish(live: &mut MaryportLive<'_, '_>, clock: &mut Instant) -> OperatingSessionReport {
    let finished = tick_until(live, clock, |snapshot| {
        snapshot.status == LiveStatus::Complete
    });
    assert!(finished.state.railway.locks.is_empty());
    let report = live.operating_session_report().expect("physics recording");
    assert_eq!(report.operating_session.movements.len(), 9);
    assert!(
        report
            .operating_session
            .movements
            .iter()
            .all(|movement| movement.status == MovementStatus::Completed)
    );
    report
}

fn replay(bytes: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_model-railway-control"))
        .args(["replay", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start CLI replay");
    child
        .stdin
        .take()
        .expect("replay input")
        .write_all(bytes)
        .expect("send recording");
    child.wait_with_output().expect("collect CLI replay")
}

fn assert_replay(report: &OperatingSessionReport) {
    let expected = serde_json::to_string_pretty(report).unwrap() + "\n";
    let replayed = replay(expected.as_bytes());
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, expected.as_bytes());
}

#[derive(Debug)]
struct Trial {
    mass_kg: u32,
    grade_permille: i32,
    acceleration: u32,
    brake_distance_mm: u32,
}

fn measure_load(preset: PhysicsPreset) -> (Trial, OperatingSessionReport) {
    with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::DrivingPhysics(preset)),
        |live| {
            let mut clock = Instant::now();
            start(live, clock, false)?;
            let on_grade = enter_grade(live, &mut clock);
            let before_braking = passenger(&on_grade.state);
            assert_eq!(before_braking.speed_mm_per_tick, 300);
            let epoch = acquire(live, clock)?;
            assert_eq!(speed(live, clock, epoch, 0)?, Outcome::Applied);
            let stopped = standstill(live, &mut clock);
            let stopped_train = passenger(&stopped.state);
            assert_eq!(stopped_train.block, GRADE);
            assert_eq!(stopped_train.facing, BlockEnd::A);
            assert!(stopped_train.position_mm > 0);
            let brake_distance_mm = before_braking.position_mm - stopped_train.position_mm;
            assert!(brake_distance_mm > 0);
            let recorded_stop = stopped.physics_stop.expect("recorded service stop");
            assert!(recorded_stop.verified);
            assert_eq!(recorded_stop.distance_mm, u64::from(brake_distance_mm));

            assert_eq!(
                speed(live, clock, epoch, PROTECTED_DEMAND)?,
                Outcome::Applied
            );
            clock += Duration::from_millis(100);
            live.tick(clock);
            let restarted = live.snapshot();
            let train = passenger(&restarted.state);
            let traction = train.traction.as_ref().expect("live traction telemetry");
            assert_eq!(train.block, GRADE);
            assert_eq!(traction.grade_block, GRADE);
            assert_ne!(traction.grade_permille, 0);
            assert!(!traction.wheel_slip);
            assert_eq!(
                restarted.state.leases[PASSENGER].requested_speed_mm_per_tick,
                300
            );
            assert!(train.speed_mm_per_tick > 0 && train.speed_mm_per_tick < 300);
            assert_eq!(
                traction.acceleration_mm_per_tick_squared,
                i64::from(train.speed_mm_per_tick),
            );
            let measured = Trial {
                mass_kg: traction.consist_mass_kg,
                grade_permille: traction.grade_permille,
                acceleration: train.speed_mm_per_tick,
                brake_distance_mm,
            };
            tick_until(live, &mut clock, |snapshot| {
                let train = passenger(&snapshot.state);
                train.speed_mm_per_tick
                    == snapshot.state.leases[PASSENGER].requested_speed_mm_per_tick
            });
            release(live, clock, epoch)?;
            Ok((measured, finish(live, &mut clock)))
        },
    )
    .expect("complete the controlled mass comparison")
}

#[test]
fn light_and_heavy_consists_accelerate_and_stop_differently_on_the_same_grade() {
    let (light, light_report) = measure_load(PhysicsPreset::Light);
    let (heavy, heavy_report) = measure_load(PhysicsPreset::Heavy);
    assert!(light.mass_kg < heavy.mass_kg);
    assert_eq!(light.grade_permille, heavy.grade_permille);
    assert!(
        light.acceleration > heavy.acceleration,
        "{light:?} {heavy:?}"
    );
    assert!(
        light.brake_distance_mm < heavy.brake_distance_mm,
        "{light:?} {heavy:?}"
    );
    assert_replay(&light_report);
    assert_replay(&heavy_report);
}

#[test]
fn wet_rail_slips_under_demand_and_lower_demand_or_sanding_restores_grip() {
    let report = with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::DrivingPhysics(PhysicsPreset::LowAdhesion)),
        |live| {
            let mut clock = Instant::now();
            start(live, clock, false)?;
            enter_grade(live, &mut clock);
            assert_ne!(sand(live, clock, 0, true)?, Outcome::Applied);
            let epoch = acquire(live, clock)?;
            assert_eq!(speed(live, clock, epoch, 0)?, Outcome::Applied);
            standstill(live, &mut clock);

            assert_eq!(
                speed(live, clock, epoch, PROTECTED_DEMAND)?,
                Outcome::Applied
            );
            clock += Duration::from_millis(100);
            live.tick(clock);
            let slip = live.snapshot();
            let slipped = passenger(&slip.state);
            let wet = slipped.traction.as_ref().expect("wet rail traction");
            assert_eq!(slipped.block, GRADE);
            assert!(wet.sanding_supported);
            assert!(wet.wheel_slip);
            assert!(!wet.sanding);
            assert!(wet.applied_tractive_effort_n < wet.requested_tractive_effort_n);

            assert_eq!(speed(live, clock, epoch, 0)?, Outcome::Applied);
            standstill(live, &mut clock);
            assert_eq!(speed(live, clock, epoch, 30)?, Outcome::Applied);
            clock += Duration::from_millis(100);
            live.tick(clock);
            let reduced = live.snapshot();
            let reduced_train = passenger(&reduced.state);
            let low = reduced_train.traction.as_ref().expect("reduced wet demand");
            assert_eq!(reduced_train.block, GRADE);
            assert!(reduced_train.speed_mm_per_tick > 0);
            assert!(low.requested_tractive_effort_n < wet.requested_tractive_effort_n);
            assert_eq!(
                low.applied_tractive_effort_n,
                low.requested_tractive_effort_n
            );
            assert!(!low.wheel_slip);
            assert!(!low.sanding);

            assert_eq!(speed(live, clock, epoch, 0)?, Outcome::Applied);
            standstill(live, &mut clock);
            assert_ne!(sand(live, clock, epoch + 1, true)?, Outcome::Applied);
            assert_eq!(sand(live, clock, epoch, true)?, Outcome::Applied);
            assert_eq!(
                speed(live, clock, epoch, PROTECTED_DEMAND)?,
                Outcome::Applied
            );
            clock += Duration::from_millis(100);
            live.tick(clock);
            let applied = live.snapshot();
            let applied_train = passenger(&applied.state);
            let dry_grip = applied_train.traction.as_ref().expect("sanded wet rail");
            assert_eq!(applied_train.block, GRADE);
            assert!(dry_grip.sanding);
            assert!(!dry_grip.wheel_slip);
            assert_eq!(
                dry_grip.requested_tractive_effort_n,
                wet.requested_tractive_effort_n
            );
            assert_eq!(
                dry_grip.applied_tractive_effort_n,
                dry_grip.requested_tractive_effort_n
            );
            assert!(dry_grip.applied_tractive_effort_n > wet.applied_tractive_effort_n);

            assert_eq!(speed(live, clock, epoch, 0)?, Outcome::Applied);
            standstill(live, &mut clock);
            assert_eq!(sand(live, clock, epoch, false)?, Outcome::Applied);
            release(live, clock, epoch)?;
            Ok(finish(live, &mut clock))
        },
    )
    .expect("complete the low-adhesion timetable");
    assert_replay(&report);

    let mut forged = serde_json::to_value(&report).unwrap();
    let slip = forged["handover"]["steps"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find_map(|step| {
            step["state"]["railway"]["locomotives"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|train| train["id"] == PASSENGER && train["traction"]["wheel_slip"] == true)
        })
        .expect("recorded wheel slip");
    slip["traction"]["wheel_slip"] = false.into();
    let replayed = replay(&serde_json::to_vec(&forged).unwrap());
    assert!(!replayed.status.success(), "forged grip accepted");
    assert!(replayed.stdout.is_empty());
}

fn locked_resources(
    state: &HandoverState,
) -> std::collections::BTreeMap<String, model_railway_control::passing_loop::RouteLock> {
    state
        .railway
        .locks
        .iter()
        .filter(|(_, lock)| lock.locomotive == PASSENGER)
        .map(|(resource, lock)| (resource.clone(), lock.clone()))
        .collect()
}

fn verify_braking_at_danger(manual: bool) -> OperatingSessionReport {
    with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::DrivingPhysics(PhysicsPreset::Heavy)),
        |live| {
            let mut clock = Instant::now();
            start(live, clock, true)?;
            let epoch = if manual {
                enter_grade(live, &mut clock);
                let epoch = acquire(live, clock)?;
                assert_eq!(
                    speed(live, clock, epoch, PROTECTED_DEMAND)?,
                    Outcome::Applied
                );
                Some(epoch)
            } else {
                None
            };
            let lost = tick_until(live, &mut clock, |snapshot| {
                signal(&snapshot.state).proof == RouteSignalProof::FeedbackLost
            });
            let speed_at_loss = passenger(&lost.state).speed_mm_per_tick;
            assert!(speed_at_loss > 0);
            assert_eq!(passenger(&lost.state).block, GRADE);
            assert_eq!(
                lost.state.leases[PASSENGER].owner,
                if manual {
                    Owner::Manual
                } else {
                    Owner::Automation
                },
            );
            let held = locked_resources(&lost.state);
            assert!(held.contains_key("block:up-ne-liftout"));
            assert!(held.contains_key("point:xo2-up"));
            if let Some(epoch) = epoch {
                assert_eq!(
                    speed(live, clock, epoch, PROTECTED_DEMAND)?,
                    Outcome::NoAuthority
                );
            }
            assert_ne!(
                live.command(
                    CabRequest::RestoreSignalProof {
                        run_id: RUN_ID,
                        client: CAB.into(),
                    },
                    clock,
                )?,
                Outcome::Applied,
            );
            let mut previous_speed = speed_at_loss;
            let stopped = tick_until(live, &mut clock, |snapshot| {
                let state = &snapshot.state;
                let train = passenger(state);
                assert_eq!(train.block, GRADE);
                assert_eq!(train.facing, BlockEnd::A);
                assert!(train.position_mm > 0, "passenger reached the red boundary");
                assert_eq!(state.railway.occupancy[LIFT_OUT], None);
                assert_eq!(signal(state).aspect, SignalAspect::Red);
                assert!(signal(state).holds_movement);
                assert_eq!(
                    locked_resources(state),
                    held,
                    "route changed during braking"
                );
                assert!(train.speed_mm_per_tick <= previous_speed);
                previous_speed = train.speed_mm_per_tick;
                previous_speed == 0 && state.leases[PASSENGER].requested_speed_mm_per_tick == 0
            });
            let stopping_distance =
                passenger(&lost.state).position_mm - passenger(&stopped.state).position_mm;
            assert!(
                stopping_distance > 0,
                "service brake stopped without advancing"
            );
            let recorded_stop = stopped.physics_stop.expect("recorded signal stop");
            assert!(recorded_stop.verified);
            assert_eq!(recorded_stop.distance_mm, u64::from(stopping_distance));
            assert_eq!(
                live.command(
                    CabRequest::RestoreSignalProof {
                        run_id: RUN_ID,
                        client: CAB.into(),
                    },
                    clock,
                )?,
                Outcome::Applied,
            );
            let awaiting_ack = live.snapshot().state;
            assert_eq!(signal(&awaiting_ack).aspect, SignalAspect::Red);
            assert_eq!(locked_resources(&awaiting_ack), held);
            assert_eq!(
                live.command(
                    CabRequest::AcknowledgeSignalProof {
                        run_id: RUN_ID,
                        client: CAB.into(),
                    },
                    clock,
                )?,
                Outcome::Applied,
            );
            if let Some(epoch) = epoch {
                release(live, clock, epoch)?;
            }
            tick_until(live, &mut clock, |snapshot| {
                let state = &snapshot.state;
                if state.railway.occupancy[LIFT_OUT].as_deref() == Some(PASSENGER) {
                    assert_eq!(signal(state).aspect, SignalAspect::Red);
                    assert_eq!(locked_resources(state), held);
                    true
                } else {
                    false
                }
            });
            Ok(finish(live, &mut clock))
        },
    )
    .expect("recover the passenger route after physics braking")
}

#[test]
fn red_signal_enforces_the_stop_with_automatic_and_manual_authority() {
    assert_replay(&verify_braking_at_danger(false));
    assert_replay(&verify_braking_at_danger(true));
}
