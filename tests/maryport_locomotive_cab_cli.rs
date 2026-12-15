use std::{
    io::Write,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

use model_railway_control::{
    handover::{
        HandoverEvent, HandoverState, Outcome, Owner, RouteSignalObservation, RouteSignalProof,
        SignalAspect,
    },
    maryport_live::{
        CabKind, CabRequest, CabReverser, LiveFeatures, LiveSnapshot, LiveStatus, MaryportLive,
        MaryportPilot, OperatingSessionReport, with_maryport_live_features,
        with_maryport_live_pilot,
    },
    passing_loop::RouteLock,
    shunting::{BlockEnd, CabDriveDemand, CabForceObservation, ShuntingObservation},
    timetable::MovementStatus,
    withrottle::ThrottleSession,
};
use serde_json::{Value, json};

const RUN_ID: u64 = 37;
const CAB: &str = "test-locomotive-desk";
const TRAIN: &str = "passenger";
const GRADE: &str = "up-east";
const SIGNAL: &str = "up-lift-out";
const LIFT_OUT: &str = "up-ne-liftout";

fn train(state: &HandoverState) -> &ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == TRAIN)
        .expect("booked train")
}

fn signal(state: &HandoverState) -> &RouteSignalObservation {
    state
        .route_signals
        .iter()
        .find(|signal| signal.id == SIGNAL)
        .expect("Up lift-out signal")
}

fn locks(state: &HandoverState) -> Vec<(&str, &RouteLock)> {
    state
        .railway
        .locks
        .iter()
        .filter(|(_, lock)| lock.locomotive == TRAIN)
        .map(|(resource, lock)| (resource.as_str(), lock))
        .collect()
}

fn assert_motion_preserved(before: &HandoverState, after: &HandoverState) {
    let (old, new) = (train(before), train(after));
    assert_eq!(old.active_route, new.active_route);
    assert_eq!(old.block, new.block);
    assert_eq!(old.position_mm, new.position_mm);
    assert_eq!(old.speed_mm_per_tick, new.speed_mm_per_tick);
    assert_eq!(old.facing, new.facing);
    assert_eq!(old.direction, new.direction);
    assert_eq!(locks(before), locks(after));
    assert_eq!(before.railway.occupancy, after.railway.occupancy);
}

struct Trial<'a, 'scenario, 'data> {
    live: &'a mut MaryportLive<'scenario, 'data>,
    clock: Instant,
}

impl Trial<'_, '_, '_> {
    fn command(&mut self, action: &str, details: Value) -> Outcome {
        let mut message = json!({"action": action, "run_id": RUN_ID, "client": CAB});
        message
            .as_object_mut()
            .unwrap()
            .extend(details.as_object().unwrap().clone());
        let request: CabRequest = serde_json::from_value(message).expect("valid wire request");
        self.live
            .command(request, self.clock)
            .expect("apply live action")
    }

    fn start(&mut self, action: &str) {
        assert_eq!(self.command(action, json!({})), Outcome::Applied);
    }

    fn acquire(&mut self) -> u64 {
        let before = self.live.snapshot().state;
        assert!(
            train(&before).speed_mm_per_tick > 0,
            "take over while moving"
        );
        assert_eq!(self.command("acquire", json!({})), Outcome::Acquired);
        let after = self.live.snapshot().state;
        assert_motion_preserved(&before, &after);
        assert_eq!(after.leases[TRAIN].owner, Owner::Manual);
        assert_eq!(after.leases["shunter"].owner, Owner::Automation);
        after.leases[TRAIN].epoch
    }

    fn drive(&mut self, epoch: u64, drive: CabDriveDemand) -> Outcome {
        self.command("cab_drive", json!({"epoch": epoch, "drive": drive}))
    }

    fn set_drive(&mut self, epoch: u64, drive: CabDriveDemand) {
        assert_eq!(self.drive(epoch, drive), Outcome::Applied, "{drive:?}");
    }

    fn reverser(&mut self, epoch: u64, reverser: CabReverser) -> Outcome {
        self.command(
            "cab_reverser",
            json!({"epoch": epoch, "reverser": reverser}),
        )
    }

    fn release(&mut self, epoch: u64) {
        let before = self.live.snapshot().state;
        assert_eq!(
            self.command("release", json!({"epoch": epoch})),
            Outcome::Released
        );
        let after = self.live.snapshot().state;
        assert_motion_preserved(&before, &after);
        assert_eq!(after.leases[TRAIN].owner, Owner::Automation);
    }

    fn advance(&mut self) -> LiveSnapshot {
        let snapshot = self.live.snapshot();
        let lease = &snapshot.state.leases[TRAIN];
        if lease.owner == Owner::Manual && snapshot.state.railway.tick.is_multiple_of(20) {
            assert_eq!(
                self.command("heartbeat", json!({"epoch": lease.epoch})),
                Outcome::Applied
            );
        }
        self.clock += Duration::from_millis(100);
        self.live.tick(self.clock);
        self.live.snapshot()
    }

    fn until(&mut self, mut predicate: impl FnMut(&LiveSnapshot) -> bool) -> LiveSnapshot {
        let mut snapshot = self.live.snapshot();
        for _ in 0..850 {
            if predicate(&snapshot) {
                return snapshot;
            }
            assert_ne!(
                snapshot.status,
                LiveStatus::Complete,
                "session ended before condition"
            );
            snapshot = self.advance();
        }
        panic!(
            "condition missed at tick {}: {:?}",
            snapshot.state.railway.tick,
            train(&snapshot.state)
        );
    }

    fn enter_grade(&mut self) -> LiveSnapshot {
        self.until(|snapshot| {
            let train = train(&snapshot.state);
            train.block == GRADE
                && train.facing == BlockEnd::A
                && train.position_mm >= 2_450
                && train.speed_mm_per_tick == 300
        })
    }

    fn stops(&mut self) -> LiveSnapshot {
        self.until(|snapshot| train(&snapshot.state).speed_mm_per_tick == 0)
    }

    fn finish(&mut self) -> OperatingSessionReport {
        let snapshot = self.until(|snapshot| snapshot.status == LiveStatus::Complete);
        assert!(snapshot.state.railway.locks.is_empty());
        let report = self
            .live
            .operating_session_report()
            .expect("completed recording");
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
}

fn run(
    kind: CabKind,
    test: impl FnOnce(&mut Trial<'_, '_, '_>) -> OperatingSessionReport,
) -> OperatingSessionReport {
    with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::LocomotiveCab(kind)),
        |live| {
            Ok(test(&mut Trial {
                live,
                clock: Instant::now(),
            }))
        },
    )
    .expect("run the locomotive cab timetable")
}

fn replay(bytes: &[u8]) -> Output {
    let mut process = Command::new(env!("CARGO_BIN_EXE_model-railway-control"))
        .args(["replay", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run replay CLI");
    process.stdin.take().unwrap().write_all(bytes).unwrap();
    process.wait_with_output().expect("collect replay results")
}

fn assert_replay(report: &OperatingSessionReport) {
    let expected = serde_json::to_string_pretty(report).unwrap() + "\n";
    let output = replay(expected.as_bytes());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, expected.as_bytes());
}

fn cab_status(snapshot: &LiveSnapshot) -> Value {
    serde_json::to_value(snapshot).unwrap()["locomotive_cab"].clone()
}

fn power(power: u8) -> CabDriveDemand {
    CabDriveDemand {
        power,
        ..CabDriveDemand::default()
    }
}

fn force(train: &ShuntingObservation) -> &CabForceObservation {
    train
        .traction
        .as_ref()
        .and_then(|traction| traction.cab_force.as_ref())
        .expect("cab force telemetry from a controlled tick")
}

#[test]
fn class_37_leases_the_moving_train_and_applies_distinct_controls_under_lock() {
    let report = run(CabKind::Class37, |trial| {
        trial.start("start");
        let entered = trial.enter_grade();
        let stock_cab_claim = trial.live.throttle_apply(HandoverEvent::Acquire {
            locomotive: TRAIN.to_owned(),
            client: "withrottle-test".to_owned(),
        });
        assert_eq!(stock_cab_claim.outcome, Some(Outcome::NoAuthority));
        assert_eq!(stock_cab_claim.state, entered.state);
        let epoch = trial.acquire();
        let acquired = trial.live.snapshot();
        assert_eq!(cab_status(&acquired)["kind"], "class_37");
        assert_eq!(cab_status(&acquired)["reverser"], "forward");

        assert_eq!(trial.drive(epoch + 1, power(70)), Outcome::StaleLease);
        assert_eq!(
            trial.command("cab_horn", json!({"epoch": epoch, "client": "second-desk"})),
            Outcome::StaleLease
        );
        assert_ne!(trial.drive(epoch, power(101)), Outcome::Applied);
        assert_ne!(
            trial.drive(
                epoch,
                CabDriveDemand {
                    remote_power: 30,
                    ..CabDriveDemand::default()
                }
            ),
            Outcome::Applied
        );
        assert_ne!(
            trial.drive(
                epoch,
                CabDriveDemand {
                    dynamic_brake: 30,
                    ..CabDriveDemand::default()
                }
            ),
            Outcome::Applied
        );
        assert_eq!(
            trial.reverser(epoch, CabReverser::Reverse),
            Outcome::Unreconciled
        );
        assert_eq!(cab_status(&trial.live.snapshot())["reverser"], "forward");
        assert_eq!(
            trial.command("cab_horn", json!({"epoch": epoch + 1})),
            Outcome::StaleLease
        );
        assert_eq!(cab_status(&trial.live.snapshot())["horn_count"], 0);
        assert_eq!(
            trial.command("cab_horn", json!({"epoch": epoch})),
            Outcome::Applied
        );
        let horn = trial.live.snapshot();
        assert_motion_preserved(&entered.state, &horn.state);
        assert_eq!(cab_status(&horn)["horn_count"], 1);

        trial.set_drive(epoch, CabDriveDemand::default());
        let coast = trial.advance();
        let coast_train = train(&coast.state);
        let coasting = force(coast_train);
        assert_eq!(coasting.lead_tractive_effort_n, 0);
        assert_eq!(coasting.train_brake_force_n, 0);
        assert_eq!(coasting.locomotive_brake_force_n, 0);
        assert!(coast_train.speed_mm_per_tick > 0);
        assert_ne!(coast_train.position_mm, train(&entered.state).position_mm);

        trial.set_drive(
            epoch,
            CabDriveDemand {
                locomotive_brake: 100,
                ..CabDriveDemand::default()
            },
        );
        let independent = trial.advance();
        let independent_train = train(&independent.state);
        let independent_force = force(independent_train);
        assert!(independent_force.locomotive_brake_force_n > 0);
        assert_eq!(independent_force.train_brake_force_n, 0);
        assert!(independent_train.speed_mm_per_tick < coast_train.speed_mm_per_tick);

        trial.set_drive(
            epoch,
            CabDriveDemand {
                train_brake: 100,
                ..CabDriveDemand::default()
            },
        );
        let brake = trial.advance();
        let brake_train = train(&brake.state);
        let train_force = force(brake_train);
        assert!(train_force.train_brake_force_n > 0);
        assert_eq!(train_force.locomotive_brake_force_n, 0);
        assert!(brake_train.speed_mm_per_tick < independent_train.speed_mm_per_tick);
        let stopped = trial.stops();
        assert_eq!(locks(&stopped.state), locks(&entered.state));

        assert_eq!(
            trial.reverser(epoch, CabReverser::Neutral),
            Outcome::Applied
        );
        assert_eq!(trial.drive(epoch, power(70)), Outcome::DirectionDenied);
        assert_eq!(
            trial.reverser(epoch, CabReverser::Reverse),
            Outcome::Applied
        );
        assert_eq!(trial.drive(epoch, power(70)), Outcome::DirectionDenied);
        assert_eq!(
            trial.reverser(epoch, CabReverser::Forward),
            Outcome::Applied
        );
        trial.set_drive(epoch, power(65));
        let driven = trial.advance();
        let driven_train = train(&driven.state);
        assert!(driven_train.speed_mm_per_tick > 0);
        assert!(
            driven_train.speed_mm_per_tick
                <= driven.state.leases[TRAIN].speed_limit_mm_per_tick.unwrap()
        );
        assert!(force(driven_train).lead_tractive_effort_n > 0);
        assert_eq!(locks(&driven.state), locks(&entered.state));
        trial.release(epoch);
        trial.finish()
    });
    assert_replay(&report);

    let mut forged = serde_json::to_value(&report).unwrap();
    let powered = forged["handover"]["steps"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find_map(|step| {
            step["state"]["railway"]["locomotives"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|train| {
                    train["id"] == TRAIN
                        && train["traction"]["cab_force"]["lead_tractive_effort_n"]
                            .as_u64()
                            .is_some_and(|effort| effort > 0)
                })
        })
        .expect("record includes cab propulsion evidence");
    powered["traction"]["cab_force"]["lead_tractive_effort_n"] = 0.into();
    let output = replay(&serde_json::to_vec(&forged).unwrap());
    assert!(!output.status.success(), "forged force reading accepted");
    assert!(output.stdout.is_empty());
}

#[test]
fn aws_warning_acknowledgement_preserves_motion_and_a_missed_warning_stops_under_lock() {
    for acknowledge_in_time in [true, false] {
        let report = run(CabKind::Class37, |trial| {
            trial.start("start_aws_drill");
            trial.until(|snapshot| train(&snapshot.state).speed_mm_per_tick > 0);
            let epoch = trial.acquire();
            assert_ne!(
                trial.command("cab_aws_acknowledge", json!({"epoch": epoch})),
                Outcome::Applied
            );
            trial.set_drive(epoch, power(65));
            let warning = trial.until(|snapshot| cab_status(snapshot)["aws"] == "warning");
            let held = locks(&warning.state);
            assert!(!held.is_empty());
            assert_eq!(train(&warning.state).block, GRADE);
            assert!(train(&warning.state).speed_mm_per_tick > 0);
            assert_eq!(cab_status(&warning)["aws_ticks_remaining"], 3);
            assert_eq!(
                trial.command("cab_aws_acknowledge", json!({"epoch": epoch + 1})),
                Outcome::StaleLease
            );

            if acknowledge_in_time {
                assert_eq!(
                    trial.command("cab_aws_acknowledge", json!({"epoch": epoch})),
                    Outcome::Applied
                );
                let acknowledged = trial.live.snapshot();
                assert_eq!(cab_status(&acknowledged)["aws"], "acknowledged");
                assert_motion_preserved(&warning.state, &acknowledged.state);
                for _ in 0..4 {
                    let next = trial.advance();
                    assert_ne!(cab_status(&next)["aws"], "brake_demand");
                    assert!(train(&next.state).speed_mm_per_tick > 0);
                }
            } else {
                let mut last_speed = train(&warning.state).speed_mm_per_tick;
                let braking = trial.until(|snapshot| cab_status(snapshot)["aws"] == "brake_demand");
                assert_eq!(locks(&braking.state), held);
                assert_ne!(trial.drive(epoch, power(65)), Outcome::Applied);
                assert_ne!(
                    trial.command("release", json!({"epoch": epoch})),
                    Outcome::Released
                );
                if train(&braking.state).speed_mm_per_tick > 0 {
                    assert_ne!(
                        trial.command("cab_aws_acknowledge", json!({"epoch": epoch})),
                        Outcome::Applied
                    );
                }
                let stopped = trial.until(|snapshot| {
                    assert_eq!(cab_status(snapshot)["aws"], "brake_demand");
                    assert_eq!(locks(&snapshot.state), held);
                    let speed = train(&snapshot.state).speed_mm_per_tick;
                    assert!(speed <= last_speed);
                    last_speed = speed;
                    speed == 0
                });
                assert_eq!(stopped.state.railway.occupancy[LIFT_OUT], None);
                assert!(train(&stopped.state).position_mm > 0);
                assert_ne!(trial.drive(epoch, power(65)), Outcome::Applied);
                assert_ne!(
                    trial.command("speed", json!({"epoch": epoch, "speed_step": 63})),
                    Outcome::Applied,
                    "legacy speed action bypassed the AWS brake"
                );
                assert_eq!(
                    trial.command("cab_aws_acknowledge", json!({"epoch": epoch})),
                    Outcome::Unreconciled,
                    "AWS brake cleared with the power handle open"
                );
                trial.set_drive(epoch, CabDriveDemand::default());
                assert_eq!(
                    trial.command("cab_aws_acknowledge", json!({"epoch": epoch})),
                    Outcome::Applied
                );
                let acknowledged = trial.live.snapshot();
                assert_motion_preserved(&stopped.state, &acknowledged.state);
                assert_eq!(cab_status(&acknowledged)["aws"], "acknowledged");
                assert_eq!(train(&trial.advance().state).speed_mm_per_tick, 0);
                trial.set_drive(epoch, power(65));
                let resumed = trial.advance();
                assert!(train(&resumed.state).speed_mm_per_tick > 0);
                assert_eq!(locks(&resumed.state), held);
            }
            trial.release(epoch);
            trial.finish()
        });
        assert_replay(&report);
    }
}

#[test]
fn session_recovery_preserves_aws_until_a_fresh_cab_acknowledges_it() -> Result<(), String> {
    for trigger in ["warning", "brake_demand"] {
        let report = with_maryport_live_features(
            RUN_ID,
            None,
            Some(MaryportPilot::LocomotiveCab(CabKind::Class37)),
            LiveFeatures {
                session_recovery: true,
                ..LiveFeatures::default()
            },
            |live| {
                let mut trial = Trial {
                    live,
                    clock: Instant::now(),
                };
                trial.start("start_aws_drill");
                trial.until(|snapshot| train(&snapshot.state).speed_mm_per_tick > 0);
                let old_epoch = trial.acquire();
                trial.set_drive(old_epoch, power(65));
                let fault = trial.until(|snapshot| cab_status(snapshot)["aws"] == trigger);
                let held = locks(&fault.state);
                assert!(!held.is_empty());
                assert_eq!(
                    trial.command("inject_session_fault", json!({"fault": "command_station"})),
                    Outcome::Applied
                );
                let hold = trial.live.snapshot().state.session_recovery.unwrap();
                assert_eq!(trial.command("acquire", json!({})), Outcome::NoAuthority);
                trial.until(|snapshot| {
                    snapshot.state.railway.tick > hold.started_tick
                        && snapshot
                            .state
                            .railway
                            .locomotives
                            .iter()
                            .all(|train| train.speed_mm_per_tick == 0)
                });
                assert_eq!(
                    trial.command(
                        "sample_session_recovery",
                        json!({"hold_id": hold.id, "sample_id": hold.feedback_floor + 1}),
                    ),
                    Outcome::Applied
                );
                assert_eq!(
                    trial.command("acknowledge_session_recovery", json!({"hold_id": hold.id})),
                    Outcome::Applied
                );
                for _ in 0..4 {
                    let stopped = trial.advance();
                    assert_eq!(train(&stopped.state).speed_mm_per_tick, 0);
                    assert_eq!(locks(&stopped.state), held);
                }
                assert_eq!(trial.command("acquire", json!({})), Outcome::Acquired);
                let fresh = trial.live.snapshot();
                let epoch = fresh.state.leases[TRAIN].epoch;
                assert_ne!(epoch, old_epoch);
                assert_eq!(cab_status(&fresh)["aws"], "brake_demand");
                assert_ne!(trial.drive(epoch, power(65)), Outcome::Applied);
                assert_eq!(
                    trial.command("cab_aws_acknowledge", json!({"epoch": old_epoch})),
                    Outcome::StaleLease
                );
                assert_eq!(
                    trial.command("cab_aws_acknowledge", json!({"epoch": epoch})),
                    Outcome::Applied
                );
                trial.release(epoch);
                Ok(trial.finish())
            },
        )?;
        assert_replay(&report);
    }
    Ok(())
}

#[test]
fn the_class_37_desk_cannot_power_through_the_up_lift_out_at_red() {
    let report = run(CabKind::Class37, |trial| {
        trial.start("start_drill");
        trial.until(|snapshot| train(&snapshot.state).speed_mm_per_tick > 0);
        let epoch = trial.acquire();
        trial.set_drive(epoch, power(100));
        let loss =
            trial.until(|snapshot| signal(&snapshot.state).proof == RouteSignalProof::FeedbackLost);
        let held = locks(&loss.state);
        assert!(
            held.iter()
                .any(|(resource, _)| *resource == "block:up-ne-liftout")
        );
        assert!(held.iter().any(|(resource, _)| *resource == "point:xo2-up"));
        assert_ne!(trial.drive(epoch, power(100)), Outcome::Applied);

        let stopped = trial.until(|snapshot| {
            let observed = train(&snapshot.state);
            assert_eq!(signal(&snapshot.state).aspect, SignalAspect::Red);
            assert!(signal(&snapshot.state).holds_movement);
            assert_eq!(snapshot.state.railway.occupancy[LIFT_OUT], None);
            assert_eq!(observed.block, GRADE);
            assert!(observed.position_mm > 0);
            assert_eq!(locks(&snapshot.state), held);
            observed.speed_mm_per_tick == 0
        });
        assert!(train(&stopped.state).position_mm < train(&loss.state).position_mm);
        assert_eq!(
            trial.command("restore_signal_proof", json!({})),
            Outcome::Applied
        );
        assert_eq!(
            signal(&trial.live.snapshot().state).aspect,
            SignalAspect::Red
        );
        assert_ne!(trial.drive(epoch, power(100)), Outcome::Applied);
        assert_eq!(
            trial.command("acknowledge_signal_proof", json!({})),
            Outcome::Applied
        );
        assert_motion_preserved(&stopped.state, &trial.live.snapshot().state);
        trial.release(epoch);
        trial.finish()
    });
    assert_replay(&report);
}

#[test]
fn distributed_freight_applies_remote_effort_and_uses_three_separate_brakes() {
    let report = run(CabKind::DistributedFreight, |trial| {
        trial.start("start");
        trial.until(|snapshot| train(&snapshot.state).speed_mm_per_tick > 0);
        let departure_lease = trial.acquire();
        trial.set_drive(
            departure_lease,
            CabDriveDemand {
                power: 68,
                remote_power: 70,
                ..CabDriveDemand::default()
            },
        );
        trial.advance();
        trial.set_drive(
            departure_lease,
            CabDriveDemand {
                dynamic_brake: 52,
                ..CabDriveDemand::default()
            },
        );
        let slow = trial.advance();
        let speed = train(&slow.state).speed_mm_per_tick;
        let limit = slow.state.leases[TRAIN].speed_limit_mm_per_tick.unwrap();
        assert!(speed > 0 && speed < limit);
        trial.release(departure_lease);
        assert_eq!(
            trial.live.snapshot().state.leases[TRAIN].requested_speed_mm_per_tick,
            speed
        );
        let restored = trial.advance();
        assert_eq!(
            restored.state.leases[TRAIN].requested_speed_mm_per_tick,
            limit
        );
        assert_eq!(locks(&restored.state), locks(&slow.state));

        trial.enter_grade();
        let epoch = trial.acquire();
        assert_eq!(
            cab_status(&trial.live.snapshot())["kind"],
            "distributed_freight"
        );
        trial.set_drive(
            epoch,
            CabDriveDemand {
                train_brake: 100,
                ..CabDriveDemand::default()
            },
        );
        let service = trial.advance();
        let train_brake = force(train(&service.state));
        assert!(train_brake.train_brake_force_n > 0);
        assert_eq!(train_brake.locomotive_brake_force_n, 0);
        assert_eq!(train_brake.dynamic_brake_force_n, 0);
        let stopped = trial.stops();

        trial.set_drive(epoch, power(50));
        let led = trial.advance();
        let lead = force(train(&led.state));
        assert!(lead.lead_tractive_effort_n > 0);
        assert_eq!(lead.remote_tractive_effort_n, 0);
        assert!(train(&led.state).speed_mm_per_tick > 0);

        trial.set_drive(
            epoch,
            CabDriveDemand {
                power: 50,
                remote_power: 50,
                ..CabDriveDemand::default()
            },
        );
        let assisted = trial.advance();
        let assistance = force(train(&assisted.state));
        assert_eq!(
            assistance.lead_tractive_effort_n,
            lead.lead_tractive_effort_n
        );
        assert!(assistance.remote_tractive_effort_n > 0);
        assert!(train(&assisted.state).speed_mm_per_tick > train(&led.state).speed_mm_per_tick);

        trial.set_drive(
            epoch,
            CabDriveDemand {
                dynamic_brake: 100,
                ..CabDriveDemand::default()
            },
        );
        let retarded = trial.advance();
        let dynamic = force(train(&retarded.state));
        assert_eq!(dynamic.lead_tractive_effort_n, 0);
        assert_eq!(dynamic.remote_tractive_effort_n, 0);
        assert_eq!(dynamic.train_brake_force_n, 0);
        assert_eq!(dynamic.locomotive_brake_force_n, 0);
        assert!(dynamic.dynamic_brake_force_n > 0);
        assert!(
            train(&retarded.state).speed_mm_per_tick < train(&assisted.state).speed_mm_per_tick
        );

        trial.set_drive(
            epoch,
            CabDriveDemand {
                locomotive_brake: 100,
                ..CabDriveDemand::default()
            },
        );
        let independently_braked = trial.advance();
        let independent = force(train(&independently_braked.state));
        assert!(independent.locomotive_brake_force_n > 0);
        assert_eq!(independent.train_brake_force_n, 0);
        assert_eq!(independent.dynamic_brake_force_n, 0);
        assert_eq!(locks(&independently_braked.state), locks(&stopped.state));
        trial.release(epoch);
        trial.finish()
    });
    assert_replay(&report);
}
