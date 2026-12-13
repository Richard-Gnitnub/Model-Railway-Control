use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::process::{Command as ProcessCommand, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use model_railway_control::dcc_ex::{
    Adapter, BlockSensor, Command, ControlLimits, FeedbackConfig, Occupancy, PointSensors,
    StationEvent,
};
use model_railway_control::passing_loop::PointPosition;
use model_railway_control::shunting::Direction;
use serde_json::{Value, json};

const IO_TIMEOUT: Duration = Duration::from_secs(1);
const AGE: Duration = Duration::from_secs(10);
const CLEAR_NORMAL: &[u8] = b"<q 12><Q 13><Q 21><q 22>";

struct Station {
    adapter: Adapter,
    peer: TcpStream,
}

impl Station {
    fn new(control: bool, age: Duration) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let endpoint = listener.local_addr().unwrap();
        let limits = control.then(|| ControlLimits {
            track: 'A',
            cab_speed_limits: BTreeMap::from([(3, 5)]),
        });
        let feedback = FeedbackConfig {
            blocks: vec![
                BlockSensor {
                    block: "approach".into(),
                    sensor: 12,
                    occupied_when_active: true,
                },
                BlockSensor {
                    block: "holding".into(),
                    sensor: 13,
                    occupied_when_active: false,
                },
            ],
            points: vec![PointSensors {
                id: 31,
                normal: 21,
                reverse: 22,
            }],
            max_age: age,
        };
        let adapter = Adapter::connect(endpoint, IO_TIMEOUT, feedback, limits).unwrap();
        let (peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
        peer.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
        Self { adapter, peer }
    }

    fn report(&mut self, bytes: &[u8], expected_count: usize) -> Vec<StationEvent> {
        self.peer.write_all(bytes).unwrap();
        let deadline = Instant::now() + IO_TIMEOUT;
        let mut events = Vec::new();
        while events.len() < expected_count {
            let wait = deadline.saturating_duration_since(Instant::now());
            assert!(!wait.is_zero(), "reports did not arrive: {events:?}");
            events.extend(self.adapter.receive(wait).unwrap());
        }
        assert_eq!(events.len(), expected_count);
        events
    }

    fn finish(self, expected: &[u8]) {
        let Self { adapter, mut peer } = self;
        drop(adapter);
        let mut requests = Vec::new();
        peer.read_to_end(&mut requests).unwrap();
        assert_eq!(requests, expected);
    }
}

fn speed(address: u16, step: u8) -> Command {
    Command::SetSpeed {
        address,
        step,
        direction: Direction::Forward,
    }
}

fn throw(id: u16) -> Command {
    Command::SetTurnout {
        id,
        position: PointPosition::Reverse,
    }
}

fn denied(adapter: &mut Adapter, command: Command) {
    assert_eq!(
        adapter.send(command).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}

fn assert_unknown(adapter: &Adapter) {
    let snapshot = adapter.feedback();
    assert_eq!(snapshot.occupancy["approach"], Occupancy::Unknown);
    assert_eq!(snapshot.occupancy["holding"], Occupancy::Unknown);
    assert_eq!(snapshot.points[&31], None);
}

#[test]
fn observation_frames_do_not_turn_actuator_or_cab_reports_into_sensor_feedback() {
    let mut station = Station::new(false, AGE);
    assert_unknown(&station.adapter);
    assert_eq!(
        station.adapter.send(Command::QueryStatus).unwrap().command,
        Command::QueryStatus
    );
    station.adapter.send(Command::QuerySensors).unwrap();
    station.peer.write_all(b"<Q 1").unwrap();
    assert!(station.adapter.receive(IO_TIMEOUT).unwrap().is_empty());
    assert_unknown(&station.adapter);

    let events = station.report(b"2><H 31 1><l 3 0 131 0><p1 A><O><Q 13 4 1>", 6);
    assert_eq!(
        events[0],
        StationEvent::Sensor {
            id: 12,
            active: true
        }
    );
    assert_eq!(
        events[1],
        StationEvent::TurnoutReported {
            id: 31,
            position: PointPosition::Reverse,
        }
    );
    assert_eq!(
        events[2],
        StationEvent::CabReported {
            address: 3,
            speed_byte: 131,
            direction: Direction::Forward,
        }
    );
    assert_eq!(
        events[3],
        StationEvent::PowerReported {
            on: true,
            track: Some('A')
        }
    );
    assert_eq!(events[4], StationEvent::StationOk);
    assert!(matches!(events[5], StationEvent::Other { .. }));
    let snapshot = station.adapter.feedback();
    assert_eq!(snapshot.occupancy["approach"], Occupancy::Occupied);
    assert_eq!(snapshot.occupancy["holding"], Occupancy::Unknown);
    assert_eq!(snapshot.points[&31], None);

    station.report(b"<Q 13><Q 21><q 22>", 3);
    let snapshot = station.adapter.feedback();
    assert_eq!(snapshot.occupancy["holding"], Occupancy::Clear);
    assert_eq!(snapshot.points[&31], Some(PointPosition::Normal));
    assert_eq!(
        station.adapter.arm_control().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    denied(&mut station.adapter, speed(3, 1));
    denied(&mut station.adapter, throw(31));
    denied(&mut station.adapter, Command::EmergencyStop);
    station.finish(b"<s><Q>");
}

#[test]
fn control_requires_arming_and_configured_limits_and_a_throw_invalidates_old_point_feedback() {
    let mut station = Station::new(true, AGE);
    assert_eq!(
        station.adapter.arm_control().unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    station.report(CLEAR_NORMAL, 4);
    station.report(b"<p1 A>", 1);
    assert_unknown(&station.adapter);
    station.report(CLEAR_NORMAL, 4);
    denied(&mut station.adapter, speed(3, 1));
    station.adapter.arm_control().unwrap();
    denied(&mut station.adapter, speed(3, 6));
    denied(&mut station.adapter, speed(4, 1));
    denied(&mut station.adapter, throw(32));
    assert_eq!(
        station.adapter.send(speed(3, 5)).unwrap().command,
        speed(3, 5)
    );
    station.adapter.send(speed(3, 0)).unwrap();
    station.adapter.send(throw(31)).unwrap();
    assert_eq!(station.adapter.feedback().points[&31], None);
    station.report(b"<H 31 1><q 21>", 2);
    assert_eq!(station.adapter.feedback().points[&31], None);
    denied(&mut station.adapter, speed(3, 1));
    station.report(b"<Q 22>", 1);
    assert_eq!(
        station.adapter.feedback().points[&31],
        Some(PointPosition::Reverse)
    );
    denied(&mut station.adapter, speed(3, 1));
    station.adapter.arm_control().unwrap();
    station.adapter.send(speed(3, 1)).unwrap();
    station.finish(b"<t 3 5 1><t 3 0 1><T 31 1><t 3 1 1>");
}

#[test]
fn unrelated_power_reports_cannot_authorise_motion_and_power_loss_requires_reconciliation() {
    let mut station = Station::new(true, AGE);
    station.report(b"<p1><p1 MAIN><p1 B>", 3);
    station.report(CLEAR_NORMAL, 4);
    station.adapter.arm_control().unwrap();
    denied(&mut station.adapter, speed(3, 1));
    station.report(b"<p1 A>", 1);
    station.report(CLEAR_NORMAL, 4);
    denied(&mut station.adapter, speed(3, 1));
    station.adapter.arm_control().unwrap();
    station.adapter.send(speed(3, 1)).unwrap();

    station.report(b"<p0 A>", 1);
    assert_unknown(&station.adapter);
    station.report(b"<p1 A>", 1);
    station.report(CLEAR_NORMAL, 4);
    denied(&mut station.adapter, speed(3, 1));
    station.adapter.arm_control().unwrap();
    station.adapter.send(speed(3, 1)).unwrap();
    station.finish(b"<t 3 1 1><t 3 1 1>");
}

#[test]
fn idle_feedback_expires_and_fresh_reports_require_explicit_rearming() {
    let age = Duration::from_millis(200);
    let mut station = Station::new(true, age);
    station.report(b"<p1 A>", 1);
    station.report(CLEAR_NORMAL, 4);
    station.adapter.arm_control().unwrap();
    assert!(
        station
            .adapter
            .receive(age + Duration::from_millis(25))
            .unwrap()
            .is_empty()
    );
    assert_unknown(&station.adapter);

    // Refresh everything without attempting a movement during the stale interval.
    station.report(b"<p1 A>", 1);
    station.report(CLEAR_NORMAL, 4);
    denied(&mut station.adapter, speed(3, 1));
    station.adapter.send(speed(3, 0)).unwrap();
    station.adapter.send(Command::EmergencyStop).unwrap();
    assert_unknown(&station.adapter);
    station.finish(b"<t 3 0 1><!>");
}

#[test]
fn turnout_disagreement_retires_the_old_position_and_control_authorisation() {
    let mut station = Station::new(true, AGE);
    station.report(b"<p1 A>", 1);
    station.report(CLEAR_NORMAL, 4);
    station.adapter.arm_control().unwrap();
    station.report(b"<H 31 1>", 1);
    assert_eq!(station.adapter.feedback().points[&31], None);
    assert_eq!(
        station.adapter.feedback().occupancy["approach"],
        Occupancy::Clear
    );

    station.report(b"<q 21><Q 22>", 2);
    assert_eq!(
        station.adapter.feedback().points[&31],
        Some(PointPosition::Reverse)
    );
    denied(&mut station.adapter, speed(3, 1));
    station.finish(b"");
}

#[test]
fn station_error_and_eof_invalidate_the_observation_set() {
    let mut station = Station::new(true, AGE);
    station.report(b"<p1 A>", 1);
    station.report(CLEAR_NORMAL, 4);
    station.adapter.arm_control().unwrap();
    assert_eq!(station.report(b"<X>", 1), [StationEvent::StationError]);
    assert_unknown(&station.adapter);
    station.report(CLEAR_NORMAL, 4);
    denied(&mut station.adapter, speed(3, 1));

    station.peer.shutdown(Shutdown::Write).unwrap();
    assert_eq!(
        station.adapter.receive(IO_TIMEOUT).unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
    assert_unknown(&station.adapter);
    assert_eq!(
        station
            .adapter
            .send(Command::QueryStatus)
            .unwrap_err()
            .kind(),
        ErrorKind::NotConnected
    );
    station.finish(b"");
}

#[test]
fn malformed_and_truncated_frames_close_the_session_without_accepting_a_partial_observation() {
    for (frame, expected) in [
        (&b"<Q invalid>"[..], ErrorKind::InvalidData),
        (&b"<Q 12"[..], ErrorKind::UnexpectedEof),
    ] {
        let mut station = Station::new(true, AGE);
        station.report(CLEAR_NORMAL, 4);
        assert!(station.adapter.feedback().all_known());
        station.peer.write_all(frame).unwrap();
        station.peer.shutdown(Shutdown::Write).unwrap();

        let deadline = Instant::now() + IO_TIMEOUT;
        let failure = loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            assert!(!wait.is_zero(), "the faulty connection did not close");
            match station.adapter.receive(wait) {
                Err(error) => break error,
                Ok(events) => assert!(events.is_empty()),
            }
        };
        assert_eq!(failure.kind(), expected);
        assert_unknown(&station.adapter);
        station.finish(b"");
    }
}

#[test]
fn cli_probe_queries_a_loopback_station_and_keeps_reports_separate_from_feedback() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = listener.local_addr().unwrap();
    let config = json!({
        "endpoint": endpoint.to_string(),
        "timeout_ms": 300,
        "max_feedback_age_ms": 10_000,
        "blocks": [{"block": "approach", "sensor": 12, "occupied_when_active": true}],
        "points": [{"id": 31, "normal": 21, "reverse": 22}],
    });
    let mut probe = ProcessCommand::new(env!("CARGO_BIN_EXE_model-railway-control"))
        .args(["probe-dcc-ex", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    probe
        .stdin
        .take()
        .unwrap()
        .write_all(config.to_string().as_bytes())
        .unwrap();

    let deadline = Instant::now() + IO_TIMEOUT;
    let mut peer = loop {
        match listener.accept() {
            Ok((peer, _)) => break peer,
            Err(error) if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(error) => panic!("probe did not connect to its loopback station: {error}"),
        }
    };
    peer.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
    let mut commands = [0; 6];
    peer.read_exact(&mut commands).unwrap();
    assert_eq!(&commands, b"<s><Q>");
    peer.write_all(b"<iDCC-EX mock><p0 A><H 31 1><Q 12><Q 21><q 22>")
        .unwrap();

    let output = probe.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["events"].as_array().unwrap().len(), 6);
    assert_eq!(report["events"][2]["type"], "turnout_reported");
    assert_eq!(report["events"][2]["position"], "reverse");
    assert_eq!(report["feedback"]["occupancy"]["approach"], "occupied");
    assert_eq!(report["feedback"]["points"]["31"], "normal");
    let mut extra = Vec::new();
    peer.read_to_end(&mut extra).unwrap();
    assert!(extra.is_empty());
}
