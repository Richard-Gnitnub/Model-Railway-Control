//! Loopback failure handling, phone permissions and completed session replay.

use super::*;
use crate::maryport_http::timeouts::{CAB, RUN, exchange, post};
use model_railway_control::maryport_live::{OperatingSessionReport, replay_operating_session};

#[test]
fn invalid_cab_requests_cannot_start_or_record_a_session() -> Result<(), String> {
    let mut server = test_server();
    let start = json!({"action":"start", "client":CAB, "run_id":RUN});
    let valid = post(&server, &start);
    let (head, _) = valid.split_once("Content-Length:").unwrap();
    let length = start.to_string().len();
    let target = "X-Maryport-Locomotive: shunter\r\nContent-Type:";
    let get = format!("GET /api/state HTTP/1.1\r\nHost: {}\r\n", server.host);
    let rejected = [
        (valid.replacen("POST", "PUT", 1), 405),
        (valid.replace("HTTP/1.1", "HTTP/1.0"), 400),
        (valid.replace("Host:", "Host: other"), 403),
        (valid.replace("application/json", "text/plain"), 415),
        (valid.replace("Content-Type:", target), 400),
        (format!("{head}Transfer-Encoding: chunked\r\n\r\n"), 400),
        (format!("{head}Content-Length: invalid\r\n\r\n"), 400),
        (format!("{head}Content-Length: 1025\r\n\r\n"), 413),
        (format!("{head}\r\n{start}"), 411),
        (format!("{get}Content-Length: {length}\r\n\r\n{start}"), 400),
        ("x".repeat(HEADER_LIMIT), 431),
        (post(&server, &json!({"action":"start"})), 400),
    ];
    with_maryport_live_features(RUN, None, None, LiveFeatures::default(), |live| {
        let initial = live.report();
        for (request, expected) in rejected {
            let (code, reply) = exchange(&mut server, live, &request, true);
            assert_eq!(code, expected, "{reply}");
            assert!(reply["error"].is_string());
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.report(), initial);
        }
        let (code, reply) = exchange(&mut server, live, &valid, true);
        assert_eq!(code, 200);
        assert_eq!(reply["outcome"], "applied");
        assert_eq!(live.snapshot().status, LiveStatus::Running);
        Ok(())
    })
}

#[test]
fn local_stop_waiting_behind_start_prevents_running_before_the_first_tick() {
    check_local_start(
        0,
        "Command superseded by emergency stop.",
        "superseded_by_stop",
    );
}

#[test]
fn a_stop_beyond_a_full_listener_batch_cannot_be_beaten_by_a_start() {
    check_local_start(
        16,
        "Start order is uncertain. Check the cab state.",
        "ordering_uncertain",
    );
}

fn check_local_start(views: usize, message: &str, reason: &str) {
    let run = getrandom::u64().unwrap();
    let mut server = test_server_for(run);
    server.phone = None;
    server.interval = Duration::from_millis(1);
    let addr = server.listener.local_addr().unwrap();
    let timeout = Duration::from_secs(3);
    let send = |message: &str| {
        let mut socket = TcpStream::connect(addr).unwrap();
        socket.set_read_timeout(Some(timeout)).unwrap();
        socket.write_all(message.as_bytes()).unwrap();
        socket
    };
    let command = |action| post(&server, &json!({"action":action,"client":CAB,"run_id":RUN}));
    let start = command("start");
    let reset = command("reset");
    let state = format!("GET /api/state HTTP/1.1\r\nHost: {addr}\r\n\r\n");

    // Both complete requests are on the same listener before the writer runs.
    let earlier = send(&start);
    let observers: Vec<_> = (0..views).map(|_| send(&state)).collect();
    let stop = send(&command("emergency_stop"));
    let worker = thread::spawn(move || {
        let pilot = Some(MaryportPilot::Automatic);
        let features = LiveFeatures::default();
        with_maryport_plan(RUN, None, pilot, features, true, |live| {
            let change = server.run(live, None)?;
            assert!(matches!(change, SessionChange::Reset(_)));
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })
    });

    let read = |socket, status: &str| {
        let text = io::read_to_string(socket).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with(status), "{head}");
        serde_json::from_str::<Value>(body).unwrap()
    };
    let current = read(send(&state), "HTTP/1.1 200");
    assert_eq!(current["status"], "ready");
    for observer in observers {
        assert_eq!(read(observer, "HTTP/1.1 200")["status"], "ready");
    }
    let held = read(stop, "HTTP/1.1 409");
    assert_eq!(current["state"], held["snapshot"]["state"]);
    assert_eq!(current["state"]["railway"]["tick"], 0);
    let refused = read(earlier, "HTTP/1.1 409");
    assert_eq!(refused["error"], message);
    assert_eq!(read(send(&start), "HTTP/1.1 200")["outcome"], "applied");
    let until = Instant::now() + Duration::from_secs(15);
    while read(send(&state), "HTTP/1.1 200")["status"] != "complete" {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(10));
    }
    let _reset = send(&reset);
    worker.join().unwrap().unwrap();
    let data = crate::audit_test::read(None, run, 4);
    assert_eq!(data.matches(reason).count(), 1);
    assert_eq!(data.matches("not_running").count(), 1);
}

#[test]
fn only_fresh_local_drills_and_goods_can_start_after_a_waiting_stop() -> Result<(), String> {
    use model_railway_control::maryport_live::CabKind;

    let signals = MaryportPilot::SignalledTimetable;
    let cab = MaryportPilot::LocomotiveCab(CabKind::Class37);
    for (action, pilot) in [
        ("start_drill", signals),
        ("start_xo3_drill", signals),
        ("start_aws_drill", cab),
        ("manual_goods", signals),
    ] {
        let mut server = test_server();
        server.phone = None;
        let features = LiveFeatures::default();
        with_maryport_plan(RUN, None, Some(pilot), features, true, |live| {
            let ready = live.snapshot();
            let mut body = json!({"action":action,"client":CAB,"run_id":RUN});
            if action == "manual_goods" {
                body["operation"] = json!("start");
            }
            let start = post(&server, &body);
            let stop = json!({"action":"emergency_stop","client":CAB,"run_id":RUN});
            let addr = server.listener.local_addr().unwrap();
            let timeout = Some(Duration::from_secs(3));
            let mut earlier = TcpStream::connect(addr).unwrap();
            earlier.set_read_timeout(timeout).unwrap();
            earlier.write_all(start.as_bytes()).unwrap();
            let mut later = TcpStream::connect(addr).unwrap();
            later.set_read_timeout(timeout).unwrap();
            later.write_all(post(&server, &stop).as_bytes()).unwrap();
            let (mut stream, _) = server.listener.accept().unwrap();
            let request = read_request(
                &mut stream,
                &server.host,
                &server.origin,
                &server.audit,
                "cab",
                live.revision(),
            )
            .unwrap();
            server.serve_request(request, Responder::Local(stream), live)?;
            assert_eq!(live.snapshot().status, LiveStatus::Ready);
            assert_eq!(live.snapshot().state, ready.state);
            let refused = io::read_to_string(earlier).unwrap();
            assert!(refused.contains("Command superseded by emergency stop."));
            let stop_reply = io::read_to_string(later).unwrap();
            assert!(stop_reply.starts_with("HTTP/1.1 409"));
            assert_eq!(exchange(&mut server, live, &start, true).0, 200);
            assert_eq!(live.snapshot().status, LiveStatus::Running);
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn stale_reset_preserves_the_download_until_the_current_cab_resets() {
    let mut server = test_server();
    let address = server.listener.local_addr().unwrap();
    let reset = |run_id| {
        let command = json!({"action":"reset", "run_id":run_id, "client":CAB});
        post(&server, &command)
    };
    let stale = reset(RUN - 1);
    let current = reset(RUN);
    let (change, received) = std::sync::mpsc::sync_channel(1);
    // The real request loop remains in charge until it accepts a reset.
    // The client bounds both the response time and the wait for that handoff.
    let worker = thread::spawn(move || {
        let pilot = Some(MaryportPilot::Automatic);
        let features = LiveFeatures::default();
        let result = with_maryport_plan(RUN, None, pilot, features, true, |live| {
            let start = CabRequest::Start {
                run_id: RUN,
                client: CAB.into(),
            };
            let now = Instant::now();
            assert_eq!(live.command(start, now)?, Outcome::Applied);
            for _ in 0..260 {
                live.tick(now);
            }
            assert_eq!(live.snapshot().status, LiveStatus::Complete);
            server.run(live, None)
        });
        change.send(result).unwrap();
    });

    let timeout = Duration::from_secs(15);
    let send = |message: &str| {
        let mut socket = TcpStream::connect_timeout(&address, timeout).unwrap();
        socket.set_read_timeout(Some(timeout)).unwrap();
        socket.set_write_timeout(Some(timeout)).unwrap();
        socket.write_all(message.as_bytes()).unwrap();
        socket
    };
    let mut refused = String::new();
    send(&stale).read_to_string(&mut refused).unwrap();
    assert!(refused.starts_with("HTTP/1.1 409 Conflict"));
    let download = format!("GET /api/replay HTTP/1.1\r\nHost: {address}\r\n\r\n");
    let mut recording = String::new();
    send(&download).read_to_string(&mut recording).unwrap();
    let (headers, body) = recording.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("HTTP/1.1 200 OK"));
    assert!(headers.contains("filename=\"maryport-operating-session.json\""));
    assert!(headers.contains(&format!("Content-Length: {}\r\n", body.len())));
    let report: OperatingSessionReport = serde_json::from_str(body).unwrap();
    assert_eq!(report.operating_session.movements.len(), 13);
    assert_eq!(report.operating_session.tick, 260);
    assert!(replay_operating_session(&report).unwrap() == report);

    let cab = send(&current);
    let result = received.recv_timeout(timeout).unwrap().unwrap();
    let SessionChange::Reset(Responder::Local(reply)) = result else {
        panic!("expected a local cab reset");
    };
    assert_eq!(reply.peer_addr().unwrap(), cab.local_addr().unwrap());
    worker.join().unwrap();
}

#[test]
fn pairing_failure_keeps_the_observer_view_and_replay_permissions_distinct() {
    let mut server = test_server();
    let invitation = server.phone.as_ref().unwrap().metadata(true, false, &[]);
    let (_, code) = invitation["join_url"]
        .as_str()
        .unwrap()
        .split_once("#join=")
        .unwrap();
    with_maryport_live_features(12, None, None, LiveFeatures::default(), |live| {
        let initial = live.report();
        let mut call = |path: &str, credential: Option<&str>, body: Option<Value>| {
            let (reply, response) = mpsc::sync_channel(1);
            let mut request = test_request(path, body);
            request.credential = credential.map(str::to_owned);
            let change = server.serve_request(request, Responder::Phone(reply), live)?;
            assert!(change.is_none());
            Ok::<_, String>(response.try_recv().unwrap())
        };
        let join = "/api/operator/join";
        let invalid = call(join, None, Some(json!({"code":42})))?;
        assert_eq!(invalid.status, "400 Bad Request");
        let wrong = call(join, None, Some(json!({"code":"expired"})))?;
        assert_eq!(wrong.status, "403 Forbidden");
        let joined = call(join, None, Some(json!({"code":code})))?;
        let identity: Value = serde_json::from_slice(&joined.body).unwrap();
        assert_eq!(identity["client"], "phone-1");
        let token = identity["credential"].as_str().unwrap();
        for (credential, state, replay) in [
            (None, "200 OK", "403 Forbidden"),
            (Some("expired"), "403 Forbidden", "403 Forbidden"),
            (Some(token), "200 OK", "409 Conflict"),
        ] {
            let info = call("/api/operator", credential, None)?;
            let metadata: Value = serde_json::from_slice(&info.body).unwrap();
            assert_eq!(metadata["authorized"], credential == Some(token));
            assert!(metadata.get("join_url").is_none());
            assert!(metadata.get("qr").is_none());
            assert_eq!(call("/api/state", credential, None)?.status, state);
            assert_eq!(call("/api/replay", credential, None)?.status, replay);
        }
        assert_eq!(live.report(), initial);
        Ok(())
    })
    .unwrap();
}
