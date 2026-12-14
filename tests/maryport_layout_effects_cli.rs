use std::{
    collections::BTreeSet,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

use model_railway_control::{
    handover::{
        HandoverEvent, HandoverState, Outcome, RouteSignalProof, SidingDetectorOccupancy,
        SignalAspect,
    },
    maryport_live::{
        CabRequest, LayoutWeather, LiveSnapshot, LiveStatus, MaryportLive, MaryportPilot,
        OperatingSessionInput, OperatingSessionReport, with_maryport_live_environment,
    },
    shunting::ShuntingObservation,
    timetable::MovementStatus,
};
use serde_json::Value;

const RUN_ID: u64 = 70;
const CLIENT: &str = "layout-effects-test";
const SIGNAL: &str = "up-lift-out";
const PASSENGER: &str = "passenger";
const BINARY: &str = env!("CARGO_BIN_EXE_model-railway-control");

fn train<'a>(state: &'a HandoverState, id: &str) -> &'a ShuntingObservation {
    state
        .railway
        .locomotives
        .iter()
        .find(|train| train.id == id)
        .expect("rostered train")
}

fn scene(snapshot: &LiveSnapshot) -> Value {
    serde_json::to_value(snapshot).expect("public snapshot")["layout_effects"].clone()
}

fn replay(input: &[u8]) -> Output {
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
        .write_all(input)
        .expect("send replay input");
    child.wait_with_output().expect("read replay")
}

fn assert_replay(report: &OperatingSessionReport) {
    let original = serde_json::to_string_pretty(report).expect("serialize session") + "\n";
    let result = replay(original.as_bytes());
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout, original.as_bytes());
}

struct Trial<'a, 'track, 'run> {
    live: &'a mut MaryportLive<'track, 'run>,
    now: Instant,
}

impl Trial<'_, '_, '_> {
    fn command(&mut self, request: CabRequest) -> Outcome {
        self.live
            .command(request, self.now)
            .expect("current cab request")
    }

    fn weather(&mut self, weather: LayoutWeather) -> Outcome {
        self.command(CabRequest::SetWeather {
            run_id: RUN_ID,
            client: CLIENT.into(),
            weather,
        })
    }

    fn start(&mut self, drill: bool) {
        let request = if drill {
            CabRequest::StartDrill {
                run_id: RUN_ID,
                client: CLIENT.into(),
            }
        } else {
            CabRequest::Start {
                run_id: RUN_ID,
                client: CLIENT.into(),
            }
        };
        assert_eq!(self.command(request), Outcome::Applied);
    }

    fn tick(&mut self) -> LiveSnapshot {
        self.now += Duration::from_millis(100);
        self.live.tick(self.now);
        self.live.snapshot()
    }

    fn until(&mut self, mut condition: impl FnMut(&LiveSnapshot) -> bool) -> LiveSnapshot {
        let mut snapshot = self.live.snapshot();
        for _ in 0..500 {
            if condition(&snapshot) {
                return snapshot;
            }
            assert_ne!(snapshot.status, LiveStatus::Complete, "condition missed");
            snapshot = self.tick();
        }
        panic!("condition missed at tick {}", snapshot.state.railway.tick);
    }

    fn finish(&mut self) -> OperatingSessionReport {
        let done = self.until(|snapshot| snapshot.status == LiveStatus::Complete);
        assert!(done.state.railway.locks.is_empty());
        let report = self
            .live
            .operating_session_report()
            .expect("finished recording");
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
}

#[test]
fn weather_and_lighting_replay_without_changing_any_railway_transition() {
    let run = |effects| {
        with_maryport_live_environment(
            RUN_ID,
            None,
            Some(MaryportPilot::SignalledTimetable),
            effects,
            |live| {
                let mut trial = Trial {
                    live,
                    now: Instant::now(),
                };
                let ready = trial.live.snapshot();
                if effects {
                    assert_eq!(scene(&ready)["minute_of_day"], 990);
                    assert_eq!(scene(&ready)["lighting"], "day");
                    assert_eq!(scene(&ready)["weather"], "clear");
                } else {
                    assert!(scene(&ready).is_null());
                    assert_eq!(trial.weather(LayoutWeather::Rain), Outcome::NoAuthority);
                }
                trial.start(false);
                let mut lighting = BTreeSet::new();
                while trial.live.snapshot().status != LiveStatus::Complete {
                    let snapshot = trial.tick();
                    let tick = snapshot.state.railway.tick;
                    if effects {
                        let before = scene(&snapshot);
                        lighting.insert(
                            before["lighting"]
                                .as_str()
                                .expect("layout lighting")
                                .to_owned(),
                        );
                        assert_eq!(
                            before["minute_of_day"].as_u64(),
                            Some((990 + 10 * tick) % 1440)
                        );
                        let change = match tick {
                            8 => Some((LayoutWeather::Rain, "rain")),
                            58 => Some((LayoutWeather::Fog, "fog")),
                            92 => Some((LayoutWeather::Clear, "clear")),
                            _ => None,
                        };
                        if let Some((weather, expected)) = change {
                            assert_eq!(trial.weather(weather), Outcome::Applied);
                            let changed = trial.live.snapshot();
                            assert_eq!(changed.state, snapshot.state);
                            assert!(changed.revision > snapshot.revision);
                            assert_eq!(scene(&changed)["weather"], expected);
                            assert_eq!(trial.weather(weather), Outcome::Applied);
                            assert_eq!(trial.live.snapshot().revision, changed.revision);
                        }
                    }
                    assert!(tick < 350, "timetable did not complete");
                }
                if effects {
                    assert_eq!(
                        lighting.iter().map(String::as_str).collect::<Vec<_>>(),
                        ["dawn", "day", "dusk", "night"]
                    );
                }
                Ok(trial.finish())
            },
        )
        .expect("run fixed-clock Maryport weather comparison")
    };
    let baseline = run(false);
    let with_effects = run(true);
    let mut observed = with_effects.handover.clone();
    let sample_at = observed
        .scenario
        .events
        .iter()
        .position(|event| matches!(event, HandoverEvent::SidingDetectorSample { .. }))
        .expect("fresh simulated radio observation");
    observed.scenario.events.remove(sample_at);
    let sample = observed.steps.remove(sample_at);
    assert!(sample.commands.is_empty());
    assert!(sample.acknowledgements.is_empty());
    assert!(sample.route_decisions.is_empty());
    for step in &mut observed.steps[sample_at..] {
        step.sequence -= 1;
        assert_eq!(
            step.state.siding_detector.take(),
            sample.state.siding_detector
        );
    }
    assert_eq!(observed, baseline.handover);
    assert_eq!(with_effects.operating_session, baseline.operating_session);
    assert_eq!(
        with_effects
            .inputs
            .iter()
            .filter(|input| !matches!(input, OperatingSessionInput::SetWeather { .. }))
            .collect::<Vec<_>>(),
        baseline.inputs.iter().collect::<Vec<_>>()
    );
    let weather_commands = with_effects
        .inputs
        .iter()
        .filter(|input| matches!(input, OperatingSessionInput::SetWeather { .. }))
        .count();
    assert_eq!(weather_commands, 3);

    assert_cue_evidence(&with_effects);
    assert_replay(&with_effects);

    let mut forged = serde_json::to_value(&with_effects).unwrap();
    let first_cue = &mut forged["layout_effects"]["cues"][0];
    first_cue["block"] = Value::String("fabricated-block".to_owned());
    assert!(
        !replay(&serde_json::to_vec(&forged).unwrap())
            .status
            .success()
    );
}

fn assert_cue_evidence(report: &OperatingSessionReport) {
    let encoded = serde_json::to_value(report).unwrap();
    let cues = encoded["layout_effects"]["cues"]
        .as_array()
        .expect("recorded cues");
    let mut kinds = BTreeSet::new();
    for (index, cue) in cues.iter().enumerate() {
        assert_eq!(cue["id"].as_u64(), Some(index as u64 + 1));
        let id = cue["locomotive"].as_str().expect("observed locomotive");
        let seq = cue["sequence"].as_u64().expect("cue evidence");
        let position = report
            .handover
            .steps
            .iter()
            .position(|step| step.sequence as u64 == seq)
            .expect("cue refers to a handover step");
        let step = &report.handover.steps[position];
        let previous = position
            .checked_sub(1)
            .map_or(&report.handover.initial, |position| {
                &report.handover.steps[position].state
            });
        assert_eq!(cue["tick"].as_u64(), Some(step.state.railway.tick));
        let before = train(previous, id);
        let now = train(&step.state, id);
        let kind = cue["kind"].as_str().expect("known cue");
        kinds.insert(kind);
        match kind {
            "departure" => {
                assert_eq!(before.speed_mm_per_tick, 0);
                assert!(now.speed_mm_per_tick > 0);
                assert_eq!(cue["block"], now.block);
            }
            "passing" => {
                assert_ne!(before.block, now.block);
                assert!(now.speed_mm_per_tick > 0);
                assert_eq!(cue["block"], now.block);
            }
            "arrival" => {
                assert!(before.active_route.is_some() && now.active_route.is_none());
                assert_eq!(now.speed_mm_per_tick, 0);
                assert_eq!(cue["block"], now.block);
            }
            "signal_at_danger" => {
                let signal = step
                    .state
                    .route_signals
                    .iter()
                    .find(|signal| cue["signal"] == signal.id)
                    .expect("protecting signal for radio report");
                assert_eq!(signal.aspect, SignalAspect::Red);
                assert!(signal.holds_movement);
                assert_eq!(signal.proof, RouteSignalProof::FeedbackLost);
                assert_eq!(signal.locomotive, id);
                assert_eq!(now.active_route.as_deref(), Some(signal.route.as_str()));
                assert_eq!(now.speed_mm_per_tick, 0);
                assert_eq!(step.state.leases[id].requested_speed_mm_per_tick, 0);
                assert!(
                    step.state
                        .railway
                        .locks
                        .values()
                        .any(|lock| { lock.locomotive == id && lock.route == signal.route })
                );
                assert_eq!(cue["block"], now.block);
            }
            "brake_test" => {
                assert!(
                    matches!(&report.handover.scenario.events[position], HandoverEvent::CoupleWagon { locomotive } if locomotive == id)
                );
                assert_eq!(step.outcome, Some(Outcome::Applied));
                assert_eq!(now.speed_mm_per_tick, 0);
                assert_eq!(step.state.leases[id].requested_speed_mm_per_tick, 0);
                assert!(
                    step.state
                        .railway
                        .locks
                        .values()
                        .any(|lock| lock.locomotive == id)
                );
                assert_eq!(cue["block"], now.block);
            }
            "wagon_set_out" => {
                let sample = step
                    .state
                    .siding_detector
                    .as_ref()
                    .expect("fresh siding sample");
                assert!(matches!(&report.handover.scenario.events[position],
                    HandoverEvent::SidingDetectorSample {
                        block,
                        reported: SidingDetectorOccupancy::Occupied,
                        sample_id,
                    } if block == "goods-siding" && *sample_id == sample.sample_id));
                assert_eq!(step.outcome, Some(Outcome::Applied));
                assert_eq!(sample.block, "goods-siding");
                assert_eq!(sample.reported, SidingDetectorOccupancy::Occupied);
                assert!(!sample.disagreement);
                assert_eq!(id, "shunter");
                assert_eq!(now.block, "headshunt");
                assert_eq!(now.active_route, None);
                assert_eq!(now.speed_mm_per_tick, 0);
                assert_eq!(step.state.leases[id].requested_speed_mm_per_tick, 0);
                let wagon = step.state.railway.wagon.as_ref().expect("parked wagon");
                assert_eq!(wagon.attached_to, None);
                assert_eq!(wagon.block.as_deref(), Some("goods-siding"));
                assert_eq!(
                    step.state.railway.occupancy["goods-siding"].as_deref(),
                    Some(wagon.id.as_str())
                );
                assert!(step.state.railway.train_separation.is_none());
            }
            _ => panic!("unexpected effect cue {kind}"),
        }
    }
    assert_eq!(
        cues.iter()
            .filter(|cue| cue["kind"] == "wagon_set_out")
            .count(),
        1
    );
    let mut expected = BTreeSet::from([
        "arrival",
        "brake_test",
        "departure",
        "passing",
        "wagon_set_out",
    ]);
    if report
        .inputs
        .contains(&OperatingSessionInput::StartSignalDrill)
    {
        expected.insert("signal_at_danger");
    }
    assert_eq!(kinds, expected);
}

#[test]
fn only_the_verified_stop_at_danger_prompts_a_driver_call() {
    let report = with_maryport_live_environment(
        RUN_ID,
        None,
        Some(MaryportPilot::SignalledTimetable),
        true,
        |live| {
            let mut trial = Trial {
                live,
                now: Instant::now(),
            };
            trial.start(true);
            let lost = trial.until(|snapshot| {
                snapshot.state.route_signals.iter().any(|signal| {
                    signal.id == SIGNAL && signal.proof == RouteSignalProof::FeedbackLost
                })
            });
            let stopped =
                trial.until(|snapshot| train(&snapshot.state, PASSENGER).speed_mm_per_tick == 0);
            assert_eq!(stopped.state.railway.locks, lost.state.railway.locks);
            let cue_ids = |snapshot: &LiveSnapshot| {
                scene(snapshot)["cues"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|cue| cue["signal"] == SIGNAL && cue["kind"] == "signal_at_danger")
                    .map(|cue| cue["id"].as_u64().unwrap())
                    .collect::<Vec<_>>()
            };
            assert!(train(&lost.state, PASSENGER).speed_mm_per_tick > 0);
            assert!(cue_ids(&lost).is_empty());
            let before = cue_ids(&stopped);
            assert_eq!(before.len(), 1);
            for _ in 0..3 {
                assert_eq!(cue_ids(&trial.tick()), before);
            }
            assert_eq!(
                trial.command(CabRequest::RestoreSignalProof {
                    run_id: RUN_ID,
                    client: CLIENT.into()
                }),
                Outcome::Applied
            );
            let awaiting = trial.live.snapshot();
            assert_eq!(cue_ids(&awaiting), before);
            assert_eq!(
                trial.command(CabRequest::AcknowledgeSignalProof {
                    run_id: RUN_ID,
                    client: CLIENT.into()
                }),
                Outcome::Applied
            );
            let cleared = trial.until(|snapshot| {
                snapshot
                    .state
                    .route_signals
                    .iter()
                    .any(|signal| signal.id == SIGNAL && signal.aspect == SignalAspect::Green)
            });
            assert_eq!(cue_ids(&cleared), before);
            assert_eq!(train(&cleared.state, PASSENGER).speed_mm_per_tick, 0);
            assert_eq!(stopped.state.railway.locks, cleared.state.railway.locks);
            Ok(trial.finish())
        },
    )
    .expect("exercise the signalled effects drill");
    assert_cue_evidence(&report);
    assert_replay(&report);
}

#[test]
fn layout_effects_require_a_signalled_virtual_timetable() {
    let display = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/tv-display/monitor.html");
    let output = Command::new(BINARY)
        .arg("serve-maryport")
        .arg(display)
        .args(["127.0.0.1:0", "100", "--signal-pilot", "--layout-effects"])
        .output()
        .expect("validate pilot selection at startup");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("require a signalled virtual timetable")
    );
}
