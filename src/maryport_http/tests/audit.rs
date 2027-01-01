use super::*;
use model_railway_control::maryport_live::replay_operating_session;

#[test]
fn refused_command_retains_its_action_after_transport_redaction() {
    let run = 1 + getrandom::u64().unwrap() % (RUN_ID_LIMIT - 1);
    let audit = Audit::start(run);
    let command = CabRequest::Start {
        run_id: run,
        client: "unverified".into(),
    };
    let envelope = test_request("/api/cab", Some(json!({"action":"redacted"})));
    let entry = audit::cab(0, None, None, &envelope, Some(&command));
    audit.record(entry.result(false, "pairing_required"));
    drop(audit);

    let data = crate::audit_test::read(None, run, 1);
    let row: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(row["action"], "start");
    assert_eq!(row["target"], "railway");
    assert_eq!(row["operator"], "unknown");
    assert_eq!(row["decision"], "refused");
    assert_eq!(row["reason"], "pairing_required");
    assert!(!data.contains("unverified"));
}

#[test]
fn unpaired_refusals_leave_the_cab_in_control_under_lock() -> Result<(), String> {
    use crate::maryport_http::timeouts::{exchange, post};

    let run = 1 + getrandom::u64().unwrap() % (RUN_ID_LIMIT - 1);
    let mut server = test_server_for(run);
    let origin = server.phone.as_ref().unwrap().origin().to_owned();
    let pilot = Some(MaryportPilot::SignalledTimetable);
    with_maryport_live_features(run, None, pilot, LiveFeatures::default(), |live| {
        let command = |action| json!({"action":action, "run_id":run, "client":"desk"});
        let start = command("start");
        let ready = live.snapshot();
        let refused = post_language(&mut server, live, &origin, None, &start);
        assert_eq!(refused.status, "403 Forbidden");
        assert_eq!(live.snapshot().status, LiveStatus::Ready);
        assert!(live.snapshot().state == ready.state);
        assert_eq!(live.revision(), ready.revision);

        let local = post(&server, &start);
        let (status, reply) = exchange(&mut server, live, &local, true);
        assert_eq!(status, 200);
        assert_eq!(reply["outcome"], "applied");
        for _ in 0..20 {
            live.tick(Instant::now());
            let trains = live.snapshot().state.railway.locomotives;
            if trains.iter().any(|train| {
                train.active_route.as_deref() == Some("shunt-to-siding")
                    && train.speed_mm_per_tick > 0
            }) {
                break;
            }
        }
        let take = post(&server, &command("acquire"));
        let (status, reply) = exchange(&mut server, live, &take, true);
        assert_eq!(status, 200);
        assert_eq!(reply["outcome"], "acquired");
        let before = live.snapshot();
        let lease = &before.state.leases["shunter"];
        assert_eq!(lease.client.as_deref(), Some("desk"));
        assert!(!before.state.railway.locks.is_empty());
        let report = live.operating_session_report().unwrap();
        let history = serde_json::to_vec_pretty(&report).unwrap();

        let stop = command("emergency_stop");
        let mut goods = command("manual_goods");
        goods["operation"] = json!("start");
        for body in [goods, command("private-label"), stop.clone()] {
            let response = post_language(&mut server, live, &origin, None, &body);
            assert_eq!(response.status, "403 Forbidden");
            assert!(live.snapshot().state == before.state);
            assert_eq!(live.revision(), before.revision);
            let current = live.operating_session_report().unwrap();
            assert!(serde_json::to_vec_pretty(&current).unwrap() == history);
        }
        let replay = replay_operating_session(&report)?;
        assert!(serde_json::to_vec_pretty(&replay).unwrap() == history);
        let mut heartbeat = command("heartbeat");
        heartbeat["epoch"] = json!(lease.epoch);
        for body in [heartbeat, stop] {
            let message = post(&server, &body);
            let (status, reply) = exchange(&mut server, live, &message, true);
            assert_eq!(status, 200);
            assert_eq!(reply["outcome"], "applied");
        }
        let stopped = live.snapshot().state;
        assert!(stopped.emergency_stop.is_some());
        assert_eq!(stopped.railway.locks, before.state.railway.locks);
        Ok(())
    })?;
    drop(server);

    let expected = [
        ("phone", "start", "railway", "pairing_required"),
        ("cab", "start", "railway", "applied"),
        ("cab", "acquire", "shunter", "acquired"),
        ("phone", "manual_goods.start", "shunter", "pairing_required"),
        ("phone", "unknown", "unknown", "pairing_required"),
        ("phone", "emergency_stop", "railway", "pairing_required"),
        ("cab", "heartbeat", "shunter", "applied"),
        ("cab", "emergency_stop", "railway", "applied"),
    ];
    let data = crate::audit_test::read(None, run, expected.len());
    assert!(!data.contains("private-label") && !data.contains("desk"));
    for (line, (source, action, target, reason)) in data.lines().zip(expected) {
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["source"], source);
        assert_eq!(row["operator"], "unknown");
        assert_eq!(row["action"], action);
        assert_eq!(row["target"], target);
        assert_eq!(row["reason"], reason);
        if source == "phone" {
            assert_eq!(row["decision"], "refused");
            assert!(row["transfers"].as_array().unwrap().is_empty());
        } else {
            assert_eq!(row["decision"], "accepted");
        }
    }
    Ok(())
}

#[test]
fn observer_requests_leave_only_the_cab_decisions_and_one_stop_latch() -> Result<(), String> {
    use crate::maryport_http::timeouts::{exchange, post};

    let run = 1 + getrandom::u64().unwrap() % (RUN_ID_LIMIT - 1);
    let mut server = test_server_for(run);
    with_maryport_live_features(run, None, None, LiveFeatures::default(), |live| {
        let address = server.listener.local_addr().unwrap();
        for (path, status) in [
            ("/", "303 See Other"),
            ("/tv", "200 OK"),
            ("/cab", "200 OK"),
            ("/favicon.ico", "204 No Content"),
            ("/api/operator", "200 OK"),
            ("/api/state", "200 OK"),
            ("/api/replay", "409 Conflict"),
        ] {
            let mut client = TcpStream::connect(address).unwrap();
            let (socket, _) = server.listener.accept().unwrap();
            let request = test_request(path, None);
            let change = server.serve_request(request, Responder::Local(socket), live)?;
            assert!(change.is_none());
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            assert!(response.starts_with(&format!("HTTP/1.1 {status}")));
            assert!(!response.contains("duplicate_of"));
        }
        let command = |action| json!({"action":action, "run_id":run, "client":"desk"});
        let start = post(&server, &command("start"));
        let stop = post(&server, &command("emergency_stop"));
        assert_eq!(exchange(&mut server, live, &stop, true).0, 409);
        assert_eq!(exchange(&mut server, live, &start, true).0, 200);
        assert_eq!(exchange(&mut server, live, &start, true).0, 409);
        live.tick(Instant::now());
        let locked = live.snapshot().state.railway.locks;
        assert!(!locked.is_empty());
        for _ in 0..2 {
            let (status, reply) = exchange(&mut server, live, &stop, true);
            assert_eq!(status, 200);
            assert_eq!(reply["outcome"], "applied");
            assert_eq!(live.snapshot().state.railway.locks, locked);
        }
        Ok(())
    })?;
    drop(server);
    let data = crate::audit_test::read(None, run, 5);
    let rows: Vec<Value> = data
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows[0]["reason"], "not_running");
    assert_eq!(rows[1]["decision"], "accepted");
    assert_eq!(rows[2]["reason"], "already_started");
    assert_eq!(rows[3]["decision"], "accepted");
    assert_eq!(rows[4]["decision"], "duplicate");
    assert_eq!(rows[4]["duplicate_of"], 4);
    Ok(())
}

#[test]
fn paired_phone_attempts_survive_reopening_without_changing_replay() -> Result<(), String> {
    let run = 1 + getrandom::u64().unwrap() % (RUN_ID_LIMIT - 1);
    let mut server = test_server_for(run);
    let phone = server.phone.as_mut().unwrap();
    let invite = phone.metadata(true, false, &[]);
    let (_, code) = invite["join_url"]
        .as_str()
        .unwrap()
        .split_once("#join=")
        .unwrap();
    let join = json!({"code":code}).to_string();
    let joined = phone.join(join.as_bytes()).unwrap();
    let token = joined["credential"].as_str().unwrap();
    let client = joined["client"].as_str().unwrap();
    assert!(client == "phone-1");
    let features = LiveFeatures {
        live_language: true,
        ..LiveFeatures::default()
    };
    let pilot = Some(MaryportPilot::SignalledTimetable);
    let revision = with_maryport_live_features(run, None, pilot, features, |live| {
        let mut send =
            |live: &mut MaryportLive<'_, '_>, body, target: Option<&str>, status: &str| {
                let mut request = test_request("/api/cab", Some(body));
                request.credential = Some(token.into());
                request.locomotive = target.map(str::to_owned);
                let (reply, response) = mpsc::sync_channel(1);
                let change = server.serve_request(request, Responder::Phone(reply), live)?;
                assert!(change.is_none());
                let response = response.try_recv().unwrap();
                assert_eq!(response.status, status);
                Ok::<Value, String>(serde_json::from_slice(&response.body).unwrap())
            };
        let start = json!({"action":"start", "client":client, "run_id":run});
        let started = send(live, start.clone(), None, "200 OK")?;
        assert_eq!(started["outcome"], "applied");
        let text = json!({
            "action":"language_command", "client":client, "run_id":run,
            "observed_revision":live.revision(), "source":"text", "text":"private-note"
        });
        let refused = send(live, text, None, "200 OK")?;
        assert_eq!(refused["language"]["outcome"]["type"], "unsupported");

        for _ in 0..19 {
            live.tick(Instant::now());
            let trains = live.snapshot().state.railway.locomotives;
            if trains.iter().any(|train| {
                train.id == "shunter" && train.active_route.as_deref() == Some("shunt-to-siding")
            }) {
                break;
            }
        }
        let voice = json!({
            "action":"language_command", "client":client, "run_id":run,
            "observed_revision":live.revision(), "source":"voice",
            "text":"Please, send passenger via Up main."
        });
        let dispatched = send(live, voice, None, "200 OK")?;
        assert_eq!(dispatched["language"]["outcome"]["result"], "granted");
        live.tick(Instant::now());
        let acquire = json!({"action":"acquire", "client":client, "run_id":run});
        let taken = send(live, acquire.clone(), Some("shunter"), "200 OK")?;
        assert_eq!(taken["outcome"], "acquired");
        let before = live.snapshot();
        assert!(!before.state.railway.locks.is_empty());
        let lease = &before.state.leases["shunter"];
        assert!(lease.client.as_deref() == Some(client));
        let report = live.operating_session_report().unwrap();
        let history = serde_json::to_vec_pretty(&report).unwrap();

        let foreign = json!({
            "action":"release", "client":"forged-claim", "run_id":run, "epoch":lease.epoch
        });
        let malformed = json!({
            "action":"speed", "client":client, "run_id":run, "epoch":lease.epoch, "speed_step":256
        });
        for (body, train, status) in [
            (foreign, "shunter", "403 Forbidden"),
            (start, "shunter", "400 Bad Request"),
            (acquire.clone(), "private-train", "200 OK"),
            (acquire, "passenger", "200 OK"),
            (malformed, "shunter", "400 Bad Request"),
        ] {
            let reply = send(live, body, Some(train), status)?;
            if status == "200 OK" {
                assert_eq!(reply["outcome"], "no_authority");
            }
            assert!(live.snapshot().state == before.state);
            assert_eq!(live.revision(), before.revision);
            let current = live.operating_session_report().unwrap();
            assert!(serde_json::to_vec_pretty(&current).unwrap() == history);
        }
        let replay = replay_operating_session(&report)?;
        assert!(serde_json::to_vec_pretty(&replay).unwrap() == history);
        Ok(before.revision)
    })?;
    drop(server);

    let expected = [
        ("start", "railway", "accepted", "applied"),
        ("text_command", "railway", "refused", "unsupported"),
        ("voice_command", "passenger-via-up", "accepted", "granted"),
        ("acquire", "shunter", "accepted", "acquired"),
        ("release", "shunter", "refused", "wrong_phone"),
        (
            "start",
            "shunter",
            "refused",
            "Unexpected locomotive selection.",
        ),
        ("acquire", "unknown", "refused", "no_authority"),
        ("acquire", "passenger", "refused", "no_authority"),
        ("speed", "shunter", "refused", "invalid_command"),
    ];
    let data = crate::audit_test::read(None, run, expected.len());
    for secret in [
        code,
        token,
        "forged-claim",
        "private-note",
        "private-train",
        "Please,",
    ] {
        assert!(!data.contains(secret));
    }
    assert_eq!(data.lines().count(), expected.len());
    for (i, (line, attempt)) in data.lines().zip(expected).enumerate() {
        let (action, target, decision, reason) = attempt;
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["session"], run);
        assert_eq!(row["sequence"], i + 1);
        assert!(row["time_us"].as_u64().unwrap() > 0);
        assert!(row["operator"] == client && row["source"] == "phone");
        assert!(row["action"] == action && row["target"] == target);
        assert!(row["decision"] == decision && row["reason"] == reason);
        if i == 3 {
            let transfer = &row["transfers"][0];
            assert_eq!(transfer["previous"], "automation");
            assert_eq!(transfer["new"], "manual");
            assert_eq!(transfer["target"], "shunter");
        } else {
            assert!(row["transfers"].as_array().unwrap().is_empty());
        }
        if i >= 3 {
            assert_eq!(row["revision"], revision);
        }
    }
    Ok(())
}

#[test]
fn clock_refusals_retain_the_cause_without_the_input() -> Result<(), String> {
    use crate::maryport_http::timeouts::{exchange, post};

    let run = 1 + getrandom::u64().unwrap() % (RUN_ID_LIMIT - 1);
    let mut server = test_server_for(run);
    let features = LiveFeatures {
        layout_effects: true,
        ..LiveFeatures::default()
    };
    let pilot = Some(MaryportPilot::SignalledTimetable);
    with_maryport_live_features(run, None, pilot, features, |live| {
        let date = |value| json!({"action":"set_operating_date", "run_id":run, "client":"desk", "date":value});
        let time = |minute| {
            json!({
                "action":"set_layout_time", "run_id":run, "client":"desk", "minute_of_day":minute
            })
        };
        for (body, expected) in [
            (date("private-value"), 409),
            (time(65536), 400),
            (time(1440), 409),
            (date("2026-03-29"), 200),
            (time(90), 409),
        ] {
            let before = live.revision();
            let request = post(&server, &body);
            assert_eq!(exchange(&mut server, live, &request, true).0, expected);
            if expected != 200 {
                assert_eq!(live.revision(), before);
            }
        }
        Ok(())
    })?;
    let data = crate::audit_test::read(None, run, 5);
    assert!(!data.contains("private-value"));
    let expected = [
        "invalid_date",
        "invalid_command",
        "invalid_time",
        "applied",
        "missing_hour",
    ];
    for (line, reason) in data.lines().zip(expected) {
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["reason"], reason);
        assert_eq!(row["decision"] == "accepted", reason == "applied");
    }
    Ok(())
}
