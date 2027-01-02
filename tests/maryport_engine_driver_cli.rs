use std::{
    collections::BTreeSet,
    io::{ErrorKind, Read, Write},
    net::TcpStream,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use model_railway_control::{
    command_audit::Audit,
    handover::{HandoverEvent, HandoverState, Outcome, Owner},
    maryport_live::{
        CabRequest, LiveSnapshot, LiveStatus, MaryportLive, MaryportPilot, OperatingSessionReport,
        with_maryport_live_pilot,
    },
    shunting::{Direction, ShuntingCommand, ShuntingObservation},
    timetable::MovementStatus,
    withrottle::Gateway,
};

#[path = "support/audit.rs"]
mod audit_test;

const RUN_ID: u64 = 1;
const SHUNTER: &str = "shunter";
const PASSENGER: &str = "passenger";
const ACQUIRE: &str = "M0+S3<;>Eshunter\n";
const RELEASE: &str = "M0-*<;>r\n";
const QUERY: &str = "M0A*<;>qV\nM0A*<;>qR\n";

struct Phone {
    socket: TcpStream,
    received: Vec<u8>,
}

impl Phone {
    fn connect(gateway: &Gateway, name: &str) -> Self {
        let socket = TcpStream::connect(gateway.local_addr().unwrap()).unwrap();
        socket.set_nodelay(true).unwrap();
        socket.set_nonblocking(true).unwrap();
        let mut phone = Self {
            socket,
            received: Vec::new(),
        };
        phone.send(&format!("N{name}\nHU{name}-test\n"));
        phone
    }

    fn send(&mut self, frames: &str) {
        self.socket.write_all(frames.as_bytes()).unwrap();
    }

    fn expect(&mut self, gateway: &mut Gateway, live: &mut MaryportLive<'_, '_>, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut lines = Vec::new();
        loop {
            gateway.poll(live).unwrap();
            let mut buffer = [0; 1024];
            match self.socket.read(&mut buffer) {
                Ok(0) => panic!("WiThrottle closed waiting for {expected:?}. Received {lines:?}"),
                Ok(count) => self.received.extend_from_slice(&buffer[..count]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => panic!("WiThrottle read failed: {error}"),
            }
            while let Some(end) = self.received.iter().position(|byte| *byte == b'\n') {
                let frame = self.received.drain(..=end).collect::<Vec<_>>();
                let line = String::from_utf8(frame).unwrap();
                if line.trim_end() == expected {
                    return;
                }
                lines.push(line);
            }
            assert!(
                Instant::now() < deadline,
                "missing WiThrottle frame {expected:?}. Received {lines:?}"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn verify_roster(&mut self, gateway: &mut Gateway, live: &mut MaryportLive<'_, '_>) {
        self.expect(gateway, live, "VN2.0");
        self.expect(gateway, live, r"RL2]\[shunter}|{3}|{S]\[passenger}|{4}|{S");
    }
}

fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == id)
        .expect("train on the Maryport roster")
}

fn locked_resources<'a>(state: &'a HandoverState, id: &str) -> BTreeSet<&'a str> {
    state
        .railway
        .locks
        .iter()
        .filter(|(_, lock)| lock.locomotive == id)
        .map(|(resource, _)| resource.as_str())
        .collect()
}

fn advance_until(
    live: &mut MaryportLive<'_, '_>,
    clock: &mut Instant,
    predicate: impl Fn(&LiveSnapshot) -> bool,
) -> LiveSnapshot {
    for _ in 0..260 {
        let snapshot = live.snapshot();
        if predicate(&snapshot) {
            return snapshot;
        }
        assert_ne!(snapshot.status, LiveStatus::Complete, "condition missed");
        *clock += Duration::from_millis(50);
        live.tick(*clock);
    }
    panic!(
        "condition missed at tick {}",
        live.snapshot().state.railway.tick
    );
}

fn moving_shunter_before_passenger_departure(
    live: &mut MaryportLive<'_, '_>,
    clock: &mut Instant,
) -> LiveSnapshot {
    let snapshot = advance_until(live, clock, |snapshot| {
        let shunter = train(&snapshot.state, SHUNTER);
        shunter.active_route.as_deref() == Some("shunt-to-siding") && shunter.speed_mm_per_tick > 0
    });
    assert_eq!(train(&snapshot.state, SHUNTER).speed_mm_per_tick, 140);
    assert_eq!(
        train(&snapshot.state, SHUNTER).direction,
        Direction::Reverse
    );
    assert_eq!(
        locked_resources(&snapshot.state, SHUNTER),
        BTreeSet::from(["block:goods-siding", "block:headshunt", "point:xo3-yard"])
    );
    assert_eq!(train(&snapshot.state, PASSENGER).speed_mm_per_tick, 0);
    assert!(train(&snapshot.state, PASSENGER).active_route.is_none());
    snapshot
}

fn start(live: &mut MaryportLive<'_, '_>, now: Instant) {
    assert_eq!(
        live.command(
            CabRequest::Start {
                run_id: RUN_ID,
                client: "operator-desk".to_owned(),
            },
            now,
        )
        .unwrap(),
        Outcome::Applied
    );
}

fn finish(live: &mut MaryportLive<'_, '_>, clock: &mut Instant) -> OperatingSessionReport {
    let finished = advance_until(live, clock, |snapshot| {
        snapshot.status == LiveStatus::Complete
    });
    assert!(finished.state.railway.locks.is_empty());
    assert_eq!(train(&finished.state, PASSENGER).block, "down-platform");
    assert_eq!(train(&finished.state, SHUNTER).block, "headshunt");
    assert_eq!(finished.state.railway.occupancy["goods-siding"], None);
    let report = live.operating_session_report().unwrap();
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

fn assert_cli_replay(report: &OperatingSessionReport) {
    let mut serialized = serde_json::to_vec_pretty(report).unwrap();
    serialized.push(b'\n');
    let mut replay = Command::new(env!("CARGO_BIN_EXE_model-railway-control"))
        .args(["replay", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    replay.stdin.take().unwrap().write_all(&serialized).unwrap();
    let replayed = replay.wait_with_output().unwrap();
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, serialized);
}

#[test]
fn engine_driver_release_returns_the_moving_shunter_while_the_passenger_departs() {
    let report = with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::EngineDriverDemo),
        |live| {
            let mut gateway = Gateway::bind(
                "127.0.0.1:0".parse().unwrap(),
                live.roster(),
                live.locomotives(),
            )?;
            let mut phone = Phone::connect(&gateway, "EngineDriver");
            phone.verify_roster(&mut gateway, live);
            let mut rival = Phone::connect(&gateway, "Second cab");
            rival.verify_roster(&mut gateway, live);

            let mut clock = Instant::now();
            start(live, clock);
            let before_takeover = moving_shunter_before_passenger_departure(live, &mut clock);
            // Stock Engine Driver release-2.44.237 roster selection and wildcard queries.
            phone.send(ACQUIRE);
            phone.expect(&mut gateway, live, "M0+S3<;>");
            phone.expect(&mut gateway, live, "M0AS3<;>V74");
            phone.expect(&mut gateway, live, "M0AS3<;>R0");
            let leased = live.snapshot();
            assert_eq!(leased.state.railway, before_takeover.state.railway);
            assert_eq!(leased.state.leases[SHUNTER].owner, Owner::Manual);
            assert_eq!(
                leased.state.leases[SHUNTER].requested_speed_mm_per_tick,
                140
            );

            rival.send(ACQUIRE);
            rival.expect(
                &mut gateway,
                live,
                "HMLocomotive is controlled by another throttle",
            );
            assert_eq!(live.snapshot().state, leased.state);

            phone.send(&format!("*+\n{QUERY}"));
            phone.expect(&mut gateway, live, "M0AS3<;>V74");
            phone.expect(&mut gateway, live, "M0AS3<;>R0");
            phone.send("M0A*<;>V63\n");
            phone.expect(&mut gateway, live, "M0AS3<;>V63");

            let departure = advance_until(live, &mut clock, |snapshot| {
                train(&snapshot.state, PASSENGER).speed_mm_per_tick > 0
            });
            assert_eq!(departure.state.leases[SHUNTER].owner, Owner::Manual);
            assert_eq!(train(&departure.state, SHUNTER).speed_mm_per_tick, 120);
            assert_eq!(
                locked_resources(&departure.state, SHUNTER),
                locked_resources(&leased.state, SHUNTER)
            );
            let passenger_locks = locked_resources(&departure.state, PASSENGER);
            assert!(!passenger_locks.is_empty());
            assert!(passenger_locks.is_disjoint(&locked_resources(&departure.state, SHUNTER)));

            let before_return = advance_until(live, &mut clock, |snapshot| {
                train(&snapshot.state, PASSENGER) != train(&departure.state, PASSENGER)
            });
            assert_eq!(before_return.state.leases[SHUNTER].owner, Owner::Manual);
            assert_eq!(train(&before_return.state, SHUNTER).speed_mm_per_tick, 120);
            // This is the stock app's release sequence with its optional stop-on-release turned off.
            phone.send(RELEASE);
            phone.expect(&mut gateway, live, "M0-S3<;>");
            let after_return = live.snapshot();
            assert_eq!(after_return.state.railway, before_return.state.railway);
            assert_eq!(after_return.state.leases[SHUNTER].owner, Owner::Automation);
            assert_eq!(
                after_return.state.leases[SHUNTER].requested_speed_mm_per_tick,
                120
            );

            let report = finish(live, &mut clock);
            let first_leg = report
                .operating_session
                .movements
                .iter()
                .find(|movement| movement.id == "passenger-up")
                .unwrap();
            assert!(first_leg.departed_tick.unwrap() > leased.state.railway.tick);
            assert!(first_leg.departed_tick.unwrap() < after_return.state.railway.tick);
            for outcome in [Outcome::Acquired, Outcome::AlreadyOwned, Outcome::Released] {
                let step = report
                    .handover
                    .steps
                    .iter()
                    .find(|step| step.outcome == Some(outcome))
                    .unwrap();
                assert!(step.commands.is_empty());
                assert!(step.acknowledgements.is_empty());
            }
            Ok(report)
        },
    )
    .unwrap();
    assert_cli_replay(&report);
}

#[test]
fn engine_driver_emergency_stop_alone_stops_the_shunter_under_lock_and_replays() {
    for stop in ["M0A*<;>V-1\n", "M0A*<;>X\n"] {
        let report = with_maryport_live_pilot(
            RUN_ID,
            None,
            Some(MaryportPilot::EngineDriverDemo),
            |live| {
                let mut gateway = Gateway::bind(
                    "127.0.0.1:0".parse().unwrap(),
                    live.roster(),
                    live.locomotives(),
                )?;
                let mut phone = Phone::connect(&gateway, "EngineDriver");
                phone.verify_roster(&mut gateway, live);
                let mut clock = Instant::now();
                start(live, clock);
                let moving = moving_shunter_before_passenger_departure(live, &mut clock);
                let locks = locked_resources(&moving.state, SHUNTER);
                phone.send(ACQUIRE);
                phone.expect(&mut gateway, live, "M0AS3<;>V74");
                let leased = live.snapshot();
                let lease = &leased.state.leases[SHUNTER];
                assert_eq!(lease.owner, Owner::Manual);
                assert_eq!(lease.requested_speed_mm_per_tick, 140);

                // A companion V0 or a disconnect could stop the train even if this frame failed.
                phone.send(stop);
                phone.expect(&mut gateway, live, "M0AS3<;>V0");
                let pending = live.snapshot();
                assert_eq!(pending.state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
                assert_eq!(train(&pending.state, SHUNTER).speed_mm_per_tick, 140);
                assert_eq!(locked_resources(&pending.state, SHUNTER), locks);

                let stopped = advance_until(live, &mut clock, |snapshot| {
                    train(&snapshot.state, SHUNTER).speed_mm_per_tick == 0
                });
                let departure = advance_until(live, &mut clock, |snapshot| {
                    train(&snapshot.state, PASSENGER).speed_mm_per_tick > 0
                });
                for snapshot in [&stopped, &departure] {
                    let state = &snapshot.state;
                    assert_eq!(train(state, SHUNTER).speed_mm_per_tick, 0);
                    assert_eq!(locked_resources(state, SHUNTER), locks);
                    assert_eq!(state.leases[SHUNTER].owner, Owner::Manual);
                    assert_eq!(state.leases[SHUNTER].client, lease.client);
                    assert_eq!(state.leases[SHUNTER].epoch, lease.epoch);
                    assert!(state.emergency_stop.is_none());
                }

                phone.send(RELEASE);
                phone.expect(&mut gateway, live, "M0-S3<;>");
                Ok(finish(live, &mut clock))
            },
        )
        .unwrap();
        assert_cli_replay(&report);
    }
}

#[test]
fn delayed_traction_cannot_override_a_selected_emergency_stop() {
    for stop in ["V-1", "X"] {
        let audit_id = getrandom::u64().unwrap();
        let report = with_maryport_live_pilot(
            RUN_ID,
            None,
            Some(MaryportPilot::EngineDriverDemo),
            |live| {
                let mut gateway = Gateway::bind(
                    "127.0.0.1:0".parse().unwrap(),
                    live.roster(),
                    live.locomotives(),
                )?;
                gateway.set_audit(Audit::start(audit_id));
                let mut phone = Phone::connect(&gateway, "EngineDriver");
                phone.verify_roster(&mut gateway, live);
                let mut clock = Instant::now();
                start(live, clock);
                let moving = moving_shunter_before_passenger_departure(live, &mut clock);
                let locks = locked_resources(&moving.state, SHUNTER);
                phone.send(ACQUIRE);
                phone.expect(&mut gateway, live, "M0AS3<;>s1");
                let held = live.snapshot().state.leases[SHUNTER].clone();

                // Send the old demand before reading any replies. qR marks the end of the burst.
                phone.send(&format!("M0A*<;>{stop}\nM0A*<;>V63\nM0A*<;>qR\n"));
                phone.expect(&mut gateway, live, "M0AS3<;>R0");
                let pending = live.snapshot().state;
                assert_eq!(pending.leases[SHUNTER].requested_speed_mm_per_tick, 0);
                assert_eq!(train(&pending, SHUNTER).speed_mm_per_tick, 140);
                let stopped = advance_until(live, &mut clock, |snapshot| {
                    train(&snapshot.state, SHUNTER).speed_mm_per_tick == 0
                });
                assert_eq!(locked_resources(&stopped.state, SHUNTER), locks);

                // Neither zero nor reselection proves a new driver demand.
                phone.send(&format!("M0A*<;>V0\n{ACQUIRE}M0A*<;>V63\n"));
                phone.expect(&mut gateway, live, "M0AS3<;>s1");
                phone.expect(&mut gateway, live, "HMEmergency stop is active");
                let departure = advance_until(live, &mut clock, |snapshot| {
                    train(&snapshot.state, PASSENGER).speed_mm_per_tick > 0
                });
                let state = &departure.state;
                assert_eq!(state.leases[SHUNTER].epoch, held.epoch);
                assert_eq!(state.leases[SHUNTER].client, held.client);
                assert_eq!(state.leases[SHUNTER].requested_speed_mm_per_tick, 0);
                assert_eq!(train(state, SHUNTER).speed_mm_per_tick, 0);
                assert_eq!(locked_resources(state, SHUNTER), locks);
                phone.send(RELEASE);
                phone.expect(&mut gateway, live, "M0-S3<;>");
                Ok(finish(live, &mut clock))
            },
        )
        .unwrap();
        assert_cli_replay(&report);
        let expected = [
            ("acquire", "accepted"),
            ("emergency_stop", "accepted"),
            ("speed", "refused"),
            ("speed", "accepted"),
            ("acquire", "duplicate"),
            ("speed", "refused"),
            ("release", "accepted"),
        ];
        let data = audit_test::read(None, audit_id, expected.len());
        for (line, (action, decision)) in data.lines().zip(expected) {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(row["target"], SHUNTER);
            assert_eq!(row["action"], action);
            assert_eq!(row["decision"], decision);
        }
    }
}

#[test]
fn buffered_throttle_payload_cannot_become_fresh_by_ending_after_reset() {
    let audit_id = getrandom::u64().unwrap();
    let pilot = Some(MaryportPilot::EngineDriverDemo);
    let report = with_maryport_live_pilot(RUN_ID, None, pilot, |live| {
        let local = "127.0.0.1:0".parse().unwrap();
        let mut gateway = Gateway::bind(local, live.roster(), live.locomotives())?;
        gateway.set_audit(Audit::start(audit_id));
        let mut phone = Phone::connect(&gateway, "EngineDriver");
        phone.verify_roster(&mut gateway, live);
        let mut clock = Instant::now();
        start(live, clock);
        let moving = moving_shunter_before_passenger_departure(live, &mut clock);
        let locks = locked_resources(&moving.state, SHUNTER);
        phone.send(ACQUIRE);
        phone.expect(&mut gateway, live, "M0AS3<;>s1");
        let stop = CabRequest::EmergencyStop {
            run_id: RUN_ID,
            client: "operator-desk".into(),
        };
        assert_eq!(live.command(stop, clock)?, Outcome::Applied);
        phone.expect(&mut gateway, live, "M0AS3<;>V0");
        let held = advance_until(live, &mut clock, |snapshot| {
            train(&snapshot.state, SHUNTER).speed_mm_per_tick == 0
        });
        assert_eq!(locked_resources(&held.state, SHUNTER), locks);

        // Only the delimiter arrives after the operator resets the layout.
        phone.send("M0A*<;>qR\nM0A*<;>V63");
        phone.expect(&mut gateway, live, "M0AS3<;>R0");
        let reset = CabRequest::ResetEmergencyStop {
            run_id: RUN_ID,
            client: "operator-desk".into(),
            stop_id: held.state.emergency_stop_id.unwrap(),
        };
        assert_eq!(live.command(reset, clock)?, Outcome::Applied);
        phone.send("\nM0A*<;>qR\n");
        phone.expect(&mut gateway, live, "M0AS3<;>R0");
        let refused = live.snapshot().state;
        assert_eq!(refused.leases[SHUNTER].requested_speed_mm_per_tick, 0);
        assert_eq!(refused.leases[SHUNTER], held.state.leases[SHUNTER]);
        assert_eq!(locked_resources(&refused, SHUNTER), locks);

        phone.send("M0A*<;>V63\n");
        phone.expect(&mut gateway, live, "M0AS3<;>V63");
        let fresh = live.snapshot().state;
        assert_eq!(fresh.leases[SHUNTER].requested_speed_mm_per_tick, 120);
        phone.send("M0A*<;>X\n");
        phone.expect(&mut gateway, live, "M0AS3<;>V0");
        phone.send(RELEASE);
        phone.expect(&mut gateway, live, "M0-S3<;>");
        Ok(finish(live, &mut clock))
    })
    .unwrap();
    assert_cli_replay(&report);
    let data = audit_test::read(None, audit_id, 5);
    let rows: Vec<serde_json::Value> = data
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows[1]["action"], "speed");
    assert_eq!(rows[1]["decision"], "refused");
    assert_eq!(rows[2]["decision"], "accepted");
    assert_eq!(rows[3]["action"], "emergency_stop");
    assert_eq!(rows[3]["decision"], "accepted");
}

#[test]
fn dropped_engine_driver_connection_holds_the_route_until_a_reconciled_reacquisition() {
    let report = with_maryport_live_pilot(
        RUN_ID,
        None,
        Some(MaryportPilot::EngineDriverDemo),
        |live| {
            let mut gateway = Gateway::bind(
                "127.0.0.1:0".parse().unwrap(),
                live.roster(),
                live.locomotives(),
            )?;
            let mut phone = Phone::connect(&gateway, "EngineDriver");
            phone.verify_roster(&mut gateway, live);
            let mut clock = Instant::now();
            start(live, clock);
            let moving = moving_shunter_before_passenger_departure(live, &mut clock);
            phone.send(ACQUIRE);
            phone.expect(&mut gateway, live, "M0+S3<;>");

            drop(phone);
            let mut reconnected = Phone::connect(&gateway, "EngineDriver");
            reconnected.verify_roster(&mut gateway, live);
            let suspended = live.snapshot();
            let stopped_lease = &suspended.state.leases[SHUNTER];
            assert_eq!(stopped_lease.owner, Owner::Suspended);
            assert_eq!(stopped_lease.requested_speed_mm_per_tick, 0);
            assert!(train(&suspended.state, SHUNTER).speed_mm_per_tick > 0);
            assert_eq!(
                locked_resources(&suspended.state, SHUNTER),
                locked_resources(&moving.state, SHUNTER)
            );

            reconnected.send(ACQUIRE);
            reconnected.expect(
                &mut gateway,
                live,
                "HMAutomation cannot reconcile this train state",
            );
            assert_eq!(live.snapshot().state, suspended.state);

            let stopped = advance_until(live, &mut clock, |snapshot| {
                train(&snapshot.state, SHUNTER).speed_mm_per_tick == 0
            });
            assert_eq!(stopped.state.leases[SHUNTER].owner, Owner::Suspended);
            assert_eq!(
                locked_resources(&stopped.state, SHUNTER),
                locked_resources(&moving.state, SHUNTER)
            );
            let passenger_running = advance_until(live, &mut clock, |snapshot| {
                train(&snapshot.state, PASSENGER).speed_mm_per_tick > 0
            });
            assert_eq!(
                passenger_running.state.leases[SHUNTER].owner,
                Owner::Suspended
            );
            assert_eq!(
                train(&passenger_running.state, SHUNTER),
                train(&stopped.state, SHUNTER)
            );
            assert_eq!(
                locked_resources(&passenger_running.state, SHUNTER),
                locked_resources(&moving.state, SHUNTER)
            );

            reconnected.send(ACQUIRE);
            reconnected.expect(&mut gateway, live, "M0+S3<;>");
            reconnected.expect(&mut gateway, live, "M0AS3<;>V0");
            let recovered = live.snapshot();
            assert_eq!(recovered.state.railway, passenger_running.state.railway);
            assert_eq!(recovered.state.leases[SHUNTER].owner, Owner::Manual);
            assert!(recovered.state.leases[SHUNTER].epoch > stopped_lease.epoch);
            reconnected.send("M0A*<;>V63\n");
            reconnected.expect(&mut gateway, live, "M0AS3<;>V63");
            let resumed = advance_until(live, &mut clock, |snapshot| {
                train(&snapshot.state, SHUNTER).speed_mm_per_tick == 120
            });
            reconnected.send(RELEASE);
            reconnected.expect(&mut gateway, live, "M0-S3<;>");
            assert_eq!(live.snapshot().state.railway, resumed.state.railway);

            let report = finish(live, &mut clock);
            let disconnect = report
                .handover
                .scenario
                .events
                .iter()
                .position(|event| matches!(event, HandoverEvent::Disconnect { .. }))
                .expect("a network disconnect in the recording");
            assert_eq!(
                report.handover.steps[disconnect].commands,
                [ShuntingCommand::SetSpeed {
                    locomotive: SHUNTER.to_owned(),
                    speed_mm_per_tick: 0,
                }]
            );
            assert_eq!(
                report.handover.steps[disconnect + 1].outcome,
                Some(Outcome::Unreconciled)
            );
            Ok(report)
        },
    )
    .unwrap();
    assert_cli_replay(&report);
}
