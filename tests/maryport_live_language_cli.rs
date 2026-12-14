use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

use model_railway_control::{
    handover::Outcome,
    maryport_live::{
        CabRequest, LanguageSource, LiveFeatures, LiveSnapshot, LiveStatus, MaryportLive,
        MaryportPilot, OperatingSessionReport, with_maryport_live_features,
    },
    timetable::MovementStatus,
};
use serde_json::{Value, json};

const RUN_ID: u64 = 81;
const CLIENT: &str = "test-maryport-dispatcher";
const PASSENGER: &str = "passenger";
const SHUNTER: &str = "shunter";
const ROUTE: &str = "passenger-via-up";
const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");

struct Trial<'a, 'track, 'run> {
    live: &'a mut MaryportLive<'track, 'run>,
    now: Instant,
}

impl Trial<'_, '_, '_> {
    fn snapshot(&self) -> LiveSnapshot {
        self.live.snapshot()
    }

    fn start(&mut self) {
        assert_eq!(
            self.live.command(
                CabRequest::Start {
                    run_id: RUN_ID,
                    client: CLIENT.to_owned(),
                },
                self.now,
            ),
            Ok(Outcome::Applied)
        );
    }

    fn request(&mut self, source: LanguageSource, text: &str) -> Value {
        let revision = self.snapshot().revision;
        self.request_at(RUN_ID, CLIENT, revision, source, text)
    }

    fn request_at(
        &mut self,
        run_id: u64,
        client: &str,
        revision: usize,
        source: LanguageSource,
        text: &str,
    ) -> Value {
        serde_json::to_value(
            self.live
                .language_command(run_id, client, revision, source, text),
        )
        .expect("language response")
    }

    fn until(&mut self, mut expected: impl FnMut(&LiveSnapshot) -> bool) -> LiveSnapshot {
        for _ in 0..500 {
            let seen = self.snapshot();
            if expected(&seen) {
                return seen;
            }
            assert_ne!(seen.status, LiveStatus::Complete, "condition missed");
            self.now += Duration::from_millis(80);
            self.live.tick(self.now);
        }
        panic!("condition missed after 500 ticks");
    }

    fn finish(&mut self) -> OperatingSessionReport {
        self.until(|snapshot| snapshot.status == LiveStatus::Complete);
        let report = self
            .live
            .operating_session_report()
            .expect("finished session");
        assert_eq!(report.operating_session.movements.len(), 9);
        assert!(
            report
                .operating_session
                .movements
                .iter()
                .all(|movement| { movement.status == MovementStatus::Completed })
        );
        report
    }
}

fn trial(
    enabled: bool,
    action: impl FnOnce(&mut Trial<'_, '_, '_>) -> OperatingSessionReport,
) -> OperatingSessionReport {
    with_maryport_live_features(
        RUN_ID,
        None,
        Some(MaryportPilot::SignalledTimetable),
        LiveFeatures {
            layout_effects: true,
            live_language: enabled,
            ..LiveFeatures::default()
        },
        |live| {
            Ok(action(&mut Trial {
                live,
                now: Instant::now(),
            }))
        },
    )
    .expect("run fixed-clock Maryport")
}

fn active_route<'a>(snapshot: &'a LiveSnapshot, locomotive: &str) -> Option<&'a str> {
    snapshot
        .state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == locomotive)
        .expect("rostered train")
        .active_route
        .as_deref()
}

fn replay(bytes: &[u8]) -> Output {
    let mut child = Command::new(BINARY)
        .args(["replay", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start CLI replay");
    child
        .stdin
        .take()
        .expect("replay input")
        .write_all(bytes)
        .expect("send report");
    child.wait_with_output().expect("read replay")
}

fn assert_replays(report: &OperatingSessionReport) {
    let original = serde_json::to_string_pretty(report).unwrap() + "\n";
    let replayed = replay(original.as_bytes());
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );
    assert_eq!(replayed.stdout, original.as_bytes());
}

#[test]
fn command_refusals_keep_the_railway_unchanged_and_voice_uses_the_booked_path() {
    let report = trial(true, |trial| {
        trial.start();
        let opening = trial.snapshot();
        let request = "Send passenger via Up main";
        let intended = json!({"type":"reserve_route","locomotive":PASSENGER,"route":ROUTE});
        assert!(active_route(&opening, SHUNTER).is_some());
        assert!(active_route(&opening, PASSENGER).is_none());

        let unauthorised = trial.request_at(
            RUN_ID,
            "withrottle-forged",
            opening.revision,
            LanguageSource::Text,
            request,
        );
        assert_eq!(unauthorised["outcome"]["type"], "unauthorized");
        assert!(unauthorised["intent"].is_null());

        let stale = trial.request_at(
            RUN_ID,
            CLIENT,
            opening.revision - 1,
            LanguageSource::Voice,
            request,
        );
        assert_eq!(stale["outcome"]["type"], "stale_context");
        assert!(stale["intent"].is_null());

        let ambiguous = trial.request(
            LanguageSource::Text,
            "Send passenger via Up main or Down main",
        );
        assert_eq!(ambiguous["outcome"]["type"], "ambiguous");
        assert!(ambiguous["intent"].is_null());

        let wrong_route = trial.request(LanguageSource::Text, "Move passenger via Down main");
        assert_eq!(wrong_route["outcome"]["type"], "not_booked");
        assert_eq!(wrong_route["intent"]["route"], "passenger-via-down");

        let conflicting = trial.request(LanguageSource::Text, request);
        assert_eq!(conflicting["intent"], intended);
        assert_eq!(
            conflicting["outcome"],
            json!({"type":"control","result":"route_conflict"})
        );
        assert_eq!(trial.snapshot().state, opening.state);

        let available =
            trial.until(|snapshot| active_route(snapshot, SHUNTER) == Some("shunt-to-siding"));
        assert!(active_route(&available, PASSENGER).is_none());
        let spoken = trial.request(LanguageSource::Voice, "Please, send passenger via Up main.");
        assert_eq!(spoken["intent"], intended);
        assert_eq!(
            spoken["outcome"],
            json!({"type":"control","result":"granted"})
        );
        let dispatched = trial.snapshot();
        assert_eq!(active_route(&dispatched, PASSENGER), Some(ROUTE));
        assert!(!dispatched.state.railway.locks.is_empty());

        let duplicate = trial.request_at(
            RUN_ID,
            CLIENT,
            available.revision,
            LanguageSource::Voice,
            request,
        );
        assert_eq!(duplicate["outcome"]["type"], "stale_context");
        assert_eq!(trial.snapshot().state, dispatched.state);
        trial.finish()
    });

    assert_replays(&report);
    let mut forged = serde_json::to_value(&report).unwrap();
    let inputs = forged["inputs"].as_array_mut().expect("recorded inputs");
    let successful_voice = inputs
        .iter_mut()
        .find(|event| {
            event["type"] == "language_command"
                && event["source"] == "voice"
                && event["reply"]["outcome"]["result"] == "granted"
        })
        .expect("recorded granted voice request");
    successful_voice["reply"]["intent"]["route"] = json!("passenger-via-down");
    assert!(
        !replay(&serde_json::to_vec(&forged).unwrap())
            .status
            .success()
    );
}

#[test]
fn unattended_timetable_dispatches_after_the_language_window() {
    let report = trial(true, |trial| {
        trial.start();
        let during_window = trial.until(|snapshot| snapshot.state.railway.tick == 12);
        assert!(active_route(&during_window, PASSENGER).is_none());
        assert!(
            during_window
                .operating_session
                .expect("timetable")
                .movements
                .iter()
                .any(|movement| movement.locomotive == SHUNTER
                    && movement.status == MovementStatus::Completed)
        );
        let departure = trial.until(|snapshot| active_route(snapshot, PASSENGER) == Some(ROUTE));
        assert!(departure.state.railway.tick >= 20);
        trial.finish()
    });
    assert_replays(&report);
}

#[test]
fn language_opt_in_returns_a_refusal_on_other_sessions() {
    let report = trial(false, |trial| {
        trial.start();
        let before = trial.snapshot();
        let refused = trial.request(LanguageSource::Text, "Send passenger via Up main");
        assert_eq!(refused["outcome"]["type"], "disabled");
        assert_eq!(trial.snapshot().state, before.state);
        trial.finish()
    });
    assert!(!report.live_language);
    assert_replays(&report);

    let display = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/tv-display/monitor.html");
    let output = Command::new(BINARY)
        .arg("serve-maryport")
        .arg(display)
        .args(["127.0.0.1:0", "100", "--signal-pilot", "--live-language"])
        .output()
        .expect("validate live language pilot selection");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("requires a signalled virtual timetable")
    );
}
