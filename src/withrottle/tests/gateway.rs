//! Drive the nonblocking gateway on loopback, advancing railway time explicitly.

use super::super::*;
use crate::handover::PointProofConfig;

fn prelude() -> HandoverScenario {
    serde_json::from_str(include_str!("../../../tests/fixtures/b04_live.json")).unwrap()
}

fn run(plan: HandoverScenario, exercise: impl FnOnce(&mut Gateway, &mut Session<'_>)) {
    with_session(&plan, |session| {
        for event in &plan.events {
            session.apply(event);
        }
        let local = "127.0.0.1:0".parse().unwrap();
        let mut gateway = Gateway::bind(local, &plan.roster, &plan.locomotives)?;
        exercise(&mut gateway, session);
        Ok(())
    })
    .unwrap();
}

const HELLO: &str = "VN2.0\nHtMaryport simulator\nRL2]\\[shunter}|{3}|{S]\\[main-train}|{4}|{S\n\
                     PPA1\n*10\nHTModelRailwayControl\n";
const MOVING: &str = "M0+S3<;>\nM0AS3<;>V126\nM0AS3<;>R0\nM0AS3<;>s1\n";

impl Gateway {
    fn connect_cab(&mut self, session: &mut Session<'_>) -> TcpStream {
        let address = self.local_addr().unwrap();
        let mut cab = TcpStream::connect_timeout(&address, Duration::from_secs(3)).unwrap();
        cab.set_nonblocking(true).unwrap();
        cab.set_nodelay(true).unwrap();
        self.exchange(session, &mut cab, b"", HELLO);
        cab
    }

    // Replies can span multiple polls, including a queued reply just before EOF.
    fn exchange(&mut self, session: &mut Session<'_>, cab: &mut TcpStream, tx: &[u8], rx: &str) {
        cab.write_all(tx).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut received = Vec::new();
        let mut bytes = [0; 1024];
        loop {
            self.poll(session).unwrap();
            match cab.read(&mut bytes) {
                Ok(0) => break,
                Ok(n) => {
                    received.extend_from_slice(&bytes[..n]);
                    if received.len() >= rx.len() {
                        break;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => thread::yield_now(),
                Err(error) => panic!("WiThrottle receive failed: {error}"),
            }
            assert!(Instant::now() < deadline, "missing response to {tx:?}");
        }
        assert_eq!(String::from_utf8(received).unwrap(), rx);
    }
}

#[test]
fn bad_rosters_and_manual_preludes_are_refused_before_listening() {
    let mut plan = prelude();
    let duplicate = "Duplicate WiThrottle roster address or locomotive";
    let missing = "WiThrottle roster locomotive does not exist";
    for (name, address, reason) in [
        ("main-train", "S3", duplicate),
        ("shunter", "S4", duplicate),
        ("unknown", "S4", missing),
        ("main-train", "S128", "Invalid locomotive address"),
    ] {
        plan.roster[1].locomotive = name.into();
        plan.roster[1].address = address.into();
        let error = build_roster(&plan.roster, &plan.locomotives).err().unwrap();
        assert_eq!(error, reason);
    }
    let mut plan = prelude();
    plan.locomotives[1].id = "main<;>train".into();
    plan.roster[1].locomotive = plan.locomotives[1].id.clone();
    let local = "127.0.0.1:0".parse().unwrap();
    let result = Gateway::bind(local, &plan.roster, &plan.locomotives);
    let delimiter = "Locomotive name contains a WiThrottle delimiter";
    assert_eq!(result.err().unwrap(), delimiter);

    let mut plan = prelude();
    plan.events.push(HandoverEvent::Acquire {
        locomotive: "shunter".into(),
        client: "old desk".into(),
    });
    let listener = TcpListener::bind(local).unwrap();
    let occupied = listener.local_addr().unwrap();
    let result = serve_withrottle(&plan, occupied, Duration::from_secs(1));
    assert_eq!(
        result.unwrap_err(),
        "Live WiThrottle prelude must contain only automatic events"
    );
}

#[test]
fn malformed_frames_do_not_drive_the_selected_train_or_hide_the_next_query() {
    run(prelude(), |gateway, session| {
        let mut cab = gateway.connect_cab(session);
        gateway.exchange(session, &mut cab, b"MT+S3<;>S3\r\n", MOVING);
        let acquired = session.state();
        let absent = "Locomotive is not on the simulation roster";
        let wrong = "Locomotive is not selected on this throttle";
        for (frame, reason) in [
            ("*-", "Heartbeat monitoring is required"),
            ("PPA0", "Unsupported WiThrottle command"),
            ("M0A*<;>V12\t", "Invalid control character"),
            ("M0AS3", "Missing <;> delimiter"),
            ("M0<;>V1", "Invalid throttle header"),
            ("MZA*<;>V1", "Invalid throttle slot"),
            ("M0+*<;>S3", "Select a locomotive address first"),
            ("M0+S3<;>E", "Missing roster name"),
            ("M0+S3<;>S4", "Selection does not match address"),
            ("M0+S3<;>Emain-train", absent),
            ("M0+L10239<;>L10239", absent),
            ("M0AL10240<;>V1", "Invalid locomotive address"),
            ("M0AS4<;>V1", wrong),
            ("M0A*<;>V-2", "Invalid speed step"),
            ("M0A*<;>V-01", "Invalid speed step"),
            ("M0A*<;>V-1x", "Invalid speed step"),
            ("M0A*<;>V127", "Speed step outside 0 to 126"),
            ("M0A*<;>R2", "Unsupported throttle action"),
            ("M0SS3<;>S3", "Unsupported throttle command"),
        ] {
            let input = format!("{frame}\nM0A*<;>qV\n");
            let expected = format!("HM{reason}\nM0AS3<;>V126\n");
            gateway.exchange(session, &mut cab, input.as_bytes(), &expected);
            assert_eq!(session.state(), acquired, "{frame}");
        }
        gateway.exchange(
            session,
            &mut cab,
            b"\xff\nPPA\nRL\n",
            "HMExpected UTF-8 WiThrottle command\nPPA1\n\
             RL2]\\[shunter}|{3}|{S]\\[main-train}|{4}|{S\n",
        );
        assert_eq!(session.state(), acquired);

        // Unlike a rejected command, an overlong frame drops the lease.
        gateway.exchange(session, &mut cab, &[b'N'; 1025], "");
        let lost = session.state();
        assert_eq!(lost.leases["shunter"].owner, Owner::Suspended);
        assert_eq!(lost.leases["shunter"].requested_speed_mm_per_tick, 0);
        assert_eq!(lost.railway.locks, acquired.railway.locks);
    });
}

#[test]
fn reselection_does_not_steal_a_slot_and_quit_drains_the_stop_reply() {
    run(prelude(), |gateway, session| {
        let mut cab = gateway.connect_cab(session);
        gateway.exchange(session, &mut cab, b"M0+S3<;>Eshunter\n", MOVING);
        let acquired = session.state();
        gateway.exchange(session, &mut cab, b"MT+S3<;>S3\n", MOVING);
        gateway.exchange(
            session,
            &mut cab,
            b"M0+S4<;>S4\nMSA*<;>V1\nMGA*<;>V1\n",
            "HMRelease the current locomotive before selecting another\n\
             HMNo locomotive selected\nHMNo locomotive selected\n",
        );
        gateway.exchange(
            session,
            &mut cab,
            b"M0A*<;>R1\nM0A*<;>R0\nM0A*<;>s1\n",
            "HMDirection change denied under this movement authority\nM0AS3<;>R0\nM0AS3<;>s1\n",
        );
        assert_eq!(session.state(), acquired);
        gateway.exchange(session, &mut cab, b"M0A*<;>X\nQ\n", "M0AS3<;>V0\n");
        gateway.exchange(session, &mut cab, b"", "");
        let lost = session.state();
        assert_eq!(lost.leases["shunter"].owner, Owner::Suspended);
        assert_eq!(lost.leases["shunter"].requested_speed_mm_per_tick, 0);
        assert_eq!(lost.railway.locks, acquired.railway.locks);
    });
}

#[test]
fn full_audit_queue_cannot_hold_back_a_throttle_stop() {
    stop_with_full_audit_queue(b"M0A*<;>X\n");
    stop_with_full_audit_queue(b"M0A*<;>V-1\n");
}

fn stop_with_full_audit_queue(stop: &[u8]) {
    let id = getrandom::u64().unwrap();
    let (audit, write) = Audit::prepare(id, 1);
    run(prelude(), |gateway, session| {
        gateway.set_audit(audit);
        let mut cab = gateway.connect_cab(session);
        gateway.exchange(session, &mut cab, b"M0+S3<;>Eshunter\n", MOVING);
        let moving = session.state();
        assert!(moving.leases["shunter"].requested_speed_mm_per_tick > 0);
        assert!(!moving.railway.locks.is_empty());
        gateway.exchange(session, &mut cab, stop, "M0AS3<;>V0\n");
        let stopping = session.state();
        assert_eq!(stopping.leases["shunter"].requested_speed_mm_per_tick, 0);
        assert_eq!(stopping.railway.locks, moving.railway.locks);
        gateway.exchange(session, &mut cab, stop, "M0AS3<;>V0\n");
        assert_eq!(session.state(), stopping);

        let stopped = session.apply(&HandoverEvent::Tick {}).state;
        let shunter = stopped
            .railway
            .locomotives
            .iter()
            .find(|train| train.id == "shunter")
            .unwrap();
        assert_eq!(shunter.speed_mm_per_tick, 0);
        assert_eq!(stopped.leases["shunter"], stopping.leases["shunter"]);
        for key in ["block:headshunt", "block:goods-siding", "point:xo3-yard"] {
            assert_eq!(moving.railway.locks[key].locomotive, "shunter");
            assert_eq!(stopped.railway.locks[key], moving.railway.locks[key]);
        }
    });
    // The writer could not drain a single decision until the stop was observed.
    write();
    let path = crate::audit_test::journal(None, id);
    let count = std::fs::read_to_string(path.with_extension("count")).unwrap();
    assert_eq!(count.trim(), "3");
    let retained = std::fs::read_to_string(path).unwrap();
    assert_eq!(retained.lines().count(), 1);
    let only: serde_json::Value = serde_json::from_str(&retained).unwrap();
    assert_eq!(only["action"], "acquire");
}

#[test]
fn engine_driver_stops_preserve_ownership_and_distinguish_ordinary_zero_in_the_audit() {
    let id = getrandom::u64().unwrap();
    let stops = [
        ("V0", "speed"),
        ("V-1", "emergency_stop"),
        ("V-1", "emergency_stop"),
        ("V0", "speed"),
        ("X", "emergency_stop"),
        ("X", "emergency_stop"),
        ("V0", "speed"),
        ("I", "speed"),
    ];
    run(prelude(), |gateway, session| {
        gateway.set_audit(Audit::start(id));
        let mut cab = gateway.connect_cab(session);
        gateway.exchange(session, &mut cab, b"M0+S3<;>S3\n", MOVING);
        let mut expected = session.state();
        let denied = "HMNo locomotive selected\n";
        gateway.exchange(session, &mut cab, b"M1A*<;>V-1\n", denied);
        assert_eq!(session.state(), expected);
        gateway.exchange(
            session,
            &mut cab,
            b"M0AS4<;>V-1\n",
            "HMLocomotive is not selected on this throttle\n",
        );
        assert_eq!(session.state(), expected);

        // Before a tick only the selected locomotive's demand may change.
        let lease = expected.leases.get_mut("shunter").unwrap();
        assert_eq!(lease.requested_speed_mm_per_tick, 250);
        lease.requested_speed_mm_per_tick = 0;
        for (value, _) in stops {
            let frame = format!("M0A*<;>{value}\n");
            gateway.exchange(session, &mut cab, frame.as_bytes(), "M0AS3<;>V0\n");
            assert_eq!(session.state(), expected, "{value}");
        }
    });

    let records = crate::audit_test::read(None, id, 3 + stops.len());
    let rows: Vec<serde_json::Value> = records
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows[0]["action"], "acquire");
    for (row, target) in rows[1..3].iter().zip(["unknown", "main-train"]) {
        assert_eq!(row["action"], "emergency_stop");
        assert_eq!(row["target"], target);
        assert_eq!(row["decision"], "refused");
    }
    for (row, (_, action)) in rows[3..].iter().zip(stops) {
        assert_eq!(row["action"], action);
        assert_eq!(row["target"], "shunter");
        assert_eq!(row["decision"], "accepted");
        assert_eq!(row["motion"]["requested_mm_per_tick"], 0);
        assert_eq!(row["motion"]["observed_mm_per_tick"], 250);
    }
}

#[test]
fn malformed_speed_stop_and_quit_retain_separate_private_decisions() {
    let id = getrandom::u64().unwrap();
    run(prelude(), |gateway, session| {
        gateway.set_audit(Audit::start(id));
        let mut cab = gateway.connect_cab(session);
        gateway.exchange(session, &mut cab, b"M0+S3<;>Eshunter\n", MOVING);
        let acquired = session.state();
        gateway.exchange(
            session,
            &mut cab,
            b"M0A*<;>Vprivate-value\nM0AS3<;>V127\nMZA*<;>V1\nM0+*<;>S3\n",
            "HMInvalid speed step\nHMSpeed step outside 0 to 126\n\
             HMInvalid throttle slot\nHMSelect a locomotive address first\n",
        );
        gateway.exchange(
            session,
            &mut cab,
            b"M0-S3<;>private-value\nM0AS3<;>R2\n",
            "HMUnsupported throttle command\nHMUnsupported throttle action\n",
        );
        assert_eq!(session.state(), acquired);
        gateway.exchange(
            session,
            &mut cab,
            b"M0A*<;>R0\nM0A*<;>V126\n",
            "M0AS3<;>R0\nM0AS3<;>V126\n",
        );
        gateway.exchange(session, &mut cab, b"MT+S3<;>S3\n", MOVING);
        gateway.exchange(session, &mut cab, b"M0-*<;>r\n", "M0-S3<;>\n");
        gateway.exchange(session, &mut cab, b"M0+S3<;>S3\n", MOVING);
        gateway.exchange(
            session,
            &mut cab,
            b"M0A*<;>Vprivate-value\nM0A*<;>X\nQ\n",
            "HMInvalid speed step\nM0AS3<;>V0\n",
        );
        gateway.exchange(session, &mut cab, b"", "");
        let lost = session.state();
        assert_eq!(lost.leases["shunter"].owner, Owner::Suspended);
        assert_eq!(lost.leases["shunter"].requested_speed_mm_per_tick, 0);
        assert_eq!(lost.railway.locks, acquired.railway.locks);
    });

    let expected = [
        ("acquire", "shunter", "accepted"),
        ("speed", "shunter", "refused"),
        ("speed", "shunter", "refused"),
        ("unknown", "unknown", "refused"),
        ("acquire", "unknown", "refused"),
        ("release", "shunter", "refused"),
        ("direction", "shunter", "refused"),
        ("direction", "shunter", "accepted"),
        ("speed", "shunter", "accepted"),
        ("acquire", "shunter", "duplicate"),
        ("release", "shunter", "accepted"),
        ("acquire", "shunter", "accepted"),
        ("speed", "shunter", "refused"),
        ("emergency_stop", "shunter", "accepted"),
        ("disconnect", "railway", "accepted"),
    ];
    let records = crate::audit_test::read(None, id, expected.len());
    assert!(!records.contains("private-value"));
    let rows: Vec<serde_json::Value> = records
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for (row, (action, target, decision)) in rows.iter().zip(expected) {
        assert_eq!(row["action"], action);
        assert_eq!(row["target"], target);
        assert_eq!(row["decision"], decision);
    }
    for row in &rows[1..7] {
        assert_eq!(row["revision"], rows[0]["revision"]);
    }
    assert_eq!(rows[12]["revision"], rows[11]["revision"]);
    assert_eq!(rows[1]["reason"], "Invalid speed step");
    assert_eq!(rows[9]["duplicate_of"], 1);
    assert!(rows[11]["duplicate_of"].is_null());
    assert_eq!(rows[14]["reason"], "quit");
    assert_eq!(rows[14]["transfers"][0]["previous"], "manual");
    assert_eq!(rows[14]["transfers"][0]["new"], "suspended");
}

#[test]
fn lost_proof_stops_the_cab_and_requires_both_acknowledgements() {
    let mut plan = prelude();
    plan.events.truncate(1);
    plan.point_proof = Some(PointProofConfig {
        point: "xo3-yard".into(),
    });
    run(plan, |gateway, session| {
        let mut cab = gateway.connect_cab(session);
        gateway.exchange(
            session,
            &mut cab,
            b"M0+S3<;>S3\nM0A*<;>V63\n",
            "M0+S3<;>\nM0AS3<;>V0\nM0AS3<;>R1\nM0AS3<;>s1\nM0AS3<;>V63\n",
        );
        let locks = session.state().railway.locks;
        let block = "headshunt".to_owned();
        let point = "xo3-yard".to_owned();
        session.apply(&HandoverEvent::DetectorLost {
            block: block.clone(),
        });
        session.apply(&HandoverEvent::PointFeedbackFailed {
            point: point.clone(),
        });
        session.apply(&HandoverEvent::Tick {});
        gateway.exchange(session, &mut cab, b"", "M0AS3<;>V0\n");
        session.apply(&HandoverEvent::DetectorFresh {
            block: block.clone(),
        });
        let speed = b"M0A*<;>V63\n";
        gateway.exchange(
            session,
            &mut cab,
            speed,
            "HMDetector feedback must be fresh and acknowledged\n",
        );
        session.apply(&HandoverEvent::AcknowledgeDetector { block });
        session.apply(&HandoverEvent::RestorePointFeedback {
            point: point.clone(),
        });
        gateway.exchange(
            session,
            &mut cab,
            speed,
            "HMPoint feedback must match and be acknowledged\n",
        );
        let held = session.state();
        assert_eq!(held.leases["shunter"].requested_speed_mm_per_tick, 0);
        assert_eq!(session.state().railway.locks, locks);
        session.apply(&HandoverEvent::AcknowledgePointProof { point });
        gateway.exchange(session, &mut cab, speed, "M0AS3<;>V63\n");
        session.apply(&HandoverEvent::EmergencyStop {});
        gateway.exchange(session, &mut cab, b"", "M0AS3<;>V0\n");
        let emergency = "HMEmergency stop is active\n";
        gateway.exchange(session, &mut cab, speed, emergency);
        assert_eq!(session.state().railway.locks, locks);
    });
}

#[test]
fn a_revoked_slot_cannot_drive_after_reconnect_or_host_reset() {
    run(prelude(), |gateway, session| {
        let mut cab = gateway.connect_cab(session);
        gateway.exchange(session, &mut cab, b"M0+S3<;>S3\n", MOVING);
        let first = session.state().leases["shunter"].clone();
        session.apply(&HandoverEvent::Disconnect {
            client: first.client.unwrap(),
        });
        gateway.exchange(session, &mut cab, b"", "M0-S3<;>\n");
        let denied = "HMNo locomotive selected\n";
        gateway.exchange(session, &mut cab, b"M0A*<;>I\n", denied);
        let revoked = session.state();
        gateway.exchange(session, &mut cab, b"M0A*<;>V-1\n", denied);
        assert_eq!(session.state(), revoked);
        gateway.reset_clients();
        gateway.exchange(session, &mut cab, b"", "");

        let mut next = gateway.connect_cab(session);
        gateway.exchange(
            session,
            &mut next,
            b"M0+S3<;>S3\n",
            "HMAutomation cannot reconcile this train state\n",
        );
        session.apply(&HandoverEvent::Tick {});
        gateway.exchange(
            session,
            &mut next,
            b"M0+S3<;>S3\n",
            "M0+S3<;>\nM0AS3<;>V0\nM0AS3<;>R0\nM0AS3<;>s1\n",
        );
        let recovered = session.state();
        assert!(recovered.leases["shunter"].epoch > first.epoch);
        assert_eq!(recovered.leases["shunter"].owner, Owner::Manual);
        assert!(recovered.railway.locks.contains_key("point:xo3-yard"));
    });
}
