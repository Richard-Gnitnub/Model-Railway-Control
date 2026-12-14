use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use model_railway_control::{
    handover::{HandoverEvent, HandoverState, Outcome, Owner},
    maryport_live::{
        CabKind, CabRequest, LiveStatus, MaryportLive, MaryportPilot, with_maryport_live_pilot,
    },
    passing_loop::RouteLock,
    shunting::ShuntingObservation,
    timetable::MovementStatus,
};

const RUN_ID: u64 = 68;
const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";
const PHONE_ONE: &str = "phone-one";
const PHONE_TWO: &str = "phone-two";
const PHONE_THREE: &str = "phone-three";
const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");

fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == id)
        .expect("rostered train")
}

fn locks<'a>(state: &'a HandoverState, id: &str) -> Vec<(&'a str, &'a RouteLock)> {
    state
        .railway
        .locks
        .iter()
        .filter(|(_, lock)| lock.locomotive == id)
        .map(|(resource, lock)| (resource.as_str(), lock))
        .collect()
}

struct Station<'a, 'track, 'run> {
    live: &'a mut MaryportLive<'track, 'run>,
    now: Instant,
}

impl Station<'_, '_, '_> {
    fn command(&mut self, id: &str, request: CabRequest) -> Outcome {
        self.live
            .operator_command(id, request, self.now)
            .expect("operator command")
    }

    fn until(&mut self, mut predicate: impl FnMut(&HandoverState) -> bool) -> HandoverState {
        for _ in 0..500 {
            let state = self.live.snapshot().state;
            if predicate(&state) {
                return state;
            }
            self.now += Duration::from_millis(30);
            self.live.tick(self.now);
        }
        panic!("condition missed after 500 explicit simulation ticks");
    }

    fn acquire_as(&mut self, id: &str, client: &str) -> Outcome {
        self.command(
            id,
            CabRequest::Acquire {
                run_id: RUN_ID,
                client: client.to_owned(),
            },
        )
    }

    fn release(&mut self, id: &str, client: &str, epoch: u64) {
        assert_eq!(
            self.command(
                id,
                CabRequest::Release {
                    run_id: RUN_ID,
                    client: client.to_owned(),
                    epoch
                }
            ),
            Outcome::Released
        );
    }

    fn heartbeat(&mut self, id: &str, client: &str, epoch: u64) -> Outcome {
        self.command(
            id,
            CabRequest::Heartbeat {
                run_id: RUN_ID,
                client: client.to_owned(),
                epoch,
            },
        )
    }

    fn start(&mut self) {
        assert_eq!(
            self.live.command(
                CabRequest::Start {
                    run_id: RUN_ID,
                    client: "local-owner".into()
                },
                self.now
            ),
            Ok(Outcome::Applied)
        );
    }
}

#[test]
fn two_selected_cabs_keep_independent_leases_and_replay_an_expired_phone() {
    let report = with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::SignalledTimetable),
        |live| {
            let mut station = Station {
                live,
                now: Instant::now(),
            };
            station.start();
            let moving = station.until(|state| {
                [SHUNTER, PASSENGER]
                    .into_iter()
                    .all(|id| train(state, id).speed_mm_per_tick > 0)
            });
            assert_eq!(
                station.acquire_as("off-roster", PHONE_ONE),
                Outcome::NoAuthority
            );
            assert_eq!(station.acquire_as(SHUNTER, PHONE_ONE), Outcome::Acquired);
            assert_eq!(
                station.acquire_as(PASSENGER, PHONE_ONE),
                Outcome::NoAuthority
            );
            assert_eq!(station.acquire_as(PASSENGER, PHONE_TWO), Outcome::Acquired);
            assert_eq!(
                station.acquire_as(PASSENGER, PHONE_THREE),
                Outcome::AlreadyOwned
            );

            let taken = station.live.snapshot().state;
            assert_eq!(taken.railway, moving.railway);
            assert!(!locks(&taken, SHUNTER).is_empty());
            assert!(!locks(&taken, PASSENGER).is_empty());
            let shunter_epoch = taken.leases[SHUNTER].epoch;
            let passenger_epoch = taken.leases[PASSENGER].epoch;
            assert_eq!(
                station.heartbeat(SHUNTER, PHONE_TWO, shunter_epoch),
                Outcome::StaleLease
            );

            station.now += Duration::from_secs(5);
            assert_eq!(
                station.heartbeat(PASSENGER, PHONE_TWO, passenger_epoch),
                Outcome::Applied
            );
            station.now += Duration::from_millis(1_100);
            station.live.tick(station.now);
            let dropped = station.live.snapshot().state;
            assert_eq!(dropped.leases[SHUNTER].owner, Owner::Suspended);
            assert_eq!(dropped.leases[SHUNTER].requested_speed_mm_per_tick, 0);
            assert_eq!(dropped.leases[PASSENGER].owner, Owner::Manual);
            assert_eq!(dropped.leases[PASSENGER].client.as_deref(), Some(PHONE_TWO));
            assert_eq!(dropped.leases[PASSENGER].epoch, passenger_epoch);
            assert_eq!(locks(&dropped, SHUNTER), locks(&taken, SHUNTER));
            assert_eq!(locks(&dropped, PASSENGER), locks(&taken, PASSENGER));
            assert_eq!(
                station.heartbeat(SHUNTER, PHONE_ONE, shunter_epoch),
                Outcome::StaleLease
            );

            station.until(|state| train(state, SHUNTER).speed_mm_per_tick == 0);
            assert_eq!(station.acquire_as(SHUNTER, PHONE_THREE), Outcome::Acquired);
            let recovered = station.live.snapshot().state;
            assert_eq!(locks(&recovered, SHUNTER), locks(&taken, SHUNTER));
            assert!(recovered.leases[SHUNTER].epoch > shunter_epoch);
            station.release(SHUNTER, PHONE_THREE, recovered.leases[SHUNTER].epoch);
            station.until(|state| {
                let passenger = train(state, PASSENGER);
                passenger.speed_mm_per_tick == state.leases[PASSENGER].requested_speed_mm_per_tick
            });
            station.release(PASSENGER, PHONE_TWO, passenger_epoch);
            for _ in 0..500 {
                if station.live.snapshot().status == LiveStatus::Complete {
                    break;
                }
                station.now += Duration::from_millis(30);
                station.live.tick(station.now);
            }
            let finished = station.live.snapshot();
            assert_eq!(finished.status, LiveStatus::Complete);
            assert!(finished.state.railway.locks.is_empty());
            let report = station
                .live
                .operating_session_report()
                .expect("completed session recording");
            assert_eq!(report.operating_session.movements.len(), 9);
            assert!(
                report
                    .operating_session
                    .movements
                    .iter()
                    .all(|movement| movement.status == MovementStatus::Completed)
            );
            assert!(report.handover.scenario.events.iter().any(|event| {
                matches!(event, HandoverEvent::Disconnect { client } if client == PHONE_ONE)
            }));
            Ok(report)
        },
    )
    .expect("complete the operator station timetable");

    let original = serde_json::to_string_pretty(&report).unwrap() + "\n";
    let mut replay = Command::new(BINARY)
        .args(["replay", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start replay");
    replay
        .stdin
        .take()
        .expect("replay input")
        .write_all(original.as_bytes())
        .expect("send replay input");
    let output = replay.wait_with_output().expect("read replay");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, original.as_bytes());
}

#[test]
fn selecting_the_shunter_does_not_expose_class_37_controls_to_it() {
    with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::LocomotiveCab(CabKind::Class37)),
        |live| {
            let mut station = Station {
                live,
                now: Instant::now(),
            };
            station.start();
            station.until(|state| train(state, SHUNTER).speed_mm_per_tick > 0);
            assert_eq!(station.acquire_as(SHUNTER, PHONE_ONE), Outcome::Acquired);
            let epoch = station.live.snapshot().state.leases[SHUNTER].epoch;
            assert_eq!(
                station.command(
                    SHUNTER,
                    CabRequest::CabHorn {
                        run_id: RUN_ID,
                        client: PHONE_ONE.into(),
                        epoch
                    }
                ),
                Outcome::NoAuthority
            );
            assert_eq!(
                station.command(
                    SHUNTER,
                    CabRequest::Speed {
                        run_id: RUN_ID,
                        client: PHONE_ONE.into(),
                        epoch,
                        speed_step: 30,
                    }
                ),
                Outcome::Applied
            );
            station.until(|state| {
                train(state, SHUNTER).speed_mm_per_tick
                    == state.leases[SHUNTER].requested_speed_mm_per_tick
            });
            station.release(SHUNTER, PHONE_ONE, epoch);
            station.until(|state| train(state, PASSENGER).speed_mm_per_tick > 0);
            assert_eq!(station.acquire_as(PASSENGER, PHONE_ONE), Outcome::Acquired);
            let epoch = station.live.snapshot().state.leases[PASSENGER].epoch;
            assert_eq!(
                station.command(
                    PASSENGER,
                    CabRequest::Speed {
                        run_id: RUN_ID,
                        client: PHONE_ONE.into(),
                        epoch,
                        speed_step: 30,
                    }
                ),
                Outcome::NoAuthority
            );
            assert_eq!(
                station.command(
                    PASSENGER,
                    CabRequest::CabHorn {
                        run_id: RUN_ID,
                        client: PHONE_ONE.into(),
                        epoch
                    }
                ),
                Outcome::Applied
            );
            assert_eq!(
                station.live.snapshot().locomotive_cab.unwrap().horn_count,
                1
            );
            Ok(())
        },
    )
    .expect("check each selected cab's controls");
}

#[test]
fn operator_listener_refuses_wildcard_public_and_loopback_bindings() {
    let display = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/tv-display/monitor.html");
    for address in ["0.0.0.0:0", "192.0.2.2:0", "127.0.0.1:0", "[::]:0"] {
        let output = Command::new(BINARY)
            .args(["serve-maryport"])
            .arg(&display)
            .args(["127.0.0.1:0", "50", "--operator-station", address])
            .output()
            .expect("check whether an unsafe listener starts");
        assert!(!output.status.success(), "{address} was accepted");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains("private") && error.contains("IPv4"),
            "{error}"
        );
    }
}
