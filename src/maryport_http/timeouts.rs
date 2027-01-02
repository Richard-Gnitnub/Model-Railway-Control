//! Real loopback traffic through the cab reader, dispatcher and response writer.

use std::net::Shutdown;

use model_railway_control::{
    handover::{Owner, SessionRecoveryReason},
    maryport_live::replay_operating_session,
};

use super::{tests::test_server, *};

pub(super) const RUN: u64 = 17;
pub(super) const CAB: &str = "local-driver";

pub(super) fn exchange(
    server: &mut Server,
    live: &mut MaryportLive<'_, '_>,
    message: &str,
    end_request: bool,
) -> (u16, Value) {
    let mut client = TcpStream::connect(server.listener.local_addr().unwrap()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    client.write_all(message.as_bytes()).unwrap();
    if end_request {
        client.shutdown(Shutdown::Write).unwrap();
    }
    let (mut socket, _) = server.listener.accept().unwrap();
    if let Some(request) = read_request(
        &mut socket,
        &server.host,
        &server.origin,
        &server.audit,
        "cab",
        live.revision(),
    ) {
        let reset = server
            .serve_request(request, Responder::Local(socket), live)
            .unwrap();
        assert!(reset.is_none());
    } else {
        drop(socket);
    }
    let mut response = String::new();
    client.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let code = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (code, serde_json::from_str(body).unwrap())
}

pub(super) fn post(server: &Server, body: &Value) -> String {
    let payload = body.to_string();
    format!(
        "POST /api/cab HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
        server.host,
        server.origin,
        payload.len()
    )
}

#[test]
fn expired_body_budget_rejects_even_a_buffered_final_byte() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut socket, _) = listener.accept().unwrap();
    client.write_all(b"}").unwrap();
    let mut body = b"{".to_vec();
    let start = Instant::now();
    let deadline = start + REQUEST_TIMEOUT;
    let result = read_more(&mut socket, &mut body, 2, deadline, || deadline);
    assert_eq!(result, Err(("408 Request Timeout", "Request timed out.")));
    assert_eq!(body, b"{");

    // The first refusal must leave the byte on the socket. Read it now,
    // starting within budget but returning exactly at the deadline.
    let mut times = [start, deadline].into_iter();
    let clock = || times.next().unwrap();
    let result = read_more(&mut socket, &mut body, 2, deadline, clock);
    assert_eq!(result, Err(("408 Request Timeout", "Request timed out.")));
    assert_eq!(body, b"{");
    assert!(times.next().is_none());
}

#[test]
fn stalled_and_truncated_requests_never_dispatch_a_partial_command() {
    let mut server = test_server();
    let start = json!({"action":"start", "client":CAB, "run_id":RUN});
    let complete = post(&server, &start);
    let partial_body = &complete[..complete.len() - 1];
    let partial_header = complete.split_once("Content-Length:").unwrap().0;
    with_maryport_live_features(RUN, None, None, LiveFeatures::default(), |live| {
        let initial = live.report();
        for partial in [partial_header, partial_body] {
            // An open writer stalls. A half-closed writer sends EOF instead.
            for (closed, expected) in [(false, 408), (true, 400)] {
                let (code, error) = exchange(&mut server, live, partial, closed);
                assert_eq!(code, expected);
                assert!(error["error"].is_string());
                assert_eq!(live.report(), initial);
            }
        }
        let (code, reply) = exchange(&mut server, live, &complete, false);
        assert_eq!(code, 200);
        assert_eq!(reply["outcome"], "applied");
        assert_eq!(live.snapshot().status, LiveStatus::Running);
        Ok(())
    })
    .unwrap();
}

// No tick between takeover and the request. A booked passenger path is available.
fn moving_shunter(live: &mut MaryportLive<'_, '_>, at: Instant) -> Result<LiveSnapshot, String> {
    let start = CabRequest::Start {
        run_id: RUN,
        client: CAB.into(),
    };
    assert_eq!(live.command(start, at)?, Outcome::Applied);
    for _ in 0..20 {
        live.tick(at);
        let state = live.snapshot().state;
        if state.railway.locomotives.iter().any(|train| {
            train.active_route.as_deref() == Some("shunt-to-siding") && train.speed_mm_per_tick > 0
        }) {
            let acquire = CabRequest::Acquire {
                run_id: RUN,
                client: CAB.into(),
            };
            let outcome = live.operator_command("shunter", acquire, at)?;
            assert_eq!(outcome, Outcome::Acquired);
            let snapshot = live.snapshot();
            assert_eq!(snapshot.state.leases["shunter"].owner, Owner::Manual);
            assert!(snapshot.state.railway.locks.contains_key("point:xo3-yard"));
            return Ok(snapshot);
        }
    }
    Err("No moving shunter in the passenger dispatch window".into())
}

const FEATURES: LiveFeatures = LiveFeatures {
    live_language: true,
    session_recovery: true,
    layout_effects: false,
};
const SILENCE: Duration = Duration::from_secs(6);

#[test]
fn a_complete_local_stop_preempts_traction_before_a_due_tick() -> Result<(), String> {
    let run = getrandom::u64().unwrap();
    let mut server = tests::test_server_for(run);
    server.phone = None;
    with_maryport_live_features(RUN, None, None, FEATURES, |live| {
        let now = Instant::now();
        let moving = moving_shunter(live, now)?;
        let epoch = moving.state.leases["shunter"].epoch;
        let zero = CabRequest::Speed {
            run_id: RUN,
            client: CAB.into(),
            epoch,
            speed_step: 0,
        };
        assert_eq!(live.command(zero, now)?, Outcome::Applied);
        let index = moving
            .state
            .railway
            .locomotives
            .iter()
            .position(|train| train.id == "shunter")
            .unwrap();
        for _ in 0..20 {
            live.tick(now);
            if live.snapshot().state.railway.locomotives[index].speed_mm_per_tick == 0 {
                break;
            }
        }
        let before = live.snapshot().state;
        let parked = &before.railway.locomotives[index];
        assert_eq!(parked.speed_mm_per_tick, 0);
        assert_eq!(before.leases["shunter"].requested_speed_mm_per_tick, 0);
        assert!(before.railway.locks.contains_key("point:xo3-yard"));
        assert!(before.emergency_stop.is_none());

        // Both complete commands are on the local listener before the writer selects speed.
        let send = |body| {
            let mut socket = TcpStream::connect(&server.host).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            socket.write_all(post(&server, &body).as_bytes()).unwrap();
            socket
        };
        let speed = send(json!({
            "action":"speed","client":CAB,"run_id":RUN,"epoch":epoch,"speed_step":10
        }));
        let body = json!({"action":"emergency_stop","client":CAB,"run_id":RUN});
        let message = post(&server, &body);
        let stop = send(body);
        // Witness the complete second request at the server without consuming its bytes.
        let queue = &mut server.local_queue;
        queue.collect(&server.listener, Instant::now(), 2).unwrap();
        let stream = &queue.waiting[1].0;
        stream.set_read_timeout(Some(REQUEST_TIMEOUT)).unwrap();
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        let mut bytes = vec![0; message.len()];
        while stream.peek(&mut bytes).unwrap() < message.len() {
            assert!(Instant::now() < deadline, "incomplete local stop");
            thread::yield_now();
        }
        assert_eq!(bytes, message.as_bytes());

        fn dispatch(server: &mut Server, live: &mut MaryportLive<'_, '_>) -> Result<(), String> {
            let next = server.local_queue.next(&server.listener).unwrap();
            let (mut stream, _, admitted) = next.unwrap();
            let mut request = read_request(
                &mut stream,
                &server.host,
                &server.origin,
                &server.audit,
                "cab",
                live.revision(),
            )
            .unwrap();
            request.started = admitted;
            let change = server.serve_request(request, Responder::Local(stream), live)?;
            assert!(change.is_none());
            Ok(())
        }
        dispatch(&mut server, live)?;
        let first = live.snapshot().state;
        // Model the next writer iteration with a tick due before its next local read.
        assert!(server.tick(live, Instant::now())?.is_none());
        let after = live.snapshot().state;
        if first.emergency_stop.is_none() {
            dispatch(&mut server, live)?;
        }
        let stopped = live.snapshot().state;
        assert!(stopped.emergency_stop.is_some());
        assert_eq!(stopped.railway.locks, before.railway.locks);
        assert_eq!(stopped.leases["shunter"].owner, Owner::Manual);
        assert_eq!(stopped.leases["shunter"].client.as_deref(), Some(CAB));
        assert_eq!(stopped.leases["shunter"].epoch, epoch);
        assert_eq!(stopped.leases["shunter"].requested_speed_mm_per_tick, 0);
        let reply = io::read_to_string(stop).unwrap();
        assert!(reply.starts_with("HTTP/1.1 200"));
        let reply = io::read_to_string(speed).unwrap();
        let report = live.operating_session_report().unwrap();
        assert_eq!(replay_operating_session(&report)?, report);
        let data = crate::audit_test::read(None, run, 2);
        let rows: Vec<Value> = data
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let train = &after.railway.locomotives[index];
        let observed = (
            reply.lines().next().unwrap(),
            first.leases["shunter"].requested_speed_mm_per_tick,
            train.speed_mm_per_tick,
            train.position_mm,
        );
        let expected = ("HTTP/1.1 409 Conflict", 0, 0, parked.position_mm);
        assert_eq!(
            observed, expected,
            "speed reply, demand, speed and position"
        );
        assert_eq!(train.block, parked.block);
        assert!(first.emergency_stop.is_some());
        assert_eq!(rows[0]["action"], "emergency_stop");
        assert_eq!(rows[0]["decision"], "accepted");
        assert_eq!(rows[1]["action"], "speed");
        assert_eq!(rows[1]["decision"], "refused");
        assert_eq!(rows[1]["reason"], "superseded_by_stop");
        Ok(())
    })
}

#[test]
fn cab_loss_precedes_dispatch_of_a_previously_valid_language_command() {
    let cases = [
        ("text", Duration::ZERO),
        ("text", SILENCE),
        ("voice", SILENCE),
    ];
    for (source, age) in cases {
        with_maryport_live_features(RUN, None, None, FEATURES, |live| {
            let mut server = test_server();
            let before = moving_shunter(live, Instant::now() - age)?;
            let request = post(
                &server,
                &json!({
                    "action":"language_command", "run_id":RUN, "client":"dispatcher",
                    "observed_revision":before.revision, "source":source,
                    "text":"Send passenger via Up main"
                }),
            );
            let (code, reply) = exchange(&mut server, live, &request, false);
            assert_eq!(code, 200);
            let outcome = &reply["language"]["outcome"];
            let after = live.snapshot().state;
            assert_eq!(after.railway.tick, before.state.railway.tick);
            if age.is_zero() {
                assert_eq!(outcome["result"], "granted");
                let lift_out = &after.railway.locks["block:up-ne-liftout"];
                assert_eq!(lift_out.locomotive, "passenger");
            } else {
                assert_eq!(outcome["type"], "stale_context");
                assert!(reply["language"]["intent"].is_null());
                assert_eq!(after.railway.locks, before.state.railway.locks);
                let hold = after.session_recovery.unwrap();
                assert_eq!(hold.reason, SessionRecoveryReason::CabDisconnected);
                assert!(!hold.standstill_verified);
            }
            let report = live.operating_session_report().unwrap();
            assert_eq!(replay_operating_session(&report)?, report);
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn tv_cannot_report_an_expired_owner_between_ticks() {
    with_maryport_live_features(RUN, None, None, FEATURES, |live| {
        let mut server = test_server();
        let before = moving_shunter(live, Instant::now() - SILENCE)?;
        let poll = format!("GET /api/state HTTP/1.1\r\nHost: {}\r\n\r\n", server.host);
        let (code, tv) = exchange(&mut server, live, &poll, false);
        assert_eq!(code, 200);
        assert_eq!(tv["state"]["recovery_required"], true);
        let after = live.snapshot();
        assert_eq!(after.state.railway.locks, before.state.railway.locks);
        assert_eq!(after.state.railway.tick, before.state.railway.tick);
        let lease = &after.state.leases["shunter"];
        assert!(lease.client.is_none());
        assert_eq!(lease.requested_speed_mm_per_tick, 0);
        assert_eq!(exchange(&mut server, live, &poll, false).1, tv);
        let report = live.operating_session_report().unwrap();
        assert_eq!(replay_operating_session(&report)?, report);
        Ok(())
    })
    .unwrap();
}

#[test]
fn idle_poll_persists_one_disconnect_before_the_next_movement_tick() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("maryport-cab-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("session.json");
    let result = with_maryport_live_features(RUN, None, None, FEATURES, |live| {
        let mut server = test_server();
        let before = moving_shunter(live, Instant::now() - SILENCE)?;
        server.checkpoint = Some(CheckpointStore::open(&path)?);
        let now = Instant::now();
        server.poll_cab_timeouts(live, now)?;
        let held = live.snapshot();
        assert_eq!(held.state.railway.tick, before.state.railway.tick);
        assert_eq!(held.state.railway.locks, before.state.railway.locks);
        assert_eq!(held.revision, before.revision + 1);
        let report = live.operating_session_report().unwrap();
        server.poll_cab_timeouts(live, now + Duration::from_secs(6))?;
        assert_eq!(live.operating_session_report().unwrap(), report);

        let store = server.checkpoint.as_ref().unwrap();
        let saved = store.load_committed()?;
        with_maryport_live_features(RUN + 1, None, None, FEATURES, |restarted| {
            saved.restore(restarted)?;
            let after = restarted.snapshot();
            let hold = after.state.session_recovery.unwrap();
            assert_eq!(hold.reason, SessionRecoveryReason::Restart);
            assert!(!hold.ready());
            assert_eq!(after.state.railway.locks, held.state.railway.locks);
            let restored = restarted.operating_session_report().unwrap();
            assert!(restored.inputs.starts_with(&report.inputs));
            assert_eq!(replay_operating_session(&restored)?, restored);
            Ok(())
        })
    });
    fs::remove_dir_all(dir).unwrap();
    result
}
