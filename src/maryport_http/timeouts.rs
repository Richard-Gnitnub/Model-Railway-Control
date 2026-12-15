//! Real loopback traffic through the cab reader, dispatcher and response writer.

use std::net::Shutdown;

use model_railway_control::{
    handover::{Owner, SessionRecoveryReason},
    maryport_live::replay_operating_session,
};

use super::{tests::test_server, *};

const RUN: u64 = 17;
const CAB: &str = "local-driver";

fn exchange(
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
    if let Some(request) = read_request(&mut socket, &server.host, &server.origin) {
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

fn post(server: &Server, body: &Value) -> String {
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

// Last cab contact was six seconds before HTTP dispatch. No movement tick
// occurs in between. A booked passenger path is available at this point.
fn expired_shunter(live: &mut MaryportLive<'_, '_>) -> Result<LiveSnapshot, String> {
    let at = Instant::now() - Duration::from_secs(6);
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

#[test]
fn cab_loss_precedes_dispatch_of_a_previously_valid_language_command() {
    for source in ["text", "voice"] {
        with_maryport_live_features(RUN, None, None, FEATURES, |live| {
            let mut server = test_server();
            let before = expired_shunter(live)?;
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
            assert_eq!(reply["language"]["outcome"]["type"], "stale_context");
            assert!(reply["language"]["intent"].is_null());
            let after = live.snapshot().state;
            assert_eq!(after.railway.tick, before.state.railway.tick);
            assert_eq!(after.railway.locks, before.state.railway.locks);
            let hold = after.session_recovery.unwrap();
            assert_eq!(hold.reason, SessionRecoveryReason::CabDisconnected);
            assert!(!hold.standstill_verified);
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
        let before = expired_shunter(live)?;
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
