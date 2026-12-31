use super::*;
use model_railway_control::maryport_live::replay_operating_session;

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
        let date = |value| {
            json!({"action":"set_operating_date", "run_id":run, "client":"desk", "date":value})
        };
        let time = |minute| {
            json!({
                "action":"set_layout_time", "run_id":run, "client":"desk", "minute_of_day":minute
            })
        };
        for (body, expected) in [
            (date("private-value"), 409),
            (time(1440), 409),
            (date("2026-03-29"), 200),
            (time(90), 409),
        ] {
            let before = live.revision();
            let request = post(&server, &body);
            assert_eq!(exchange(&mut server, live, &request, true).0, expected);
            if expected == 409 {
                assert_eq!(live.revision(), before);
            }
        }
        Ok(())
    })?;
    let data = crate::audit_test::read(None, run, 4);
    assert!(!data.contains("private-value"));
    let expected = ["invalid_date", "invalid_time", "applied", "missing_hour"];
    for (line, reason) in data.lines().zip(expected) {
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["reason"], reason);
        assert_eq!(row["decision"] == "accepted", reason == "applied");
    }
    Ok(())
}
